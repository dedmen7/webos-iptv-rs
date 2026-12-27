use super::{App, Item, Kind, hide_channel_zap};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, OnceCell};

#[derive(Default, Deserialize, Serialize)]
pub(in crate::web) struct RadioHistory {
    current: String,
    previous: Option<String>,
}

impl From<String> for RadioHistory {
    fn from(current: String) -> Self {
        Self {
            current,
            previous: None,
        }
    }
}

impl App {
    pub(in crate::web) fn last_station(&self) -> Option<&str> {
        self.library
            .radio_history
            .get(&self.source_key)
            .map(|pair| pair.current.as_str())
    }
}

pub(super) fn record(state: &mut App) {
    let Some(play) = state.playback.as_ref() else {
        return;
    };
    if play.item.id.is_empty() || state.last_station() == Some(&play.item.id) {
        return;
    }
    let id = play.item.id.clone();
    let history = state
        .library
        .radio_history
        .entry(state.source_key.clone())
        .or_default();
    history.previous = (!history.current.is_empty()).then(|| std::mem::take(&mut history.current));
    history.current = id;
    state.persist_progress();
}

pub(super) fn previous<'a>(state: &'a App, current: &str) -> Option<&'a Item> {
    let history = state.library.radio_history.get(&state.source_key)?;
    // During a failed tune the last confirmed station is still the way back.
    let id = if current == history.current {
        history.previous.as_ref()?
    } else {
        &history.current
    };
    state
        .browse_catalog(Kind::Radio)?
        .items
        .iter()
        .find(|item| item.id == *id)
}

#[derive(Clone, Default)]
pub(super) struct Dial {
    filtered: OnceCell<Vec<usize>>,
    cursor: Cell<Option<usize>>,
}

impl Dial {
    pub(super) fn preview_number(&self) -> String {
        self.cursor
            .get()
            .map(|pos| (pos + 1).to_string())
            .unwrap_or_default()
    }
}

pub(in crate::web) fn radio_catalog_changed(state: &mut App) {
    state.live_guide.radio = Dial::default();
    if state
        .playback
        .as_ref()
        .is_some_and(|p| p.item.kind == Kind::Radio)
    {
        hide_channel_zap(state);
    }
}

pub(super) enum Tune<'a> {
    Number(usize),
    Step { current: &'a str, forward: bool },
}

pub(super) fn station<'a>(state: &'a App, tune: Tune<'_>) -> Option<&'a Item> {
    let catalog = state.browse_catalog(Kind::Radio)?;
    let dial = &state.live_guide.radio;
    // The full grid already follows catalog order. Only rank filtered matches once per hold.
    let filtered = (state.view == super::View::Radio
        && (!state.query.trim().is_empty() || !state.catalog_filter.is_all()))
    .then(|| {
        dial.filtered.get_or_init(|| {
            catalog
                .search_filtered(
                    &state.query,
                    state.catalog_filter.borrowed(),
                    false,
                    usize::MAX,
                )
                .0
        })
    });
    let count = filtered.map_or(catalog.items.len(), Vec::len);
    let at = |position: usize| {
        let index = match filtered {
            Some(indices) => *indices.get(position)?,
            None => position,
        };
        catalog.items.get(index)
    };
    match tune {
        Tune::Number(number) => at(number.checked_sub(1)?),
        Tune::Step { current, forward } => {
            let here = |pos: &usize| at(*pos).is_some_and(|station| station.id == current);
            let mut cursor = dial
                .cursor
                .get()
                .filter(here)
                .or_else(|| (0..count).find(here));
            for _ in 0..count {
                let next = match (cursor, forward) {
                    (Some(index), true) => (index + 1) % count,
                    (Some(index), false) if index > 0 => index - 1,
                    (None, true) => 0,
                    _ => count - 1,
                };
                cursor = Some(next);
                let station = at(next)?;
                if station.id != current && station.playback_url(&state.settings.source).is_some() {
                    dial.cursor.set(cursor);
                    return Some(station);
                }
            }
            None
        }
    }
}
