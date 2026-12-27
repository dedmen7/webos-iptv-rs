pub(super) mod audio;
pub(super) mod caption_clock;
mod captions;
pub(super) mod continuity;
pub(super) mod opening;
mod recovery;
pub(super) mod seek;
mod speed;
mod vod_health;
pub(super) use captions::{back_from_subtitles, switch_subtitle_language};
pub(super) use vod_health::VodHealth;
pub(super) mod preparation;
use super::i18n::{message, tr};
use super::sources::SubtitleProvider;
use super::{
    App, CONFIG_KEY, LIBRARY_KEY, Playback, Shared, View, find_item, focus, io, live, on, sources,
    ui,
};
use crate::{
    catalog::{Item, Kind, Language, http_url, language},
    live_feeds::FeedSample,
    live_routes::{Choice, FEED_TRIAL_THRESHOLD_MS, Format},
    series::SeriesProgress,
    stable_hash::StableHasher,
    subtitles::{self, Download, Subtitle, SubtitleLanguage},
    sync::Timing,
};
use js_sys::{Array, Reflect};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Blob, BlobPropertyBag, HtmlElement, HtmlInputElement, HtmlMediaElement, HtmlTrackElement,
    TextTrack, TextTrackKind, TextTrackMode,
};

#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace=window,js_name=sierusPair)]
    fn paired(
        video: &web_sys::HtmlVideoElement,
        picture: &str,
        audio: &str,
        plan: &str,
        start: f64,
    ) -> bool;
    #[wasm_bindgen(js_namespace = window, js_name = sierusSource)]
    fn stream_source(video: &web_sys::HtmlVideoElement, current: bool) -> String;
    #[wasm_bindgen(js_namespace = window, js_name = sierusSet)]
    fn set_stream(video: &web_sys::HtmlVideoElement, url: &str);
    #[wasm_bindgen(js_namespace = window, js_name = sierusResume)]
    fn native_resume(video: &web_sys::HtmlVideoElement, url: &str, start_ms: f64) -> bool;
    #[wasm_bindgen(js_namespace = window, js_name = sierusReload)]
    fn reload_stream(video: &web_sys::HtmlVideoElement);
    #[wasm_bindgen(js_namespace = window, js_name = sierusFailed)]
    fn stream_failed(video: &web_sys::HtmlVideoElement) -> bool;
    #[wasm_bindgen(js_namespace = window, js_name = sierusPreferHls)]
    fn prefer_hls() -> bool;
    #[wasm_bindgen(js_namespace = window, js_name = sierusTryHls)]
    fn try_hls(video: &web_sys::HtmlVideoElement) -> bool;
}

// Allow for a single media clock update without replaying an entire keyframe interval.
const RESUME_TOLERANCE_SECONDS: f64 = 0.25;
const LIVE_PRELOAD_DELAY_MS: i32 = 450;
const LIVE_PRELOAD_LIMIT_MS: i32 = 12_000;
const STREAM_START_TIMEOUT_MS: i32 = 18_000;
const RESUME_NO_METADATA_MS: i32 = 5_000;
const NATIVE_PREFIX_GRACE_MS: f64 = 4_000.;
const IDLE_PREFIX_GRACE_MS: f64 = 1_000.;
const NATIVE_CLOCK_GRACE_MS: f64 = 10_000.;
const RESUME_STALL_MS: f64 = 6_000.;
const UHD_RESUME_STALL_MS: f64 = 12_000.;
const UHD_SEEK_STALL_MS: f64 = 24_000.;
const SUPERSEDED_SEEK_STALL_MS: f64 = 8_000.;
const RESUME_PREROLL_SECONDS: f64 = 12.;
const MAX_RESUME_RECONNECTS: u8 = 2;
const LIVE_NO_METADATA_TIMEOUT_MS: i32 = 6_000;
const KNOWN_LIVE_ROUTE_TIMEOUT_MS: i32 = 9_000;
const LIVE_STALL_SECONDS: i64 = 8;
const LIVE_RECOVERY_RESET_SECONDS: i64 = 30;
const MAX_LIVE_RETRIES: u8 = 3;
pub(super) const LIVE_ROUTES_KEY: &str = "iptv-rs.live-routes";
pub(super) const LIVE_FEEDS_KEY: &str = "iptv-rs.live-feeds";
const STREAM_FAILED: &str = "Deze stream kon niet worden afgespeeld.";
const STREAM_RECONNECTING: &str = "Verbinding herstellen…";
const RADIO_LOADING: &str = "Radiozender laden…";
const SYNC_UNAVAILABLE: &str = "Automatische controle niet beschikbaar voor deze stream.";
const LIVE_LOADING_MESSAGES: &[&str] = &[
    "Even de antenne rechtzetten…",
    "SIERUS zoekt beeld…",
    "De zender komt eraan…",
];

#[derive(Default)]
pub(super) struct StreamHealth {
    observation: Option<StreamProgress>,
    retries: u8,
    user_paused: bool,
}

struct StreamProgress {
    position: f64,
    advanced_at: i64,
    stable_since: i64,
}

impl StreamHealth {
    fn stalled(&mut self, position: f64, now: i64) -> bool {
        let progress = self.observation.get_or_insert(StreamProgress {
            position,
            advanced_at: now,
            stable_since: now,
        });
        let stopped_for = now.saturating_sub(progress.advanced_at);
        if (position - progress.position).abs() >= 0.05 {
            if stopped_for > 3 {
                progress.stable_since = now;
            }
            progress.position = position;
            progress.advanced_at = now;
            if now.saturating_sub(progress.stable_since) >= LIVE_RECOVERY_RESET_SECONDS {
                self.retries = 0;
            }
            return false;
        }
        stopped_for >= LIVE_STALL_SECONDS
    }
}

pub(super) struct LiveRoute {
    key: String,
    choice: Option<Choice>,
    source: String,
    physical_id: String,
    epg_id: String,
    url: url::Url,
    startup: Option<StartupClock>,
    awaiting_picture: bool,
    fallback: Option<Box<StreamUrls>>,
    previous_urls: Vec<url::Url>,
    donor_limit_ms: Option<u32>,
    minimum_size: Option<(u32, u32)>,
    full_hd_trial: bool,
}

fn media_clock_ms() -> f64 {
    web_sys::window()
        .and_then(|window| window.performance())
        .map_or_else(js_sys::Date::now, |clock| clock.now())
}

impl LiveRoute {
    fn trial_limit_ms(&self) -> Option<u32> {
        self.donor_limit_ms
            .or_else(|| self.choice.as_ref()?.trial_limit_ms)
    }

    fn current(&self, video: &web_sys::HtmlVideoElement) -> bool {
        stream_source(video, true) == self.url.as_str()
            && stream_source(video, false) == self.url.as_str()
    }
}

#[derive(Clone, Copy)]
enum StartupClock {
    Cold { started_at: f64 },
    Focused { started_at: f64, idle_ms: f64 },
}

impl StartupClock {
    fn cold() -> Self {
        Self::Cold {
            started_at: media_clock_ms(),
        }
    }

    fn elapsed_ms(self) -> Option<u32> {
        let now = media_clock_ms();
        let elapsed = match self {
            Self::Cold { started_at } => now - started_at,
            Self::Focused {
                started_at,
                idle_ms,
            } => now - started_at - idle_ms,
        };
        (0.0..=f64::from(STREAM_START_TIMEOUT_MS))
            .contains(&elapsed)
            .then(|| elapsed.round().max(1.0) as u32)
    }
}

struct PreloadedStream {
    url: url::Url,
    load_started_at: Option<f64>,
    decoded_at: Option<f64>,
}

impl PreloadedStream {
    fn startup(&self, video: &web_sys::HtmlVideoElement, selected_at: f64) -> Option<StartupClock> {
        let current = stream_source(video, true);
        if (!current.is_empty() && current != self.url.as_str()) || video.seeking() {
            return None;
        }
        let (started_at, idle_ms) = match (self.load_started_at, self.decoded_at) {
            (Some(start), Some(decoded)) => (start, selected_at - decoded),
            (_, _) if has_picture(video) => return None,
            (Some(start), None) if video.network_state() == HtmlMediaElement::NETWORK_LOADING => {
                (start, 0.)
            }
            (None, None) if video.ready_state() == HtmlMediaElement::HAVE_NOTHING => {
                (selected_at, 0.)
            }
            _ => return None,
        };
        Some(StartupClock::Focused {
            started_at,
            idle_ms,
        })
    }
}

fn has_picture(video: &web_sys::HtmlVideoElement) -> bool {
    video.ready_state() >= HtmlMediaElement::HAVE_CURRENT_DATA
        && video.video_width() > 0
        && video.video_height() > 0
}

struct StreamUrls {
    primary: url::Url,
    alternate: Option<url::Url>,
    live_route: Option<LiveRoute>,
}

pub(super) struct LivePreload {
    key: String,
    revision: u64,
    sequence: u64,
    stream: Option<PreloadedStream>,
}

