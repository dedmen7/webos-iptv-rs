use super::{
    App, SavedSubtitle, Shared, StreamSwitch, SubtitleSelection, focus, io, load_subtitles,
    media_clock_ms, request_play, start_automatic_subtitles, subtitle_request_active, tr,
    watch_stream_start,
};
use futures::channel::oneshot;
use futures::future::{AbortHandle, Abortable};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlElement, HtmlMediaElement, HtmlTrackElement};

const PREPARE_LIMIT_MS: f64 = 4000.;
const STABLE_SECONDS: f64 = 0.5;
const RESUME_CLOCK_SLACK_SECONDS: f64 = 2.;
const SEEK_RANGE_GRACE_MS: f64 = 3_000.;

#[derive(Default)]
pub(in crate::web) struct Preparation {
    pub(super) active: bool,
    pub(in crate::web) startup_done: bool,
    pub(super) preserve_checkpoint: bool,
    pub(super) index: Option<io::SubtitleIndex>,
    pending: Option<String>,
    probe: Option<AbortHandle>,
    open_panel: bool,
    jobs: Vec<AbortHandle>,
    progress: Option<(f64, f64)>,
    metadata_waiter: Option<oneshot::Sender<()>>,
}

impl Preparation {
    pub(super) fn new(active: bool, pending: Option<String>, open_panel: bool) -> Self {
        Self {
            active: active || pending.is_some(),
            startup_done: false,
            preserve_checkpoint: false,
            pending,
            open_panel,
            index: None,
            probe: None,
            jobs: Vec::new(),
            progress: None,
            metadata_waiter: None,
        }
    }

    pub(super) fn wake_selection(&mut self) {
        if let Some(waiter) = self.metadata_waiter.take() {
            let _ = waiter.send(());
        }
    }

    pub(super) fn cancel(&mut self) {
        self.wake_selection();
        if let Some(probe) = self.probe.take() {
            probe.abort();
        }
        for handle in self.jobs.drain(..) {
            handle.abort();
        }
    }

    fn busy(&self) -> bool {
        self.jobs.iter().any(|job| !job.is_aborted())
    }
}

impl Drop for Preparation {
    fn drop(&mut self) {
        self.cancel();
    }
}

// Stop and next episode drop the old playback, including any pending HTTP requests.
pub(super) fn spawn_job(app: &Shared, job: impl Future<Output = ()> + 'static) {
    if let Some(play) = app.borrow_mut().playback.as_mut() {
        play.preparation.spawn(job);
    }
}

impl Preparation {
    pub(super) fn spawn(&mut self, job: impl Future<Output = ()> + 'static) {
        let (handle, registration) = AbortHandle::new_pair();
        self.jobs.retain(|job| !job.is_aborted());
        self.jobs.push(handle.clone());
        spawn_local(async move {
            let _ = Abortable::new(job, registration).await;
            handle.abort();
        });
    }
}

pub(in crate::web) fn active(state: &App) -> bool {
    state
        .playback
        .as_ref()
        .is_some_and(|play| play.preparation.active)
}

pub(super) fn hide(state: &App) {
    let screen = state.element("vod-loading").unchecked_into::<HtmlElement>();
    screen.set_hidden(true);
    let _ = screen.remove_attribute("data-preparing");
    let _ = screen.remove_attribute("data-controls");
    let _ = screen.remove_attribute("data-paused");
}

pub(in crate::web) fn play_now(app: &Shared) {
    let (version, attempt, open_panel) = {
        let mut state = app.borrow_mut();
        let Some(play) = state
            .playback
            .as_mut()
            .filter(|play| play.preparation.active)
        else {
            return;
        };
        play.preparation.active = false;
        play.preparation.wake_selection();
        play.controls_until = io::now() + 6;
        let ids = (
            play.version,
            play.stream_attempt,
            play.preparation.open_panel,
        );
        if let Some(url) = play.preparation.pending.take() {
            if let Some(probe) = play.preparation.probe.take() {
                probe.abort();
            }
            super::set_initial_stream(&mut state, &url);
        }
        if state.playback.as_ref().is_some_and(|p| p.opening.is_some()) {
            super::opening::show_picture_wait(&state);
        } else {
            hide(&state);
        }
        focus(&state.document, &state.element("player-play"));
        ids
    };
    request_play(app);
    if open_panel {
        super::show_panel(app, true);
    }
    watch_stream_start(app, version, attempt, StreamSwitch::Deadline);
}

