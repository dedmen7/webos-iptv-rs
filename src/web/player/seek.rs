use super::{
    HtmlMediaElement, Playback, RESUME_STALL_MS, ResumePlayback, Shared, UHD_SEEK_STALL_MS, io,
    is_uhd, media_clock_ms, reconnect_resume, spawn_local, update_timeline,
};
use crate::web::timing::native_webos;
use js_sys::Reflect;
use std::{cell::Cell, rc::Rc};

const QUIET_MS: f64 = 180.;
const UHD_QUIET_MS: f64 = 350.;
const TARGET_TOLERANCE: f64 = 0.01;
const MAX_LATE_SECONDS: f64 = 0.5;
const BUFFERED_CONFIRM_MS: f64 = 160.;
const PREROLL_RATE: f64 = 3.;
const NORMAL_TAIL_SECONDS: f64 = 0.55;

#[derive(Clone, Copy, Default)]
enum Pace {
    #[default]
    Normal,
    Accelerated,
    Finished,
}

// Keep the native decoder running, but don't present the keyframe lead-in to the viewer.
pub(super) struct Preroll {
    video: HtmlMediaElement,
    was_muted: bool,
    sampling: Cell<bool>,
    pace: Cell<Pace>,
    generation: Cell<u32>,
}

impl Preroll {
    pub(super) fn begin(video: &HtmlMediaElement) -> Rc<Self> {
        let was_muted = video.muted();
        video.set_muted(true);
        let _ = video.set_attribute("data-preroll", "");
        Rc::new(Self {
            video: video.clone(),
            was_muted,
            sampling: Cell::new(false),
            pace: Cell::default(),
            generation: Cell::default(),
        })
    }

    fn normal_rate(&self) {
        if matches!(self.pace.get(), Pace::Accelerated) {
            for _ in 0..2 {
                if self.video.playback_rate() == 1. {
                    break;
                }
                let _ = Reflect::set(&self.video, &"playbackRate".into(), &1.0.into());
            }
            if self.video.playback_rate() == 1. {
                self.pace.set(Pace::Finished);
            }
        }
    }

    // Some native engines reject rate changes or report the new value while decoding at 1x.
    // Only try it behind the muted cover, never change the requested timestamp.
    pub(super) fn catch_up(self: &Rc<Self>, target: f64) {
        let video = &self.video;
        let remaining = target - video.current_time();
        if !video.muted() || video.paused() || video.seeking() || remaining <= NORMAL_TAIL_SECONDS {
            self.normal_rate();
            return;
        }
        if !matches!(self.pace.get(), Pace::Normal)
            || video.playback_rate() != 1.
            || video.ready_state() < HtmlMediaElement::HAVE_FUTURE_DATA
            || !(1.5..=super::RESUME_PREROLL_SECONDS).contains(&remaining)
        {
            return;
        }
        self.pace.set(Pace::Accelerated);
        if Reflect::set(video, &"playbackRate".into(), &PREROLL_RATE.into()) != Ok(true)
            || video.playback_rate() != PREROLL_RATE
        {
            self.normal_rate();
            return;
        }
        let active = Rc::downgrade(self);
        let generation = self.generation.get();
        let start = media_clock_ms();
        spawn_local(async move {
            loop {
                io::delay(36).await;
                let Some(guard) = active.upgrade() else {
                    return;
                };
                if guard.generation.get() != generation
                    || !matches!(guard.pace.get(), Pace::Accelerated)
                {
                    return;
                }
                let video = &guard.video;
                let elapsed = (media_clock_ms() - start) / 1000.;
                let left = target - video.current_time();
                if left <= NORMAL_TAIL_SECONDS
                    || !video.muted()
                    || video.paused()
                    || video.seeking()
                    || video.ended()
                    || video.ready_state() < HtmlMediaElement::HAVE_CURRENT_DATA
                    || elapsed >= 4.
                    || (elapsed >= 0.6 && remaining - left < elapsed * 1.3)
                {
                    guard.normal_rate();
                    return;
                }
            }
        });
    }

    // Native timeupdate events can be a quarter second apart. Only sample near the destination.
    fn follow_clock(self: &Rc<Self>, app: &Shared) {
        if self.sampling.replace(true) {
            return;
        }
        let active = Rc::downgrade(self);
        let app = app.clone();
        spawn_local(async move {
            for _ in 0..18 {
                io::delay(18).await;
                if active.strong_count() == 0 {
                    return;
                }
                observe(&app);
            }
            if let Some(active) = active.upgrade() {
                active.sampling.set(false);
            }
        });
    }
}

