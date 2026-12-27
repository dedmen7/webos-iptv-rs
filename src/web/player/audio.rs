use super::{App, LIBRARY_KEY, Playback, Shared, focus, io, message, on, tr};
use crate::audio::{Track, identity, merge, preferred};
use crate::catalog::Kind;
use crate::stable_hash::StableHasher;
use js_sys::Reflect;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::hash::{Hash, Hasher};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement};

#[derive(Serialize, Deserialize)]
pub(in crate::web) struct Choice {
    mix: u64,
    native: u64,
    index: usize,
    enriched: bool,
}

#[derive(Default)]
pub(in crate::web) struct Audio {
    pub(in crate::web) format: String,
    pub(super) header: Vec<Track>,
    pub(super) backups: Vec<crate::editions::Backup>,
    pub(in crate::web) edition: Option<String>,
    pub(super) switched: bool,
    pub(super) pair: Option<crate::editions::Pair>,
    pub(in crate::web) open: bool,
    default_live: Cell<Option<usize>>,
}

impl Playback {
    pub(in crate::web) fn panel_open(&self) -> bool {
        self.panel || self.audio.open
    }
}

fn property(value: &JsValue, key: &str) -> Option<JsValue> {
    Reflect::get(value, &key.into())
        .ok()
        .filter(|v| !v.is_null() && !v.is_undefined())
}

fn list(state: &App) -> Option<JsValue> {
    property(&state.video(), "audioTracks")
}

struct Tracks {
    native: Vec<JsValue>,
    info: Vec<Track>,
    signature: u64,
    enriched: bool,
}

impl Tracks {
    fn read(state: &App, play: &Playback) -> Self {
        let list = list(state).unwrap_or_default();
        let count = property(&list, "length")
            .and_then(|v| v.as_f64())
            .unwrap_or_default() as usize;
        let mut native = Vec::new();
        let mut info = Vec::new();
        for index in 0..count.min(64) {
            let Some(entry) = property(&list, &index.to_string()) else {
                break;
            };
            let text = |key| {
                property(&entry, key)
                    .and_then(|v| v.as_string())
                    .unwrap_or_default()
            };
            let kind = text("kind");
            let mut track = Track {
                language: text("language"),
                label: text("label"),
                codec: text("codec"),
                channels: property(&entry, "channels")
                    .and_then(|v| v.as_f64())
                    .unwrap_or_default() as u8,
                commentary: kind == "commentary",
                described: matches!(kind.as_str(), "descriptions" | "main-desc"),
            };
            track.normalize();
            native.push(entry);
            info.push(track);
        }
        let mut signature = StableHasher::new();
        play.item.key().hash(&mut signature);
        info.hash(&mut signature);
        let enriched = if play.audio.pair.is_some() && state.video().has_attribute("data-pair") {
            info = vec![Track {
                language: "en".into(),
                codec: "Dolby Digital".into(),
                channels: 6,
                ..Default::default()
            }];
            true
        } else {
            merge(&mut info, &play.audio.header)
        };
        Self {
            native,
            info,
            signature: signature.finish(),
            enriched,
        }
    }

    fn enabled(&self, index: usize) -> bool {
        if self.native.is_empty() && self.info.len() == 1 {
            return true;
        }
        property(&self.native[index], "enabled").and_then(|v| v.as_bool()) == Some(true)
    }

    fn current(&self) -> Option<usize> {
        (0..self.native.len()).find(|&i| self.enabled(i))
    }

    fn activate(&self, index: usize) -> bool {
        let Some(track) = self.native.get(index) else {
            return false;
        };
        if !self.enabled(index) {
            let _ = Reflect::set(track, &"enabled".into(), &JsValue::TRUE);
            if !self.enabled(index) {
                return false;
            }
        }
        for (i, other) in self.native.iter().enumerate() {
            if i != index && self.enabled(i) {
                let _ = Reflect::set(other, &"enabled".into(), &JsValue::FALSE);
            }
        }
        self.current() == Some(index)
            && self
                .native
                .iter()
                .enumerate()
                .all(|(i, _)| i == index || !self.enabled(i))
    }