fn begin_selection(app: &Shared) {
    let restore = {
        let mut state = app.borrow_mut();
        let Some(play) = state.playback.as_mut() else {
            return;
        };
        play.initial_subtitles_pending = false;
        if let Some(SavedSubtitle::Embedded(saved)) = &play.subtitle_choice {
            let saved = saved.clone();
            drop(state);
            super::restore_missing_embedded(app, saved);
            return;
        }
        if let Some(SavedSubtitle::External { subtitle, timing }) = play.subtitle_choice.clone() {
            Some((subtitle, timing, play.subtitle_restore_key.take()))
        } else {
            None
        }
    };
    if let Some((subtitle, timing, legacy_key)) = restore {
        load_subtitles(
            app,
            vec![subtitle],
            SubtitleSelection::Restore {
                timing,
                legacy_key,
                automatic: true,
            },
        );
    } else {
        start_automatic_subtitles(app);
    }
}

// Finish range reads before opening the decoder on providers that allow a single connection.
async fn start_indexed_source(app: &Shared, version: u64) {
    let (url, registration, check) = {
        let mut state = app.borrow_mut();
        let Some(play) = state.playback.as_mut().filter(|p| p.version == version) else {
            return;
        };
        let Some(url) = play.preparation.pending.clone() else {
            return;
        };
        let (handle, registration) = AbortHandle::new_pair();
        play.preparation.probe = Some(handle);
        let check = if play.preparation.open_panel || play.audio.pair.is_some() {
            io::HeaderCheck::VerifyVersion
        } else if play.resume.is_some()
            && super::super::timing::native_webos()
            && matches!(&play.subtitle_choice, Some(SavedSubtitle::External { timing, .. }) if timing.scope.is_none())
        {
            io::HeaderCheck::ResumeUnscoped
        } else {
            io::HeaderCheck::Standard
        };
        (url, registration, check)
    };
    let probe = async {
        match futures::future::select(
            Box::pin(io::media_index(&url, check)),
            Box::pin(io::delay(1600)),
        )
        .await
        {
            futures::future::Either::Left((index, _)) => index,
            _ => None,
        }
    };
    let Ok(index) = Abortable::new(probe, registration).await else {
        return;
    };
    let mut state = app.borrow_mut();
    let Some(play) = state
        .playback
        .as_mut()
        .filter(|p| p.version == version && p.preparation.active)
    else {
        return;
    };
    play.preparation.probe = None;
    if let Some((tracks, index)) = index {
        if play.audio.pair.is_some() && tracks != play.audio.header {
            play.audio.pair = None
        }
        play.audio.header = tracks;
        play.preparation.index = index;
    }
    play.preparation.pending = None;
    super::set_initial_stream(&mut state, &url);
}

fn restore_external(app: &Shared, version: u64) {
    let restore = app.borrow().playback.as_ref().is_some_and(|play| {
        play.version == version
            && play.preparation.active
            && !play.preparation.open_panel
            && play.resume.is_some()
            && play.initial_subtitles_pending
            && play.subtitle_load == 0
            && matches!(play.subtitle_choice, Some(SavedSubtitle::External { .. }))
    });
    if restore {
        begin_selection(app);
    }
}

pub(super) fn start(app: &Shared, version: u64) {
    {
        let state = app.borrow();
        let screen = state.element("vod-loading").unchecked_into::<HtmlElement>();
        let _ = screen.set_attribute("data-preparing", "");
        screen.set_hidden(false);
        state
            .element("subtitle-loading-title")
            .set_text_content(state.playback.as_ref().map(|play| play.item.title.as_str()));
        state
            .element("subtitle-loading-status")
            .set_text_content(Some(tr("Ondertitels voorbereiden…")));
        focus(&state.document, &screen);
    }
    let deadline = media_clock_ms() + PREPARE_LIMIT_MS;
    let app = app.clone();
    spawn_local(async move {
        io::after_frame().await;
        // The selected edition may only reveal its resolution after the header arrives.
        let early_restore = app.borrow().playback.as_ref().is_some_and(|play| {
            play.version == version
                && play.preparation.pending.is_some()
                && play.resume.is_some()
                && play.audio.pair.is_none()
                && super::super::timing::native_webos()
        });
        if early_restore {
            restore_external(&app, version);
        }
        start_indexed_source(&app, version).await;
        if !early_restore {
            restore_external(&app, version);
        }
        loop {
            let begin = {
                let state = app.borrow();
                let Some(play) = state
                    .playback
                    .as_ref()
                    .filter(|p| p.version == version && p.preparation.active)
                else {
                    return;
                };
                let video = state.video();
                if play.preparation.open_panel
                    || play.stream_failed
                    || play.started
                    || media_clock_ms() >= deadline
                {
                    break;
                }
                if !play.initial_subtitles_pending {
                    let loading_track = video
                        .query_selector("track[data-online]")
                        .ok()
                        .flatten()
                        .and_then(|el| el.dyn_into::<HtmlTrackElement>().ok())
                        .is_some_and(|track| track.ready_state() < HtmlTrackElement::LOADED);
                    if !play.preparation.busy() && !loading_track {
                        break;
                    }
                    false
                } else {
                    video.ready_state() >= HtmlMediaElement::HAVE_METADATA && !video.seeking()
                }
            };
            if begin {
                app.borrow()
                    .element("subtitle-loading-status")
                    .set_text_content(Some(tr("Ondertitels en timing controleren…")));
                begin_selection(&app);
            }
            io::delay(60).await;
        }
        play_now(&app);
    });
}

