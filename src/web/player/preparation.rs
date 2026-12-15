use super::{
    App, SavedSubtitle, Shared, StreamSwitch, SubtitleSelection, focus, io, load_subtitles,
    media_clock_ms, request_play, start_automatic_subtitles, subtitle_request_active, tr,
    watch_stream_start,
};
use futures::future::{AbortHandle, Abortable};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlElement, HtmlMediaElement, HtmlTrackElement};

const PREPARE_LIMIT_MS: f64 = 4000.;
const STABLE_SECONDS: f64 = 0.5;

#[derive(Default)]
pub(in crate::web) struct Preparation {
    pub(super) active: bool,
    jobs: Vec<AbortHandle>,
    progress: Option<(f64, f64)>,
}

impl Preparation {
    pub(super) fn new(active: bool) -> Self {
        Self {
            active,
            jobs: Vec::new(),
            progress: None,
        }
    }

    pub(super) fn cancel(&mut self) {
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
    let (handle, registration) = AbortHandle::new_pair();
    if let Some(play) = app.borrow_mut().playback.as_mut() {
        let jobs = &mut play.preparation.jobs;
        jobs.retain(|job| !job.is_aborted());
        jobs.push(handle.clone());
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
    state
        .element("subtitle-loading")
        .unchecked_into::<HtmlElement>()
        .set_hidden(true);
}

pub(in crate::web) fn play_now(app: &Shared) {
    let (version, attempt) = {
        let mut state = app.borrow_mut();
        let Some(play) = state
            .playback
            .as_mut()
            .filter(|play| play.preparation.active)
        else {
            return;
        };
        play.preparation.active = false;
        play.controls_until = io::now() + 6;
        let ids = (play.version, play.stream_attempt);
        hide(&state);
        focus(&state.document, &state.element("player-play"));
        ids
    };
    request_play(app);
    watch_stream_start(app, version, attempt, StreamSwitch::Deadline);
}

fn begin_selection(app: &Shared) {
    let restore = {
        let mut state = app.borrow_mut();
        let Some(play) = state.playback.as_mut() else {
            return;
        };
        play.initial_subtitles_pending = false;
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

pub(super) fn start(app: &Shared, version: u64) {
    {
        let state = app.borrow();
        state
            .element("subtitle-loading-title")
            .set_text_content(state.playback.as_ref().map(|play| play.item.title.as_str()));
        state
            .element("subtitle-loading-status")
            .set_text_content(Some(tr("Ondertitels voorbereiden…")));
        state
            .element("subtitle-loading")
            .unchecked_into::<HtmlElement>()
            .set_hidden(false);
        focus(&state.document, &state.element("subtitle-skip"));
    }
    let deadline = media_clock_ms() + PREPARE_LIMIT_MS;
    let app = app.clone();
    spawn_local(async move {
        io::after_frame().await;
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
                if play.stream_failed || play.started || media_clock_ms() >= deadline {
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
    if let Some(play) = &mut state.playback {
        play.preparation.progress = None;
    }
}

fn stable(state: &mut App) -> bool {
    let video = state.video();
    let Some(play) = state.playback.as_mut() else {
        return false;
    };
    if play.preparation.active {
        return !video.seeking() && video.ready_state() >= HtmlMediaElement::HAVE_METADATA;
    }
    if !play.started
        || state.document.hidden()
        || video.paused()
        || video.seeking()
        || video.ended()
        || video.ready_state() < HtmlMediaElement::HAVE_FUTURE_DATA
    {
        play.preparation.progress = None;
        return false;
    }
    let time = video.current_time();
    let now = media_clock_ms();
    let (at, wall) = *play.preparation.progress.get_or_insert((time, now));
    if time < at {
        play.preparation.progress = None;
        return false;
    }
    time - at >= STABLE_SECONDS && now - wall >= STABLE_SECONDS * 1000.
}

pub(super) fn on_progress(app: &Shared) {
    let start = {
        let mut state = app.borrow_mut();
        if !state.playback.as_ref().is_some_and(|play| {
            !play.preparation.active
                && !play.stream_failed
                && (play.initial_subtitles_pending || play.preparation.busy())
        }) {
            return;
        }
        stable(&mut state)
            && state
                .playback
                .as_ref()
                .is_some_and(|play| play.initial_subtitles_pending && play.subtitle_load == 0)
    };
    if start {
        begin_selection(app);
    }
}

// A late download after Skip or the deadline may finish while the decoder is buffering.
pub(super) async fn wait_to_apply(app: &Shared, version: u64, request: u64) -> bool {
    loop {
        {
            let mut state = app.borrow_mut();
            if !subtitle_request_active(&state, version, request) {
                return false;
            }
            if stable(&mut state) {
                return true;
            }
        }
        io::delay(200).await;
    }
}