    fn saved(&self, state: &App, play: &Playback) -> Option<usize> {
        let saved = state.library.audio_choices.get(&key(state, play))?;
        let known = (0..self.info.len()).find(|&i| identity(&self.info, i) == saved.mix);
        // A disabled subtitle probe can leave two identical native language labels.
        known.or_else(|| {
            (self.enriched != saved.enriched
                && self.signature == saved.native
                && saved.index < self.info.len())
            .then_some(saved.index)
        })
    }

    fn automatic(&self, play: &Playback) -> Option<usize> {
        if play.item.kind == Kind::Live {
            play.audio
                .default_live
                .get()
                .filter(|&i| i < self.info.len())
        } else {
            preferred(&self.info, self.current())
        }
    }
}

fn key(state: &App, play: &Playback) -> String {
    item_key(state, &play.item)
}

pub(super) fn item_key(state: &App, item: &crate::catalog::Item) -> String {
    let id = if item.kind == Kind::Episode && !item.series_id.is_empty() {
        format!("Series:{}", item.series_id)
    } else {
        item.key()
    };
    format!("{}:{id}", state.watch_source())
}

pub(super) fn wire(app: &Shared) -> Result<(), JsValue> {
    let Some(list) = list(&app.borrow()).and_then(|v| v.dyn_into::<web_sys::EventTarget>().ok())
    else {
        return Ok(());
    };
    for name in ["addtrack", "removetrack"] {
        let shared = app.clone();
        on(&list, name, move |_| {
            if let Ok(state) = shared.try_borrow()
                && state.video().ready_state() >= 1
            {
                restore(&state);
            }
        })?;
    }
    Ok(())
}

pub(super) fn restore(state: &App) {
    let Some(play) = state
        .playback
        .as_ref()
        .filter(|p| p.item.kind != Kind::Radio)
    else {
        return;
    };
    let tracks = Tracks::read(state, play);
    let multiple = tracks.info.len() > 1;
    if play.item.kind == Kind::Live {
        state
            .element("player-audio")
            .unchecked_into::<HtmlElement>()
            .set_hidden(!multiple && !play.audio.open);
    }
    if multiple {
        let current = tracks.current();
        if play.item.kind == Kind::Live && play.audio.default_live.get().is_none() {
            play.audio.default_live.set(current);
        }
        let target = tracks.saved(state, play).or_else(|| tracks.automatic(play));
        if let Some(index) = target
            && current != Some(index)
            && tracks.activate(index)
        {
            super::opening::interrupt(state);
        }
    }
    if play.audio.open {
        render(state, play, &tracks);
    }
}

pub(in crate::web) fn show(app: &Shared, visible: bool) {
    let mut state = app.borrow_mut();
    let Some(play) = state.playback.as_mut() else {
        return;
    };
    if play.audio.open == visible || play.panel {
        return;
    }
    play.audio.open = visible;
    play.controls_until = io::now() + 6;
    let player = state.element("player");
    let _ = player.set_attribute("data-controls", "true");
    state
        .element("audio-panel")
        .unchecked_into::<HtmlElement>()
        .set_hidden(!visible);
    state
        .element("player-actions")
        .unchecked_into::<HtmlElement>()
        .set_hidden(visible);
    if visible {
        let _ = player.set_attribute("data-subtitles-open", "");
        state
            .element("audio-title")
            .set_text_content(state.element("player-title").text_content().as_deref());
        state.element("audio-notice").set_text_content(None);
        let play = state.playback.as_ref().unwrap();
        render(&state, play, &Tracks::read(&state, play));
    } else {
        let _ = player.remove_attribute("data-subtitles-open");
        focus(&state.document, &state.element("player-audio"));
    }
}

pub(super) fn choose(app: &Shared, value: &str) {
    let mut state = app.borrow_mut();
    let Some(play) = state.playback.as_ref().filter(|p| p.audio.open) else {
        return;
    };
    let tracks = Tracks::read(&state, play);
    if tracks.info.len() < 2 {
        return;
    }
    let key = key(&state, play);
    let notice = state.element("audio-notice");
    let target = if value == "auto" {
        tracks.automatic(play)
    } else {
        let Some(index) = value
            .parse::<usize>()
            .ok()
            .filter(|&i| i < tracks.info.len())
        else {
            return;
        };
        Some(index)
    };
    if let Some(index) = target
        && !tracks.activate(index)
    {
        notice.set_text_content(Some(tr("Dit audiospoor is niet beschikbaar.")));
        return;
    }
    if value == "auto" {
        state.library.audio_choices.remove(&key);
    } else if let Some(index) = target {
        state.library.audio_choices.insert(
            key,
            Choice {
                mix: identity(&tracks.info, index),
                native: tracks.signature,
                index,
                enriched: tracks.enriched,
            },
        );
    }
    let saved = io::save_private(LIBRARY_KEY, &state.library);
    notice.set_text_content((!saved).then(|| tr("Instellingen opslaan mislukt op dit apparaat.")));
    render(&state, state.playback.as_ref().unwrap(), &tracks);
}

