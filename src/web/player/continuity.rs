use super::{
    App, HtmlElement, JsCast, Kind, Playback, Shared, focus, message, next_episode_item, seek,
    start, tr,
};
use serde::{Deserialize, Serialize};
use web_sys::Element;

#[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::web) enum Captions {
    #[default]
    EnglishCc,
    Dutch,
    Off,
}

#[derive(Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub(in crate::web) struct Preferences {
    manual_next: bool,
    captions: Captions,
}

pub(super) fn captions(state: &App) -> Captions {
    state
        .library
        .playback_preferences
        .get(state.watch_source().as_ref())
        .map_or_else(Captions::default, |p| p.captions)
}

pub(in crate::web) fn settings(state: &App, parent: &Element) {
    let card = state.node(parent, "div", "settings-card playback-options", "");
    state.node(
        &card,
        "h2",
        "",
        &message(
            "Afspelen voor {viewer}",
            &[("viewer", state.profile_label(state.settings.watch_profile))],
        ),
    );
    let row = state.node(&card, "div", "actions settings-source-actions", "");
    let next = state.button(&row, "", "preference-next", "", "");
    next.set_id("preference-next");
    let language = state.button(&row, "", "preference-captions", "", "");
    language.set_id("preference-captions");
    paint(state, &next, &language);
}

pub(in crate::web) fn paint(state: &App, next: &Element, language: &Element) {
    let prefs = state
        .library
        .playback_preferences
        .get(state.watch_source().as_ref())
        .copied()
        .unwrap_or_default();
    next.set_text_content(Some(if prefs.manual_next {
        tr("Volgende aflevering handmatig")
    } else {
        tr("Volgende aflevering automatisch")
    }));
    let _ = next.set_attribute(
        "aria-pressed",
        if prefs.manual_next { "false" } else { "true" },
    );
    language.set_text_content(Some(match prefs.captions {
        Captions::EnglishCc => tr("Ondertitels · Engels CC"),
        Captions::Dutch => tr("Ondertitels · Nederlands"),
        Captions::Off => tr("Ondertitels · Uit"),
    }));
}

pub(super) fn change(app: &Shared, cmd: &str) {
    let mut state = app.borrow_mut();
    if state.view != super::View::Settings || state.playback.is_some() || state.family.locked {
        return;
    }
    let id = state.watch_source().into_owned();
    state.library.stamp(&format!("{id}:prefs"));
    let prefs = state.library.playback_preferences.entry(id).or_default();
    if cmd == "preference-next" {
        prefs.manual_next = !prefs.manual_next;
    } else {
        prefs.captions = match prefs.captions {
            Captions::EnglishCc => Captions::Dutch,
            Captions::Dutch => Captions::Off,
            Captions::Off => Captions::EnglishCc,
        };
    }
    state.persist_progress();
    paint(
        &state,
        &state.element("preference-next"),
        &state.element("preference-captions"),
    );
}

#[derive(Default)]
pub(in crate::web) struct Transition {
    deadline: Option<f64>,
    remaining: u32,
    showing_intro: bool,
    after_credits: Option<crate::catalog::Item>,
}

pub(super) fn reset(state: &App) {
    state
        .element("skip-intro")
        .set_text_content(Some(tr("Intro overslaan")));
    for id in ["skip-intro", "next-countdown"] {
        state
            .element(id)
            .unchecked_into::<HtmlElement>()
            .set_hidden(true);
    }
    let _ = state.element("player").remove_attribute("data-rewind");
}

pub(super) fn schedule(app: &Shared) {
    let mut state = app.borrow_mut();
    if state.family.locked
        || state.document.hidden()
        || state
            .library
            .playback_preferences
            .get(state.watch_source().as_ref())
            .is_some_and(|p| p.manual_next)
    {
        return;
    }
    if let Some(play) = &mut state.playback
        && play.completed
        && !play.panel_open()
        && play.transition.deadline.is_none()
    {
        play.transition.deadline = Some(super::media_clock_ms() + 10_000.);
    }
    drop(state);
    tick(app);
}

pub(in crate::web) fn cancel(app: &Shared) -> bool {
    let mut state = app.borrow_mut();
    let Some(play) = state.playback.as_mut() else {
        return false;
    };
    if play.transition.deadline.take().is_none() {
        return false;
    }
    play.transition.remaining = 0;
    state
        .element("next-countdown")
        .unchecked_into::<HtmlElement>()
        .set_hidden(true);
    true
}