impl Drop for Preroll {
    fn drop(&mut self) {
        self.normal_rate();
        if matches!(self.pace.get(), Pace::Accelerated) {
            let _ = self.video.pause();
        }
        let _ = self.video.remove_attribute("data-preroll");
        self.video.set_muted(self.was_muted);
    }
}

pub(super) enum Move {
    Relative(f64),
    Absolute(f64),
}

// A timeline can span multiple discontinuous ranges. Confirm the same target we send to the decoder.
pub(super) fn destination(video: &HtmlMediaElement, requested: f64) -> Option<(f64, (f64, f64))> {
    let ranges = video.seekable();
    let mut bounds = None;
    let mut nearest = None;
    for i in 0..ranges.length() {
        let start = ranges.start(i).ok()?;
        let end = ranges.end(i).ok()?;
        if !start.is_finite() || !end.is_finite() || start >= end {
            continue;
        }
        bounds.get_or_insert((start, end)).1 = end;
        let candidate = requested.clamp(start, end);
        if nearest.is_none_or(|at: f64| (candidate - requested).abs() < (at - requested).abs()) {
            nearest = Some(candidate);
        }
    }
    Some((nearest?, bounds?))
}

enum Phase {
    Queued(f64),
    WaitingForDecoder(f64),
    Sent {
        deadline: f64,
        observed: Option<f64>,
        release_after: Option<f64>,
    },
}

pub(in crate::web) struct Pending {
    pub(super) target: f64,
    pub(super) bounds: (f64, f64),
    user_paused: bool,
    origin: f64,
    attempt: u64,
    phase: Phase,
    native: bool,
    uhd: bool,
    retried: bool,
    preroll: Option<Rc<Preroll>>,
}

impl Pending {
    fn begin_attempt(&mut self) {
        let budget = if self.uhd {
            UHD_SEEK_STALL_MS
        } else {
            RESUME_STALL_MS
        };
        self.phase = Phase::Sent {
            deadline: media_clock_ms() + budget,
            observed: None,
            release_after: None,
        };
    }

    fn send(&mut self, video: &HtmlMediaElement) {
        if let Some((target, bounds)) = destination(video, self.target) {
            self.target = target;
            self.bounds = bounds;
        }
        self.begin_attempt();
        if self.native && !self.user_paused && !video.paused() {
            self.preroll.get_or_insert_with(|| Preroll::begin(video));
        }
        video.set_current_time(self.target);
    }

    pub(super) fn set_paused(&mut self, video: &HtmlMediaElement, paused: bool) {
        self.user_paused = paused;
        if !self.native {
            return;
        }
        if paused {
            self.preroll = None;
        } else if let Phase::Sent {
            deadline, observed, ..
        } = &mut self.phase
        {
            if observed.is_some() {
                *deadline = deadline.max(media_clock_ms() + RESUME_STALL_MS);
            }
            self.preroll.get_or_insert_with(|| Preroll::begin(video));
        }
    }

    pub(super) fn confirmed_position(&self) -> Option<f64> {
        match self.phase {
            Phase::Sent {
                observed: Some(_), ..
            } => Some(self.target),
            _ => None,
        }
    }
}

pub(super) fn suspend(play: &mut Playback) {
    if let Some(seek) = &mut play.manual_seek {
        match &mut seek.phase {
            Phase::Queued(_) | Phase::WaitingForDecoder(_) => play.manual_seek = None,
            Phase::Sent { release_after, .. } => {
                *release_after = None;
                seek.preroll = None;
            }
        }
    }
}

pub(super) fn playing(app: &Shared) {
    let mut state = app.borrow_mut();
    if let Some(seek) = state
        .playback
        .as_mut()
        .and_then(|play| play.manual_seek.as_mut())
        && let Phase::Sent { release_after, .. } = &mut seek.phase
    {
        *release_after = Some(0.);
    }
    drop(state);
    observe(app);
}

pub(super) fn pending(play: &Playback) -> Option<&Pending> {
    play.manual_seek
        .as_ref()
        .filter(|s| s.attempt == play.stream_attempt && !play.stream_failed)
}

