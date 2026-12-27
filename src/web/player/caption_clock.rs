use super::{
    App, HtmlMediaElement, TextTrack, TextTrackKind, TextTrackMode, attach_online_track,
    detach_online_track, external_track, media_clock_ms, show_only_track,
};

const FREEZE_MS: f64 = 1_500.;
const REPAIR_COOLDOWN_MS: f64 = 10_000.;
const CUE_GRACE_SECONDS: f64 = 0.4;

#[derive(Default)]
pub(in crate::web) struct Clock {
    hidden: Option<(TextTrack, f64)>,
    sample: Option<(f64, f64)>,
    last_repair: Option<(f64, f64)>,
    missing: Option<(TextTrack, f64)>,
}

pub(super) enum Signal {
    Progress,
    Ready,
    Seeked,
}

fn clock(state: &App) -> Option<&Clock> {
    state.playback.as_ref()?.caption_clock.as_ref()
}

fn clock_mut(state: &mut App) -> Option<&mut Clock> {
    state.playback.as_mut()?.caption_clock.as_mut()
}

pub(super) fn display_mode(state: &App, track: &TextTrack) -> TextTrackMode {
    if clock(state)
        .and_then(|c| c.hidden.as_ref())
        .is_some_and(|(t, _)| t == track)
    {
        TextTrackMode::Hidden
    } else {
        TextTrackMode::Showing
    }
}

pub(super) fn selected(state: &App, track: &TextTrack) -> bool {
    track.mode() == display_mode(state, track)
}

pub(super) fn interrupt(state: &mut App) {
    if !state.playback.as_ref().is_some_and(|play| {
        play.started
            && play
                .caption_clock
                .as_ref()
                .is_some_and(|c| c.hidden.is_none())
    }) {
        return;
    }
    let video = state.video();
    if video.paused() {
        return;
    }
    let Some(tracks) = video.text_tracks() else {
        return;
    };
    let Some(track) = (0..tracks.length())
        .filter_map(|i| tracks.get(i))
        .find(|t| {
            matches!(t.kind(), TextTrackKind::Captions | TextTrackKind::Subtitles)
                && t.mode() == TextTrackMode::Showing
        })
    else {
        return;
    };
    // Hidden clears the native caption plane without unloading the timeline.
    if let Some(clock) = clock_mut(state) {
        clock.missing = None;
        clock.hidden = Some((track.clone(), video.current_time()));
        track.set_mode(TextTrackMode::Hidden);
    }
}

pub(super) fn resume(state: &mut App, signal: Signal) {
    let Some(current) = clock(state) else {
        return;
    };
    if current.hidden.is_none() && !matches!(signal, Signal::Seeked) {
        return;
    }
    let video = state.video();
    let time = video.current_time();
    if video.seeking()
        || !time.is_finite()
        || video.ready_state() < HtmlMediaElement::HAVE_CURRENT_DATA
        || (matches!(signal, Signal::Progress)
            && (video.ready_state() < HtmlMediaElement::HAVE_FUTURE_DATA
                || current
                    .hidden
                    .as_ref()
                    .is_some_and(|(_, position)| (time - position).abs() < 0.02)))
    {
        return;
    }
    let Some(clock) = clock_mut(state) else {
        return;
    };
    clock.sample = None;
    if let Some((track, _)) = clock.hidden.take()
        && track.mode() != TextTrackMode::Disabled
        && video.text_tracks().is_some_and(|tracks| {
            (0..tracks.length()).any(|i| tracks.get(i).as_ref() == Some(&track))
        })
    {
        show_only_track(state, Some(&track));
    }
    repair_expired(state, time, matches!(signal, Signal::Seeked));
}

// Use the existing one-second player timer, including when a freeze emits no waiting event.
pub(super) fn tick(state: &mut App) {
    let Some(play) = state
        .playback
        .as_ref()
        .filter(|p| p.caption_clock.is_some())
    else {
        return;
    };
    let video = state.video();
    let time = video.current_time();
    let active = play.started && !play.stream_failed && !state.document.hidden();
    let Some(clock) = clock_mut(state) else {
        return;
    };
    if !active || video.paused() || video.seeking() || video.ended() || !time.is_finite() {
        clock.sample = None;
        clock.missing = None;
        return;
    }
    if clock.hidden.is_some() {
        resume(state, Signal::Progress);
        return;
    }
    let now = media_clock_ms();
    if let Some((last, since)) = clock.sample
        && (last - time).abs() < 0.02
    {
        if now - since >= FREEZE_MS {
            interrupt(state);
        }
        return;
    }
    clock.sample = Some((time, now));
    repair_expired(state, time, false);
}

fn repair_expired(state: &mut App, time: f64, seeked: bool) {
    let previous = clock_mut(state).and_then(|c| c.missing.take());
    let Some(play) = state
        .playback
        .as_ref()
        .filter(|p| p.selected_subtitle.is_some() && p.tracks_url.is_some())
    else {
        return;
    };
    let now = media_clock_ms();
    if play
        .caption_clock
        .as_ref()
        .and_then(|c| c.last_repair)
        .is_some_and(|(last, position)| {
            now - last < REPAIR_COOLDOWN_MS
                && (!seeked || (position - time).abs() <= CUE_GRACE_SECONDS)
        })
    {
        return;
    }
    let Some(track) = external_track(state).filter(|t| t.mode() == TextTrackMode::Showing) else {
        return;
    };
    let Some(cues) = track.active_cues() else {
        return;
    };
    // A timed track can stay enabled while the decoder stops delivering cues.
    let missing = if cues.length() == 0 && !seeked {
        expected(&track, time)
    } else {
        None
    };
    let Some(clock) = clock_mut(state) else {
        return;
    };
    let missed_twice = missing.is_some()
        && previous.is_some_and(|(t, pos)| t == track && (0.05..=2.5).contains(&(time - pos)));
    clock.missing = missing.map(|_| (track, time));
    // Two simultaneous lines are valid. Only discard a cue outside its retimed interval.
    if (missed_twice
        || (0..cues.length()).any(|i| {
            cues.get(i).is_some_and(|cue| {
                time > cue.end_time() + CUE_GRACE_SECONDS
                    || time < cue.start_time() - CUE_GRACE_SECONDS
            })
        }))
        && let Some(clock) = clock_mut(state)
    {
        clock.last_repair = Some((now, time));
        clock.missing = None;
        state.monitor.repairs += 1;
        detach_online_track(state);
        attach_online_track(state);
    }
}

fn expected(track: &TextTrack, time: f64) -> Option<f64> {
    let list = track.cues()?;
    let (mut lo, mut hi) = (0, list.length());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if list.get(mid)?.start_time() <= time {
            lo = mid + 1
        } else {
            hi = mid
        }
    }
    let cue = list.get(lo.checked_sub(1)?)?;
    (time > cue.start_time() + CUE_GRACE_SECONDS && time < cue.end_time() - CUE_GRACE_SECONDS)
        .then(|| cue.start_time())
}