pub(super) fn tick(app: &Shared) {
    let state = app.borrow();
    let Some(play) = state.playback.as_ref() else {
        return;
    };
    let Some(end) = play.transition.deadline else {
        return;
    };
    if !play.completed
        || play.panel_open()
        || state.document.hidden()
        || !state.video().ended()
        || state.family.locked
        || play.stream_failed
    {
        drop(state);
        cancel(app);
        return;
    }
    let seconds = ((end - super::media_clock_ms()) / 1000.).ceil() as u32;
    if seconds == 0 {
        let next = next_episode_item(&state);
        drop(state);
        if cancel(app)
            && let Some(item) = next
        {
            start(app, item, false);
        }
    } else if seconds != play.transition.remaining {
        let note = state
            .element("next-countdown")
            .unchecked_into::<HtmlElement>();
        note.set_text_content(Some(&message(
            "Volgende aflevering over {n} s · Terug om te stoppen",
            &[("n", &seconds.to_string())],
        )));
        note.set_hidden(false);
        drop(state);
        if let Some(play) = &mut app.borrow_mut().playback {
            play.transition.remaining = seconds;
        }
    }
}

fn target(state: &App, play: &Playback) -> Option<f64> {
    let marker = play.item.intro?;
    if play.item.kind != Kind::Episode
        || play.completed
        || play.stream_failed
        || play.panel_open()
        || !play.started
        || play.resume.is_some()
        || seek::pending(play).is_some()
        || !play.preparation.startup_done
    {
        return None;
    }
    let video = state.video();
    let at = marker.target(video.current_time(), video.duration())?;
    let (to, _) = seek::destination(&video, at)?;
    ((to - at).abs() < 0.05).then_some(to)
}

pub(super) fn update_intro(state: &mut App) {
    let Some(play) = state.playback.as_ref() else {
        return;
    };
    if play.item.credits_start != 0 && !state.family.locked {
        let video = state.video();
        let show = play.started
            && !play.completed
            && !play.stream_failed
            && !play.panel_open()
            && play.resume.is_none()
            && !video.seeking()
            && seek::pending(play).is_none()
            && play.item.at_credits(video.current_time(), video.duration());
        if show != play.transition.after_credits.is_some() {
            let next = if show { next_episode_item(state) } else { None };
            if next.is_some() || !show {
                let b = state.element("skip-intro").unchecked_into::<HtmlElement>();
                b.set_hidden(next.is_none());
                b.set_text_content(Some(tr(if next.is_some() {
                    "Volgende aflevering"
                } else {
                    "Intro overslaan"
                })));
                let t = &mut state.playback.as_mut().unwrap().transition;
                t.showing_intro = next.is_some();
                t.after_credits = next;
            }
        }
        if show {
            return;
        }
    }
    let play = state.playback.as_ref().unwrap();
    if play.item.intro.is_none() {
        return;
    }
    let show = target(state, play).is_some();
    if show == play.transition.showing_intro {
        return;
    }
    let button = state.element("skip-intro").unchecked_into::<HtmlElement>();
    if !show
        && state
            .document
            .active_element()
            .is_some_and(|el| el.id() == "skip-intro")
    {
        focus(&state.document, &state.element("player-play"));
    }
    button.set_hidden(!show);
    if let Some(play) = &mut state.playback {
        play.transition.showing_intro = show;
    }
}

pub(super) fn skip_intro(app: &Shared) {
    let prepared = app
        .borrow()
        .playback
        .as_ref()
        .and_then(|p| p.transition.after_credits.clone());
    if let Some(next) = prepared {
        let state = app.borrow();
        let v = state.video();
        if !state.family.locked
            && state
                .playback
                .as_ref()
                .is_some_and(|p| p.item.at_credits(v.current_time(), v.duration()))
        {
            drop(state);
            super::save_position(app, true, true);
            start(app, next, false);
        }
        return;
    }
    let to = {
        let state = app.borrow();
        state
            .playback
            .as_ref()
            .and_then(|play| target(&state, play))
    };
    if let Some(to) = to {
        seek::queue(app, seek::Move::Absolute(to));
        update_intro(&mut app.borrow_mut());
    }
}

pub(in crate::web) fn key(app: &Shared, key: &str, back: bool, repeat: bool) -> bool {
    if app.borrow().playback.is_none() {
        return false;
    }
    if !repeat && cancel(app) && back {
        return true;
    }
    let state = app.borrow();
    let Some(play) = state
        .playback
        .as_ref()
        .filter(|p| p.transition.showing_intro && !p.panel_open())
    else {
        return false;
    };
    if play.transition.after_credits.is_none() && target(&state, play).is_none() {
        return false;
    }
    if key == "Enter" && super::controls_hidden(&state) {
        drop(state);
        if !repeat {
            skip_intro(app);
        }
        return true;
    }
    let current = state
        .document
        .active_element()
        .map(|el| el.id())
        .unwrap_or_default();
    let dest = match (key, current.as_str()) {
        ("ArrowUp", "player-seek") => "skip-intro",
        ("ArrowDown", "skip-intro") => "player-seek",
        _ => return false,
    };
    focus(&state.document, &state.element(dest));
    true
}