pub(super) fn queue(app: &Shared, movement: Move) {
    let mut state = app.borrow_mut();
    if state
        .playback
        .as_ref()
        .is_some_and(|p| p.item.kind == crate::catalog::Kind::Live)
    {
        let video = state.video();
        if let Some((start, end)) = super::seek_bounds(&state) {
            let at = match movement {
                Move::Relative(delta) => video.current_time() + delta,
                Move::Absolute(time) => time,
            };
            // A live window moves while the user is navigating. Keep a little headroom at both ends.
            if let Some((safe, _)) = destination(&video, at.clamp(start + 0.25, end - 0.5)) {
                video.set_current_time(safe);
                update_timeline(&state);
            }
        }
        return;
    }
    let Some(play) = state
        .playback
        .as_ref()
        .filter(|p| !p.stream_failed && !p.item.kind.is_live_stream())
    else {
        return;
    };
    let previous = pending(play);
    let video = state.video();
    let time = video.current_time();
    // webOS may announce playing and a destination before the first decoded frame.
    if let Some(resume) = play.resume.as_ref()
        && (resume.uhd || resume.deferred_seek.is_some() || resume.retry_after.is_none())
        && super::can_seek_during_resume(&state)
    {
        let target = match movement {
            Move::Relative(delta) => resume.destination() + delta,
            Move::Absolute(position) => position,
        };
        if target.is_finite() {
            let duration = video.duration();
            let end = if duration.is_finite() && duration > 0. {
                Some(duration)
            } else {
                super::saved_duration(&state, play)
            };
            let target = end.map_or(target.max(0.), |end| {
                target.clamp(0., (end - super::RESUME_TOLERANCE_SECONDS).max(0.))
            });
            let play = state.playback.as_mut().unwrap();
            play.resume.as_mut().unwrap().deferred_seek = Some(target);
            if play.preparation.active {
                let elapsed = super::ui::playback_time(target);
                let status = super::message("Verder vanaf {time}", &[("time", &elapsed)]);
                state
                    .element("subtitle-loading-status")
                    .set_text_content(Some(&status));
            }
            update_timeline(&state);
        }
        return;
    }
    let target = match movement {
        Move::Relative(delta) => previous.map_or(time, |s| s.target) + delta,
        Move::Absolute(position) => position,
    };
    if !target.is_finite() {
        return;
    }
    let Some((target, bounds)) = destination(&video, target).or_else(|| {
        // webOS may temporarily report no ranges while an earlier seek is still in flight.
        let bounds = previous?.bounds;
        Some((target.clamp(bounds.0, bounds.1), bounds))
    }) else {
        return;
    };
    let waiting = previous.is_some_and(|s| matches!(s.phase, Phase::Queued(_)));
    // On webOS, even a range reported as buffered can start a new decoder seek.
    let native = play.audio.pair.is_none() && play.archive.is_none() && native_webos();
    let uhd = native && (previous.is_some_and(|seek| seek.uhd) || is_uhd(&video));
    let quiet_ms = if uhd { UHD_QUIET_MS } else { QUIET_MS };
    let immediate = previous.is_none()
        && matches!(movement, Move::Relative(_))
        && ((!native && !video.seeking() && buffered(&video, target))
            || (time == 0. && play.resume.is_some()));
    let play = state.playback.as_mut().unwrap();
    play.resume = None;
    if let Some(health) = &mut play.vod_health {
        health.reset_clock();
    }
    play.preparation.startup_done = true;
    play.preparation.preserve_checkpoint = false;
    let preroll = play.manual_seek.take().and_then(|s| s.preroll);
    if let Some(guard) = &preroll {
        guard.generation.set(guard.generation.get().wrapping_add(1));
        guard.normal_rate();
        if !matches!(guard.pace.get(), Pace::Accelerated) {
            guard.pace.set(Pace::Normal);
        }
    }
    let mut seek = Pending {
        target,
        bounds,
        user_paused: video.paused(),
        origin: time,
        attempt: play.stream_attempt,
        native,
        uhd,
        retried: false,
        preroll,
        phase: Phase::Queued(media_clock_ms() + quiet_ms),
    };
    if immediate {
        seek.send(&video);
    } else if !waiting {
        let app = app.clone();
        let (version, attempt) = (play.version, play.stream_attempt);
        spawn_local(async move { flush(app, version, attempt).await });
    }
    play.manual_seek = Some(seek);
    update_timeline(&state);
}

fn buffered(video: &HtmlMediaElement, target: f64) -> bool {
    let ranges = video.buffered();
    (0..ranges.length()).any(|i| {
        ranges.start(i).is_ok_and(|start| start <= target)
            && ranges.end(i).is_ok_and(|end| end >= target + 0.5)
    })
}

// Keep one timer per burst. Keys and pointer input update the same destination.
async fn flush(app: Shared, version: u64, attempt: u64) {
    let mut delay = QUIET_MS;
    loop {
        io::delay(delay.ceil() as i32).await;
        let mut state = app.borrow_mut();
        let video = state.video();
        let Some(play) = state
            .playback
            .as_mut()
            .filter(|p| p.version == version && p.stream_attempt == attempt && !p.stream_failed)
        else {
            return;
        };
        let Some(seek) = play.manual_seek.as_mut() else {
            return;
        };
        let Phase::Queued(due) = seek.phase else {
            return;
        };
        let now = media_clock_ms();
        delay = due - now;
        if delay <= 0. {
            if seek.uhd && video.seeking() {
                seek.phase = Phase::WaitingForDecoder(now + UHD_SEEK_STALL_MS);
            } else {
                seek.send(&video);
            }
            return;
        }
    }
}

