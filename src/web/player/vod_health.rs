use super::{App, HtmlMediaElement, Playback, ResumePlayback, Shared, is_uhd, media_clock_ms};

const STALL_MS: f64 = 10_000.;
const UHD_STALL_MS: f64 = 16_000.;
const RESET_MS: f64 = 30_000.;

#[derive(Default)]
pub(in crate::web) struct VodHealth {
    checkpoint: Option<f64>,
    progress: Option<Progress>,
    pub(super) user_paused: bool,
    pub(super) reconnects: u8,
}

struct Progress {
    position: f64,
    advanced_at: f64,
    stable_since: f64,
}

pub(super) enum Signal {
    Tick,
    Error,
}

impl VodHealth {
    pub(super) fn reset_clock(&mut self) {
        self.progress = None;
    }

    fn frozen(&mut self, time: f64, uhd: bool) -> bool {
        let now = media_clock_ms();
        let sample = self.progress.get_or_insert(Progress {
            position: time,
            advanced_at: now,
            stable_since: now,
        });
        if (time - sample.position).abs() >= 0.05 {
            if time < sample.position || now - sample.advanced_at > 3000. {
                sample.stable_since = now;
            }
            sample.position = time;
            sample.advanced_at = now;
            if now - sample.stable_since >= RESET_MS {
                self.reconnects = 0;
            }
            return false;
        }
        now - sample.advanced_at >= if uhd { UHD_STALL_MS } else { STALL_MS }
    }
}

fn running(play: &Playback) -> bool {
    play.vod_health.is_some()
        && play.started
        && !play.completed
        && !play.stream_failed
        && play.preparation.startup_done
        && !play.preparation.active
        && play.manual_seek.is_none()
        && play.resume.is_none()
        && play.audio.pair.is_none()
}

// A decoder can reset currentTime before the error event reaches us.
pub(super) fn remember(state: &mut App) {
    if !state.playback.as_ref().is_some_and(running) {
        return;
    }
    let video = state.video();
    let time = video.current_time();
    if time.is_finite()
        && time > 0.
        && !video.seeking()
        && video.ready_state() >= HtmlMediaElement::HAVE_CURRENT_DATA
        && let Some(health) = state
            .playback
            .as_mut()
            .and_then(|play| play.vod_health.as_mut())
    {
        health.checkpoint = Some(time);
    }
}

pub(super) fn recover(app: &Shared, signal: Signal) -> bool {
    let mut state = app.borrow_mut();
    if !state.playback.as_ref().is_some_and(running) {
        return false;
    }
    let video = state.video();
    let hidden = state.document.hidden();
    let play = state.playback.as_mut().unwrap();
    let panel_open = play.panel_open();
    let version = play.version;
    let health = play.vod_health.as_mut().unwrap();
    let time = video.current_time();
    let suspended = hidden || panel_open || health.user_paused || video.ended();
    if matches!(signal, Signal::Tick) {
        if suspended || video.paused() || video.seeking() || !time.is_finite() {
            health.reset_clock();
            return false;
        }
        if !health.frozen(time, is_uhd(&video)) {
            return false;
        }
    }
    let position = if time.is_finite() && time > 0. && !video.seeking() {
        time
    } else {
        health.checkpoint.unwrap_or(0.)
    };
    health.reset_clock();
    let repeated = health.reconnects > 0;
    play.resume = Some(ResumePlayback {
        uhd: is_uhd(&video),
        position,
        reconnects: health.reconnects,
        interrupted: true,
        ..Default::default()
    });
    play.preparation.startup_done = false;
    drop(state);
    if repeated && !suspended && super::retry_edition(app) {
        return true;
    }
    match signal {
        Signal::Error if suspended => super::fail_stream(app, version),
        Signal::Error => {
            super::queue_resume_reconnect(app);
        }
        Signal::Tick => super::reconnect_resume(app),
    }
    true
}
