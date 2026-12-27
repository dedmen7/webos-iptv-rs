use super::{
    App, STREAM_START_TIMEOUT_MS, Shared, has_picture, io, media_clock_ms, preparation, tr,
};
use futures::{channel::oneshot, future};
use js_sys::{Function, Reflect};
use std::cell::Cell;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlElement, HtmlMediaElement, HtmlVideoElement};

#[derive(Default)]
pub(in crate::web) struct Opening {
    epoch: Cell<u32>,
    sampling: bool,
    started: Option<(u64, f64)>,
}

pub(super) fn show_picture_wait(state: &App) {
    state
        .element("subtitle-loading-title")
        .set_text_content(state.playback.as_ref().map(|p| p.item.title.as_str()));
    state
        .element("subtitle-loading-status")
        .set_text_content(Some(tr("Beeld en geluid laden…")));
    let screen = state.element("vod-loading").unchecked_into::<HtmlElement>();
    let _ = screen.remove_attribute("data-preparing");
    screen.set_hidden(false);
}

pub(super) fn user_pause(app: &Shared, paused: bool) {
    if app
        .borrow()
        .playback
        .as_ref()
        .is_none_or(|p| p.opening.is_none())
    {
        return;
    }
    if paused {
        super::show_controls(app);
    }
    let state = app.borrow();
    let screen = state.element("vod-loading");
    if paused {
        let _ = screen.set_attribute("data-paused", "");
        state
            .element("subtitle-loading-status")
            .set_text_content(Some(tr("Gepauzeerd")));
    } else {
        let _ = screen.remove_attribute("data-paused");
        show_picture_wait(&state);
    }
}

pub(super) fn interrupt(state: &App) {
    if let Some(opening) = state.playback.as_ref().and_then(|p| p.opening.as_ref()) {
        opening.epoch.set(opening.epoch.get().wrapping_add(1));
    }
}

pub(super) fn finish(state: &mut App) {
    if let Some(play) = &mut state.playback
        && play.opening.take().is_some()
    {
        preparation::hide(state);
    }
}

// The normal stream timeout ends at 'playing', even when only the audio clock advances.
pub(super) fn tick(app: &Shared) {
    let mut state = app.borrow_mut();
    let Some(play) = state.playback.as_ref().filter(|p| p.opening.is_some()) else {
        return;
    };
    let video = state.video();
    let active = play.started
        && !play.preparation.active
        && !state.document.hidden()
        && !video.paused()
        && !video.seeking()
        && !video.ended();
    let Some(play) = state.playback.as_mut() else {
        return;
    };
    let Some(opening) = &mut play.opening else {
        return;
    };
    if !active {
        opening.started = None;
        return;
    }
    let Some((attempt, since)) = opening.started else {
        return;
    };
    if attempt != play.stream_attempt {
        return;
    }
    let elapsed = media_clock_ms() - since;
    if elapsed >= f64::from(STREAM_START_TIMEOUT_MS) {
        let version = play.version;
        drop(state);
        if !super::retry_edition(app) && !super::retry_direct_source(app) {
            super::fail_stream(app, version);
        }
    } else if elapsed >= 600. {
        let status = state.element("subtitle-loading-status");
        let waiting = tr("Wachten op stabiel beeld…");
        if status.text_content().as_deref() != Some(waiting) {
            status.set_text_content(Some(waiting));
        }
    }
}

enum Sample {
    Picture(f64),
    Clock(f64),
    Missed,
}

async fn next_frame(video: &HtmlVideoElement) -> Sample {
    let method = |name: &str| {
        Reflect::get(video, &name.into())
            .ok()?
            .dyn_into::<Function>()
            .ok()
    };
    let (Some(request), Some(cancel)) = (
        method("requestVideoFrameCallback"),
        method("cancelVideoFrameCallback"),
    ) else {
        io::delay(34).await;
        return Sample::Clock(video.current_time());
    };
    let (sender, receiver) = oneshot::channel();
    let mut sender = Some(sender);
    let callback = Closure::<dyn FnMut(f64, JsValue)>::new(move |_, frame: JsValue| {
        if let Some(sender) = sender.take() {
            let _ = sender.send(
                Reflect::get(&frame, &"mediaTime".into())
                    .ok()
                    .and_then(|t| t.as_f64()),
            );
        }
    });
    let Ok(id) = request.call1(video, callback.as_ref()) else {
        io::delay(34).await;
        return Sample::Clock(video.current_time());
    };
    match future::select(receiver, Box::pin(io::delay(250))).await {
        future::Either::Left((Ok(time), _)) => {
            Sample::Picture(time.unwrap_or_else(|| video.current_time()))
        }
        _ => {
            let _ = cancel.call1(video, &id);
            Sample::Missed
        }
    }
}

pub(super) fn observe(app: &Shared) {
    let (version, video) = {
        let mut state = app.borrow_mut();
        let Some(play) = state.playback.as_mut() else {
            return;
        };
        let Some(opening) = &mut play.opening else {
            return;
        };
        if !play.started || play.preparation.active || opening.sampling {
            return;
        }
        if opening
            .started
            .is_none_or(|(attempt, _)| attempt != play.stream_attempt)
        {
            opening.started = Some((play.stream_attempt, media_clock_ms()));
        }
        opening.sampling = true;
        (play.version, state.video())
    };
    let app = app.clone();
    spawn_local(async move {
        let mut first = None;
        loop {
            let generation = {
                let state = app.borrow();
                let Some(play) = state.playback.as_ref().filter(|p| p.version == version) else {
                    return;
                };
                let Some(opening) = &play.opening else {
                    return;
                };
                (play.stream_attempt, opening.epoch.get())
            };
            let frame = next_frame(&video).await;
            let mut state = app.borrow_mut();
            let hidden = state.document.hidden();
            let Some(play) = state.playback.as_mut().filter(|p| p.version == version) else {
                return;
            };
            let Some(opening) = &mut play.opening else {
                return;
            };
            if hidden
                || !play.started
                || video.paused()
                || video.ended()
                || video.seeking()
                || !has_picture(&video)
                || video.ready_state() < HtmlMediaElement::HAVE_FUTURE_DATA
            {
                opening.sampling = false;
                return;
            }
            if generation != (play.stream_attempt, opening.epoch.get()) {
                first = None;
                continue;
            }
            // A missing callback on a working decoder is a stall, not a clock-only TV.
            let (time, frames) = match frame {
                Sample::Picture(t) => (t, true),
                Sample::Clock(t) => (t, false),
                Sample::Missed => {
                    first = None;
                    continue;
                }
            };
            let now = media_clock_ms();
            let (at, wall, decoded) = *first.get_or_insert((time, now, frames));
            let elapsed = now - wall;
            let max_advance = elapsed * video.playback_rate().max(1.) / 1_000. + 0.25;
            if decoded != frames || time < at || time - at > max_advance {
                first = Some((time, now, frames));
            } else if time > at && elapsed >= 60. {
                finish(&mut state);
                return;
            } else if elapsed >= 900. {
                // Wait for the next progress event instead of polling a frozen clock.
                opening.sampling = false;
                return;
            }
        }
    });
}