pub(super) fn observe(app: &Shared) {
    let mut state = app.borrow_mut();
    if state
        .playback
        .as_ref()
        .and_then(|play| play.manual_seek.as_ref())
        .is_none()
    {
        return;
    }
    let video = state.video();
    let hidden = state.document.hidden();
    let play = state.playback.as_mut().unwrap();
    if pending(play).is_none() || video.ended() {
        play.manual_seek = None;
        return;
    }
    if hidden {
        suspend(play);
        return;
    }
    let panel_open = play.panel_open();
    let seek = play.manual_seek.as_mut().unwrap();
    if let Phase::WaitingForDecoder(deadline) = seek.phase {
        if !video.seeking() {
            seek.send(&video);
        } else if !panel_open
            && !seek.user_paused
            && !video.paused()
            && media_clock_ms() >= deadline
        {
            drop(state);
            if transfer_failure(app) {
                reconnect_resume(app);
            }
        }
        return;
    }
    let Phase::Sent {
        deadline,
        observed,
        release_after,
    } = &mut seek.phase
    else {
        return;
    };
    let now = media_clock_ms();
    let paused = seek.user_paused || video.paused();
    if paused {
        seek.preroll = None;
        *release_after = None;
    } else if seek.native && seek.preroll.is_none() {
        seek.preroll = Some(Preroll::begin(&video));
        if observed.is_some() {
            *deadline = deadline.max(now + RESUME_STALL_MS);
        }
    }
    let time = video.current_time();
    let ready = !video.seeking()
        && time.is_finite()
        && video.ready_state() >= HtmlMediaElement::HAVE_CURRENT_DATA;
    // A keyframe can precede the target. An advancing clock at the old position is not a seek.
    let delta = time - seek.target;
    let jumped = delta.abs() < (time - seek.origin).abs();
    if ready && (delta.abs() <= 1.5 || (jumped && delta.abs() <= 8.)) {
        let advancing = observed.is_some_and(|at| time > at + 0.02);
        if !seek.native && (seek.user_paused || advancing) {
            play.manual_seek = None;
            return;
        }
        // A tentative seeked timestamp can precede a jump back to the real starting frame.
        // Buffered seeks can omit playing, but a single decoded frame is never sufficient.
        let confirmed = !paused
            && video.ready_state() >= HtmlMediaElement::HAVE_FUTURE_DATA
            && now >= *release_after.get_or_insert(now + BUFFERED_CONFIRM_MS);
        if seek.uhd
            && advancing
            && confirmed
            && let Some(guard) = &seek.preroll
        {
            guard.catch_up(seek.target);
        }
        if seek.native && advancing && confirmed && delta >= -TARGET_TOLERANCE {
            if delta > MAX_LATE_SECONDS && !seek.retried && seek.target > seek.bounds.0 {
                seek.retried = true;
                let earlier = (seek.target - delta - 0.5).max(seek.bounds.0);
                seek.begin_attempt();
                let earlier = destination(&video, earlier).map_or(earlier, |(time, _)| time);
                video.set_current_time(earlier);
                return;
            }
            play.manual_seek = None;
            return;
        }
        if advancing || observed.is_none() {
            *deadline = deadline.max(now + RESUME_STALL_MS);
        }
        if observed.is_none_or(|at| time < at) || advancing {
            *observed = Some(time);
        }
        if !paused
            && delta.abs() < 0.32
            && let Some(preroll) = &seek.preroll
        {
            preroll.follow_clock(app);
        }
    }
    if panel_open || paused || now < *deadline {
        return;
    }
    drop(state);
    if transfer_failure(app) {
        reconnect_resume(app);
    }
}

pub(super) fn transfer_failure(app: &Shared) -> bool {
    let mut state = app.borrow_mut();
    let Some(play) = state.playback.as_mut() else {
        return false;
    };
    let Some(seek) = play.manual_seek.take() else {
        return false;
    };
    if seek.attempt != play.stream_attempt
        || play.stream_failed
        || !play.started
        || play.archive.is_some()
        || play.completed
        || play.audio.pair.is_some()
    {
        return false;
    }
    play.resume = Some(ResumePlayback {
        position: seek.target,
        uhd: seek.uhd,
        user_paused: seek.user_paused,
        ..Default::default()
    });
    play.preparation.startup_done = false;
    true
}