pub(super) fn reset(state: &mut App) {
    super::opening::interrupt(state);
    if let Some(play) = &mut state.playback {
        play.preparation.progress = None;
        if let Some(start) = play
            .resume
            .as_mut()
            .and_then(|resume| resume.native.as_mut())
        {
            start.playing_since = None;
        }
    }
}

fn stable(state: &mut App) -> bool {
    let video = state.video();
    let Some(play) = state.playback.as_mut() else {
        return false;
    };
    if play.preparation.active {
        return play.preparation.pending.is_none()
            && !video.seeking()
            && video.ready_state() >= HtmlMediaElement::HAVE_METADATA;
    }
    let time = video.current_time();
    if !play.started
        || play
            .resume
            .as_ref()
            .is_some_and(|resume| !resume.decoder_ready(time) || super::stream_failed(&video))
        || state.document.hidden()
        || video.paused()
        || video.seeking()
        || video.ended()
        || video.ready_state() < HtmlMediaElement::HAVE_FUTURE_DATA
    {
        play.preparation.progress = None;
        return false;
    }
    let now = media_clock_ms();
    let (at, wall) = *play.preparation.progress.get_or_insert((time, now));
    // A speculative timestamp can jump far ahead even after a successful seeked event.
    let jumped = play.resume.as_ref().is_some_and(|resume| {
        if !resume.uhd || resume.deferred_seek.is_some() {
            return false;
        }
        let rate = video.playback_rate().max(1.);
        let allowed = |elapsed: f64| elapsed.max(0.) / 1000. * rate + RESUME_CLOCK_SLACK_SECONDS;
        at - resume.position > allowed(wall - resume.metadata_at) || time - at > allowed(now - wall)
    });
    if time < at || jumped {
        play.preparation.progress = None;
        return false;
    }
    time - at >= STABLE_SECONDS && now - wall >= STABLE_SECONDS * 1000.
}

pub(super) fn on_progress(app: &Shared) {
    super::opening::observe(app);
    let (start, deferred) = {
        let mut state = app.borrow_mut();
        if !state.playback.as_ref().is_some_and(|play| {
            !play.preparation.active
                && !play.stream_failed
                && (super::pending_vod(play)
                    || play.resume.is_some()
                    || play.initial_subtitles_pending
                    || play.preparation.busy())
        }) {
            return;
        }
        if !stable(&mut state) {
            return;
        }
        let Some(play) = state.playback.as_ref() else {
            return;
        };
        let mut deferred = play.resume.as_ref().and_then(|resume| resume.deferred_seek);
        // A prefix or a gap in a growing range must never redirect an early rewind.
        let unseekable = deferred.is_some_and(|target| {
            super::seek::destination(&state.video(), target)
                .is_none_or(|(valid, _)| valid != target)
        });
        if unseekable {
            // Let a moving, non-seekable source continue instead of restarting it indefinitely.
            if play
                .preparation
                .progress
                .is_some_and(|(_, since)| media_clock_ms() - since < SEEK_RANGE_GRACE_MS)
            {
                return;
            }
            deferred = None;
        }
        if play.audio.switched && !play.preparation.startup_done {
            let id = play.audio.edition.as_deref().unwrap_or(&play.item.id);
            crate::web::editions::remember_recovery(&state, &play.item, id);
        }
        let play = state.playback.as_mut().unwrap();
        play.resume = None;
        play.preparation.preserve_checkpoint |= unseekable;
        play.preparation.startup_done = true;
        // Keep the two verified alternatives in memory for a failure during playback.
        play.audio.switched = false;
        (
            play.initial_subtitles_pending && play.subtitle_load == 0,
            deferred,
        )
    };
    if let Some(target) = deferred {
        super::seek::queue(app, super::seek::Move::Absolute(target));
    }
    if start {
        begin_selection(app);
    }
}

// A late download after Skip or the deadline may finish while the decoder is buffering.
pub(super) async fn wait_to_apply(app: &Shared, version: u64, request: u64) -> bool {
    loop {
        let wake = {
            let mut state = app.borrow_mut();
            if !subtitle_request_active(&state, version, request) {
                return false;
            }
            if stable(&mut state) {
                return true;
            }
            if active(&state)
                && state.video().ready_state() < HtmlMediaElement::HAVE_METADATA
                && let Some(play) = &mut state.playback
                && play.preparation.metadata_waiter.is_none()
            {
                let (sender, receiver) = oneshot::channel();
                play.preparation.metadata_waiter = Some(sender);
                Some(receiver)
            } else {
                None
            }
        };
        if let Some(receiver) = wake {
            let _ = receiver.await;
        } else {
            io::delay(200).await;
        }
    }
}