#[derive(Clone, Copy, PartialEq)]
enum StreamSwitch {
    Error,
    Resolution,
    Deadline,
    NoMetadata,
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SavedSubtitle {
    Off,
    Disabled(Box<SavedSubtitle>),
    Embedded(EmbeddedTrack),
    External {
        subtitle: Subtitle,
        timing: SubtitleTiming,
    },
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct EmbeddedTrack {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    edition: Option<String>,
    id: String,
    label: String,
    language: Language,
    cc: bool,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
pub(super) struct SubtitleTiming {
    #[serde(flatten)]
    clock: Timing,
    auto: bool,
    #[serde(default)]
    manual_choice: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<[u8; 16]>,
}

impl Playback {
    fn current_timing(&self) -> SubtitleTiming {
        SubtitleTiming {
            clock: self.subtitle_timing,
            auto: self.sync_enabled,
            manual_choice: self.manual_subtitle,
            scope: self.subtitle_scope,
        }
    }
}

#[derive(Default)]
pub(super) struct ResumePlayback {
    position: f64,
    deferred_seek: Option<f64>,
    stalled_seek: Option<StalledSeek>,
    uhd: bool,
    metadata_at: f64,
    metadata_timeout: bool,
    awaiting_duration: bool,
    retry_after: Option<i64>,
    retries: u8,
    native: Option<NativeStart>,
    user_paused: bool,
    reconnect_at: Option<f64>,
    buffer: Option<ResumeBuffer>,
    reconnects: u8,
    interrupted: bool,
}

struct StalledSeek {
    position: f64,
    since: f64,
    buffered_end: Option<f64>,
}

fn last_buffered_time(video: &web_sys::HtmlVideoElement) -> Option<f64> {
    let ranges = video.buffered();
    match ranges.length().checked_sub(1) {
        Some(i) => ranges
            .end(i)
            .ok()
            .filter(|end| end.is_finite() && *end >= 0.),
        None => Some(0.),
    }
}

struct ResumeBuffer {
    started_at: f64,
    deadline: f64,
    furthest_frame: Option<f64>,
}

fn has_native_start(video: &web_sys::HtmlVideoElement) -> bool {
    video
        .query_selector("source[data-resume]")
        .ok()
        .flatten()
        .is_some()
}

fn is_uhd(video: &web_sys::HtmlVideoElement) -> bool {
    video.video_height() > 1080 || video.video_width() > 1920
}

impl ResumePlayback {
    fn initialize(&mut self, video: &web_sys::HtmlVideoElement) {
        let duration = video.duration();
        self.awaiting_duration = !duration.is_finite() || duration <= 0.;
        if self.awaiting_duration || (self.position >= duration && !self.uhd && !is_uhd(video)) {
            return;
        }
        self.uhd |= is_uhd(video);
        let last = (duration - RESUME_TOLERANCE_SECONDS).max(0.);
        self.position = self.position.min(last);
        if let Some(target) = &mut self.deferred_seek {
            *target = target.min(last);
        }
        if self.retry_after.is_none() {
            self.reset_timer();
            self.metadata_at = media_clock_ms();
            self.metadata_timeout = false;
        }
        self.retry_after = Some(io::now() + 2);
        if has_native_start(video) {
            self.native = Some(NativeStart {
                preroll: None,
                playing_since: None,
                waiting_for_range: false,
            });
        } else {
            self.native = None;
            self.seek_direct(video);
        }
    }

    fn destination(&self) -> f64 {
        self.deferred_seek.unwrap_or(self.position)
    }

    fn apply_deferred(&mut self) {
        if let Some(target) = self.deferred_seek.take() {
            self.position = target;
        }
    }

    fn seek_direct(&mut self, video: &web_sys::HtmlVideoElement) {
        let target = self.destination();
        video.set_current_time(target);
        // webOS can ignore a seek before ranges are known. Keep that command until the clock runs.
        if video.seeking() || (video.current_time() - target).abs() <= RESUME_TOLERANCE_SECONDS {
            self.apply_deferred();
        } else if self.uhd && super::timing::native_webos() {
            self.deferred_seek = Some(target);
        }
    }

    fn decoder_ready(&self, time: f64) -> bool {
        self.reached_target(time)
            || (self.deferred_seek.is_some()
                && !self.user_paused
                && self.retry_after.is_some()
                && self.native.is_none()
                && time.is_finite()
                && time > 0.)
    }

    fn reached_target(&self, time: f64) -> bool {
        !self.user_paused
            && self.native.is_none()
            && self.retry_after.is_some()
            && time + RESUME_TOLERANCE_SECONDS >= self.position
    }

    fn reset_timer(&mut self) {
        self.reconnect_at = None;
        self.buffer = None;
        self.stalled_seek = None;
        if let Some(start) = &mut self.native {
            start.preroll = None;
        }
    }

    fn seek_buffer_stalled(&mut self, video: &web_sys::HtmlVideoElement, now: f64) -> bool {
        let target = self.destination();
        let Some(stall) = &mut self.stalled_seek else {
            return false;
        };
        if !video.seeking()
            || video.paused()
            || (video.current_time() - stall.position).abs() > 0.05
        {
            self.stalled_seek = None;
            return false;
        }
        let end = last_buffered_time(video);
        if stall.buffered_end != end {
            stall.buffered_end = end;
            stall.since = now;
            return false;
        }
        // LG may only have buffered the opening seconds, far from either requested frame.
        let budget = if (target - self.position).abs() > RESUME_TOLERANCE_SECONDS {
            SUPERSEDED_SEEK_STALL_MS
        } else if has_native_start(video) {
            // A native reopen can still be decoding even when webOS reports an empty range.
            return false;
        } else {
            UHD_RESUME_STALL_MS
        };
        now - stall.since >= budget
            && end.is_some_and(|end| {
                end == 0. || end + RESUME_PREROLL_SECONDS < target.min(stall.position)
            })
    }

    fn last_uhd_retry(&self) -> bool {
        self.uhd
            && !self.interrupted
            && self.reconnects == MAX_RESUME_RECONNECTS
            && super::timing::native_webos()
    }

    fn needs_reconnect(&mut self, video: &web_sys::HtmlVideoElement) -> bool {
        let now = media_clock_ms();
        if let Some(retry) = self.reconnect_at {
            return now >= retry;
        }
        if self.seek_buffer_stalled(video, now) {
            return true;
        }
        let watch = self.buffer.get_or_insert(ResumeBuffer {
            started_at: now,
            deadline: now + RESUME_STALL_MS,
            furthest_frame: None,
        });
        if self.retry_after.is_none() {
            // Until metadata arrives, an active request can be the only indication of a large file.
            if super::timing::native_webos()
                && (self.uhd || video.network_state() == HtmlMediaElement::NETWORK_LOADING)
            {
                let budget = if self.reconnects == 0 && !self.interrupted {
                    f64::from(STREAM_START_TIMEOUT_MS)
                } else {
                    UHD_RESUME_STALL_MS
                };
                watch.deadline = watch.deadline.max(watch.started_at + budget);
            }
            return now >= watch.deadline;
        }
        if self.uhd || is_uhd(video) {
            let budget = if video.seeking() && super::timing::native_webos() {
                UHD_SEEK_STALL_MS
            } else {
                UHD_RESUME_STALL_MS
            };
            watch.deadline = watch.deadline.max(watch.started_at + budget);
        }
        // webOS can report the target first and then decode from an earlier keyframe.
        // Only forward progress near the target earns more time, never repeated waiting events.
        let time = video.current_time();
        if self
            .native
            .as_ref()
            .is_none_or(|start| start.preroll.is_some())
            && !video.seeking()
            && !video.paused()
            && video.ready_state() >= HtmlMediaElement::HAVE_CURRENT_DATA
            && time > 0.
            && (self.position - RESUME_PREROLL_SECONDS..self.position).contains(&time)
            && watch.furthest_frame.is_none_or(|last| time > last + 0.05)
        {
            if watch.furthest_frame.is_some() {
                watch.deadline = watch.deadline.max(now + RESUME_STALL_MS);
            }
            watch.furthest_frame = Some(time);
        }
        now >= watch.deadline
    }

    fn reset_attempt(&mut self) {
        self.native = None;
        self.retry_after = None;
        self.awaiting_duration = false;
        self.retries = 0;
        self.reset_timer();
    }
}

struct NativeStart {
    preroll: Option<std::rc::Rc<seek::Preroll>>,
    playing_since: Option<f64>,
    waiting_for_range: bool,
}

fn set_initial_stream(state: &mut App, url: &str) {
    let video = state.video();
    if let Some(play) = &state.playback
        && let Some(pair) = play.audio.pair.as_ref()
        && let Some(donor) = state
            .settings
            .source
            .playback(play.item.kind, &pair.donor, "mkv")
        && let Ok(data) = serde_json::to_string(pair)
        && super::editions::begin_pair(state, &play.item)
        && paired(
            &video,
            url,
            donor.as_str(),
            &data,
            play.resume.as_ref().map_or(0., |r| r.position),
        )
    {
        return;
    }
    // A skipped or unsupported pair runs on the native decoder and needs its recovery path.
    if let Some(play) = &mut state.playback {
        play.audio.pair = None;
    }
    if let Some(play) = &mut state.playback
        && matches!(play.item.kind, Kind::Movie | Kind::Episode)
        && let Some(resume) = &mut play.resume
        && (10.0..=2_147_483.).contains(&resume.destination())
        && super::timing::native_webos()
        && url
            .split(['?', '#'])
            .next()
            .and_then(|path| path.rsplit_once('.'))
            .is_some_and(|(_, ext)| {
                ext.eq_ignore_ascii_case("mp4") || ext.eq_ignore_ascii_case("mkv")
            })
        && native_resume(&video, url, (resume.destination() * 1000.).round())
    {
        resume.apply_deferred();
        return;
    }
    set_stream(&video, url);
}

fn check_native_resume(state: &mut App) {
    let Some(play) = state.playback.as_ref().filter(|play| {
        !play.stream_failed
            && play
                .resume
                .as_ref()
                .is_some_and(|resume| resume.native.is_some())
    }) else {
        return;
    };
    let started = play.started;
    if !started && (play.preparation.active || !pending_vod(play)) {
        return;
    }
    let video = state.video();
    let Some(resume) = state
        .playback
        .as_mut()
        .and_then(|play| play.resume.as_mut())
    else {
        return;
    };
    let target = resume.destination();
    let Some(start) = &mut resume.native else {
        return;
    };
    if resume.user_paused
        || resume.reconnect_at.is_some()
        || video.seeking()
        || video.paused()
        || video.ended()
        || state.document.hidden()
    {
        return;
    }
    let at = video.current_time();
    let now = media_clock_ms();
    if !at.is_finite() {
        return;
    }
    let elapsed_ms = now - resume.metadata_at;
    if !started {
        // webOS can expose only the opening seconds at zero and never fire playing.
        let grace = if video.network_state() == HtmlMediaElement::NETWORK_IDLE {
            IDLE_PREFIX_GRACE_MS
        } else {
            NATIVE_PREFIX_GRACE_MS
        };
        if resume.uhd
            && at == 0.
            && elapsed_ms >= grace
            && !stream_failed(&video)
            && video.ready_state() >= HtmlMediaElement::HAVE_METADATA
            && last_buffered_time(&video)
                .is_some_and(|end| end > 0. && end + RESUME_PREROLL_SECONDS < target)
            && seek::destination(&video, target).is_some_and(|(valid, _)| valid == target)
        {
            resume.native = None;
            resume.reset_timer();
            resume.seek_direct(&video);
        }
        return;
    }
    // A real first timestamp can arrive one clock update after playing reports zero.
    if at <= 0. && elapsed_ms < NATIVE_CLOCK_GRACE_MS {
        start.playing_since.get_or_insert(now);
        return;
    }
    let elapsed = start
        .playing_since
        .map_or(0., |since| ((now - since) / 1000.).clamp(0., 0.5));
    let delta = at - resume.position;
    if resume.deferred_seek.is_some() {
        // Once the user replaces the destination, never issue a corrective seek to the old one.
        if at <= 0. {
            resume.seek_direct(&video);
        }
        resume.native = None;
        return;
    }
    // LG can start on a buffered keyframe just before the destination. Seeking again discards it.
    if let Some(preroll) = &start.preroll {
        if at >= resume.position {
            resume.native = None;
        } else {
            preroll.catch_up(resume.position);
        }
        return;
    }
    if at > 0.
        && (-RESUME_PREROLL_SECONDS..-RESUME_TOLERANCE_SECONDS).contains(&delta)
        && (resume.uhd || is_uhd(&video))
        && last_buffered_time(&video).is_some_and(|end| end >= at)
    {
        start.preroll = Some(seek::Preroll::begin(&video));
        return;
    }
    if delta < -RESUME_TOLERANCE_SECONDS || delta > RESUME_TOLERANCE_SECONDS + elapsed {
        let in_range = seek::destination(&video, resume.position)
            .is_some_and(|(valid, _)| valid == resume.position);
        if start.waiting_for_range && !in_range && elapsed_ms < NATIVE_CLOCK_GRACE_MS {
            return;
        }
        video.set_current_time(resume.position);
        if !in_range
            && elapsed_ms < NATIVE_CLOCK_GRACE_MS
            && !video.seeking()
            && (video.current_time() - resume.position).abs() > RESUME_TOLERANCE_SECONDS
        {
            start.waiting_for_range = true;
            return;
        }
    }
    resume.native = None;
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum SubtitleSize {
    Original,
    #[default]
    Standard,
    Large,
}

impl SubtitleSize {
    fn value(self) -> &'static str {
        match self {
            Self::Original => "100",
            Self::Standard => "120",
            Self::Large => "150",
        }
    }
}

fn transport_state(state: &App) {
    let control = state.element("player-play");
    let paused = state.video().paused() || state.video().ended();
    if paused {
        let _ = control.set_attribute("data-paused", "");
    } else {
        let _ = control.remove_attribute("data-paused");
    }
    let _ = control.set_attribute(
        "aria-label",
        if paused {
            tr("Afspelen")
        } else {
            tr("Pauzeren")
        },
    );
}

pub fn wire(app: &Shared) -> Result<(), JsValue> {
    audio::wire(app)?;
    super::monitor::wire(app)?;
    live::wire_secondary(app)?;
    render_subtitle_size(&app.borrow());
    let video = app.borrow().video();
    let shared = app.clone();
    on(&video, "resize", move |_| {
        let mut state = shared.borrow_mut();
        opening::interrupt(&state);
        if is_uhd(&state.video())
            && let Some(resume) = state
                .playback
                .as_mut()
                .and_then(|play| play.resume.as_mut())
        {
            resume.uhd = true;
        }
    })?;
    for event in ["playing", "pause", "ended"] {
        let shared = app.clone();
        on(&video, event, move |_| {
            if let Ok(state) = shared.try_borrow() {
                transport_state(&state);
            }
        })?;
    }
    for event in ["loadstart", "loadeddata", "canplay", "resize"] {
        let shared = app.clone();
        on(&video, event, move |_| {
            observe_preload(&shared, event == "loadstart")
        })?;
    }
    let shared = app.clone();
    on(&video, "loadedmetadata", move |_| {
        let mut state = shared.borrow_mut();
        opening::interrupt(&state);
        let video = state.video();
        let mut removed_profile = false;
        if let Some(play) = &mut state.playback {
            play.preparation.wake_selection();
            let same_index = play
                .preparation
                .index
                .as_ref()
                .zip(play.subtitle_profile.as_ref())
                .is_some_and(|(index, profile)| {
                    index.video == profile.video
                        && (video.duration() - profile.duration).abs() < 0.5
                });
            if !same_index {
                play.subtitle_profile_checked = false;
                removed_profile = play.subtitle_profile.take().is_some();
            }
            play.awaiting_cross_origin = false;
            if let Some(resume) = &mut play.resume
                && (resume.retry_after.is_none() || resume.native.is_some())
            {
                resume.initialize(&video);
            }
        }
        if removed_profile {
            apply_online(&mut state);
        }
        speed::metadata(&shared, &mut state);
        audio::restore(&state);
        restore_tracks(&state);
        update_timeline(&state);
    })?;
    let shared = app.clone();
    on(&video, "timeupdate", move |_| {
        seek::observe(&shared);
        caption_clock::resume(&mut shared.borrow_mut(), caption_clock::Signal::Progress);
        check_native_resume(&mut shared.borrow_mut());
        save_position(&shared, false, false);
        continuity::update_intro(&mut shared.borrow_mut());
        update_timeline(&shared.borrow());
        preparation::on_progress(&shared);
        vod_health::remember(&mut shared.borrow_mut());
    })?;
    let shared = app.clone();
    on(&video, "seeked", move |_| {
        if let Some(resume) = shared
            .borrow_mut()
            .playback
            .as_mut()
            .and_then(|play| play.resume.as_mut())
        {
            resume.stalled_seek = None;
        }
        seek::observe(&shared);
        caption_clock::resume(&mut shared.borrow_mut(), caption_clock::Signal::Seeked);
        preparation::on_progress(&shared);
        update_timeline(&shared.borrow());
    })?;
    let shared = app.clone();
    on(&video, "durationchange", move |_| {
        let mut state = shared.borrow_mut();
        let video = state.video();
        // Some Matroska streams report an infinite duration at loadedmetadata.
        if video.ready_state() >= HtmlMediaElement::HAVE_METADATA
            && let Some(play) = state.playback.as_mut()
            && !play.stream_failed
            && !play.completed
            && let Some(resume) = play.resume.as_mut()
            && resume.awaiting_duration
            && resume.retry_after.is_none()
            && resume.reconnect_at.is_none()
        {
            resume.initialize(&video);
        }
        speed::metadata(&shared, &mut state);
        update_timeline(&state)
    })?;
    let shared = app.clone();
    let seek: HtmlInputElement = app.borrow().element("player-seek").unchecked_into();
    on(&seek, "input", move |event| {
        if let Some(input) = event
            .target()
            .and_then(|target| target.dyn_into::<HtmlInputElement>().ok())
        {
            seek::queue(&shared, seek::Move::Absolute(input.value_as_number()));
        }
    })?;
    let shared = app.clone();
    on(&video, "pause", move |_| {
        seek::observe(&shared);
        save_position(&shared, true, false);
        if paused_for_sync(&shared.borrow()) {
            super::replica::checkpoint(&shared);
        }
    })?;
    for event in ["seeking", "waiting", "pause", "ended"] {
        let shared = app.clone();
        on(&video, event, move |_| {
            preparation::reset(&mut shared.borrow_mut())
        })?;
    }
    for event in ["seeking", "waiting", "emptied", "error"] {
        let shared = app.clone();
        on(&video, event, move |_| {
            let mut state = shared.borrow_mut();
            if matches!(event, "emptied" | "error") {
                opening::interrupt(&state);
            }
            caption_clock::interrupt(&mut state);
        })?;
    }
    for event in ["playing", "pause", "waiting", "ended", "error"] {
        let shared = app.clone();
        on(&video, event, move |_| {
            update_radio_motion(&shared.borrow())
        })?;
    }
    let shared = app.clone();
    let document = app.borrow().document.clone();
    for event in ["focusin", "focusout"] {
        let shared = app.clone();
        on(&document, event, move |_| queue_live_preload(&shared))?;
    }
    on(&document, "visibilitychange", move |_| {
        if shared.borrow().document.hidden() {
            live::secondary_stop(&shared.borrow());
            continuity::cancel(&shared);
        }
        preparation::reset(&mut shared.borrow_mut());
        update_radio_motion(&shared.borrow());
        queue_live_preload(&shared);
        super::load_visible_live_programmes(&shared);
        if let Some(play) = shared.borrow_mut().playback.as_mut() {
            if let Some(health) = &mut play.stream_health {
                health.observation = None;
            }
            if let Some(health) = &mut play.vod_health {
                health.reset_clock();
            }
            if let Some(resume) = &mut play.resume {
                resume.reset_timer();
            }
        }
        if shared.borrow().document.hidden() {
            save_position(&shared, true, false);
            {
                let mut state = shared.borrow_mut();
                live::cancel_channel(&mut state);
                if let Some(play) = state.playback.as_mut() {
                    seek::suspend(play);
                }
                super::discovery::cancel_series(&mut state);
                if state
                    .live_preload
                    .take()
                    .is_some_and(|preload| preload.stream.is_some())
                {
                    release_preloaded_media(&state);
                }
            }
            if let Some(route) = shared
                .borrow_mut()
                .playback
                .as_mut()
                .and_then(|play| play.live_route.as_mut())
            {
                route.startup = None;
            }
        } else {
            seek::observe(&shared);
            focus_live_video(&shared.borrow());
            super::discovery::check_series(&shared);
        }
    })?;
    let shared = app.clone();
    let window = web_sys::window().ok_or(tr("Browservenster ontbreekt"))?;
    on(&window, "pagehide", move |_| {
        super::home::flush(&mut shared.borrow_mut());
        live::secondary_stop(&shared.borrow());
        save_position(&shared, true, false)
    })?;
    let shared = app.clone();
    on(&video, "ended", move |_| {
        opening::finish(&mut shared.borrow_mut());
        let live_version = {
            let state = shared.borrow();
            let Some(play) = &state.playback else { return };
            if play.stream_failed
                || play
                    .stream_health
                    .as_ref()
                    .is_some_and(|health| health.user_paused)
            {
                return;
            }
            play.stream_health
                .as_ref()
                .filter(|_| play.started)
                .map(|_| play.version)
        };
        if let Some(version) = live_version {
            reconnect_stream(&shared, version);
            return;
        }
        save_position(&shared, true, true);
        continuity::update_intro(&mut shared.borrow_mut());
        let has_next = next_episode_item(&shared.borrow()).is_some();
        if has_next {
            continuity::schedule(&shared);
            shared
                .borrow()
                .player_note(tr("Aflevering afgelopen · druk op OK voor de volgende"));
            show_controls(&shared);
            let state = shared.borrow();
            let play = state.element("player-play");
            let _ = play.set_attribute("aria-label", tr("Volgende aflevering"));
            if !state
                .playback
                .as_ref()
                .is_some_and(|play| play.panel_open())
            {
                focus(&state.document, &play);
            }
        } else {
            shared.borrow().player_note(tr("Einde van deze titel"));
        }
    })?;
    let shared = app.clone();
    on(&video, "stalled", move |_| {
        verify_startup(&shared, 450);
        verify_uhd_start(&shared);
    })?;
    let shared = app.clone();
    on(&video, "error", move |_| {
        if seek::transfer_failure(&shared) {
            queue_resume_reconnect(&shared);
            return;
        }
        if fallback_pair(&shared)
            || vod_health::recover(&shared, vod_health::Signal::Error)
            || retry_edition(&shared)
            || retry_direct_source(&shared)
        {
            return;
        }
        let mut state = shared.borrow_mut();
        let video = state.video();
        let Some(play) = &mut state.playback else {
            return;
        };
        if play.stream_failed
            || play.live_route.as_ref().is_some_and(|route| {
                let current = stream_source(&video, true);
                !stream_failed(&video)
                    || stream_source(&video, false) != route.url.as_str()
                    || (!current.is_empty() && current != route.url.as_str())
            })
            || play
                .stream_health
                .as_ref()
                .is_some_and(|health| health.user_paused)
        {
            return;
        }
        if play.started && play.stream_health.is_some() {
            let version = play.version;
            drop(state);
            reconnect_stream(&shared, version);
        } else if play.awaiting_cross_origin {
            play.awaiting_cross_origin = false;
            let url = stream_source(&video, false);
            video.set_cross_origin(None);
            set_stream(&video, &url);
            drop(state);
            request_play(&shared);
        } else {
            let version = play.version;
            drop(state);
            if !queue_resume_reconnect(&shared)
                && !try_alternate_stream(&shared, version, StreamSwitch::Error)
            {
                fail_stream(&shared, version);
            }
        }
    })?;
    let shared = app.clone();
    let tracks = video
        .text_tracks()
        .ok_or(tr("Ondertitelsporen ontbreken"))?;
    on(&tracks, "change", move |_| {
        // A decoder may re-enable its first caption track after we add an external file.
        let state = shared.borrow();
        if state
            .playback
            .as_ref()
            .is_some_and(|play| play.selected_subtitle.is_some())
            && let Some(track) = external_track(&state)
        {
            show_only_track(&state, Some(&track));
        }
    })?;
    let shared = app.clone();
    on(&tracks, "addtrack", move |_| {
        let state = shared.borrow();
        restore_tracks(&state);
        if state.playback.as_ref().is_some_and(|play| play.panel) {
            render_results(&state);
        }
    })?;
    let shared = app.clone();
    on(&video, "playing", move |_| {
        seek::playing(&shared);
        caption_clock::resume(&mut shared.borrow_mut(), caption_clock::Signal::Ready);
        media_playing(&shared)
    })?;
    for event in ["resize", "timeupdate"] {
        let shared = app.clone();
        on(&video, event, move |_| {
            if shared
                .borrow()
                .playback
                .as_ref()
                .and_then(|play| play.live_route.as_ref())
                .is_some_and(|route| route.awaiting_picture)
            {
                media_playing(&shared);
            }
        })?;
    }
    let shared = app.clone();
    on(&video, "click", move |_| {
        let playback = shared
            .borrow()
            .playback
            .as_ref()
            .map(|play| (play.item.kind, play.panel));
        if shared
            .borrow()
            .playback
            .as_ref()
            .is_some_and(|p| p.audio.open)
        {
            audio::show(&shared, false);
            return;
        }
        let Some((kind, panel)) = playback else {
            return;
        };
        if panel {
            show_panel(&shared, false);
            return;
        }
        let live = kind == Kind::Live;
        if live && dismiss_controls(&shared) {
            return;
        }
        if !show_controls(&shared) && !live {
            toggle(&shared);
        }
    })?;
    let shared = app.clone();
    let player = app.borrow().element("player");
    on(&player, "mousemove", move |_| {
        let live = shared
            .borrow()
            .playback
            .as_ref()
            .is_some_and(|play| play.item.kind == Kind::Live);
        if !live {
            show_controls(&shared);
        }
    })?;
    let playback_monitor = app.clone();
    let shifted = app.clone();
    let app = app.clone();
    let hide_controls = Closure::<dyn FnMut()>::new(move || {
        super::home::tick(&app);
        super::replica::tick(&app);
        live::tools::habit(&mut app.borrow_mut());
        super::monitor::tick(&mut app.borrow_mut());
        check_stream_health(&playback_monitor);
        opening::tick(&playback_monitor);
        vod_health::recover(&playback_monitor, vod_health::Signal::Tick);
        seek::observe(&app);
        resume_playback(&app);
        caption_clock::tick(&mut app.borrow_mut());
        update_subtitle_sync(&app);
        continuity::tick(&app);
        let state = app.borrow();
        super::playback_report::tick(&state);
        if state.playback.as_ref().is_some_and(|play| {
            !play.panel_open()
                && !play.stream_failed
                && play.item.kind != Kind::Radio
                && play.controls_until < io::now()
                && (play.item.kind == Kind::Live
                    || (!state.video().paused() && (play.archive.is_none() || play.started)))
        }) && !state.live_guide.is_open()
            && !controls_hidden(&state)
        {
            hide_controls(&state);
        }
    });
    web_sys::window()
        .ok_or(tr("Browservenster ontbreekt"))?
        .set_interval_with_callback_and_timeout_and_arguments_0(
            hide_controls.as_ref().unchecked_ref(),
            1000,
        )?;
    hide_controls.forget();
    on(&video, "seeking", move |_| {
        let mut state = shifted.borrow_mut();
        let time = state.video().current_time();
        if let Some(timing) = state.playback.as_mut().and_then(|play| play.sync.as_mut()) {
            timing.skip(time);
        }
    })?;
    Ok(())
}

fn update_radio_motion(state: &App) {
    let player = state.element("player");
    let video = state.video();
    if player.has_attribute("data-radio")
        && !state.document.hidden()
        && state.playback.is_some()
        && !video.paused()
        && !video.ended()
        && !stream_failed(&video)
        && video.ready_state() >= HtmlMediaElement::HAVE_FUTURE_DATA
    {
        let _ = player.set_attribute("data-radio-playing", "");
    } else {
        let _ = player.remove_attribute("data-radio-playing");
    }
}

fn focused_live_key(state: &App) -> Option<String> {
    if state.view != View::Live || state.playback.is_some() || state.document.hidden() {
        return None;
    }
    let tile = state.document.active_element()?;
    tile.matches("#search-results .tile[data-cmd='item']")
        .ok()?
        .then(|| tile.get_attribute("data-value"))
        .flatten()
}

fn remember_live_focus(state: &mut App, key: String) -> u64 {
    let sequence = state.next_sequence();
    state.live_preload = Some(LivePreload {
        key,
        revision: state.revision,
        sequence,
        stream: None,
    });
    sequence
}

pub(super) fn queue_live_preload(app: &Shared) {
    let app = app.clone();
    spawn_local(async move {
        let sequence = {
            let mut state = app.borrow_mut();
            let key = focused_live_key(&state);
            if state.live_preload.as_ref().is_some_and(|preload| {
                key.as_ref() == Some(&preload.key) && preload.revision == state.revision
            }) {
                return;
            }
            if state
                .live_preload
                .take()
                .is_some_and(|preload| preload.stream.is_some())
            {
                release_preloaded_media(&state);
            }
            let Some(key) = key else { return };
            remember_live_focus(&mut state, key)
        };
        io::delay(LIVE_PRELOAD_DELAY_MS).await;
        if !preload_focused_stream(&app, sequence) {
            return;
        }
        io::delay(LIVE_PRELOAD_LIMIT_MS).await;
        let mut state = app.borrow_mut();
        if let Some(preload) = &mut state.live_preload
            && preload.sequence == sequence
            && preload.stream.take().is_some()
        {
            release_preloaded_media(&state);
        }
    });
}

fn preload_focused_stream(app: &Shared, sequence: u64) -> bool {
    let mut state = app.borrow_mut();
    let Some(preload) = state.live_preload.as_ref().filter(|preload| {
        preload.sequence == sequence
            && preload.revision == state.revision
            && focused_live_key(&state).as_ref() == Some(&preload.key)
    }) else {
        return false;
    };
    let Some(item) = find_item(&state, &preload.key).filter(|item| item.kind == Kind::Live) else {
        return false;
    };
    let Some(streams) = stream_urls(&state, &item) else {
        return false;
    };
    let video = state.video();
    video.set_cross_origin(None);
    video.set_preload("auto");
    set_stream(&video, streams.primary.as_str());
    if let Some(preload) = &mut state.live_preload {
        preload.stream = Some(PreloadedStream {
            url: streams.primary,
            load_started_at: None,
            decoded_at: None,
        });
    }
    true
}

fn observe_preload(app: &Shared, load_start: bool) {
    let mut state = app.borrow_mut();
    if state.live_preload.is_none() || state.playback.is_some() || state.document.hidden() {
        return;
    }
    let video = state.video();
    if video.seeking() || !video.paused() || stream_failed(&video) {
        return;
    }
    let revision = state.revision;
    let focused = focused_live_key(&state);
    if let Some(preload) = &mut state.live_preload
        && preload.revision == revision
        && focused.as_ref() == Some(&preload.key)
        && let Some(stream) = &mut preload.stream
        && stream_source(&video, false) == stream.url.as_str()
    {
        let current = stream_source(&video, true);
        if load_start && (current.is_empty() || current == stream.url.as_str()) {
            stream.load_started_at.get_or_insert_with(media_clock_ms);
        } else if !load_start
            && stream.decoded_at.is_none()
            && current == stream.url.as_str()
            && has_picture(&video)
        {
            stream.decoded_at = Some(media_clock_ms());
        }
    }
}

fn media_playing(shared: &Shared) {
    let save_episode = {
        let mut state = shared.borrow_mut();
        super::monitor::playing(&mut state, media_clock_ms());
        speed::metadata(shared, &mut state);
        let video = state.video();
        let visible = !state.document.hidden();
        let App {
            playback,
            live_routes,
            live_feeds,
            live_preview,
            ..
        } = &mut *state;
        let Some(play) = playback else { return };
        if play.stream_failed
            || play
                .live_route
                .as_ref()
                .is_some_and(|route| !route.current(&video))
            || (play.stream_health.as_ref().is_some_and(|health| {
                health.user_paused
                    || video.paused()
                    || video.ready_state() < HtmlMediaElement::HAVE_CURRENT_DATA
            }))
        {
            return;
        }
        if let Some(route) = &mut play.live_route {
            route.awaiting_picture = play.item.kind == Kind::Live
                && (video.video_width() == 0 || video.video_height() == 0);
            if route.awaiting_picture {
                return;
            }
            if !play.started
                && let Some((width, height)) = route.minimum_size
                && (video.video_width() < width || video.video_height() < height)
            {
                let version = play.version;
                drop(state);
                if !try_alternate_stream(shared, version, StreamSwitch::Resolution) {
                    fail_stream(shared, version);
                }
                return;
            }
        }
        let first_play = !play.started;
        if first_play && let Some(resume) = &mut play.resume {
            resume.uhd |= is_uhd(&video);
        }
        if first_play
            && (!visible || video.seeking())
            && let Some(route) = &mut play.live_route
        {
            route.startup = None;
        }
        play.started = true;
        play.completed = false;
        if first_play && pending_vod(play) {
            let (version, attempt) = (play.version, play.stream_attempt);
            let app = shared.clone();
            spawn_local(async move {
                io::delay(4200).await;
                if app.borrow().playback.as_ref().is_some_and(|p| {
                    p.version == version && p.stream_attempt == attempt && p.started
                }) {
                    verify_startup(&app, 600);
                }
            });
        }
        if first_play
            && visible
            && !video.seeking()
            && let Some(route) = &mut play.live_route
        {
            let startup = route.startup.take();
            let startup_ms = startup.and_then(StartupClock::elapsed_ms);
            let estimated = matches!(startup, Some(StartupClock::Focused { .. }));
            let now = io::now();
            if let Some(choice) = &route.choice {
                if estimated && let Some(ms) = startup_ms {
                    live_routes.success_estimated(&route.key, choice.format, now, ms);
                } else {
                    live_routes.success(&route.key, choice.format, now, startup_ms);
                }
                io::save_private(LIVE_ROUTES_KEY, live_routes);
            }
            if play.item.kind == Kind::Live
                && let Some(startup_ms) = startup_ms
            {
                let sample = FeedSample {
                    format: route.choice.as_ref().map(|choice| choice.format),
                    epg_id: &route.epg_id,
                    startup_ms,
                    width: video.video_width(),
                    height: video.video_height(),
                };
                let changed = if estimated {
                    live_feeds.record_estimated(&route.source, &route.physical_id, now, sample)
                } else {
                    live_feeds.record(&route.source, &route.physical_id, now, sample)
                };
                if changed {
                    io::save_private(LIVE_FEEDS_KEY, live_feeds);
                    live_preview.feed_changed(shared, &route.epg_id);
                }
            }
        }
        let episode = play.item.kind == Kind::Episode;
        if first_play {
            audio::restore(&state);
        }
        check_native_resume(&mut state);
        episode
    };
    if save_episode {
        save_position(shared, true, false);
    }
    let mut state = shared.borrow_mut();
    state.hide_live_loading();
    live::record_playing(&mut state);
    let live_channel = state
        .playback
        .as_ref()
        .is_some_and(|play| play.item.kind == Kind::Live);
    focus_live_video(&state);
    if state.playback.is_some() && !state.playback.as_ref().is_some_and(Playback::panel_open) {
        state.player_note("");
    }
    restore_tracks(&state);
    update_timeline(&state);
    drop(state);
    if live_channel {
        super::load_visible_live_programmes(shared);
    }
    apply_saved_profile(shared);
    preparation::on_progress(shared);
}

fn release_preloaded_media(state: &App) {
    let video = state.video();
    set_stream(&video, "");
    video.set_preload("metadata");
    video.load();
}

enum FeedSelection {
    Explore,
    Preferred,
    Measured(Option<Format>),
}

pub(super) fn secondary_url(state: &App, item: &Item) -> Option<url::Url> {
    feed_urls(state, item, FeedSelection::Preferred).map(|urls| urls.primary)
}

fn stream_urls(state: &App, item: &Item) -> Option<StreamUrls> {
    if item.kind == Kind::Live && live::tools::preferred(state, &item.id) {
        return feed_urls(state, item, FeedSelection::Preferred);
    }
    let catalog = state
        .model
        .get(&Kind::Live)
        .or_else(|| state.catalog_previews.get(&Kind::Live));
    if item.kind == Kind::Live
        && !item.epg_id.trim().is_empty()
        && let Some(catalog) = catalog
        && let Some((id, format, startup_ms)) =
            state
                .live_feeds
                .best_feed(&state.source_key, &item.id, &item.epg_id, io::now(), |id| {
                    catalog.equivalent_live_feed(item, id).is_some()
                })
        && let Some(donor) = catalog.equivalent_live_feed(item, id)
        && let Some(mut streams) = feed_urls(state, donor, FeedSelection::Measured(format))
        && let Some(route) = &mut streams.live_route
        && let Some(original) = feed_urls(state, item, FeedSelection::Preferred)
    {
        route.minimum_size =
            state
                .live_feeds
                .minimum_size(&state.source_key, &item.id, &item.epg_id, io::now());
        route.fallback = Some(Box::new(original));
        // The TV can still be starting its decoder on the first click from the cached list.
        let minimum_ms = if state.model.contains_key(&Kind::Live) {
            2000
        } else {
            4500
        };
        route.donor_limit_ms = Some(startup_ms.saturating_add(1500).clamp(minimum_ms, 12_000));
        if startup_ms >= FEED_TRIAL_THRESHOLD_MS
            && let Some(mut trial) = feed_urls(state, item, FeedSelection::Explore)
            && let Some(trial_route) = &mut trial.live_route
            && let Some(choice) = &mut trial_route.choice
            && choice.trial_against_feed(startup_ms)
        {
            // Recovery can still use the known original after the donor, without repeating the trial.
            if let Some(original) = &mut route.fallback {
                original.alternate = None;
            }
            trial_route.fallback = Some(Box::new(streams));
            return Some(trial);
        }
        return Some(streams);
    }
    if item.kind == Kind::Live
        && let Some(candidate) = catalog.and_then(|catalog| {
            catalog.full_hd_trial(item, &state.live_feeds, &state.source_key, io::now())
        })
        && let Some(mut trial) = feed_urls(state, candidate, FeedSelection::Preferred)
        && let Some(route) = &mut trial.live_route
        && let Some(original) = feed_urls(state, item, FeedSelection::Preferred)
        && trial.primary != original.primary
    {
        route.full_hd_trial = true;
        route.minimum_size = Some((1920, 1080));
        route.donor_limit_ms = Some(3000);
        route.fallback = Some(Box::new(original));
        return Some(trial);
    }
    feed_urls(state, item, FeedSelection::Explore)
}

fn feed_urls(state: &App, item: &Item, selection: FeedSelection) -> Option<StreamUrls> {
    let source = &state.settings.source;
    let mut primary = item.playback_url(source)?;
    let mut alternate = item.alternate_live_url(source, &primary);
    let key = state.library_key(item);
    let choice = if let Some(other) = &mut alternate {
        let advertised = if primary.path().ends_with(".ts") {
            Format::Ts
        } else {
            Format::Hls
        };
        let preferred = if prefer_hls() {
            Format::Hls
        } else {
            advertised
        };
        let choice = match selection {
            FeedSelection::Explore => state.live_routes.select(&key, preferred, io::now()),
            FeedSelection::Preferred => state.live_routes.preferred(&key, preferred, io::now()),
            FeedSelection::Measured(Some(format)) => Choice {
                format,
                proven: true,
                trial_limit_ms: None,
            },
            FeedSelection::Measured(None) => return None,
        };
        if choice.format != advertised {
            std::mem::swap(&mut primary, other);
        }
        Some(choice)
    } else if matches!(selection, FeedSelection::Measured(Some(_))) {
        return None;
    } else {
        None
    };
    let live_route = item.kind.is_live_stream().then(|| LiveRoute {
        key,
        choice,
        source: state.source_key.clone(),
        physical_id: item.id.clone(),
        epg_id: item.epg_id.clone(),
        url: primary.clone(),
        startup: None,
        awaiting_picture: false,
        fallback: None,
        previous_urls: Vec::new(),
        donor_limit_ms: None,
        minimum_size: None,
        full_hd_trial: false,
    });
    Some(StreamUrls {
        primary,
        alternate,
        live_route,
    })
}

pub fn start(app: &Shared, item: Item, with_subtitles: bool) {
    let streams = stream_urls(&app.borrow(), &item);
    let Some(streams) = streams else {
        app.borrow()
            .note(tr("Deze titel heeft geen geldige afspeellink."));
        return;
    };
    start_media(app, item, streams, with_subtitles, false);
}

pub(super) struct ArchivePlayback {
    guide: live::State,
    primary: url::Url,
    alternate: Option<url::Url>,
}

pub fn start_archive(
    app: &Shared,
    mut item: Item,
    title: &str,
    urls: (url::Url, Option<url::Url>),
) {
    item.kind = Kind::Movie;
    item.title = title.to_owned();
    let (primary, alternate) = urls;
    start_media(
        app,
        item,
        StreamUrls {
            primary,
            alternate,
            live_route: None,
        },
        false,
        true,
    );
}

fn start_media(app: &Shared, item: Item, streams: StreamUrls, with_subtitles: bool, archive: bool) {
    if !app.borrow().child_playable(&item) {
        return;
    }
    let StreamUrls {
        mut primary,
        mut alternate,
        live_route,
    } = streams;
    app.borrow_mut().editions.cancel();
    let mut edition = (!archive && matches!(item.kind, Kind::Movie | Kind::Episode))
        .then(|| super::editions::cached(&app.borrow(), &item))
        .flatten();
    let live_item = item.kind == Kind::Live;
    let radio_item = item.kind == Kind::Radio;
    let can_retry = alternate.is_some()
        || live_route
            .as_ref()
            .is_some_and(|route| route.fallback.is_some());
    let version = {
        let mut state = app.borrow_mut();
        let video = state.video();
        let selected_at = media_clock_ms();
        super::home::flush(&mut state);
        state.monitor = super::monitor::Monitor::start(selected_at);
        let preload = state
            .live_preload
            .take()
            .filter(|preload| {
                live_item && preload.revision == state.revision && preload.key == item.key()
            })
            .and_then(|preload| preload.stream)
            .filter(|stream| {
                stream.url == primary
                    && stream_source(&video, false) == primary.as_str()
                    && !stream_failed(&video)
            });
        if let Some(route) = &live_route
            && let Some(choice) = &route.choice
            && choice.trial_limit_ms.is_some()
        {
            state
                .live_routes
                .begin_trial(&route.key, choice.format, io::now());
        }
        if let Some(route) = &live_route
            && route.full_hd_trial
        {
            state.live_feeds.begin_trial(
                &route.source,
                &route.physical_id,
                &route.epg_id,
                io::now(),
            );
            io::save_private(LIVE_FEEDS_KEY, &state.live_feeds);
        }
        let archive_playback = archive.then(|| ArchivePlayback {
            guide: state.live_guide.archive_return(),
            primary: primary.clone(),
            alternate: alternate.clone(),
        });
        live::secondary_stop(&state);
        live::clear(&mut state);
        let series_detail = state.detail.as_ref().filter(|detail| {
            item.kind == Kind::Episode
                && detail.item.kind == Kind::Series
                && detail.item.id == item.series_id
        });
        let series = series_detail.map(|detail| detail.item.clone());
        let previous_episode_key =
            series_detail.and_then(|detail| state.previous_episode_key(detail, &item));
        let resume_at = if archive {
            0.
        } else if let Some(retry) = state
            .playback
            .as_ref()
            .filter(|play| {
                play.stream_failed && play.archive.is_none() && play.item.key() == item.key()
            })
            .and_then(|play| play.resume.as_ref())
        {
            // Retry the failed jump without writing an unconfirmed position to the library.
            retry.destination()
        } else {
            series_detail.map_or_else(
                || state.position(&item),
                |detail| state.episode_position(detail, &item),
            )
        };
        let subtitle_key = if archive {
            None
        } else {
            subtitle_key(&state, &item)
        };
        let saved_subtitle = subtitle_key.as_deref().and_then(|key| {
            let id_key = state.library_key(&item);
            [
                Some(key),
                Some(id_key.as_str()),
                previous_episode_key.as_deref(),
            ]
            .into_iter()
            .flatten()
            .find_map(|candidate| {
                let choice = state.library.subtitle_choices.get(candidate)?;
                if let SavedSubtitle::External { subtitle, timing } = choice
                    && timing.auto
                    && !timing.manual_choice
                    && !subtitles::automatic_match(&item, subtitle)
                {
                    return None;
                }
                if let SavedSubtitle::Embedded(track) = choice
                    && !subtitles::embedded_matches_edition(&item, &track.label)
                {
                    return None;
                }
                Some((
                    choice.clone(),
                    (candidate != key).then(|| candidate.to_owned()),
                ))
            })
        });
        let (mut subtitle_choice, legacy_subtitle_key) = saved_subtitle
            .map(|(choice, key)| (Some(choice), key))
            .unwrap_or_default();
        let version = state.next_sequence();
        let vod = !item.kind.is_live_stream() && !archive;
        let show_tracks = vod && !super::timing::native_webos();
        if vod
            && subtitle_choice.is_none()
            && continuity::captions(&state) == continuity::Captions::Off
        {
            subtitle_choice = Some(SavedSubtitle::Off);
        }
        let prepare = vod
            && !with_subtitles
            && match &subtitle_choice {
                Some(SavedSubtitle::External { .. }) => true,
                Some(_) => false,
                None => {
                    !item.sidecars.is_empty()
                        || !state.settings.subdl.is_empty()
                        || !state.settings.opensubtitles.is_empty()
                }
            };
        if state
            .library
            .audio_choices
            .contains_key(&audio::item_key(&state, &item))
            || with_subtitles
            || matches!(&subtitle_choice, Some(SavedSubtitle::Embedded(track)) if track.edition.is_none())
        {
            edition = None;
        }
        if let Some(choice) = &mut edition {
            if let Some(SavedSubtitle::Embedded(track)) = &subtitle_choice {
                if !track.edition.as_deref().is_some_and(|id| choice.prefer(id)) {
                    edition = None;
                }
            } else if !state.settings.alternate_audio {
                super::editions::prefer_recovery(choice);
            }
        }
        if subtitle_choice.is_none()
            && edition
                .as_mut()
                .is_some_and(|choice| !choice.preserve_captions())
        {
            edition = None;
        }
        let mut audio = audio::Audio::default();
        if let Some(choice) = edition
            && let Some(picture) = state
                .settings
                .source
                .playback(item.kind, &choice.picture, "mkv")
        {
            if picture != primary {
                audio.edition = Some(choice.picture);
                alternate = Some(std::mem::replace(&mut primary, picture));
            }
            audio.format = choice.format;
            audio.header = choice.tracks;
            if !state.settings.alternate_audio {
                audio.backups = choice.backups;
                // Only retry a version whose language and running time have been checked.
                alternate = None;
            }
            if state.settings.alternate_audio {
                audio.pair = choice.pair;
            }
        }
        let probe = vod
            && (prepare || with_subtitles)
            && primary
                .path()
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("mkv"));
        clear_external(&mut state);
        preparation::hide(&state);
        let resume_uhd = resume_at > 0. && audio.edition.is_none() && App::item_is_uhd(&item);
        state.playback = Some(Playback {
            item,
            version,
            alternate_url: alternate,
            early_retry_url: None,
            live_route,
            stream_attempt: 0,
            stream_failed: false,
            stream_health: (live_item || radio_item).then(StreamHealth::default),
            vod_health: vod.then(VodHealth::default),
            archive: archive_playback,
            last_save_attempt: resume_at,
            movie_credits: MovieCredits::Before,
            manual_seek: None,
            transition: Default::default(),
            caption_clock: (vod && super::timing::native_webos())
                .then(caption_clock::Clock::default),
            resume: (resume_at > 0.).then_some(ResumePlayback {
                position: resume_at,
                uhd: resume_uhd,
                ..Default::default()
            }),
            previous_episode_key,
            series,
            started: false,
            completed: false,
            selected_subtitle: None,
            tracks_url: None,
            subtitle_timing: Timing::default(),
            subtitle_scope: None,
            subtitle_awaiting_duration: None,
            subtitle_sections: Vec::new(),
            subtitle_profile: None,
            subtitle_profile_checked: false,
            subtitle_key,
            subtitle_choice: subtitle_choice.clone(),
            subtitle_restore_key: legacy_subtitle_key.clone(),
            initial_subtitles_pending: vod
                && !matches!(
                    subtitle_choice,
                    Some(SavedSubtitle::Off | SavedSubtitle::Disabled(_))
                ),
            preparation: preparation::Preparation::new(
                prepare,
                probe.then(|| primary.to_string()),
                with_subtitles,
            ),
            opening: (vod && resume_at == 0.).then(opening::Opening::default),
            subtitle_load: 0,
            subtitle_results: Vec::new(),
            subtitle_search: 0,
            subtitle_browse: SubtitleBrowse::Ready,
            subtitle_language: None,
            subtitle_origin: None,
            subtitle_notice: String::new(),
            manual_subtitle: false,
            panel: false,
            audio,
            controls_until: io::now() + 6,
            sync_enabled: true,
            sync_ready_since: None,
            sync_attempted: false,
            sync: None,
            sync_notice: String::new(),
            awaiting_cross_origin: show_tracks,
        });
        render_subtitle_size(&state);
        if state
            .playback
            .as_ref()
            .is_some_and(|p| p.opening.is_some() && !p.preparation.active)
        {
            opening::show_picture_wait(&state);
        }
        if legacy_subtitle_key.is_some()
            && let Some(
                choice @ (SavedSubtitle::Off
                | SavedSubtitle::Disabled(_)
                | SavedSubtitle::Embedded(_)),
            ) = subtitle_choice.clone()
        {
            remember_subtitle(&mut state, choice);
        }
        state
            .element("app")
            .unchecked_into::<HtmlElement>()
            .set_hidden(true);
        // Free browse/detail DOM, poster textures, and inactive catalogs before the TV video decoder allocates buffers.
        let content = state.element("content");
        state.rails.get_mut().clear_rendered();
        super::poster::discard_under(&content);
        content.set_text_content(None);
        if vod {
            state.live_preload = None;
            if !matches!(state.source_refresh, super::SourceRefresh::Loading { .. }) {
                super::vod::cancel(&mut state);
                state.pending.remove(&Kind::Live);
            }
            super::evict_inactive_catalogs(&mut state, None, false, false);
            state.recommendations.get_mut().clear();
        }
        state
            .element("player")
            .unchecked_into::<HtmlElement>()
            .set_hidden(false);
        state
            .element("player-audio")
            .unchecked_into::<HtmlElement>()
            .set_hidden(live_item || radio_item);
        state
            .element("audio-panel")
            .unchecked_into::<HtmlElement>()
            .set_hidden(true);
        if let Some(play) = &state.playback {
            let item = &play.item;
            let (context, title) = match item.kind {
                Kind::Movie => {
                    let mut tag = tr("Film").to_owned();
                    if let Some(release) = crate::movie_discovery::release(item) {
                        tag.push_str(" · ");
                        tag.push_str(&release.year.to_string());
                    }
                    (tag, crate::movie_discovery::lookup_title(&item.title))
                }
                Kind::Episode => {
                    let name = crate::movie_discovery::lookup_title(&item.series_title);
                    let code = format!("S{:02}E{:02}", item.season, item.episode);
                    if item.title.is_empty() || item.title == item.series_title {
                        (code, name)
                    } else {
                        (format!("{name}  ·  {code}"), item.title.clone())
                    }
                }
                Kind::Radio => (tr("Radio").to_owned(), item.title.clone()),
                _ => (tr("Live").to_owned(), item.title.clone()),
            };
            state.element("player-title").set_text_content(Some(&title));
            state
                .element("player-context")
                .set_text_content(Some(&context));
        }
        transport_state(&state);
        let _ = state.element("player-seek").remove_attribute("style");
        let player = state.element("player");
        if live_item {
            let _ = player.set_attribute("data-live", "");
        } else {
            let _ = player.remove_attribute("data-live");
        }
        if radio_item {
            let _ = player.set_attribute("data-radio", "");
        } else {
            let _ = player.remove_attribute("data-radio");
        }
        let _ = player.remove_attribute("data-radio-playing");
        let _ = player.set_attribute(
            "aria-label",
            if radio_item {
                tr("Radiospeler")
            } else {
                tr("Videospeler")
            },
        );
        state
            .element("quick-guide-button")
            .unchecked_into::<HtmlElement>()
            .set_hidden(!live_item);
        if radio_item && let Some(play) = &state.playback {
            state
                .element("radio-stage-title")
                .set_text_content(Some(&play.item.title));
            state
                .element("radio-stage-meta")
                .set_text_content(Some(&play.item.category));
        }
        update_player_favorite(&state);
        continuity::reset(&state);
        update_next_episode_hint(&state);
        state.player_note("");
        state.hide_live_loading();
        let _ = state
            .element("player")
            .set_attribute("data-controls", if live_item { "false" } else { "true" });
        if let Some(preload) = preload {
            if !state.document.hidden()
                && let Some(route) = state
                    .playback
                    .as_mut()
                    .and_then(|play| play.live_route.as_mut())
            {
                route.startup = preload.startup(&video, selected_at);
            }
        } else {
            if live_item || radio_item {
                let _ = video.pause();
            }
            if probe && !stream_source(&video, false).is_empty() {
                release_preloaded_media(&state);
            }
            let buffer_resume = prepare && resume_at > 0. && super::timing::native_webos();
            video.set_preload(if buffer_resume { "auto" } else { "metadata" });
            video.set_cross_origin(show_tracks.then_some("anonymous"));
            if let Some(route) = state
                .playback
                .as_mut()
                .and_then(|play| play.live_route.as_mut())
            {
                route.startup = Some(StartupClock::cold());
            }
            if !probe {
                set_initial_stream(&mut state, primary.as_str());
            }
        }
        set_seek_available(&state, false);
        if resume_uhd {
            update_timeline(&state);
        }
        version
    };
    super::load_visible_live_programmes(app);
    let prepare = preparation::active(&app.borrow());
    if !prepare {
        request_play(app);
    }
    {
        let state = app.borrow();
        live::update_last_channel_action(&state);
        live::render_now(&state);
    }
    if !prepare {
        watch_stream_start(app, version, 0, StreamSwitch::Deadline);
    }
    if can_retry && (live_item || radio_item) {
        watch_stream_start(app, version, 0, StreamSwitch::NoMetadata);
    }
    show_panel(app, with_subtitles && !prepare);
    app.borrow().note_tuning();
    if prepare {
        preparation::start(app, version);
    } else if !with_subtitles {
        let state = app.borrow();
        focus(
            &state.document,
            &state.element(if live_item { "player" } else { "player-play" }),
        );
    }
}

fn next_episode_item(state: &App) -> Option<Item> {
    let play = state.playback.as_ref()?;
    if play.item.kind != Kind::Episode {
        return None;
    }
    let detail = state.detail.as_ref()?;
    let current = (play.item.season, play.item.episode);
    detail
        .episodes
        .iter()
        .filter(|ep| ep.id != play.item.id && (ep.season, ep.episode) > current)
        .min_by_key(|ep| (ep.season, ep.episode))
        .cloned()
}

fn update_next_episode_hint(state: &App) {
    let hint = state
        .element("player-next-episode")
        .unchecked_into::<HtmlElement>();
    if let Some(next) = next_episode_item(state) {
        let code = format!("S{:02}E{:02}", next.season, next.episode);
        hint.set_text_content(Some(&format!("{} · {code}", tr("Volgende"))));
        hint.set_hidden(false);
    } else {
        hint.set_hidden(true);
    }
}

fn episode_shortcut(state: &App, key: &str) -> bool {
    let Some(play) = &state.playback else {
        return false;
    };
    if play.panel_open()
        || !play.started
        || play.item.kind != Kind::Episode
        || controls_hidden(state)
    {
        return false;
    }
    let Some(active) = state.document.active_element() else {
        return false;
    };
    match key {
        "ArrowDown" => active.closest(".cinema-controls").ok().flatten().is_some(),
        "ArrowRight" => play.completed && state.video().ended() && active.id() == "player-play",
        _ => false,
    }
}

pub(super) fn update_player_favorite(state: &App) {
    let button = state
        .element("player-favorite")
        .unchecked_into::<HtmlElement>();
    let Some(play) = state
        .playback
        .as_ref()
        .filter(|play| play.item.kind.is_live_stream())
    else {
        button.set_hidden(true);
        return;
    };
    let saved = state
        .library
        .favorites
        .contains_key(&state.library_key(&play.item));
    let _ = button.set_attribute("aria-pressed", if saved { "true" } else { "false" });
    button.set_hidden(false);
}

fn controls_hidden(state: &App) -> bool {
    state
        .element("player")
        .get_attribute("data-controls")
        .as_deref()
        == Some("false")
}

fn focus_live_video(state: &App) {
    if !state.document.hidden()
        && controls_hidden(state)
        && !state.live_guide.is_open()
        && state
            .playback
            .as_ref()
            .is_some_and(|play| play.item.kind == Kind::Live && !play.panel_open())
    {
        focus(&state.document, &state.element("player"));
    }
}

pub(super) fn hide_controls(state: &App) {
    let player = state.element("player");
    let _ = player.set_attribute("data-controls", "false");
    if !state.document.hidden() {
        focus(&state.document, &player);
    }
}

pub fn dismiss_controls(app: &Shared) -> bool {
    let state = app.borrow();
    if state.playback.as_ref().is_some_and(|p| p.opening.is_some())
        && !state.element("vod-loading").has_attribute("data-controls")
    {
        return false;
    }
    if !state.live_guide.is_open()
        && !controls_hidden(&state)
        && state
            .playback
            .as_ref()
            .is_some_and(|play| !play.panel_open())
    {
        hide_controls(&state);
        return true;
    }
    false
}

pub(super) fn can_seek_during_resume(state: &App) -> bool {
    state.playback.as_ref().is_some_and(|p| {
        p.resume.is_some()
            && p.audio.pair.is_none()
            && p.archive.is_none()
            && super::timing::native_webos()
    })
}

pub(super) fn handle_media_key(app: &Shared, key: &str) -> bool {
    if !key.starts_with("Media") || app.borrow().playback.is_none() {
        return false;
    }
    let paused = app.borrow().video().paused();
    match key {
        "MediaPlayPause" => toggle(app),
        "MediaPlay" if paused => toggle(app),
        "MediaPause" if !paused => toggle(app),
        "MediaPlay" | "MediaPause" => {}
        "MediaStop" => stop(app),
        _ => return seek_key(app, key),
    }
    true
}

pub fn handle_controls_key(app: &Shared, key: &str, repeat: bool) -> bool {
    if !matches!(
        key,
        "Enter" | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight"
    ) {
        return false;
    }
    {
        let state = app.borrow();
        if state.playback.is_none() {
            return false;
        }
        if episode_shortcut(&state, key)
            && let Some(next) = next_episode_item(&state)
        {
            drop(state);
            if !repeat {
                start(app, next, false);
            }
            return true;
        }
        if key != "Enter"
            && controls_hidden(&state)
            && state
                .playback
                .as_ref()
                .is_some_and(|play| play.item.kind == Kind::Live)
        {
            return false;
        }
    }
    show_controls(app)
}

pub fn show_controls(app: &Shared) -> bool {
    let mut state = app.borrow_mut();
    if state.live_guide.is_open() {
        return false;
    }
    let Some(play) = &mut state.playback else {
        return false;
    };
    play.controls_until = io::now() + 6;
    if play.opening.is_some() && !play.preparation.active {
        let _ = state
            .element("vod-loading")
            .set_attribute("data-controls", "");
    }
    let player = state.element("player");
    let was_hidden = player.get_attribute("data-controls").as_deref() == Some("false");
    if was_hidden {
        let _ = player.set_attribute("data-controls", "true");
        update_timeline(&state);
        live::render_now(&state);
        focus(
            &state.document,
            &state.element(if player.has_attribute("data-live") {
                "quick-guide-button"
            } else {
                "player-play"
            }),
        );
    }
    if was_hidden && player.has_attribute("data-live") {
        drop(state);
        super::load_visible_live_programmes(app);
    }
    was_hidden
}

pub(super) fn paused_for_sync(state: &App) -> bool {
    state.playback.as_ref().is_some_and(|play| {
        play.started
            && !play.stream_failed
            && play.archive.is_none()
            && play.resume.is_none()
            && play.manual_seek.is_none()
            && play
                .vod_health
                .as_ref()
                .is_some_and(|health| health.user_paused)
            && state.video().paused()
    })
}

pub fn stop(app: &Shared) {
    let save_now = app
        .borrow()
        .playback
        .as_ref()
        .is_some_and(|p| p.started && p.archive.is_none() && !p.item.kind.is_live_stream());
    super::home::flush(&mut app.borrow_mut());
    save_position(app, true, false);
    let (returning_to_guide, returning_to_shelf, return_item, reload_kind, reload_guide) = {
        let mut state = app.borrow_mut();
        live::secondary_stop(&state);
        live::clear(&mut state);
        state.hide_live_loading();
        preparation::hide(&state);
        let mut returning_to_guide = false;
        let resume_detail = state
            .detail
            .as_ref()
            .filter(|detail| detail.resume_from_shelf)
            .map(|detail| (detail.item.key(), detail.origin_page));
        let mut return_item = None;
        if let Some(play) = state.playback.take() {
            if play.audio.pair.is_some() && state.video().has_attribute("data-pair") {
                super::editions::finish_pair(&state, &play.item);
            }
            if state.detail.is_none() {
                state.reveal_station(&play.item);
                return_item = Some(play.item.key());
            }
            if let Some(url) = play.tracks_url {
                let _ = web_sys::Url::revoke_object_url(&url);
            }
            if let Some(archive) = play.archive {
                state.view = super::View::Guide;
                state.live_guide = archive.guide;
                returning_to_guide = true;
            }
        }
        let video = state.video();
        let _ = video.pause();
        detach_online_track(&state);
        set_stream(&video, "");
        video.set_preload("metadata");
        video.set_text_content(None);
        video.load();
        for name in ["subtitle-panel", "audio-panel"] {
            state
                .element(name)
                .unchecked_into::<HtmlElement>()
                .set_hidden(true);
        }
        let _ = state
            .element("player")
            .remove_attribute("data-subtitles-open");
        state
            .element("player")
            .unchecked_into::<HtmlElement>()
            .set_hidden(true);
        state
            .element("app")
            .unchecked_into::<HtmlElement>()
            .set_hidden(false);
        if let Some((key, page)) = resume_detail.as_ref() {
            state.detail = None;
            state.page = *page;
            return_item = Some(key.clone());
        }
        if state.detail.is_none() {
            ui::clamp_library_page(&mut state);
        } else {
            state.align_series_page();
            super::refresh_title_suggestions(&mut state);
        }
        let reload_kind = state
            .detail
            .is_none()
            .then(|| state.view.kind())
            .flatten()
            .filter(|kind| {
                let model_kind = if *kind == Kind::Radio {
                    Kind::Live
                } else {
                    *kind
                };
                !state.model.contains_key(&model_kind)
            });
        if matches!(state.view, View::Movies | View::Series) {
            state.rails.get_mut().resume(return_item.clone());
        }
        let reload_guide = returning_to_guide && state.guide.is_none();
        (
            returning_to_guide,
            resume_detail.is_some(),
            return_item,
            reload_kind,
            reload_guide,
        )
    };
    if save_now {
        super::replica::checkpoint(app);
    }
    super::load_visible_live_programmes(app);
    if returning_to_guide {
        ui::render(app);
        if reload_guide {
            super::load_guide(app, false);
        }
        if let Some(kind) = reload_kind {
            super::load_catalog(app, kind, false);
        }
        let state = app.borrow();
        if let Ok(Some(button)) = state
            .element("content")
            .query_selector(".guide-detail [data-cmd='live-guide-archive']")
        {
            focus(&state.document, &button);
            return;
        }
    }
    if returning_to_shelf {
        ui::render(app);
    } else {
        ui::render_content(app);
    }
    if let Some(kind) = reload_kind {
        super::load_catalog(app, kind, false);
    }
    if !return_item.is_some_and(|key| {
        ui::focus_shelf(app, &key, "continue-item")
            || ui::focus_result(app, &key)
            || ui::reveal_library_card(app, &key)
    }) {
        ui::focus_catalog(app);
    }
    // Restoring focus after Stop must not reopen the stream we just released.
    {
        let mut state = app.borrow_mut();
        if let Some(key) = focused_live_key(&state) {
            remember_live_focus(&mut state, key);
        }
    }
    super::discovery::check_series(app);
}

pub fn dispatch(app: &Shared, cmd: &str, value: &str) {
    continuity::cancel(app);
    match cmd {
        "skip-intro" => continuity::skip_intro(app),
        "preference-captions" | "preference-next" => continuity::change(app, cmd),
        "stop" => stop(app),
        "pause" => toggle(app),
        "rewind" => skip(app, -10.),
        "forward" => skip(app, 30.),
        "subs" => show_panel(app, true),
        "subs-close" => back_from_subtitles(app),
        "subs-search" => captions::browse(app, value),
        "subs-language" => switch_subtitle_language(app, value),
        "subs-best" => enable_automatic_subtitles(app),
        "subs-english-cc" => enable_english_cc(app),
        "subs-dutch" => search_subtitles(app, SubtitleSearch::Dutch),
        "subs-current" => show_panel(app, false),
        "subtitle-size" => set_subtitle_size(&mut app.borrow_mut(), value),
        "subs-pick" => {
            if let Ok(index) = value.parse::<usize>() {
                pick(app, index);
            }
        }
        "sidecar" => {
            if let Ok(index) = value.parse::<usize>() {
                let subtitle = app
                    .borrow()
                    .playback
                    .as_ref()
                    .and_then(|play| play.item.sidecars.get(index))
                    .and_then(sidecar_subtitle);
                if let Some(subtitle) = subtitle {
                    load_subtitles(app, vec![subtitle], SubtitleSelection::Manual);
                }
            }
        }
        "track" => {
            if let Ok(index) = value.parse::<u32>() {
                let mut state = app.borrow_mut();
                let browsing = state
                    .playback
                    .as_ref()
                    .is_some_and(|play| play.subtitle_language.is_some());
                choose_embedded_track(&mut state, index);
                if browsing {
                    drop(state);
                    show_panel(app, false);
                }
            }
        }
        "track-off" => {
            let mut state = app.borrow_mut();
            let disabled = state
                .playback
                .as_ref()
                .and_then(|play| play.subtitle_choice.clone())
                .map_or(SavedSubtitle::Off, |choice| match choice {
                    SavedSubtitle::Off | SavedSubtitle::Disabled(_) => choice,
                    _ => SavedSubtitle::Disabled(Box::new(choice)),
                });
            clear_external(&mut state);
            if let Some(play) = &mut state.playback {
                play.subtitle_language = None;
            }
            remember_subtitle(&mut state, disabled);
            restore_tracks(&state);
            render_results(&state);
            state.player_note(tr("Ondertitels uit"));
        }
        "sync-toggle" => {
            let mut state = app.borrow_mut();
            if let Some(play) = &mut state.playback {
                play.sync_enabled = !play.sync_enabled;
                play.sync_attempted = false;
                play.sync_ready_since = None;
                if !play.sync_enabled {
                    disable_sync(&mut state);
                } else {
                    play.sync_notice.clear();
                    speed::retry(app, &mut state);
                }
            }
            remember_external(&mut state);
            refresh_tracks(&state);
        }
        "offset" => {
            if let Ok(delta) = value.parse::<f64>() {
                shift(app, delta);
            }
        }
        "audio-open" => audio::show(app, true),
        "audio-close" => audio::show(app, false),
        "audio" => audio::choose(app, value),
        _ => {}
    }
}

fn retry_archive(app: &Shared) -> bool {
    let mut state = app.borrow_mut();
    let video = state.video();
    let Some(play) = state.playback.as_mut().filter(|play| play.stream_failed) else {
        return false;
    };
    let Some(archive) = &play.archive else {
        return false;
    };
    // Archive items borrow the movie controls, but their IDs belong to channels.
    play.started = false;
    play.stream_failed = false;
    play.manual_seek = None;
    play.stream_attempt += 1;
    play.alternate_url = archive.alternate.clone();
    play.early_retry_url = None;
    let (version, attempt) = (play.version, play.stream_attempt);
    set_stream(&video, archive.primary.as_str());
    state.player_note(tr(STREAM_RECONNECTING));
    drop(state);
    request_play(app);
    watch_stream_start(app, version, attempt, StreamSwitch::Deadline);
    true
}

fn toggle(app: &Shared) {
    {
        let state = app.borrow();
        if state
            .playback
            .as_ref()
            .is_some_and(|play| play.completed && !play.panel_open())
            && state.video().ended()
            && let Some(next) = next_episode_item(&state)
        {
            drop(state);
            start(app, next, false);
            return;
        }
    }
    let retry = app
        .borrow()
        .playback
        .as_ref()
        .filter(|play| play.stream_failed)
        .map(|play| play.item.clone());
    if let Some(item) = retry {
        if !retry_archive(app) {
            start(app, item, false);
        }
        return;
    }
    let video = app.borrow().video();
    if video.paused() {
        let pending = {
            let mut state = app.borrow_mut();
            let Some(play) = &mut state.playback else {
                return;
            };
            if let Some(resume) = &mut play.resume {
                resume.user_paused = false;
            }
            if let Some(health) = &mut play.vod_health {
                health.user_paused = false;
                health.reset_clock();
            }
            if let Some(seek) = &mut play.manual_seek {
                seek.set_paused(&video, false);
            }
            play.stream_health.as_mut().and_then(|health| {
                health.user_paused = false;
                if stream_failed(&video) {
                    play.started = false;
                    reload_stream(&video);
                }
                (!play.started).then_some((
                    play.version,
                    play.stream_attempt,
                    play.alternate_url.is_some()
                        || play
                            .live_route
                            .as_ref()
                            .is_some_and(|route| route.fallback.is_some()),
                ))
            })
        };
        opening::user_pause(app, false);
        request_play(app);
        if let Some((version, attempt, has_alternate)) = pending {
            watch_stream_start(app, version, attempt, StreamSwitch::Deadline);
            if has_alternate {
                watch_stream_start(app, version, attempt, StreamSwitch::NoMetadata);
            }
        }
    } else {
        if let Some(play) = &mut app.borrow_mut().playback {
            if let Some(seek) = &mut play.manual_seek {
                seek.set_paused(&video, true);
            }
            if let Some(health) = &mut play.vod_health {
                health.user_paused = true;
                health.reset_clock();
            }
            if let Some(resume) = &mut play.resume {
                resume.user_paused = true;
                resume.reset_timer();
            } else {
                play.preparation.startup_done = true;
            }
            if let Some(health) = &mut play.stream_health {
                health.user_paused = true;
                health.observation = None;
                if let Some(route) = &mut play.live_route {
                    route.startup = None;
                }
                play.stream_attempt += 1;
            }
        }
        if video.pause().is_ok() {
            opening::user_pause(app, true);
            caption_clock::resume(&mut app.borrow_mut(), caption_clock::Signal::Ready);
        }
    }
}

// A network error and a rejected play promise can describe the same failed attempt.
fn queue_resume_reconnect(app: &Shared) -> bool {
    let mut state = app.borrow_mut();
    let Some(play) = state.playback.as_mut() else {
        return false;
    };
    let pending = pending_vod(play);
    let Some(resume) = &mut play.resume else {
        return false;
    };
    if pending {
        let delay = if resume.reconnects == 0 { 350. } else { 1_200. };
        let deadline = media_clock_ms() + delay;
        resume.reconnect_at = Some(resume.reconnect_at.map_or(deadline, |at| at.min(deadline)));
        state.player_note(tr(STREAM_RECONNECTING));
    }
    true
}

fn resume_playback(app: &Shared) {
    {
        let mut state = app.borrow_mut();
        let Some(play) = &state.playback else {
            return;
        };
        let Some(resume) = &play.resume else {
            return;
        };
        // A failed request cannot produce the metadata that caption preparation needs.
        if state.document.hidden()
            || play.stream_failed
            || (play.preparation.active && resume.reconnect_at.is_none())
        {
            return;
        }
        check_native_resume(&mut state);
    }
    preparation::on_progress(app);
    let mut state = app.borrow_mut();
    let video = state.video();
    let Some(play) = state.playback.as_mut() else {
        return;
    };
    let pending = pending_vod(play);
    let Some(resume) = &mut play.resume else {
        return;
    };
    if !pending || video.ended() {
        resume.reset_timer();
        return;
    }
    if resume.needs_reconnect(&video) {
        let version = play.version;
        // Two silent opens of the same file cannot justify another full set of decoder retries.
        let missing_metadata = resume.retry_after.is_none()
            && resume.reconnect_at.is_none()
            && !resume.interrupted
            && video.ready_state() == HtmlMediaElement::HAVE_NOTHING
            && super::timing::native_webos();
        let exhausted = missing_metadata && resume.metadata_timeout;
        resume.metadata_timeout |= missing_metadata;
        drop(state);
        if retry_edition(app) {
            return;
        }
        if exhausted {
            fail_stream(app, version);
        } else if !retry_direct_source(app) {
            reconnect_resume(app);
        }
        return;
    }
    if resume.retries < 2
        && resume.retry_after.is_some_and(|at| io::now() >= at)
        && video.paused()
        && !stream_failed(&video)
        && video.ready_state() >= HtmlMediaElement::HAVE_CURRENT_DATA
    {
        resume.retries += 1;
        resume.retry_after = Some(io::now() + 3);
        drop(state);
        request_play(app);
    }
}

fn reconnect_resume(app: &Shared) {
    let mut state = app.borrow_mut();
    let video = state.video();
    preparation::reset(&mut state);
    let Some(play) = state.playback.as_mut().filter(|p| pending_vod(p)) else {
        return;
    };
    let Some(resume) = &mut play.resume else {
        return;
    };
    let version = play.version;
    if resume.reconnects >= MAX_RESUME_RECONNECTS || stream_source(&video, false).is_empty() {
        drop(state);
        fail_stream(app, version);
        return;
    }
    resume.reconnects += 1;
    if resume.interrupted
        && let Some(health) = &mut play.vod_health
    {
        health.reconnects = resume.reconnects;
    }
    resume.reset_attempt();
    play.started = false;
    play.stream_attempt += 1;
    let attempt = play.stream_attempt;
    let play_now = !play.preparation.active;
    // A direct reload may repeatedly buffer only the opening seconds on webOS.
    let native_start = resume.last_uhd_retry() || has_native_start(&video);
    state.player_note(tr(STREAM_RECONNECTING));
    if native_start {
        let url = stream_source(&video, false);
        set_initial_stream(&mut state, &url);
    } else {
        reload_stream(&video);
    }
    drop(state);
    if play_now {
        request_play(app);
        watch_stream_start(app, version, attempt, StreamSwitch::Deadline);
    }
}

fn fallback_pair(app: &Shared) -> bool {
    let (version, attempt, play_now) = {
        let mut state = app.borrow_mut();
        let video = state.video();
        let Some(play) = state.playback.as_mut() else {
            return false;
        };
        if !video.has_attribute("data-pair") || play.audio.pair.take().is_none() {
            return false;
        }
        let url = stream_source(&video, false);
        let at = video.current_time();
        let user_paused = play.started && video.paused() && video.error().is_none();
        if let Some(resume) = &mut play.resume {
            resume.reset_attempt();
        } else if at.is_finite() && at > 0. {
            play.resume = Some(ResumePlayback {
                position: at,
                user_paused,
                ..Default::default()
            });
        }
        play.started = false;
        play.stream_attempt += 1;
        let ids = (
            play.version,
            play.stream_attempt,
            !play.preparation.active && !user_paused,
        );
        super::editions::forget_pair(&mut state);
        set_initial_stream(&mut state, &url);
        ids
    };
    if play_now {
        request_play(app);
        watch_stream_start(app, version, attempt, StreamSwitch::Deadline);
    }
    true
}

// A stalled event alone is normal on LG. Switch routes only if a native UHD start stays at
// zero with no frame, no seek, and the same playback attempt after the network has had time to recover.
fn stalled_uhd_start(state: &App) -> Option<(u64, u64)> {
    let play = state.playback.as_ref()?;
    let resume = play.resume.as_ref()?;
    let video = state.video();
    (!play.started
        && pending_vod(play)
        && !resume.interrupted
        && resume.reconnect_at.is_none()
        && !state.document.hidden()
        && !video.seeking()
        && !video.ended()
        && (!video.paused() || play.preparation.active)
        && video.ready_state() == HtmlMediaElement::HAVE_METADATA
        && resume.native.is_some()
        && video.current_time() == 0.
        && (resume.uhd || is_uhd(&video))
        && last_buffered_time(&video) == Some(0.)
        && has_native_start(&video))
    .then_some((play.version, play.stream_attempt))
}

fn verify_uhd_start(app: &Shared) {
    {
        let mut state = app.borrow_mut();
        let video = state.video();
        if video.seeking()
            && !video.paused()
            && !state.document.hidden()
            && is_uhd(&video)
            && super::timing::native_webos()
            && let Some(play) = state.playback.as_mut().filter(|play| pending_vod(play))
            && let Some(resume) = play.resume.as_mut()
        {
            resume.stalled_seek.get_or_insert_with(|| StalledSeek {
                position: video.current_time(),
                since: media_clock_ms(),
                buffered_end: last_buffered_time(&video),
            });
            return;
        }
    }
    let Some(attempt) = stalled_uhd_start(&app.borrow()) else {
        return;
    };
    let app = app.clone();
    spawn_local(async move {
        io::delay(1000).await;
        if stalled_uhd_start(&app.borrow()) == Some(attempt) {
            retry_direct_source(&app);
        }
    });
}

// A native playing event can arrive while webOS is still showing a frozen first frame.
fn verify_startup(app: &Shared, delay: i32) {
    let (version, attempt, time) = {
        let state = app.borrow();
        let Some(play) = state.playback.as_ref().filter(|play| pending_vod(play)) else {
            return;
        };
        // Native resumes have a dedicated watchdog. A stalled event also fires during a healthy seek.
        if play.resume.is_some() && super::timing::native_webos() {
            return;
        }
        (
            play.version,
            play.stream_attempt,
            state.video().current_time(),
        )
    };
    let app = app.clone();
    spawn_local(async move {
        io::delay(delay).await;
        let stalled = {
            let state = app.borrow();
            let video = state.video();
            !state.document.hidden()
                && state.playback.as_ref().is_some_and(|p| {
                    p.version == version
                        && p.stream_attempt == attempt
                        && pending_vod(p)
                        && (video.ready_state() < HtmlMediaElement::HAVE_FUTURE_DATA
                            || (p.started
                                && !video.paused()
                                && (!video.seeking() || p.resume.is_some())))
                })
                && (video.current_time() - time).abs() < 0.05
        };
        if stalled && !retry_edition(&app) {
            retry_direct_source(&app);
        }
    });
}

fn pending_vod(play: &Playback) -> bool {
    matches!(play.item.kind, Kind::Movie | Kind::Episode)
        && play.archive.is_none()
        && !play.completed
        && !play.stream_failed
        && play.audio.pair.is_none()
        && !play.preparation.startup_done
        && !play.panel_open()
        && play
            .resume
            .as_ref()
            .is_none_or(|resume| !resume.user_paused)
}

fn retry_edition(app: &Shared) -> bool {
    let (version, attempt, play_now) = {
        let mut state = app.borrow_mut();
        let Some(play) = state.playback.as_ref().filter(|p| pending_vod(p)) else {
            return false;
        };
        let Some(backup) = play.audio.backups.first() else {
            return false;
        };
        if state.document.hidden()
            || play
                .resume
                .as_ref()
                .is_some_and(|resume| resume.interrupted && resume.reconnects == 0)
            || matches!(play.subtitle_choice, Some(SavedSubtitle::Embedded(_)))
            || play.manual_subtitle
            || state
                .library
                .audio_choices
                .contains_key(&audio::item_key(&state, &play.item))
        {
            return false;
        }
        let Some(url) = state
            .settings
            .source
            .playback(play.item.kind, &backup.id, "mkv")
        else {
            return false;
        };
        super::editions::failure(&state);
        let play = state.playback.as_mut().unwrap();
        let next = play.audio.backups.remove(0);
        play.audio.format = next.format;
        play.audio.header = next.tracks;
        play.audio.switched = true;
        play.audio.edition = (next.id != play.item.id).then_some(next.id);
        preparation::reset(&mut state);
        let play = state.playback.as_mut().unwrap();
        play.preparation.index = None;
        play.stream_attempt += 1;
        play.started = false;
        if let Some(resume) = &mut play.resume {
            resume.metadata_timeout = false;
            resume.reset_attempt();
        }
        let ids = (play.version, play.stream_attempt, !play.preparation.active);
        set_initial_stream(&mut state, url.as_str());
        ids
    };
    if play_now {
        request_play(app);
        watch_stream_start(app, version, attempt, StreamSwitch::Deadline);
    }
    true
}

fn retry_direct_source(app: &Shared) -> bool {
    let (version, attempt, play_now) = {
        let mut state = app.borrow_mut();
        let video = state.video();
        if state.document.hidden()
            || !state.playback.as_ref().is_some_and(pending_vod)
            || state
                .playback
                .as_ref()
                .and_then(|p| p.resume.as_ref())
                .is_some_and(|resume| resume.interrupted || resume.last_uhd_retry())
            || !has_native_start(&video)
        {
            return false;
        }
        let url = stream_source(&video, false);
        preparation::reset(&mut state);
        let play = state.playback.as_mut().unwrap();
        play.started = false;
        play.stream_attempt += 1;
        let play_now = !play.preparation.active;
        if let Some(resume) = &mut play.resume {
            resume.reset_attempt();
        }
        set_stream(&video, &url);
        (play.version, play.stream_attempt, play_now)
    };
    if play_now {
        request_play(app);
        watch_stream_start(app, version, attempt, StreamSwitch::Deadline);
    }
    true
}

fn request_play(app: &Shared) {
    if preparation::active(&app.borrow()) {
        return;
    }
    let (video, version, attempt) = {
        let state = app.borrow();
        let Some(play) = state.playback.as_ref().filter(|play| !play.stream_failed) else {
            return;
        };
        (state.video(), play.version, play.stream_attempt)
    };
    let cross_origin = video.cross_origin();
    let Ok(promise) = video.play() else {
        opening::finish(&mut app.borrow_mut());
        if video.paused() {
            seek::observe(app);
        }
        return;
    };
    let app = app.clone();
    spawn_local(async move {
        let Err(error) = JsFuture::from(promise).await else {
            return;
        };
        if video.paused() {
            seek::observe(&app);
        }
        let name = Reflect::get(&error, &JsValue::from_str("name"))
            .ok()
            .and_then(|name| name.as_string());
        if name.as_deref() == Some("AbortError") {
            return;
        }
        let should_fallback = {
            let mut state = app.borrow_mut();
            if state.video().cross_origin() != cross_origin {
                return;
            }
            let Some(play) = state.playback.as_mut().filter(|play| {
                play.version == version && play.stream_attempt == attempt && !play.stream_failed
            }) else {
                return;
            };
            let blocked = name.as_deref() == Some("NotAllowedError");
            if blocked && let Some(resume) = &mut play.resume {
                resume.user_paused = true;
                resume.reset_timer();
            }
            if !blocked && (!play.started || play.resume.is_some()) {
                true
            } else {
                opening::finish(&mut state);
                state.player_note(tr(
                    "Afspelen kon niet starten. Controleer de stream en probeer opnieuw.",
                ));
                false
            }
        };
        if should_fallback
            && !fallback_pair(&app)
            && !retry_edition(&app)
            && !retry_direct_source(&app)
            && !queue_resume_reconnect(&app)
            && !try_alternate_stream(&app, version, StreamSwitch::Error)
        {
            let mut state = app.borrow_mut();
            opening::finish(&mut state);
            state.player_note(tr(
                "Afspelen kon niet starten. Controleer de stream en probeer opnieuw.",
            ));
        }
    });
}

fn check_stream_health(app: &Shared) {
    let stalled_version = {
        let mut state = app.borrow_mut();
        if state
            .playback
            .as_ref()
            .is_none_or(|play| play.stream_health.is_none())
        {
            return;
        }
        let video = state.video();
        let visible = !state.document.hidden();
        let Some(play) = state
            .playback
            .as_mut()
            .filter(|play| play.started && !play.stream_failed)
        else {
            return;
        };
        let Some(health) = &mut play.stream_health else {
            return;
        };
        let position = video.current_time();
        if !visible
            || health.user_paused
            || video.paused()
            || video.seeking()
            || !position.is_finite()
        {
            health.observation = None;
            return;
        }
        health.stalled(position, io::now()).then_some(play.version)
    };
    if let Some(version) = stalled_version {
        reconnect_stream(app, version);
    }
}

fn reconnect_stream(app: &Shared, version: u64) {
    let attempt = {
        let mut state = app.borrow_mut();
        let video = state.video();
        let Some(play) = state
            .playback
            .as_mut()
            .filter(|play| play.version == version && play.started && !play.stream_failed)
        else {
            return;
        };
        let Some(health) = &mut play.stream_health else {
            return;
        };
        if health.user_paused {
            return;
        }
        let has_fallback_feed = play
            .live_route
            .as_ref()
            .is_some_and(|route| route.fallback.is_some());
        if health.retries >= MAX_LIVE_RETRIES || has_fallback_feed {
            play.started = false;
            drop(state);
            if !try_alternate_stream(app, version, StreamSwitch::Error) {
                fail_stream(app, version);
            }
            return;
        }
        health.retries += 1;
        health.observation = None;
        if let Some(route) = &mut play.live_route {
            route.startup = None;
            route.awaiting_picture = false;
        }
        play.started = false;
        play.stream_attempt += 1;
        let attempt = play.stream_attempt;
        if play.item.kind == Kind::Live {
            state.show_live_loading(tr(STREAM_RECONNECTING));
        } else {
            state.player_note(tr(STREAM_RECONNECTING));
        }
        reload_stream(&video);
        attempt
    };
    request_play(app);
    watch_stream_start(app, version, attempt, StreamSwitch::Deadline);
}

fn fail_stream(app: &Shared, version: u64) {
    {
        let mut state = app.borrow_mut();
        let Some(play) = state
            .playback
            .as_mut()
            .filter(|play| play.version == version && !play.stream_failed)
        else {
            return;
        };
        play.stream_failed = true;
        play.opening = None;
        play.preparation.active = false;
        play.preparation.cancel();
        if play.archive.is_none() && !play.item.kind.is_live_stream() && !state.document.hidden() {
            super::editions::failure(&state);
        }
        preparation::hide(&state);
        let video = state.video();
        let _ = video.pause();
        set_stream(&video, "");
        video.load();
        state.hide_live_loading();
        state.player_note(tr(STREAM_FAILED));
    }
    show_controls(app);
}

fn try_alternate_stream(app: &Shared, version: u64, reason: StreamSwitch) -> bool {
    let (attempt, has_alternate) = {
        let mut state = app.borrow_mut();
        let video = state.video();
        let visible = !state.document.hidden();
        let App {
            playback,
            live_routes,
            live_feeds,
            live_preview,
            ..
        } = &mut *state;
        let Some(play) = playback
            .as_mut()
            .filter(|play| play.version == version && !play.started && !play.stream_failed)
        else {
            return false;
        };
        if reason == StreamSwitch::Error && try_hls(&video) {
            play.stream_attempt += 1;
            let attempt = play.stream_attempt;
            drop(state);
            request_play(app);
            watch_stream_start(app, version, attempt, StreamSwitch::Deadline);
            return true;
        }
        if visible && let Some(route) = &play.live_route {
            let now = io::now();
            if reason != StreamSwitch::Resolution
                && let Some(choice) = &route.choice
            {
                live_routes.failure(&route.key, choice.format, now);
                io::save_private(LIVE_ROUTES_KEY, live_routes);
            }
            if live_feeds.failure(
                &route.source,
                &route.physical_id,
                now,
                route.choice.as_ref().map(|choice| choice.format),
            ) {
                io::save_private(LIVE_FEEDS_KEY, live_feeds);
                live_preview.feed_changed(app, &route.epg_id);
            }
        }
        let mut previous_urls = Vec::new();
        let fallback = play.live_route.as_mut().and_then(|route| {
            previous_urls = std::mem::take(&mut route.previous_urls);
            previous_urls.push(route.url.clone());
            route.fallback.take()
        });
        let (url, has_alternate) = if let Some(fallback) = fallback {
            play.live_route = fallback.live_route;
            play.alternate_url = fallback.alternate;
            play.early_retry_url = None;
            let can_retry = play.alternate_url.is_some()
                || play
                    .live_route
                    .as_ref()
                    .is_some_and(|route| route.fallback.is_some());
            (fallback.primary, can_retry)
        } else {
            let next = play.alternate_url.take().or_else(|| {
                let slow_url = play.early_retry_url.take();
                slow_url.filter(|_| reason == StreamSwitch::Error)
            });
            let Some(url) = next else {
                return false;
            };
            // Give a slow primary one more chance if the early alternate fails outright.
            if reason == StreamSwitch::NoMetadata {
                play.early_retry_url = http_url(&stream_source(&video, false));
            }
            if let Some(choice) = play
                .live_route
                .as_mut()
                .and_then(|route| route.choice.as_mut())
            {
                choice.format = choice.format.other();
                choice.trial_limit_ms = None;
            }
            (url, false)
        };
        if let Some(route) = &mut play.live_route {
            route.url = url.clone();
            route.startup = (!previous_urls.contains(&url)).then(StartupClock::cold);
            route.previous_urls = previous_urls;
            route.awaiting_picture = false;
        }
        play.preparation.index = None;
        play.audio.header.clear();
        play.stream_attempt += 1;
        if let Some(health) = &mut play.stream_health {
            health.retries = 0;
            health.observation = None;
        }
        let attempt = play.stream_attempt;
        state.note_tuning();
        set_stream(&video, url.as_str());
        (attempt, has_alternate)
    };
    request_play(app);
    watch_stream_start(app, version, attempt, StreamSwitch::Deadline);
    if has_alternate {
        watch_stream_start(app, version, attempt, StreamSwitch::NoMetadata);
    }
    true
}

fn watch_stream_start(app: &Shared, version: u64, attempt: u64, reason: StreamSwitch) {
    let early = reason == StreamSwitch::NoMetadata;
    let (timeout, trial) = if early {
        let state = app.borrow();
        match state
            .playback
            .as_ref()
            .and_then(|play| play.live_route.as_ref())
        {
            Some(route) if let Some(limit) = route.trial_limit_ms() => (limit as i32, true),
            Some(route) if route.choice.as_ref().is_some_and(|choice| choice.proven) => {
                (KNOWN_LIVE_ROUTE_TIMEOUT_MS, false)
            }
            _ => (LIVE_NO_METADATA_TIMEOUT_MS, false),
        }
    } else {
        (STREAM_START_TIMEOUT_MS, false)
    };
    let native_resume = !early
        && app.borrow().playback.as_ref().is_some_and(|p| {
            p.resume.is_some() && matches!(p.item.kind, Kind::Movie | Kind::Episode)
        });
    // Let the resume monitor own metadata and seek deadlines so pause and visibility reset both.
    if native_resume
        && super::timing::native_webos()
        && app.borrow().playback.as_ref().is_some_and(|play| {
            play.audio.pair.is_none() && play.archive.is_none() && !play.preparation.startup_done
        })
    {
        return;
    }
    let app = app.clone();
    spawn_local(async move {
        // webOS sometimes leaves a native resume pending without emitting an error.
        if native_resume {
            io::delay(RESUME_NO_METADATA_MS).await;
            let missing = {
                let state = app.borrow();
                !state.document.hidden()
                    && state.playback.as_ref().is_some_and(|p| {
                        p.version == version
                            && p.stream_attempt == attempt
                            && !p.started
                            && !p.stream_failed
                            && p.resume.as_ref().is_some_and(|r| !r.user_paused)
                    })
                    && state.video().ready_state() == HtmlMediaElement::HAVE_NOTHING
            };
            if missing && (retry_edition(&app) || retry_direct_source(&app)) {
                return;
            }
            io::delay(timeout - RESUME_NO_METADATA_MS).await;
        } else {
            io::delay(timeout).await;
        }
        {
            let state = app.borrow();
            if !state.playback.as_ref().is_some_and(|play| {
                play.version == version
                    && play.stream_attempt == attempt
                    && !play.started
                    && !play.stream_failed
            }) || (early
                && !trial
                && state.video().ready_state() != HtmlMediaElement::HAVE_NOTHING)
            {
                return;
            }
        }
        if !early && (fallback_pair(&app) || retry_edition(&app) || queue_resume_reconnect(&app)) {
            return;
        }
        if !try_alternate_stream(&app, version, reason) && !early {
            fail_stream(&app, version);
        }
    });
}

fn skip(app: &Shared, delta: f64) {
    seek::queue(app, seek::Move::Relative(delta));
}

pub fn seek_key(app: &Shared, key: &str) -> bool {
    match key {
        "ArrowLeft" | "MediaRewind" => skip(app, -10.),
        "ArrowRight" | "MediaFastForward" => skip(app, 10.),
        _ => return false,
    }
    true
}

fn seek_bounds(state: &App) -> Option<(f64, f64)> {
    let play = state.playback.as_ref()?;
    if play.item.kind == Kind::Radio {
        return None;
    }
    let ranges = state.video().seekable();
    let last = ranges.length().checked_sub(1)?;
    let start = ranges.start(0).ok()?;
    let end = ranges.end(last).ok()?;
    if play.item.kind == Kind::Live && end - start < 10. {
        return None;
    }
    (start.is_finite() && end.is_finite() && end > start).then_some((start, end))
}

fn set_seek_available(state: &App, available: bool) {
    state
        .element("player-timeline")
        .unchecked_into::<HtmlElement>()
        .set_hidden(!available);
    for id in ["player-rewind", "player-forward"] {
        state
            .element(id)
            .unchecked_into::<web_sys::HtmlButtonElement>()
            .set_disabled(!available);
    }
}

fn saved_duration(state: &App, play: &Playback) -> Option<f64> {
    let key = state.library_key(play.series.as_ref().unwrap_or(&play.item));
    let duration = state.library.watching.get(&key)?.duration;
    (duration.is_finite() && duration > play.last_save_attempt).then_some(duration)
}

fn update_timeline(state: &App) {
    if state
        .playback
        .as_ref()
        .is_none_or(|play| play.item.kind == Kind::Radio)
        || controls_hidden(state)
    {
        return;
    }
    let pending = state.playback.as_ref().and_then(seek::pending);
    let resuming = state.playback.as_ref().and_then(|play| {
        let resume = play.resume.as_ref()?;
        (resume.uhd || resume.deferred_seek.is_some()).then_some((play, resume))
    });
    let bounds = pending
        .map(|seek| seek.bounds)
        .or_else(|| seek_bounds(state))
        .or_else(|| saved_duration(state, resuming?.0).map(|duration| (0., duration)));
    let live = state
        .playback
        .as_ref()
        .is_some_and(|p| p.item.kind == Kind::Live);
    if live {
        let player = state.element("player");
        if bounds.is_some() {
            let _ = player.set_attribute("data-rewind", "");
        } else {
            let _ = player.remove_attribute("data-rewind");
        }
    }
    set_seek_available(state, bounds.is_some());
    let Some((start, end)) = bounds else {
        return;
    };
    let current = pending.map_or_else(
        || {
            resuming
                .map_or_else(|| state.video().current_time(), |(_, r)| r.destination())
                .clamp(start, end)
        },
        |seek| seek.target,
    );
    let seek: HtmlInputElement = state.element("player-seek").unchecked_into();
    seek.set_min(&start.to_string());
    seek.set_max(&end.to_string());
    seek.set_value_as_number(current);
    let played = (current - start) * 100. / (end - start).max(0.01);
    let _ = seek.set_attribute("style", &format!("--played:{played:.2}%"));
    let (elapsed, total) = if live {
        (
            format!("−{}", ui::playback_time(end - current)),
            tr("Live").to_owned(),
        )
    } else {
        (
            ui::playback_time(current - start),
            ui::playback_time(end - start),
        )
    };
    state
        .element("player-elapsed")
        .set_text_content(Some(&elapsed));
    state
        .element("player-duration")
        .set_text_content(Some(&total));
    let _ = seek.set_attribute("aria-valuetext", &format!("{elapsed} / {total}"));
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MovieCredits {
    Before,
    Pending,
    Saved,
}

const MOVIE_CREDITS_SECONDS: f64 = 5. * 60.;
const MOVIE_WATCHED_FRACTION: f64 = 0.9;

fn save_position(app: &Shared, force: bool, completed: bool) {
    let mut state = app.borrow_mut();
    let Some(play) = state.playback.as_ref().filter(|play| {
        play.archive.is_none()
            && !play.completed
            && matches!(play.item.kind, Kind::Movie | Kind::Episode)
    }) else {
        return;
    };
    let episode = play.item.kind == Kind::Episode;
    if episode && !play.started {
        return;
    }
    let video = state.video();
    let completed = completed || video.ended();
    let current = match seek::pending(play) {
        Some(seek) if !completed => {
            let Some(target) = seek.confirmed_position().filter(|_| force) else {
                return;
            };
            target
        }
        _ => video.current_time(),
    };
    if !completed
        && (!current.is_finite()
            || (play.preparation.preserve_checkpoint && current < play.last_save_attempt)
            || play.resume.as_ref().is_some_and(|resume| {
                !play.started
                    || resume.uhd
                    || play.stream_failed
                    || resume.deferred_seek.is_some()
                    || !resume.reached_target(current)
                    || current <= resume.position
                    || video.seeking()
                    || stream_failed(&video)
            }))
    {
        return;
    }
    let duration = video.duration();
    let duration = if duration.is_finite() && duration > 0. {
        duration
    } else {
        0.
    };
    let was_in_credits = play.movie_credits != MovieCredits::Before;
    let in_credits = if duration == 0. {
        // A temporary loss of stream metadata is not a rewind.
        was_in_credits
    } else {
        !episode
            && play.started
            && current >= duration * MOVIE_WATCHED_FRACTION
            && duration - current <= MOVIE_CREDITS_SECONDS
    };
    if !completed {
        if (episode || in_credits || was_in_credits) && video.seeking() {
            return;
        }
        let save_interval = if episode { 5. } else { 15. };
        let credits_changed = in_credits != was_in_credits;
        if !force && !credits_changed && (current - play.last_save_attempt).abs() < save_interval {
            return;
        }
    }
    let finished_for_library = completed || in_credits;
    let Some(play) = &mut state.playback else {
        return;
    };
    play.completed = completed;
    if play.movie_credits == MovieCredits::Saved && finished_for_library {
        return;
    }
    play.movie_credits = if in_credits {
        MovieCredits::Pending
    } else {
        MovieCredits::Before
    };
    let item = play.item.clone();
    let series = play.series.clone();
    play.last_save_attempt = current;
    play.preparation.preserve_checkpoint = false;
    let previous_episode_key = play.previous_episode_key.take();
    let key = state.library_key(&item);
    if finished_for_library && !item.id.is_empty() {
        state.library.watched.insert(key.clone());
    }
    if let Some(series) = series {
        if let Some(old_key) = previous_episode_key {
            state.library.positions.remove(&old_key);
            state.library.recent.remove(&old_key);
        }
        let series_key = state.library_key(&series);
        state.library.hidden_resume.remove(&series_key);
        let watch_source = state.watch_source().into_owned();
        let App {
            library, detail, ..
        } = &mut *state;
        if !library.series.contains_key(&series_key)
            && let Some(detail) = detail
        {
            for old_episode in &detail.episodes {
                library
                    .recent
                    .remove(&format!("{watch_source}:{}", old_episode.key()));
            }
        }
        library.recent.remove(&key);
        if completed || current < 1. {
            library.positions.remove(&key);
        } else {
            library.positions.insert(key, current);
        }
        let progress = SeriesProgress {
            series,
            episode_id: item.id,
            season: item.season,
            episode: item.episode,
            finished: completed,
        };
        let previous = library.watching.get(&series_key).filter(|_| {
            library
                .series
                .get(&series_key)
                .is_some_and(|last| last.episode_id == progress.episode_id)
        });
        let has_next = detail
            .as_ref()
            .filter(|detail| {
                (completed || crate::series::near_episode_end(current, duration))
                    && !detail.episodes.is_empty()
                    && detail.item.id == progress.series.id
            })
            .map(|detail| progress.following_episode(&detail.episodes).is_some());
        library.watching.insert(
            series_key.clone(),
            super::WatchDetails {
                updated: io::now(),
                duration,
                has_next,
                new_episode: previous.and_then(|watch| watch.new_episode),
                ..Default::default()
            },
        );
        library.series.insert(series_key, progress);
    } else if finished_for_library {
        let watch_source = state.watch_source().into_owned();
        super::discovery::remember_movie(&mut state.library, &watch_source, &item);
        state.library.positions.remove(&key);
        state.library.recent.remove(&key);
        state.library.watching.remove(&key);
        state.library.progress_changes.insert(key, io::now());
    } else if current >= 5. && current.is_finite() {
        state.library.positions.insert(key.clone(), current);
        state.library.progress_changes.remove(&key);
        state.library.watching.insert(
            key.clone(),
            super::WatchDetails {
                updated: io::now(),
                duration,
                ..Default::default()
            },
        );
        state.library.hidden_resume.remove(&key);
        state.library.recent.insert(key, item);
    } else {
        return;
    }
    state.invalidate_watch_recommendations();
    if state.persist_progress()
        && in_credits
        && let Some(play) = &mut state.playback
    {
        play.movie_credits = MovieCredits::Saved;
    }
}

impl App {
    fn note_tuning(&self) {
        let Some(play) = &self.playback else { return };
        match play.item.kind {
            Kind::Live if !play.started && !play.stream_failed => {
                let index = play.version as usize % LIVE_LOADING_MESSAGES.len();
                self.show_live_loading(tr(LIVE_LOADING_MESSAGES[index]));
            }
            Kind::Radio => self.player_note(tr(RADIO_LOADING)),
            _ => {}
        }
    }

    fn show_live_loading(&self, message: &str) {
        self.player_note("");
        self.element("stream-loading-title")
            .set_text_content(self.playback.as_ref().map(|play| play.item.title.as_str()));
        self.element("stream-loading-message")
            .set_text_content(Some(message));
        self.element("stream-loading")
            .unchecked_into::<HtmlElement>()
            .set_hidden(false);
    }

    fn hide_live_loading(&self) {
        self.element("stream-loading")
            .unchecked_into::<HtmlElement>()
            .set_hidden(true);
    }

    pub(super) fn player_note(&self, message: &str) {
        let player = self.element("player");
        if message.is_empty() {
            let _ = player.remove_attribute("data-notice");
        } else {
            let _ = player.set_attribute("data-notice", "");
        }
        self.element("player-notice")
            .set_text_content(Some(message));
        if self.playback.as_ref().is_some_and(|play| play.panel) {
            self.element("subtitle-notice")
                .set_text_content(Some(message));
        }
    }
}

pub fn show_panel(app: &Shared, visible: bool) {
    let mut state = app.borrow_mut();
    let player = state.element("player");
    let Some(play) = &mut state.playback else {
        return;
    };
    let was_visible = play.panel;
    play.panel = visible;
    if !visible {
        play.subtitle_language = None;
    }
    if !visible && play.subtitle_load == play.subtitle_search {
        play.subtitle_load = 0;
    }
    play.controls_until = io::now() + 6;
    if visible {
        let _ = player.set_attribute("data-subtitles-open", "");
    } else {
        let _ = player.remove_attribute("data-subtitles-open");
    }
    if visible || was_visible {
        let _ = player.set_attribute("data-controls", "true");
    }
    state
        .element("subtitle-panel")
        .unchecked_into::<HtmlElement>()
        .set_hidden(!visible);
    state
        .element("player-actions")
        .unchecked_into::<HtmlElement>()
        .set_hidden(visible);
    if visible {
        if !was_visible {
            state.element("subtitle-body").set_scroll_top(0);
            state
                .element("subtitle-title")
                .set_text_content(state.element("player-title").text_content().as_deref());
        }
        render_results(&state);
        state.player_note("");
        state.element("subtitle-notice").set_text_content(
            state
                .playback
                .as_ref()
                .map(|play| play.subtitle_notice.as_str()),
        );
        captions::focus_main(&state);
    } else {
        state.player_note("");
        if was_visible {
            focus(&state.document, &state.element("player-subs"));
        }
    }
}

fn set_subtitle_size(state: &mut App, value: &str) {
    let Some(size) = [
        SubtitleSize::Original,
        SubtitleSize::Standard,
        SubtitleSize::Large,
    ]
    .into_iter()
    .find(|size| size.value() == value) else {
        return;
    };
    if size == subtitle_size(state) {
        return;
    }
    let mut settings = state.settings.clone();
    if state.family.locked {
        settings.kids_subtitle_size = size;
    } else if let Some(profile) = subtitle_size_profile(state) {
        settings.watch_subtitle_sizes.insert(profile, size);
    } else {
        settings.subtitle_size = size;
    }
    if io::save_private(CONFIG_KEY, &settings) {
        state.settings = settings;
        render_subtitle_size(state);
    } else {
        state.player_note(tr("Instellingen opslaan mislukt op dit apparaat."));
    }
}

fn subtitle_size_profile(state: &App) -> Option<super::WatchProfile> {
    state.playback.as_ref().and_then(|play| {
        (play.archive.is_none() && matches!(play.item.kind, Kind::Movie | Kind::Episode))
            .then_some(state.settings.watch_profile)
    })
}

fn subtitle_size(state: &App) -> SubtitleSize {
    if state.family.locked {
        return state.settings.kids_subtitle_size;
    }
    let Some(profile) = subtitle_size_profile(state) else {
        return state.settings.subtitle_size;
    };
    state
        .settings
        .watch_subtitle_sizes
        .get(&profile)
        .copied()
        .unwrap_or_else(|| {
            if profile == super::WatchProfile::Together {
                state.settings.subtitle_size
            } else {
                SubtitleSize::default()
            }
        })
}

fn render_subtitle_size(state: &App) {
    let value = subtitle_size(state).value();
    let _ = state
        .element("video")
        .set_attribute("data-subtitle-size", value);
    if let Ok(buttons) = state.element("subtitle-size").query_selector_all("button") {
        for index in 0..buttons.length() {
            if let Some(button) = buttons
                .item(index)
                .and_then(|node| node.dyn_into::<web_sys::Element>().ok())
            {
                let selected = button.get_attribute("data-value").as_deref() == Some(value);
                let _ =
                    button.set_attribute("aria-pressed", if selected { "true" } else { "false" });
            }
        }
    }
}

impl EmbeddedTrack {
    fn from_track(track: &TextTrack) -> Option<Self> {
        if !matches!(
            track.kind(),
            TextTrackKind::Subtitles | TextTrackKind::Captions
        ) {
            return None;
        }
        let label = track.label();
        let tag = track.language();
        let language = match language(tag.split('-').next().unwrap_or(&tag)) {
            detected @ (Language::Dutch | Language::English) => detected,
            _ => language(label.split_whitespace().next().unwrap_or("")),
        };
        matches!(language, Language::Dutch | Language::English).then(|| Self {
            edition: None,
            id: track.id(),
            cc: track.kind() == TextTrackKind::Captions || subtitles::caption_label(&label),
            label,
            language,
        })
    }
}

fn subtitle_key(state: &App, item: &Item) -> Option<String> {
    if !matches!(item.kind, Kind::Movie | Kind::Episode) || item.id.is_empty() {
        return None;
    }
    let id_key = state.library_key(item);
    if item.kind == Kind::Episode
        && item.episode != 0
        && let Some(detail) = &state.detail
        && detail.item.kind == Kind::Series
        && detail.item.id == item.series_id
        && detail
            .episodes
            .iter()
            .filter(|other| (other.season, other.episode) == (item.season, item.episode))
            .take(2)
            .count()
            == 1
    {
        return Some(format!(
            "{}:Series:{}:S{}E{}",
            state.watch_source(),
            item.series_id,
            item.season,
            item.episode
        ));
    }
    Some(id_key)
}

fn remember_subtitle(state: &mut App, choice: SavedSubtitle) {
    let Some(play) = &mut state.playback else {
        return;
    };
    if play.subtitle_choice.as_ref() != Some(&choice) {
        play.subtitle_choice = Some(choice.clone());
    }
    let Some(key) = &play.subtitle_key else {
        return;
    };
    let mut timing_changed = false;
    if let SavedSubtitle::External { subtitle, timing } = &choice {
        let base_key = subtitle_cache_key(key, &subtitle.download);
        let timing_key = speed::clock_key(&base_key, timing.scope);
        if timing.clock == Timing::default() && timing.auto && !timing.manual_choice {
            timing_changed = state.library.subtitle_timings.remove(&timing_key).is_some();
        } else if state.library.subtitle_timings.get(&timing_key) != Some(timing) {
            state
                .library
                .subtitle_timings
                .insert(timing_key.clone(), *timing);
            timing_changed = true;
        }
        if !play.subtitle_sections.is_empty()
            && state.library.subtitle_sections.get(&timing_key) != Some(&play.subtitle_sections)
        {
            state
                .library
                .subtitle_sections
                .insert(timing_key, play.subtitle_sections.clone());
            timing_changed = true;
        }
    }
    let choice_changed = state.library.subtitle_choices.get(key) != Some(&choice);
    if choice_changed {
        state.library.subtitle_choices.insert(key.clone(), choice);
    }
    if choice_changed || timing_changed {
        state.persist_progress();
    }
}

fn remember_external(state: &mut App) {
    let Some(play) = &state.playback else {
        return;
    };
    let Some((subtitle, _)) = &play.selected_subtitle else {
        return;
    };
    let choice = SavedSubtitle::External {
        subtitle: subtitle.clone(),
        timing: play.current_timing(),
    };
    remember_subtitle(state, choice);
}

fn external_track(state: &App) -> Option<TextTrack> {
    state
        .video()
        .query_selector("track[data-online]")
        .ok()
        .flatten()?
        .dyn_into::<HtmlTrackElement>()
        .ok()?
        .track()
}

fn detach_online_track(state: &App) {
    if let Ok(Some(node)) = state.video().query_selector("track[data-online]") {
        if let Some(track) = node.unchecked_ref::<HtmlTrackElement>().track() {
            track.set_mode(TextTrackMode::Disabled);
        }
        node.remove();
    }
}

fn clear_external(state: &mut App) {
    let Some(play) = &mut state.playback else {
        return;
    };
    play.preparation.cancel();
    play.subtitle_search = 0;
    if play.subtitle_browse == SubtitleBrowse::Loading {
        play.subtitle_browse = SubtitleBrowse::Ready;
    }
    play.initial_subtitles_pending = false;
    play.subtitle_load = 0;
    play.selected_subtitle = None;
    play.subtitle_timing = Timing::default();
    play.subtitle_scope = None;
    play.subtitle_awaiting_duration = None;
    play.subtitle_sections.clear();
    play.subtitle_profile = None;
    play.subtitle_profile_checked = false;
    play.subtitle_notice.clear();
    play.manual_subtitle = false;
    play.sync = None;
    if let Some(url) = play.tracks_url.take() {
        let _ = web_sys::Url::revoke_object_url(&url);
    }
    if let Some(clock) = &mut play.caption_clock {
        *clock = caption_clock::Clock::default();
    }
    detach_online_track(state);
}

fn choose_embedded_track(state: &mut App, index: u32) {
    let Some(track) = state
        .video()
        .text_tracks()
        .and_then(|tracks| tracks.get(index))
    else {
        return;
    };
    if external_track(state).as_ref() == Some(&track) {
        return;
    }
    let Some(mut choice) = EmbeddedTrack::from_track(&track) else {
        return;
    };
    clear_external(state);
    choice.edition = state
        .playback
        .as_ref()
        .and_then(|play| play.audio.edition.clone());
    remember_subtitle(state, SavedSubtitle::Embedded(choice));
    show_only_track(state, Some(&track));
    render_results(state);
}

fn restore_tracks(state: &App) {
    if let Some(choice) = state
        .playback
        .as_ref()
        .and_then(|play| play.subtitle_choice.as_ref())
        && let Some(tracks) = state.video().text_tracks()
    {
        let selected = match choice {
            SavedSubtitle::Off | SavedSubtitle::Disabled(_) => None,
            SavedSubtitle::External { .. } => external_track(state).or_else(|| {
                attach_online_track(state);
                external_track(state)
            }),
            SavedSubtitle::Embedded(saved) => {
                let candidates: Vec<_> = (0..tracks.length())
                    .filter_map(|index| {
                        let track = tracks.get(index)?;
                        let mut info = EmbeddedTrack::from_track(&track)?;
                        info.edition.clone_from(&saved.edition);
                        (info.language == saved.language && info.cc == saved.cc)
                            .then_some((track, info))
                    })
                    .collect();
                candidates
                    .iter()
                    .find(|(_, info)| info == saved)
                    .or_else(|| {
                        candidates
                            .iter()
                            .find(|(_, info)| !saved.label.is_empty() && info.label == saved.label)
                    })
                    .or_else(|| (candidates.len() == 1).then(|| &candidates[0]))
                    .map(|(track, _)| track.clone())
            }
        };
        show_only_track(state, selected.as_ref());
    }
    refresh_tracks(state);
}

fn show_only_track(state: &App, selected: Option<&TextTrack>) {
    if let Some(tracks) = state.video().text_tracks() {
        for index in 0..tracks.length() {
            if let Some(track) = tracks.get(index)
                && matches!(
                    track.kind(),
                    TextTrackKind::Subtitles | TextTrackKind::Captions
                )
            {
                let mode = if selected == Some(&track) {
                    caption_clock::display_mode(state, &track)
                } else {
                    TextTrackMode::Disabled
                };
                if track.mode() != mode {
                    track.set_mode(mode);
                }
            }
        }
    }
}

fn refresh_tracks(state: &App) {
    if !state.playback.as_ref().is_some_and(|play| play.panel) {
        return;
    }
    let panel = state.element("subtitle-tracks");
    let active = state.document.active_element().and_then(|element| {
        (panel.contains(Some(&element))).then(|| {
            (
                element.get_attribute("data-cmd"),
                element.get_attribute("data-value"),
            )
        })
    });
    panel.set_text_content(None);
    let modes = state.node(&panel, "div", "subtitle-modes", "");
    let _ = modes.set_attribute("data-subtitle-row", "");
    if subtitle_search_enabled(state)
        || state.element("subtitle-results").first_child().is_some()
        || state
            .playback
            .as_ref()
            .is_some_and(|play| matches!(play.subtitle_choice, Some(SavedSubtitle::Disabled(_))))
    {
        state.button(&modes, tr("Automatisch"), "subs-best", "", "");
    }
    let has_active_track = state.video().text_tracks().is_some_and(|tracks| {
        (0..tracks.length()).any(|index| {
            tracks.get(index).is_some_and(|track| {
                caption_clock::selected(state, &track)
                    && matches!(
                        track.kind(),
                        TextTrackKind::Subtitles | TextTrackKind::Captions
                    )
            })
        })
    });
    let off = state.button(&modes, tr("Uit"), "track-off", "", "");
    let _ = off.set_attribute(
        "aria-pressed",
        if has_active_track { "false" } else { "true" },
    );
    if let Some(play) = &state.playback
        && play.selected_subtitle.is_some()
    {
        let timing = state.node(&panel, "div", "subtitle-timing", "");
        let sync = state.node(&timing, "div", "subtitle-sync", "");
        let auto = state.button(&sync, "Auto-sync", "sync-toggle", "", "");
        let _ = auto.set_attribute(
            "aria-pressed",
            if play.sync_enabled { "true" } else { "false" },
        );
        state.node(&sync, "span", "muted sync-status", &play.sync_notice);
        let shift = state.node(&timing, "div", "subtitle-shift", "");
        let _ = shift.set_attribute("data-subtitle-row", "");
        state.button(
            &shift,
            &format!("{} ½ s", tr("Eerder")),
            "offset",
            "-0.5",
            "",
        );
        let now = state.video().current_time();
        let sections = play
            .subtitle_profile
            .as_ref()
            .map_or(play.subtitle_sections.as_slice(), |profile| {
                profile.sections.as_slice()
            });
        let mut timing_now = sections
            .iter()
            .find(|section| section.video_range().contains(&now))
            .map_or(play.subtitle_timing, |section| section.clock);
        if play.subtitle_profile.is_some() {
            timing_now.offset += play.subtitle_timing.offset;
        }
        state.node(
            &shift,
            "span",
            "subtitle-offset",
            &format!("{:+.1} s", now - timing_now.subtitle_time(now)),
        );
        state.button(&shift, &format!("{} ½ s", tr("Later")), "offset", "0.5", "");
    }
    if let Some((command, value)) = active
        && let Ok(buttons) = panel.query_selector_all("button")
    {
        for index in 0..buttons.length() {
            let Some(element) = buttons
                .item(index)
                .and_then(|node| node.dyn_into::<web_sys::Element>().ok())
            else {
                continue;
            };
            if element.get_attribute("data-cmd") == command
                && element.get_attribute("data-value") == value
            {
                focus(&state.document, &element);
                break;
            }
        }
    }
}

fn subtitle_search_enabled(state: &App) -> bool {
    state
        .playback
        .as_ref()
        .is_some_and(|play| !play.item.kind.is_live_stream())
        && (!state.settings.opensubtitles.is_empty() || !state.settings.subdl.is_empty())
}

fn enable_automatic_subtitles(app: &Shared) {
    let state = app.borrow();
    let Some(play) = state
        .playback
        .as_ref()
        .filter(|play| play.panel && !play.item.kind.is_live_stream())
    else {
        return;
    };
    if let Some(SavedSubtitle::Disabled(previous)) = &play.subtitle_choice
        && let SavedSubtitle::External { subtitle, timing } = previous.as_ref()
        && subtitle.is_english_cc()
        && subtitles::automatic_match(&play.item, subtitle)
    {
        let subtitle = subtitle.clone();
        let timing = SubtitleTiming {
            auto: true,
            manual_choice: false,
            ..*timing
        };
        drop(state);
        load_subtitles(
            app,
            vec![subtitle],
            SubtitleSelection::Restore {
                timing,
                legacy_key: None,
                automatic: false,
            },
        );
        show_panel(app, false);
        return;
    }
    drop(state);
    start_default_subtitles(app, SubtitleSearch::Best);
}

fn enable_english_cc(app: &Shared) {
    if !app
        .borrow()
        .playback
        .as_ref()
        .is_some_and(|play| play.panel && !play.item.kind.is_live_stream())
    {
        return;
    }
    start_default_subtitles(app, SubtitleSearch::EnglishCc);
}

fn restore_missing_embedded(app: &Shared, saved: EmbeddedTrack) {
    let Some(language) = SubtitleLanguage::ALL
        .into_iter()
        .find(|lang| lang.matches(saved.language, saved.cc))
    else {
        return;
    };
    let owner = app.clone();
    preparation::spawn_job(app, async move {
        // Native decoders may announce their subtitle tracks after the first frames.
        io::delay(1200).await;
        let state = owner.borrow();
        let Some(play) = state.playback.as_ref() else {
            return;
        };
        if play.stream_failed
            || play.completed
            || play.panel
            || play.subtitle_load != 0
            || play.subtitle_search != 0
            || !matches!(&play.subtitle_choice, Some(SavedSubtitle::Embedded(track)) if *track == saved)
            || preferred_embedded_subtitle(&state, language).is_some()
        {
            return;
        }
        let sidecars = automatic_sidecars(&state, language);
        let online = subtitle_search_enabled(&state);
        drop(state);
        let mode = SubtitleSearch::AutomaticLanguage(language);
        if !sidecars.is_empty() {
            load_subtitles(&owner, sidecars, SubtitleSelection::Provider { mode });
        } else if online {
            search_subtitles(&owner, mode);
        }
    });
}

fn start_automatic_subtitles(app: &Shared) {
    if !app.borrow().playback.as_ref().is_some_and(|play| {
        play.archive.is_none()
            && matches!(play.item.kind, Kind::Movie | Kind::Episode)
            && play.subtitle_choice.is_none()
            && play.subtitle_load == 0
            && play.subtitle_search == 0
    }) {
        return;
    }
    let preference = continuity::captions(&app.borrow());
    if preference == continuity::Captions::Dutch && start_dutch_fallback(app) {
        return;
    }
    start_default_subtitles(app, SubtitleSearch::Automatic);
}

fn start_default_subtitles(app: &Shared, mode: SubtitleSearch) {
    let mut state = app.borrow_mut();
    let english = SubtitleLanguage::EnglishCc;
    if let Some(index) = preferred_embedded_subtitle(&state, english) {
        choose_embedded_track(&mut state, index);
        drop(state);
        if mode != SubtitleSearch::Automatic {
            show_panel(app, false);
        }
        return;
    }
    let sidecars = automatic_sidecars(&state, english);
    let search_online = subtitle_search_enabled(&state);
    drop(state);
    if !sidecars.is_empty() {
        load_subtitles(app, sidecars, SubtitleSelection::Provider { mode });
    } else if search_online {
        search_subtitles(app, mode);
    } else if mode != SubtitleSearch::EnglishCc {
        start_local_dutch(app);
    }
}

fn start_local_dutch(app: &Shared) -> bool {
    let mut state = app.borrow_mut();
    if let Some(index) = preferred_embedded_subtitle(&state, SubtitleLanguage::Dutch) {
        choose_embedded_track(&mut state, index);
        state.player_note("");
        return true;
    }
    let sidecars = automatic_sidecars(&state, SubtitleLanguage::Dutch);
    drop(state);
    if sidecars.is_empty() {
        return false;
    }
    load_subtitles(
        app,
        sidecars,
        SubtitleSelection::Provider {
            mode: SubtitleSearch::AutomaticLanguage(SubtitleLanguage::Dutch),
        },
    );
    true
}

fn start_dutch_fallback(app: &Shared) -> bool {
    if start_local_dutch(app) {
        return true;
    }
    let can_search = subtitle_search_enabled(&app.borrow());
    if can_search {
        search_subtitles(
            app,
            SubtitleSearch::AutomaticLanguage(SubtitleLanguage::Dutch),
        );
    }
    can_search
}

fn automatic_sidecars(state: &App, language: SubtitleLanguage) -> Vec<Subtitle> {
    let Some(play) = &state.playback else {
        return Vec::new();
    };
    let mut sidecars: Vec<_> = play
        .item
        .sidecars
        .iter()
        .filter_map(sidecar_subtitle)
        .filter(|subtitle| {
            language.matches(subtitle.language, subtitle.cc)
                && subtitles::automatic_match(&play.item, subtitle)
        })
        .collect();
    subtitles::rank(&play.item, &mut sidecars);
    sidecars.truncate(2);
    sidecars
}

fn preferred_embedded_subtitle(state: &App, language: SubtitleLanguage) -> Option<u32> {
    let item = &state.playback.as_ref()?.item;
    let external = external_track(state);
    let tracks = state.video().text_tracks()?;
    (0..tracks.length())
        .filter_map(|index| {
            let track = tracks.get(index)?;
            if external.as_ref() == Some(&track) {
                return None;
            }
            let info = EmbeddedTrack::from_track(&track)?;
            (language.matches(info.language, info.cc)
                && subtitles::embedded_matches_edition(item, &info.label))
            .then(|| (!caption_clock::selected(state, &track), index))
        })
        .min()
        .map(|(_, index)| index)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SubtitleSearch {
    Best,
    Automatic,
    AutomaticLanguage(SubtitleLanguage),
    EnglishCc,
    Dutch,
}

impl SubtitleSearch {
    fn background(self) -> bool {
        matches!(self, Self::Automatic | Self::AutomaticLanguage(_))
    }
}

#[derive(PartialEq, Eq)]
pub(super) enum SubtitleBrowse {
    Ready,
    Loading,
    Loaded,
}

fn search_subtitles(app: &Shared, mode: SubtitleSearch) {
    let background = mode.background();
    let language = match mode {
        SubtitleSearch::EnglishCc => Some(SubtitleLanguage::EnglishCc),
        SubtitleSearch::Dutch => Some(SubtitleLanguage::Dutch),
        SubtitleSearch::AutomaticLanguage(language) => Some(language),
        _ => None,
    };
    let (item, version, request, active_search, os, subdl, playback_url) = {
        let mut state = app.borrow_mut();
        let request = state.next_sequence();
        let Some(play) = &mut state.playback else {
            return;
        };
        if (!background && !play.panel) || play.item.kind.is_live_stream() {
            return;
        }
        play.subtitle_load = request;
        if !background {
            play.subtitle_language = None;
            if play.subtitle_browse == SubtitleBrowse::Loading {
                play.subtitle_browse = SubtitleBrowse::Ready;
            }
            play.subtitle_search = request;
        }
        let active_search = play.subtitle_search;
        play.subtitle_notice.clear();
        let item = play.item.clone();
        let version = play.version;
        if !background {
            state.player_note(tr("Ondertitels zoeken…"));
        }
        render_results(&state);
        (
            item,
            version,
            request,
            active_search,
            state.settings.opensubtitles.clone(),
            state.settings.subdl.clone(),
            (background && !super::timing::native_webos())
                .then(|| stream_source(&state.video(), true)),
        )
    };
    let owner = app.clone();
    preparation::spawn_job(app, async move {
        let app = owner;
        let lookup = if let Some(language) = language {
            sources::SubtitleLookup::Language(language)
        } else {
            sources::SubtitleLookup::BestMatch {
                video: playback_url.as_deref(),
            }
        };
        let results = sources::find_subtitles(&item, &os, &subdl, lookup).await;
        let mut state = app.borrow_mut();
        let Some(play) = &mut state.playback else {
            return;
        };
        if play.version != version
            || play.subtitle_search != active_search
            || play.subtitle_load != request
        {
            return;
        }
        let mut fallback = None;
        let mut candidates = Vec::new();
        let message = match results {
            Ok(matches) => {
                let found = !matches.results.is_empty();
                candidates = subtitles::automatic_candidates(&item, &matches.results);
                if background {
                    candidates.truncate(2);
                }
                captions::merge_results(play, matches.results);
                if !matches.checked_opensubtitles && !os.is_empty() {
                    fallback = Some(SubtitleFallback {
                        provider: SubtitleProvider::OpenSubtitles,
                        target: Some(match language.unwrap_or(SubtitleLanguage::EnglishCc) {
                            SubtitleLanguage::EnglishCc => (Language::English, true),
                            SubtitleLanguage::Dutch => (Language::Dutch, false),
                        }),
                    });
                }
                if !found {
                    matches.error.unwrap_or_else(|| {
                        tr(match language {
                            Some(SubtitleLanguage::EnglishCc) => "Geen Engelse CC gevonden.",
                            Some(SubtitleLanguage::Dutch) => {
                                "Geen Nederlandse ondertitels gevonden."
                            }
                            None => "Geen Nederlandse ondertitels of Engelse CC gevonden.",
                        })
                        .to_owned()
                    })
                } else if candidates.is_empty() {
                    tr("Geen ondertitel voor deze filmversie gevonden.").to_owned()
                } else {
                    String::new()
                }
            }
            Err(error) => error,
        };
        let panel_visible = play.panel;
        play.subtitle_notice = message.clone();
        render_results(&state);
        if panel_visible {
            state.player_note(&message);
        }
        drop(state);
        if candidates.is_empty() && language.is_none() {
            start_dutch_fallback(&app);
        } else if !candidates.is_empty() {
            load_subtitles(
                &app,
                candidates,
                SubtitleSelection::Best {
                    request,
                    fallback,
                    mode,
                },
            );
        }
    });
}

fn render_results(state: &App) {
    let Some(play) = state.playback.as_ref().filter(|play| play.panel) else {
        return;
    };
    captions::render(state, play);
    refresh_tracks(state);
}

fn pick(app: &Shared, index: usize) {
    let subtitle = app
        .borrow()
        .playback
        .as_ref()
        .and_then(|play| play.subtitle_results.get(index))
        .cloned();
    if let Some(subtitle) = subtitle {
        load_subtitles(app, vec![subtitle], SubtitleSelection::Manual);
    }
}

fn sidecar_subtitle(track: &crate::catalog::Sidecar) -> Option<Subtitle> {
    let url = http_url(&track.url)?;
    let language = language(&track.lang);
    if !matches!(language, Language::Dutch | Language::English) {
        return None;
    }
    Some(Subtitle {
        name: track.name.clone(),
        language,
        cc: subtitles::caption_label(&track.name),
        download: Download::Sidecar(url),
        downloads: None,
        hash_match: false,
    })
}

enum SubtitleSelection {
    Manual,
    Restore {
        automatic: bool,
        timing: SubtitleTiming,
        legacy_key: Option<String>,
    },
    Best {
        request: u64,
        fallback: Option<SubtitleFallback>,
        mode: SubtitleSearch,
    },
    Provider {
        mode: SubtitleSearch,
    },
}

struct SubtitleFallback {
    provider: SubtitleProvider,
    target: Option<(Language, bool)>,
}

fn subtitle_request_active(state: &App, version: u64, request: u64) -> bool {
    state.playback.as_ref().is_some_and(|play| {
        !play.stream_failed && play.version == version && play.subtitle_load == request
    })
}

fn subtitle_cache_key(key: &str, download: &Download) -> String {
    let mut hash = StableHasher::new();
    download.hash(&mut hash);
    format!("subtitle:{key}:{:016x}", hash.finish())
}

fn avoid_subtitle(state: &mut App, key: Option<&str>) {
    let Some(key) = key else { return };
    let now = io::now();
    let failed = &mut state.library.subtitle_cooldown;
    failed.retain(|_, until| *until > now);
    if failed.len() >= 64
        && let Some(oldest) = failed
            .iter()
            .min_by_key(|(_, time)| *time)
            .map(|(key, _)| key.clone())
    {
        failed.remove(&oldest);
    }
    // A provider can repair the file. Only skip it for automatic choices for one day.
    failed.insert(key.to_owned(), now + 86400);
}

async fn cached_subtitle(key: &str) -> Option<String> {
    let data = io::cached_raw(key).await?;
    serde_json::from_str::<(f64, String)>(&data)
        .ok()
        .map(|(_, body)| body)
}

fn load_subtitles(app: &Shared, candidates: Vec<Subtitle>, selection: SubtitleSelection) {
    let background = match &selection {
        SubtitleSelection::Best { mode, .. } | SubtitleSelection::Provider { mode } => {
            mode.background()
        }
        _ => false,
    };
    let best = matches!(
        selection,
        SubtitleSelection::Best { .. } | SubtitleSelection::Provider { .. }
    );
    let follow_up = match &selection {
        SubtitleSelection::Provider { mode } => Some(*mode),
        _ => None,
    };
    let explicit_file = matches!(selection, SubtitleSelection::Manual);
    let manual = matches!(
        selection,
        SubtitleSelection::Manual
            | SubtitleSelection::Provider {
                mode: SubtitleSearch::EnglishCc
            }
            | SubtitleSelection::Best {
                mode: SubtitleSearch::EnglishCc | SubtitleSearch::Dutch,
                ..
            }
    );
    let fall_back_to_dutch = matches!(
        selection,
        SubtitleSelection::Best {
            mode: SubtitleSearch::Best | SubtitleSearch::Automatic,
            ..
        } | SubtitleSelection::Provider {
            mode: SubtitleSearch::Best | SubtitleSearch::Automatic,
        }
    );
    let automatic = background
        || matches!(
            selection,
            SubtitleSelection::Restore {
                automatic: true,
                ..
            }
        );
    let (restored, legacy_key) = match &selection {
        SubtitleSelection::Restore {
            timing, legacy_key, ..
        } => (Some(*timing), legacy_key.clone()),
        _ => (None, None),
    };
    let allow_fallback = !explicit_file && !restored.is_some_and(|timing| timing.manual_choice);
    let (version, request, os, subdl_key, title_key) = {
        let mut state = app.borrow_mut();
        let request = match &selection {
            SubtitleSelection::Best { request, .. } => *request,
            _ => state.next_sequence(),
        };
        let Some(play) = &mut state.playback else {
            return;
        };
        if matches!(selection, SubtitleSelection::Best { .. }) && play.subtitle_load != request {
            return;
        }
        if explicit_file {
            play.subtitle_search = request;
            if play.subtitle_browse == SubtitleBrowse::Loading {
                play.subtitle_browse = SubtitleBrowse::Ready;
            }
        }
        play.subtitle_load = request;
        let version = play.version;
        let title_key = play.subtitle_key.clone();
        play.subtitle_notice.clear();
        if restored.is_none() && !background {
            state.player_note(tr("Ondertitels downloaden…"));
        }
        (
            version,
            request,
            state.settings.opensubtitles.clone(),
            state.settings.subdl.clone(),
            title_key,
        )
    };
    let mut fallback = match selection {
        SubtitleSelection::Best { fallback, .. } => fallback,
        _ => None,
    };
    let owner = app.clone();
    preparation::spawn_job(app, async move {
        let app = owner;
        let mut error = String::new();
        let mut fallback_attempted = false;
        let mut recovery_attempted = false;
        let mut candidates = candidates.into_iter();
        loop {
            let mut subtitle = if let Some(subtitle) = candidates.next() {
                subtitle
            } else if let Some(next) = fallback.take() {
                fallback_attempted = true;
                let item =
                    {
                        let state = app.borrow();
                        let Some(play) = state.playback.as_ref().filter(|play| {
                            play.version == version && play.subtitle_load == request
                        }) else {
                            return;
                        };
                        play.item.clone()
                    };
                let language = match next.target {
                    Some((Language::English, true)) => Some(SubtitleLanguage::EnglishCc),
                    Some((Language::Dutch, _)) => Some(SubtitleLanguage::Dutch),
                    _ => None,
                };
                let subtitles = match next.provider {
                    SubtitleProvider::SubDl => {
                        sources::find_subdl_with_title_fallback(&item, &subdl_key, language)
                            .await
                            .map_err(|reason| format!("SubDL: {reason}"))
                    }
                    SubtitleProvider::OpenSubtitles => {
                        sources::find_opensubtitles(
                            &item,
                            &os,
                            language.map_or(
                                sources::SubtitleLookup::Browse,
                                sources::SubtitleLookup::Language,
                            ),
                        )
                        .await
                    }
                };
                let mut state = app.borrow_mut();
                if !subtitle_request_active(&state, version, request) {
                    return;
                }
                let mut subtitles = match subtitles {
                    Ok(subtitles) => subtitles,
                    Err(reason) => {
                        error = reason;
                        break;
                    }
                };
                if let Some(target) = next.target {
                    subtitles.retain(|entry| {
                        language.map_or((entry.language, entry.cc) == target, |language| {
                            language.matches(entry.language, entry.cc)
                        })
                    });
                }
                let mut next_candidates = subtitles::automatic_candidates(&item, &subtitles);
                if background {
                    next_candidates.truncate(2);
                }
                candidates = next_candidates.into_iter();
                if let Some(play) = &mut state.playback {
                    captions::merge_results(play, subtitles);
                }
                render_results(&state);
                continue;
            } else {
                break;
            };
            let mut cache_key = title_key
                .as_ref()
                .map(|key| subtitle_cache_key(key, &subtitle.download));
            if !explicit_file
                && !restored.is_some_and(|t| t.manual_choice)
                && cache_key
                    .as_ref()
                    .and_then(|key| app.borrow().library.subtitle_cooldown.get(key).copied())
                    .is_some_and(|expiry| expiry > io::now())
            {
                error = tr("Dit ondertitelbestand kan niet worden gelezen.").to_owned();
                continue;
            }
            let mut cached = if let Some(key) = &cache_key {
                cached_subtitle(key).await
            } else {
                None
            };
            let mut cache_hit = cached.is_some();
            if !cache_hit && let Some(key) = &legacy_key {
                cached = cached_subtitle(&subtitle_cache_key(key, &subtitle.download)).await;
            }
            if !subtitle_request_active(&app.borrow(), version, request) {
                return;
            }
            let mut result = match cached {
                Some(body) => Ok(body),
                None => sources::subtitle_file(&subtitle, &os).await,
            };
            let preparing_restore =
                automatic && restored.is_some() && preparation::active(&app.borrow());
            if result.is_ok()
                && automatic
                && !preparing_restore
                && !preparation::wait_to_apply(&app, version, request).await
            {
                return;
            }
            let mut parsed = result
                .as_ref()
                .ok()
                .map(|body| subtitles::ParsedSubtitles::parse(body));
            if parsed.is_some() {
                io::after_frame().await;
                if automatic && !preparation::wait_to_apply(&app, version, request).await {
                    return;
                }
            }
            let mut indexed = (|| {
                let state = app.borrow();
                if !subtitle_request_active(&state, version, request) {
                    return None;
                }
                let key = cache_key.as_deref()?;
                let timing = restored
                    .filter(|_| !fallback_attempted)
                    .or_else(|| state.library.subtitle_timings.get(key).copied());
                speed::resolve(&state, key, result.as_ref().ok()?, parsed.as_ref()?, timing)
            })();
            if !recovery_attempted
                && allow_fallback
                && indexed.as_ref().is_some_and(|s| s.unmatched)
            {
                recovery_attempted = true;
                let recovery = recovery::Recovery {
                    app: &app,
                    version,
                    request,
                    original: &subtitle,
                };
                let replacement = recovery.try_next().await;
                if !subtitle_request_active(&app.borrow(), version, request)
                    || automatic && !preparation::wait_to_apply(&app, version, request).await
                {
                    return;
                }
                if let Some(better) = replacement {
                    subtitle = better.subtitle;
                    cache_key = Some(better.key);
                    cache_hit = better.cached;
                    result = Ok(better.body);
                    parsed = Some(better.parsed);
                    indexed = Some(better.selection);
                }
            }
            let (indexed_timing, profile) = indexed
                .map(|selection| (Some(selection.timing), selection.profile))
                .unwrap_or_default();
            if let Some(parsed) = &parsed
                && profile.is_none()
                && (best || fallback_attempted || recovery_attempted)
                && !parsed.fits_duration(app.borrow().video().duration())
            {
                avoid_subtitle(&mut app.borrow_mut(), cache_key.as_deref());
                error = tr("De geteste ondertitel past niet bij de speelduur.").to_owned();
                if recovery_attempted {
                    break;
                }
                continue;
            }
            let body_to_cache = {
                let mut state = app.borrow_mut();
                if !subtitle_request_active(&state, version, request) {
                    return;
                }
                let body = match result {
                    Ok(body) => body,
                    Err(sources::SubtitleFileError::OpenSubtitlesUnavailable) => {
                        error = sources::opensubtitles_unavailable().to_owned();
                        if allow_fallback
                            && !subdl_key.is_empty()
                            && !fallback_attempted
                            && fallback.is_none()
                        {
                            fallback = Some(SubtitleFallback {
                                provider: SubtitleProvider::SubDl,
                                target: Some((subtitle.language, subtitle.cc)),
                            });
                        }
                        continue;
                    }
                    Err(sources::SubtitleFileError::Other(reason)) => {
                        error = reason;
                        if allow_fallback
                            && matches!(subtitle.download, Download::SubDl(_))
                            && !os.is_empty()
                            && !fallback_attempted
                            && fallback.is_none()
                        {
                            fallback = Some(SubtitleFallback {
                                provider: SubtitleProvider::OpenSubtitles,
                                target: Some((subtitle.language, subtitle.cc)),
                            });
                        }
                        continue;
                    }
                };
                let body_to_cache = (!cache_hit && cache_key.is_some() && body.len() <= 512 * 1024)
                    .then(|| body.clone());
                let timing = indexed_timing
                    .or_else(|| restored.filter(|t| !fallback_attempted && t.scope.is_none()))
                    .or_else(|| {
                        state
                            .library
                            .subtitle_timings
                            .get(cache_key.as_ref()?)
                            .copied()
                    });
                let sections = cache_key
                    .as_ref()
                    .map(|key| speed::sections(&state, key, timing.and_then(|t| t.scope)).to_vec())
                    .unwrap_or_default();
                let Some(play) = &mut state.playback else {
                    return;
                };
                let timing = timing.or_else(|| {
                    play.selected_subtitle
                        .as_ref()
                        .filter(|(current, _)| current.download == subtitle.download)
                        .map(|_| play.current_timing())
                });
                let chosen = SelectedFile {
                    subtitle,
                    body,
                    parsed,
                    timing,
                    profile,
                    sections,
                    awaiting_duration: indexed_timing.is_none(),
                    manual: manual || restored.is_some_and(|timing| timing.manual_choice),
                    recovered: recovery_attempted,
                };
                if let Some(key) = &cache_key {
                    state.library.subtitle_cooldown.remove(key);
                }
                if !chosen.apply(&mut state, cache_key.as_deref()) {
                    avoid_subtitle(&mut state, cache_key.as_deref());
                    error = tr("Dit ondertitelbestand kan niet worden gelezen.").to_owned();
                    if recovery_attempted {
                        break;
                    }
                    continue;
                }
                body_to_cache
            };
            if restored.is_none() && !background {
                show_panel(&app, false);
            }
            apply_saved_profile(&app);
            if let (Some(key), Some(body)) = (cache_key, body_to_cache) {
                io::after_frame().await;
                io::put(&key, &body).await;
            }
            return;
        }
        // An expired automatic choice can fail before the embedded tracks are known.
        if automatic
            && restored.is_some_and(|timing| !timing.manual_choice)
            && !preparation::wait_to_apply(&app, version, request).await
        {
            return;
        }
        let mut state = app.borrow_mut();
        if !subtitle_request_active(&state, version, request) {
            return;
        }
        if recovery_attempted {
            if let Some(play) = &mut state.playback {
                play.subtitle_notice.clone_from(&error);
            }
            if !background || state.playback.as_ref().is_some_and(|p| p.panel) {
                state.player_note(&error);
            }
            return;
        }
        if restored.is_some() {
            if restored.is_some_and(|timing| timing.manual_choice) {
                if let Some(play) = &mut state.playback {
                    play.subtitle_notice.clone_from(&error);
                }
                if state.playback.as_ref().is_some_and(|play| play.panel) {
                    state.player_note(&error);
                }
                return;
            }
            if let Some(play) = &mut state.playback {
                play.subtitle_choice = None;
                play.subtitle_load = 0;
            }
            drop(state);
            start_automatic_subtitles(&app);
        } else {
            if let Some(mode) = follow_up.filter(|_| subtitle_search_enabled(&state)) {
                drop(state);
                search_subtitles(&app, mode);
                return;
            }
            if fall_back_to_dutch {
                drop(state);
                if start_dutch_fallback(&app) {
                    return;
                }
                state = app.borrow_mut();
            }
            if let Some(play) = &mut state.playback {
                play.subtitle_notice.clone_from(&error);
            }
            if !background || state.playback.as_ref().is_some_and(|play| play.panel) {
                state.player_note(&error);
            }
        }
    });
}

struct SelectedFile {
    subtitle: Subtitle,
    body: String,
    parsed: Option<subtitles::ParsedSubtitles>,
    timing: Option<SubtitleTiming>,
    profile: Option<subtitles::SubtitleProfile>,
    sections: Vec<crate::sync::TimingSection>,
    awaiting_duration: bool,
    manual: bool,
    recovered: bool,
}

impl SelectedFile {
    fn apply(self, state: &mut App, cache_key: Option<&str>) -> bool {
        let Self {
            subtitle,
            body,
            parsed,
            timing,
            profile,
            sections,
            awaiting_duration,
            manual,
            recovered,
        } = self;
        let Some(play) = &mut state.playback else {
            return false;
        };
        let previous = play.selected_subtitle.replace((subtitle, body));
        let previous_timing = play.subtitle_timing;
        let previous_sections = std::mem::replace(&mut play.subtitle_sections, sections);
        let previous_profile = std::mem::replace(&mut play.subtitle_profile, profile.clone());
        let profile_checked = std::mem::take(&mut play.subtitle_profile_checked);
        play.subtitle_timing = timing
            .filter(|t| profile.is_none() || !t.auto)
            .map_or_else(Timing::default, |timing| timing.clock.bounded());
        if !apply_parsed(state, parsed) {
            if let Some(play) = &mut state.playback {
                play.selected_subtitle = previous;
                play.subtitle_timing = previous_timing;
                play.subtitle_sections = previous_sections;
                play.subtitle_profile = previous_profile;
                play.subtitle_profile_checked = profile_checked;
            }
            return false;
        }
        if let Some(play) = &mut state.playback {
            play.sync = None;
            play.subtitle_scope = timing.and_then(|t| t.scope);
            play.subtitle_awaiting_duration =
                (awaiting_duration && play.preparation.index.is_some() && cache_key.is_some())
                    .then_some(play.subtitle_load);
            play.sync_enabled = timing.is_none_or(|timing| timing.auto);
            play.sync_attempted = false;
            play.sync_ready_since = None;
            play.sync_notice.clear();
            if profile.is_some() {
                play.sync_notice = tr("Timing gecontroleerd").to_owned();
            }
            play.manual_subtitle = manual;
        }
        if state
            .playback
            .as_ref()
            .is_some_and(|play| !play.sync_enabled)
        {
            disable_sync(state);
        }
        if recovered
            && let Some(play) = &mut state.playback
            && let Some((selected, _)) = &play.selected_subtitle
            && !matches!(selected.download, Download::Sidecar(_))
        {
            captions::merge_results(play, vec![selected.clone()]);
        }
        remember_external(state);
        if let (Some(key), Some(profile)) = (cache_key, profile) {
            speed::remember(state, key.to_owned(), profile);
        }
        render_results(state);

        true
    }
}

const BUNDLED_PROFILES: Option<&str> = option_env!("ORBIS_SUBTITLE_PROFILES_JSON");

fn bundled_profile(
    video: &str,
    subtitle: &str,
    duration: f64,
) -> Option<subtitles::SubtitleProfile> {
    let profiles: Vec<subtitles::SubtitleProfile> = serde_json::from_str(BUNDLED_PROFILES?).ok()?;
    profiles
        .into_iter()
        .find(|p| p.matches(video, subtitle, duration))
}

fn apply_saved_profile(app: &Shared) {
    let (version, request, cache_key, stream, body, duration, stored, use_bundled, automatic) = {
        let mut state = app.borrow_mut();
        let video = state.video();
        let stream = stream_source(&video, true);
        let duration = video.duration();
        if stream.is_empty() || !duration.is_finite() || duration <= 0. {
            return;
        }
        let App {
            playback, library, ..
        } = &mut *state;
        let Some(play) = playback
            .as_mut()
            .filter(|play| !play.subtitle_profile_checked)
        else {
            return;
        };
        let Some((subtitle, body)) = &play.selected_subtitle else {
            return;
        };
        let Some(key) = &play.subtitle_key else {
            return;
        };
        let cache_key = subtitle_cache_key(key, &subtitle.download);
        let stored = library
            .subtitle_profiles
            .get(&cache_key)
            .cloned()
            .unwrap_or_default();
        let use_bundled = play.sync_enabled && BUNDLED_PROFILES.is_some();
        play.subtitle_profile_checked = true;
        if play.subtitle_profile.is_some() || (!use_bundled && stored.is_empty()) {
            return;
        }
        (
            play.version,
            play.subtitle_load,
            cache_key,
            stream,
            body.clone(),
            duration,
            stored,
            use_bundled,
            play.preparation.active || !play.manual_subtitle,
        )
    };
    let owner = app.clone();
    preparation::spawn_job(app, async move {
        let app = owner;
        let (Some(video_id), Some(subtitle_id)) = futures::join!(
            super::vault::fingerprint(&stream),
            super::vault::fingerprint(&body)
        ) else {
            return;
        };
        let matches = |profile: &subtitles::SubtitleProfile| {
            profile.matches(&video_id, &subtitle_id, duration)
        };
        let cached = stored.into_iter().find(matches);
        let previously_saved = cached.is_some();
        let bundled = use_bundled
            .then(|| bundled_profile(&video_id, &subtitle_id, duration))
            .flatten();
        let Some(profile) = bundled.or(cached) else {
            return;
        };
        if automatic && !preparation::wait_to_apply(&app, version, request).await {
            return;
        }
        let mut state = app.borrow_mut();
        if stream_source(&state.video(), true) != stream
            || !subtitle_request_active(&state, version, request)
        {
            return;
        }
        let Some(play) = &mut state.playback else {
            return;
        };
        if !play.sync_enabled && !previously_saved {
            return;
        }
        let previous_timing = play.subtitle_timing;
        if play.sync_enabled {
            play.subtitle_timing = Timing::default();
        }
        play.subtitle_profile = Some(profile.clone());
        if !apply_online(&mut state) {
            if let Some(play) = &mut state.playback {
                play.subtitle_profile = None;
                play.subtitle_timing = previous_timing;
            }
            return;
        }
        if let Some(play) = &mut state.playback {
            play.sync = None;
            if play.sync_enabled {
                play.sync_notice = tr("Timing gecontroleerd").to_owned();
            }
        }
        remember_external(&mut state);
        speed::remember(&mut state, cache_key, profile);
        refresh_tracks(&state);
    });
}

fn shift(app: &Shared, delta: f64) {
    let mut state = app.borrow_mut();
    let Some(play) = state
        .playback
        .as_mut()
        .filter(|play| play.selected_subtitle.is_some())
    else {
        return;
    };
    play.subtitle_timing = Timing {
        offset: play.subtitle_timing.offset + delta,
        ..play.subtitle_timing
    }
    .bounded();
    for section in &mut play.subtitle_sections {
        section.clock.offset += delta;
        section.clock = section.clock.bounded();
    }
    disable_sync(&mut state);
    if apply_online(&mut state) {
        remember_external(&mut state);
    }
}

fn disable_sync(state: &mut App) {
    if let Some(play) = &mut state.playback {
        play.sync_enabled = false;
        play.sync = None;
        play.sync_notice = tr("Automatische synchronisatie uit").to_owned();
    }
}

fn update_subtitle_sync(app: &Shared) {
    let mut state = app.borrow_mut();
    let visible = !state.document.hidden();
    let video = state.video();
    let Some(play) = state.playback.as_mut().filter(|play| {
        play.sync_enabled
            && !play.sync_attempted
            && play.sync.is_none()
            && play.selected_subtitle.is_some()
            && play.subtitle_profile.is_none()
    }) else {
        return;
    };
    if !visible
        || !play.started
        || seek::pending(play).is_some()
        || video.paused()
        || video.seeking()
        || video.ended()
        || video.ready_state() < HtmlMediaElement::HAVE_FUTURE_DATA
        || video.video_width() == 0
    {
        play.sync_ready_since = None;
        return;
    }
    let now = io::now();
    let ready_since = *play.sync_ready_since.get_or_insert(now);
    if now - ready_since < 4 {
        return;
    }
    play.sync_attempted = true;
    if super::timing::native_webos() {
        play.sync_notice = tr(SYNC_UNAVAILABLE).to_owned();
        refresh_tracks(&state);
        return;
    }
    let Some((_, body)) = &play.selected_subtitle else {
        return;
    };
    let cues = subtitles::sync_cues(body);
    let app = std::rc::Rc::downgrade(app);
    let sample = move || {
        if let Some(app) = app.upgrade() {
            sample_sync(&app);
        }
    };
    match super::timing::AudioSync::start(&video, cues, sample) {
        Ok(sync) => {
            play.sync = Some(sync);
            play.sync_notice = tr("Timing meten tijdens afspelen…").to_owned();
        }
        Err(_) => {
            play.sync = None;
            play.sync_notice = tr(SYNC_UNAVAILABLE).to_owned();
        }
    }
    refresh_tracks(&state);
}

fn sample_sync(app: &Shared) {
    let mut state = app.borrow_mut();
    if state
        .playback
        .as_ref()
        .is_none_or(|play| play.sync.is_none())
    {
        return;
    }
    let video = state.video();
    if video.paused()
        || video.seeking()
        || video.ready_state() < HtmlMediaElement::HAVE_CURRENT_DATA
    {
        return;
    }
    let Some(play) = &mut state.playback else {
        return;
    };
    let Some(sync) = &mut play.sync else {
        return;
    };
    let time = video.current_time();
    if !sync.available() {
        if play.sync_notice != tr(SYNC_UNAVAILABLE) {
            sync.skip(time);
            play.sync_notice = tr(SYNC_UNAVAILABLE).to_owned();
            refresh_tracks(&state);
        }
        return;
    }
    if play.sync_notice == tr(SYNC_UNAVAILABLE) {
        play.sync_notice = tr("Timing meten tijdens afspelen…").to_owned();
        refresh_tracks(&state);
        return;
    }
    let Some(estimate) = sync.sample(time, play.subtitle_timing, &play.subtitle_sections) else {
        return;
    };
    let previous_notice = play.sync_notice.clone();
    let mut apply = false;
    let adjusted = match estimate {
        Some(super::timing::Adjustment::Section(section)) => {
            let previous = play.subtitle_sections.clone();
            crate::sync::remember_section(&mut play.subtitle_sections, section);
            if play.subtitle_sections != previous {
                apply = true;
            }
            Some(section.clock)
        }
        Some(super::timing::Adjustment::Clock(clock)) => {
            let previous = play.subtitle_timing;
            if previous.rate != clock.rate || (clock.offset - previous.offset).abs() >= 0.25 {
                play.subtitle_timing = clock;
                apply = true;
            }
            Some(clock)
        }
        None => None,
    };
    if let Some(clock) = adjusted {
        if apply {
            play.sync_notice = message(
                "Automatisch bijgesteld: {offset} s",
                &[(
                    "offset",
                    &format!("{:+.1}", time - clock.subtitle_time(time)),
                )],
            );
        } else {
            play.sync_notice = tr("Timing gecontroleerd").to_owned();
        }
    } else {
        play.sync_notice = tr("Geen betrouwbare afwijking gemeten").to_owned();
    }
    let notice_changed = play.sync_notice != previous_notice;
    if apply && apply_online(&mut state) {
        remember_external(&mut state);
    } else if notice_changed {
        refresh_tracks(&state);
    }
}

fn apply_online(state: &mut App) -> bool {
    apply_parsed(state, None)
}

fn apply_parsed(state: &mut App, parsed: Option<subtitles::ParsedSubtitles>) -> bool {
    let Some(play) = &mut state.playback else {
        return false;
    };
    let Some((_, body)) = &play.selected_subtitle else {
        return false;
    };
    let parsed = parsed.unwrap_or_else(|| subtitles::ParsedSubtitles::parse(body));
    let vtt = if let Some(profile) = &play.subtitle_profile {
        parsed.retime_profile(profile, play.subtitle_timing.offset)
    } else {
        parsed.retime(play.subtitle_timing, &play.subtitle_sections)
    };
    let Some(vtt) = vtt else {
        return false;
    };
    let body = Array::of1(&JsValue::from_str(&vtt));
    drop(vtt);
    let options = BlobPropertyBag::new();
    options.set_type("text/vtt");
    let Some(url) = Blob::new_with_str_sequence_and_options(&body, &options)
        .ok()
        .and_then(|file| web_sys::Url::create_object_url_with_blob(&file).ok())
    else {
        return false;
    };
    if let Some(old) = play.tracks_url.replace(url) {
        let _ = web_sys::Url::revoke_object_url(&old);
    }
    if let Some(clock) = &mut play.caption_clock {
        *clock = caption_clock::Clock::default();
    }
    detach_online_track(state);
    show_only_track(state, None);
    attach_online_track(state);
    refresh_tracks(state);
    true
}

fn attach_online_track(state: &App) {
    if let Some(play) = &state.playback
        && let Some((subtitle, _)) = &play.selected_subtitle
        && let Some(url) = &play.tracks_url
    {
        let lang = if subtitle.language == Language::Dutch {
            "nl"
        } else {
            "en"
        };
        append_track(state, &subtitle.label_with(tr), lang, url, true);
    }
}

fn append_track(state: &App, name: &str, lang: &str, url: &str, online: bool) {
    let track = state
        .document
        .create_element("track")
        .expect("track element")
        .unchecked_into::<HtmlTrackElement>();
    track.set_kind(if name.to_ascii_lowercase().contains(" cc") {
        "captions"
    } else {
        "subtitles"
    });
    track.set_label(name);
    track.set_srclang(lang);
    track.set_src(url);
    track.set_default(online);
    if online {
        let _ = track.set_attribute("data-online", "true");
    }
    let _ = state.video().append_child(&track);
    if online && let Some(track) = track.track() {
        track.set_mode(TextTrackMode::Showing);
    }
}