fn name(track: &Track, index: usize) -> String {
    match track.language.as_str() {
        "en" => tr("Engels").to_owned(),
        "nl" => tr("Nederlands").to_owned(),
        "" => message("Audio · {label}", &[("label", &(index + 1).to_string())]),
        lang => lang.to_uppercase(),
    }
}

fn description(track: &Track) -> String {
    let mut parts = Vec::new();
    if !track.codec.is_empty() {
        parts.push(track.codec.clone())
    }
    match track.channels {
        0 => (),
        1 => parts.push("Mono".into()),
        2 => parts.push("Stereo".into()),
        6 => parts.push("5.1".into()),
        8 => parts.push("7.1".into()),
        n => parts.push(message("{count} kanalen", &[("count", &n.to_string())])),
    }
    if track.commentary {
        parts.push(tr("Commentaar").into())
    } else if track.described {
        parts.push(tr("Audiodescriptie").into())
    } else if !track.label.is_empty() && track.codec.is_empty() {
        parts.push(track.label.clone())
    }
    parts.join(" · ")
}

fn row(
    state: &App,
    root: &Element,
    value: &str,
    title: &str,
    detail: &str,
    pressed: bool,
) -> Element {
    let button = state.button(root, "", "audio", value, "subtitle-result");
    let _ = button.set_attribute("aria-pressed", if pressed { "true" } else { "false" });
    state.node(&button, "strong", "", title);
    if !detail.is_empty() {
        state.node(&button, "span", "release-name", detail);
    }
    button
}

fn render(state: &App, play: &Playback, tracks: &Tracks) {
    let root = state.element("audio-list");
    let focused = state.document.active_element();
    let close = state.element("audio-close");
    let last = focused
        .as_ref()
        .filter(|el| root.contains(Some(el)))
        .and_then(|el| el.get_attribute("data-mix"));
    root.set_text_content(None);
    let current = tracks.current();
    let saved = tracks.saved(state, play).filter(|i| Some(*i) == current);
    let recommended = tracks
        .automatic(play)
        .or(current)
        .map(|i| {
            let track = &tracks.info[i];
            [name(track, i), description(track)]
                .into_iter()
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .unwrap_or_default();
    if tracks.info.is_empty() {
        state.node(&root, "p", "muted", tr("Geen audiosporen om te kiezen."));
    } else if tracks.info.len() > 1 {
        let auto = row(
            state,
            &root,
            "auto",
            tr("Automatisch"),
            &recommended,
            saved.is_none(),
        );
        let _ = auto.set_attribute("data-mix", "auto");
    }
    for (i, track) in tracks.info.iter().enumerate() {
        let mut title = name(track, i);
        let detail = description(track);
        if tracks
            .info
            .iter()
            .enumerate()
            .any(|(n, other)| n != i && name(other, n) == title && description(other) == detail)
        {
            title.push_str(&format!(" · {}", i + 1));
        }
        let button = row(
            state,
            &root,
            &i.to_string(),
            &title,
            &detail,
            saved == Some(i) || tracks.info.len() == 1,
        );
        let _ = button.set_attribute("data-mix", &identity(&tracks.info, i).to_string());
        if tracks.info.len() == 1 {
            let _ = button.set_attribute("disabled", "");
        }
        if current == Some(i) {
            let _ = button.set_attribute("data-playing", "");
            state.node(&button, "span", "audio-playing", tr("Actief"));
        }
    }
    if focused.as_ref() == Some(&close) {
        return;
    }
    let target = last
        .and_then(|id| {
            root.query_selector(&format!("button[data-mix='{id}']:enabled"))
                .ok()
                .flatten()
        })
        .or_else(|| {
            root.query_selector("button[aria-pressed=true]:enabled")
                .ok()
                .flatten()
        })
        .unwrap_or(close);
    focus(&state.document, &target);
}
