use super::i18n::{message, tr};
use super::{
    App, LIBRARY_KEY, Shared, View, focus, io, load_catalog, load_guide, player, sources, ui,
};
use crate::{
    catalog::{Item, Kind, fold},
    guide::{Programme, now_and_next, overlap},
};
use js_sys::Date;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, HtmlElement, HtmlInputElement};

const WINDOW: i64 = 2 * 60 * 60;
const TIME_STEP: i64 = 30 * 60;
const QUICK_CHANNELS: usize = 8;
const GUIDE_CHANNELS: usize = 6;
const CHANNEL_ZAP_DELAY_MS: i32 = 1100;
const FIRST_CHANNEL_REPEAT_MS: i32 = 650;
const CHANNEL_RELEASE_TIMEOUT_MS: i32 = 230;
const MAX_ZAP_DIGITS: usize = 4;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Panel {
    Quick,
    Timeline,
}

#[derive(Clone, Default)]
pub(super) struct State {
    panel: Option<Panel>,
    page: usize,
    start: Option<i64>,
    query: String,
    selected: Option<(String, i64)>,
    zap_digits: String,
    zap_target: Option<(bool, Item)>,
    zap_sequence: u64,
}

impl State {
    pub fn is_open(&self) -> bool {
        self.panel.is_some()
    }

    pub fn quick_page(&self) -> Option<usize> {
        (self.panel == Some(Panel::Quick)).then_some(self.page)
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn archive_return(&self) -> Self {
        Self {
            panel: None,
            query: String::new(),
            ..self.clone()
        }
    }

    pub fn clear_selection_for_search(&mut self) {
        self.selected = None;
        self.page = 0;
    }

    fn page_size(&self) -> usize {
        if self.panel == Some(Panel::Quick) {
            QUICK_CHANNELS
        } else {
            GUIDE_CHANNELS
        }
    }

    fn from(&self) -> i64 {
        self.start.unwrap_or_else(window_now)
    }
}

fn window_now() -> i64 {
    io::now().div_euclid(TIME_STEP) * TIME_STEP
}

pub(super) fn time(unix: i64) -> String {
    let date = Date::new(&JsValue::from_f64(unix as f64 * 1000.));
    format!("{:02}:{:02}", date.get_hours(), date.get_minutes())
}

fn day(unix: i64) -> String {
    let date = Date::new(&JsValue::from_f64(unix as f64 * 1000.));
    format!("{:02}-{:02}", date.get_date(), date.get_month() + 1)
}

fn live_item(state: &App) -> Option<&Item> {
    state
        .playback
        .as_ref()
        .map(|play| &play.item)
        .filter(|item| item.kind == Kind::Live)
}

fn channels(state: &App) -> impl Iterator<Item = &Item> {
    state
        .model
        .get(&Kind::Live)
        .into_iter()
        .flat_map(|catalog| catalog.guide_channels())
}

pub(super) fn quick_page_channels(state: &App, page: usize) -> Vec<String> {
    let now = io::now();
    channels(state)
        .skip(page * QUICK_CHANNELS)
        .take(QUICK_CHANNELS)
        .filter(|item| {
            let (current, next) = programmes_for(state, &item.id, &item.epg_id, now);
            current.is_none() || next.is_none()
        })
        .map(|item| item.id.clone())
        .collect()
}

fn channel(state: &App, id: &str) -> Option<Item> {
    state
        .model
        .get(&Kind::Live)?
        .items
        .iter()
        .find(|item| item.id == id)
        .cloned()
}

fn schedule<'a>(state: &'a App, item: &Item) -> &'a [Programme] {
    schedule_by_epg_id(state, &item.epg_id)
}

fn schedule_by_epg_id<'a>(state: &'a App, epg_id: &str) -> &'a [Programme] {
    state
        .guide
        .as_ref()
        .and_then(|guide| guide.get(&epg_id.trim().to_ascii_lowercase()))
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub(super) fn programmes_for<'a>(
    state: &'a App,
    id: &str,
    epg_id: &str,
    now: i64,
) -> (Option<&'a Programme>, Option<&'a Programme>) {
    let full = schedule_by_epg_id(state, epg_id);
    let short = state
        .live_programmes
        .get(id)
        .map_or(&[][..], |(_, programmes)| programmes.as_slice());
    let current = now_and_next(full, now)
        .0
        .or_else(|| now_and_next(short, now).0);
    let after = current.map_or_else(|| now.saturating_add(1), |programme| programme.stop_unix);
    let next = [full, short]
        .into_iter()
        .filter_map(|programmes| {
            programmes.get(programmes.partition_point(|programme| programme.start_unix < after))
        })
        .min_by_key(|programme| programme.start_unix);
    (current, next)
}

pub fn record_playing(state: &mut App) {
    let Some(profile) = state.settings.active_source else {
        return;
    };
    let Some(item) = live_item(state).cloned() else {
        return;
    };
    if state
        .last_live
        .as_ref()
        .is_none_or(|last| last.id != item.id)
    {
        state.previous_live = state.last_live.replace(item.clone());
        update_last_channel_action(state);
    }
    if state.library.last_channel.get(&profile) != Some(&item.id) {
        state.library.last_channel.insert(profile, item.id.clone());
        io::save_private(LIBRARY_KEY, &state.library);
    }
}

pub fn remembered_channel(state: &App) -> Option<&Item> {
    let id = state
        .library
        .last_channel
        .get(&state.settings.active_source?)?;
    state
        .model
        .get(&Kind::Live)?
        .visible_items(false)
        .find(|item| item.id == *id)
}

pub fn resume(app: &Shared) {
    let channel = remembered_channel(&app.borrow()).cloned();
    if let Some(channel) = channel {
        player::start(app, channel, false);
    }
}

fn neighbors<'a>(state: &'a App, item: &Item) -> Option<(&'a Item, &'a Item)> {
    state
        .model
        .get(&Kind::Live)
        .or_else(|| state.catalog_previews.get(&Kind::Live))?
        .live_neighbors_for_source(item, false, &state.settings.source)
}

pub fn update_last_channel_action(state: &App) {
    state
        .element("last-channel")
        .unchecked_into::<HtmlElement>()
        .set_hidden(previous_channel(state).is_none());
}

fn previous_channel(state: &App) -> Option<&Item> {
    let active = live_item(state)?;
    state
        .last_live
        .as_ref()
        .filter(|last| last.id != active.id)
        .or(state.previous_live.as_ref())
        .filter(|item| item.id != active.id)
}

fn zap(app: &Shared, forward: bool) {
    let (sequence, timeout) = {
        let mut state = app.borrow_mut();
        let current = state
            .live_guide
            .zap_target
            .as_ref()
            .map(|(_, item)| item)
            .or_else(|| live_item(&state));
        let Some(target) = current
            .and_then(|item| neighbors(&state, item))
            .map(|(previous, next)| if forward { next } else { previous })
            .cloned()
        else {
            return;
        };
        state.live_guide.zap_digits.clear();
        show_zap(&state, "", &target.title);
        let timeout = if state.live_guide.zap_target.is_some() {
            CHANNEL_RELEASE_TIMEOUT_MS
        } else {
            FIRST_CHANNEL_REPEAT_MS
        };
        state.live_guide.zap_target = Some((forward, target));
        state.live_guide.zap_sequence = state.next_sequence();
        (state.live_guide.zap_sequence, timeout)
    };
    // Some remotes send channel keydown without a matching keyup.
    let app = app.clone();
    spawn_local(async move {
        io::delay(timeout).await;
        if app.borrow().live_guide.zap_sequence == sequence {
            release_channel(&app, forward);
        }
    });
}

pub(super) fn release_channel(app: &Shared, forward: bool) {
    let target = {
        let mut state = app.borrow_mut();
        let Some((_, target)) = state
            .live_guide
            .zap_target
            .take_if(|(direction, _)| *direction == forward)
        else {
            return;
        };
        hide_channel_zap(&mut state);
        if state.document.hidden()
            || state.live_guide.is_open()
            || state.playback.as_ref().is_none_or(|play| {
                play.panel_open() || play.item.kind != Kind::Live || play.item.id == target.id
            })
        {
            return;
        }
        target
    };
    player::start(app, target, false);
}

pub(super) fn cancel_channel(state: &mut App) {
    if state.live_guide.zap_target.is_some() {
        hide_channel_zap(state);
    }
}

fn show_zap(state: &App, digits: &str, title: &str) {
    state
        .element("channel-zap-number")
        .set_text_content(Some(digits));
    state
        .element("channel-zap-name")
        .set_text_content(Some(title));
    state
        .element("channel-zap")
        .unchecked_into::<HtmlElement>()
        .set_hidden(false);
}

fn channel_by_number(state: &App, number: usize) -> Option<&Item> {
    let active = live_item(state)?;
    state
        .model
        .get(&Kind::Live)
        .or_else(|| state.catalog_previews.get(&Kind::Live))?
        .live_channel_by_number(active, number, false, &state.settings.source)
}

fn hide_channel_zap(state: &mut App) {
    state.live_guide.zap_digits.clear();
    state.live_guide.zap_target = None;
    state.live_guide.zap_sequence = 0;
    state
        .element("channel-zap")
        .unchecked_into::<HtmlElement>()
        .set_hidden(true);
}

fn push_zap_digit(app: &Shared, digit: char) {
    let sequence = {
        let mut state = app.borrow_mut();
        if state.live_guide.zap_digits.len() >= MAX_ZAP_DIGITS {
            state.live_guide.zap_digits.clear();
        }
        state.live_guide.zap_digits.push(digit);
        state.live_guide.zap_sequence = state.next_sequence();
        let digits = state.live_guide.zap_digits.clone();
        let preview = digits
            .parse::<usize>()
            .ok()
            .and_then(|number| channel_by_number(&state, number))
            .map(|item| item.title.clone())
            .unwrap_or_else(|| tr("Zender niet gevonden").to_owned());
        show_zap(&state, &digits, &preview);
        state.live_guide.zap_sequence
    };
    let app = app.clone();
    spawn_local(async move {
        io::delay(CHANNEL_ZAP_DELAY_MS).await;
        if app.borrow().live_guide.zap_sequence == sequence {
            commit_zap(&app);
        }
    });
}

fn commit_zap(app: &Shared) {
    let (number, target, current_id) = {
        let mut state = app.borrow_mut();
        let digits = state.live_guide.zap_digits.clone();
        hide_channel_zap(&mut state);
        let Ok(number) = digits.parse::<usize>() else {
            return;
        };
        let current_id = live_item(&state).map(|item| item.id.clone());
        let target = channel_by_number(&state, number).cloned();
        (number, target, current_id)
    };
    if let Some(target) = target {
        if current_id.as_deref() != Some(target.id.as_str()) {
            player::start(app, target, false);
        }
    } else {
        app.borrow().player_note(&message(
            "Zender {number} niet gevonden",
            &[("number", &number.to_string())],
        ));
    }
}

pub fn clear(state: &mut App) {
    state.live_guide.reset();
    let _ = state.element("player").remove_attribute("data-guide-open");
    state
        .element("live-guide-modal")
        .unchecked_into::<HtmlElement>()
        .set_hidden(true);
    state
        .element("channel-zap")
        .unchecked_into::<HtmlElement>()
        .set_hidden(true);
}

pub(super) fn page_guide(app: &Shared, key: &str) -> bool {
    let state = app.borrow();
    let modal = state.live_guide.is_open();
    if !modal && (state.view != View::Guide || state.playback.is_some()) {
        return false;
    }
    let root = state.element(if modal {
        "live-guide-content"
    } else {
        "content"
    });
    let query = if modal {
        &state.live_guide.query
    } else {
        &state.query
    };
    let active = state.document.active_element();
    if state.live_guide.selected.is_some()
        || !query.trim().is_empty()
        || active.as_ref().is_some_and(|el| el.tag_name() == "INPUT")
    {
        return false;
    }
    if let Some(active) = active.as_ref().filter(|el| root.contains(Some(el))) {
        if active.matches(".guide-window").unwrap_or(false) {
            let step = match key {
                "ArrowLeft" => "prev",
                "ArrowRight" => "next",
                "ChannelUp" => "prev-day",
                "ChannelDown" => "next-day",
                "ArrowDown" => {
                    if let Ok(Some(channel)) = root.query_selector(".guide-channel") {
                        focus(&state.document, &channel);
                    }
                    return true;
                }
                _ => return false,
            };
            drop(state);
            dispatch(app, "live-guide-time", step);
            return true;
        }
        if key == "ArrowLeft"
            && active.matches(".guide-channel").unwrap_or(false)
            && let Ok(Some(clock)) = root.query_selector(".guide-window")
        {
            focus(&state.document, &clock);
            return true;
        }
    }
    let page_key = matches!(key, "ChannelUp" | "ChannelDown");
    let forward = matches!(key, "ChannelDown" | "ArrowRight" | "ArrowDown");
    let quick = state.live_guide.panel == Some(Panel::Quick);
    let channels = if quick {
        ".quick-channel"
    } else {
        ".guide-channel"
    };
    let mut column = None;
    let mut programme = false;
    if !page_key {
        let Some(active) = active.filter(|el| root.contains(Some(el))) else {
            return false;
        };
        if quick && active.matches(channels).unwrap_or(false) {
            if matches!(key, "ArrowLeft" | "ArrowRight") {
                let next = if forward {
                    active.next_element_sibling()
                } else {
                    active.previous_element_sibling()
                };
                if let Some(next) = next {
                    focus(&state.document, &next);
                    return true;
                }
            } else {
                let rect = active.get_bounding_client_rect();
                if ui::edge_card(&root, channels, !forward, None)
                    .is_some_and(|edge| edge.get_bounding_client_rect().top() != rect.top())
                {
                    return false;
                }
                column = Some(rect.left() + rect.width() / 2.);
            }
        } else if !quick && matches!(key, "ArrowUp" | "ArrowDown") {
            let Ok(Some(row)) = active.closest(".guide-row") else {
                return false;
            };
            let neighbor = if forward {
                row.next_element_sibling()
            } else {
                row.previous_element_sibling()
            };
            if neighbor.is_some_and(|el| !el.matches(".guide-hours").unwrap_or(false)) {
                return false;
            }
            programme = active.matches(".guide-programme").unwrap_or(false);
            if programme {
                let rect = active.get_bounding_client_rect();
                column = Some(rect.left() + rect.width() / 2.);
            }
        } else {
            return false;
        }
    }
    let guide = &state.live_guide;
    let has_more = if forward {
        state.model.get(&Kind::Live).is_some_and(|catalog| {
            (guide.page + 1) * guide.page_size() < catalog.guide_channels().len()
        })
    } else {
        guide.page > 0
    };
    if !has_more {
        return key != "ArrowUp";
    }
    let page = if forward {
        guide.page + 1
    } else {
        guide.page - 1
    };
    drop(state);
    app.borrow_mut().live_guide.page = page;
    super::load_visible_live_programmes(app);
    redraw(app);
    let first = page_key || forward;
    if let Some(channel) = ui::edge_card(&root, channels, first, column) {
        let target = if programme {
            channel
                .parent_element()
                .and_then(|row| ui::edge_card(&row, ".guide-programme", true, column))
        } else {
            None
        };
        focus(&app.borrow().document, &target.unwrap_or(channel));
    }
    true
}

pub fn handle_key(app: &Shared, key: &str) -> bool {
    if matches!(
        key,
        "ChannelUp" | "ChannelDown" | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight"
    ) && page_guide(app, key)
    {
        return true;
    }
    let is_digit = key.len() == 1 && key.as_bytes()[0].is_ascii_digit();
    if !is_digit
        && !matches!(
            key,
            "Enter"
                | "ArrowUp"
                | "ArrowDown"
                | "ArrowLeft"
                | "ArrowRight"
                | "ChannelUp"
                | "ChannelDown"
        )
    {
        return false;
    }
    let (controls_hidden, has_zap_digits) = {
        let state = app.borrow();
        if live_item(&state).is_none()
            || state.live_guide.is_open()
            || state
                .playback
                .as_ref()
                .is_some_and(|play| play.panel_open())
        {
            return false;
        }
        let controls_hidden = state
            .element("player")
            .get_attribute("data-controls")
            .as_deref()
            == Some("false");
        (controls_hidden, !state.live_guide.zap_digits.is_empty())
    };
    if key == "0" && !has_zap_digits {
        dispatch(app, "previous-live", "");
        return true;
    }
    if is_digit {
        if let Some(digit) = key.chars().next() {
            push_zap_digit(app, digit);
        }
        return true;
    }
    if key == "Enter" && has_zap_digits {
        commit_zap(app);
        return true;
    }
    match key {
        "ChannelUp" | "ChannelDown" => {
            zap(app, key == "ChannelUp");
            true
        }
        "ArrowUp" => {
            open(app, Panel::Quick);
            true
        }
        "ArrowDown" | "ArrowLeft" | "ArrowRight" if controls_hidden => player::show_controls(app),
        _ => false,
    }
}

pub fn set_query(app: &Shared, query: String) {
    {
        let mut state = app.borrow_mut();
        if !state.live_guide.is_open() {
            return;
        }
        state.live_guide.query = query;
        state.live_guide.selected = None;
        state.live_guide.page = 0;
    }
    render_modal_results(app);
}

pub fn dispatch(app: &Shared, command: &str, value: &str) {
    match command {
        "live-guide-quick" => open(app, Panel::Quick),
        "live-guide-full" => open(app, Panel::Timeline),
        "live-guide-close" => close(app),
        "live-guide-refresh" => {
            load_catalog(app, Kind::Live, true);
            load_guide(app, true);
        }
        "live-guide-tune" => {
            let item = channel(&app.borrow(), value);
            if let Some(item) = item {
                if live_item(&app.borrow()).is_some_and(|active| active.id == item.id) {
                    close(app);
                } else {
                    player::start(app, item, false);
                }
            }
        }
        "live-guide-archive" => start_archive(app),
        "previous-live" => {
            let item = previous_channel(&app.borrow()).cloned();
            if let Some(item) = item {
                player::start(app, item, false);
            }
        }
        "live-guide-programme" => {
            let selected = value
                .rsplit_once(':')
                .and_then(|(id, time)| Some((id.to_owned(), time.parse().ok()?)));
            if selected.is_some() {
                app.borrow_mut().live_guide.selected = selected;
                redraw(app);
                let state = app.borrow();
                let root = state.element(if state.live_guide.is_open() {
                    "live-guide-content"
                } else {
                    "content"
                });
                if let Ok(Some(button)) =
                    root.query_selector(".guide-detail [data-cmd='live-guide-archive'], .guide-detail [data-cmd='live-guide-detail-back']")
                {
                    focus(&state.document, &button);
                }
            }
        }
        "live-guide-detail-back" => {
            let previous = app.borrow_mut().live_guide.selected.take();
            redraw(app);
            if let Some((id, start)) = previous {
                let state = app.borrow();
                let root = state.element(if state.live_guide.is_open() {
                    "live-guide-content"
                } else {
                    "content"
                });
                focus_command(
                    &state,
                    &root,
                    "live-guide-programme",
                    &format!("{id}:{start}"),
                );
            }
        }
        "live-guide-time" => {
            {
                let mut state = app.borrow_mut();
                let guide = &mut state.live_guide;
                let offset = match value {
                    "prev" => -WINDOW,
                    "next" => WINDOW,
                    "prev-day" => -86_400,
                    "next-day" => 86_400,
                    _ => 0,
                };
                guide.start = (offset != 0).then(|| {
                    (guide.from() + offset).clamp(
                        window_now() - sources::GUIDE_DAYS * 86_400,
                        window_now() + sources::GUIDE_DAYS * 86_400 - WINDOW,
                    )
                });
                guide.selected = None;
            }
            redraw(app);
        }
        _ => {}
    }
}

pub fn back(app: &Shared) -> bool {
    if !app.borrow().live_guide.zap_digits.is_empty() {
        hide_channel_zap(&mut app.borrow_mut());
        return true;
    }
    let selector = {
        let state = app.borrow();
        (state.live_guide.is_open() || (state.view == View::Guide && state.playback.is_none()))
            && state.live_guide.selected.is_some()
    };
    if selector {
        dispatch(app, "live-guide-detail-back", "");
        return true;
    }
    if app.borrow().live_guide.is_open() {
        close(app);
        return true;
    }
    false
}

fn can_replay(item: &Item, programme: &Programme, now: i64) -> bool {
    item.archive.as_ref().is_some_and(|archive| {
        archive.available(programme.start_unix, programme.stop_unix, now)
            && (matches!(archive, crate::catalog::Archive::Xtream { .. })
                || archive.template_url(item, programme, now).is_some())
    })
}

fn archive_notice(state: &App, message: &str) {
    let root = state.element(if state.live_guide.is_open() {
        "live-guide-content"
    } else {
        "content"
    });
    if let Ok(Some(status)) = root.query_selector(".archive-notice") {
        status.set_text_content(Some(message));
    }
}

fn start_archive(app: &Shared) {
    let (item, programme, source, revision, request, selection) = {
        let mut state = app.borrow_mut();
        let Some(selection) = state.live_guide.selected.clone() else {
            return;
        };
        let Some(item) = channel(&state, &selection.0) else {
            return;
        };
        let Some(programme) = schedule(&state, &item)
            .iter()
            .find(|entry| entry.start_unix == selection.1 && can_replay(&item, entry, io::now()))
            .cloned()
        else {
            return;
        };
        archive_notice(&state, tr("Afspelen…"));
        let request = state.next_sequence();
        (
            item,
            programme,
            state.settings.source.clone(),
            state.revision,
            request,
            selection,
        )
    };
    let app = app.clone();
    spawn_local(async move {
        let urls = sources::archive_urls(&source, &item, &programme).await;
        {
            let state = app.borrow();
            if state.revision != revision
                || state.sequence != request
                || state.live_guide.selected.as_ref() != Some(&selection)
            {
                return;
            }
        }
        match urls {
            Ok(urls) => player::start_archive(&app, item, programme.name(), urls),
            Err(error) => archive_notice(&app.borrow(), &error),
        }
    });
}

fn open(app: &Shared, panel: Panel) {
    {
        let mut state = app.borrow_mut();
        let Some(item) = live_item(&state) else {
            return;
        };
        let page_size = if panel == Panel::Quick {
            QUICK_CHANNELS
        } else {
            GUIDE_CHANNELS
        };
        let index = channels(&state)
            .position(|channel| channel.id == item.id)
            .unwrap_or(0);
        hide_channel_zap(&mut state);
        state.live_guide = State {
            panel: Some(panel),
            page: index / page_size,
            ..State::default()
        };
        let _ = state.element("player").set_attribute("data-guide-open", "");
        state
            .element("live-guide-modal")
            .unchecked_into::<HtmlElement>()
            .set_hidden(false);
        state
            .element("live-guide-search")
            .unchecked_into::<HtmlInputElement>()
            .set_value("");
        state
            .element("live-guide-search")
            .unchecked_into::<HtmlInputElement>()
            .set_hidden(panel == Panel::Quick);
        state
            .element("live-guide-heading")
            .set_text_content(Some(if panel == Panel::Quick {
                tr("Snelle gids")
            } else {
                tr("Programmagids")
            }));
        state
            .element("live-guide-switch")
            .set_text_content(Some(if panel == Panel::Quick {
                tr("Hele gids")
            } else {
                tr("Snelle gids")
            }));
        let _ = state.element("live-guide-switch").set_attribute(
            "data-cmd",
            if panel == Panel::Quick {
                "live-guide-full"
            } else {
                "live-guide-quick"
            },
        );
    }
    load_catalog(app, Kind::Live, false);
    super::load_visible_live_programmes(app);
    if panel == Panel::Timeline {
        load_guide(app, false);
    }
    render_modal_results(app);
    let state = app.borrow();
    let root = state.element("live-guide-content");
    if let Some(item) = live_item(&state)
        && focus_command(&state, &root, "live-guide-tune", &item.id)
    {
        return;
    }
    focus(&state.document, &state.element("live-guide-close"));
}

fn close(app: &Shared) {
    let failed = {
        let mut state = app.borrow_mut();
        if !state.live_guide.is_open() {
            return;
        }
        clear(&mut state);
        let failed = state
            .playback
            .as_ref()
            .is_some_and(|play| play.stream_failed);
        if !failed {
            player::hide_controls(&state);
        }
        failed
    };
    if failed {
        player::show_controls(app);
    }
    super::load_visible_live_programmes(app);
}

fn redraw(app: &Shared) {
    if app.borrow().live_guide.is_open() {
        render_modal_results(app);
    } else {
        ui::render_content(app);
    }
}

fn focus_command(state: &App, root: &Element, expected_cmd: &str, expected_value: &str) -> bool {
    let Ok(buttons) = root.query_selector_all("button[data-cmd]") else {
        return false;
    };
    for i in 0..buttons.length() {
        let Some(button) = buttons
            .item(i)
            .and_then(|node| node.dyn_into::<Element>().ok())
        else {
            continue;
        };
        if button.get_attribute("data-cmd").as_deref() == Some(expected_cmd)
            && button.get_attribute("data-value").as_deref() == Some(expected_value)
        {
            focus(&state.document, &button);
            return true;
        }
    }
    false
}

pub fn refresh(app: &Shared) {
    {
        let state = app.borrow();
        update_last_channel_action(&state);
        render_now(&state);
    }
    if app.borrow().live_guide.is_open() {
        render_modal_results(app);
    }
}

pub fn render_now(state: &App) {
    let root = state.element("live-now");
    let Some(item) = live_item(state) else {
        root.unchecked_into::<HtmlElement>().set_hidden(true);
        return;
    };
    root.clone()
        .unchecked_into::<HtmlElement>()
        .set_hidden(false);
    root.set_text_content(None);
    let now = io::now();
    let (current, next) = programmes_for(state, &item.id, &item.epg_id, now);
    let title = state.node(&root, "div", "live-current-channel", "");
    state.node(&title, "span", "live-indicator", "LIVE");
    state.node(&title, "strong", "", &item.title);
    if current.is_none() && next.is_none() {
        let hint = if state.guide.is_none() && !state.guide_pending && state.guide_error.is_none() {
            tr("Programma-informatie via Snelle gids.")
        } else {
            epg_message(state)
        };
        state.node(&root, "p", "live-epg-hint", hint);
        return;
    }
    let pair = state.node(&root, "div", "live-programmes", "");
    if let Some(programme) = current {
        let tile = programme_summary(state, &pair, tr("Nu"), programme);
        progress(state, &tile, programme, now);
    } else {
        state.node(
            &pair,
            "p",
            "live-programme-card muted",
            tr("Geen lopend programma in de gids."),
        );
    }
    if let Some(programme) = next {
        programme_summary(state, &pair, tr("Straks"), programme);
    }
}

fn programme_summary(
    state: &App,
    parent: &Element,
    caption: &str,
    programme: &Programme,
) -> Element {
    let card = state.node(parent, "div", "live-programme-card", "");
    let range = format!(
        "{caption} · {}–{}",
        time(programme.start_unix),
        time(programme.stop_unix)
    );
    state.node(&card, "span", "live-programme-time", &range);
    state.node(&card, "strong", "", programme.name());
    card
}

pub(super) fn progress_track(state: &App, parent: &Element) -> Element {
    let track = state.node(parent, "span", "live-progress", "");
    let _ = track.set_attribute("role", "progressbar");
    let _ = track.set_attribute("aria-label", tr("Voortgang programma"));
    state.node(&track, "span", "", "");
    track
}

pub(super) fn update_progress(track: &Element, programme: Option<&Programme>, now: i64) {
    let hidden = programme.is_none();
    if track.has_attribute("hidden") != hidden
        && let Some(track) = track.dyn_ref::<HtmlElement>()
    {
        track.set_hidden(hidden);
    }
    let Some(programme) = programme else { return };
    let length = programme
        .stop_unix
        .saturating_sub(programme.start_unix)
        .max(1) as f64;
    let passed = now.saturating_sub(programme.start_unix);
    set_progress_fraction(track, passed as f64 / length);
}

pub(super) fn set_progress_fraction(track: &Element, fraction: f64) {
    let percent = (fraction * 100.).clamp(0., 100.);
    let _ = track.set_attribute("aria-valuenow", &format!("{percent:.0}"));
    if let Some(fill) = track.first_element_child() {
        let _ = fill.set_attribute("style", &format!("width:{percent:.2}%"));
    }
}

fn progress(state: &App, parent: &Element, programme: &Programme, now: i64) {
    let track = progress_track(state, parent);
    update_progress(&track, Some(programme), now);
    if parent.class_name() == "live-programme-card" {
        let left = ((programme.stop_unix - now).max(0) + 59) / 60;
        state.node(
            parent,
            "span",
            "live-programme-time",
            &message("Nog {minutes} min", &[("minutes", &left.to_string())]),
        );
    }
}

fn epg_message(state: &App) -> &str {
    if state.guide_pending || state.live_programmes_pending.is_some() {
        tr("Programma-informatie ophalen…")
    } else {
        tr("Geen programma-informatie beschikbaar.")
    }
}

fn render_modal_results(app: &Shared) {
    let state = app.borrow();
    let root = state.element("live-guide-content");
    let key = state
        .document
        .active_element()
        .filter(|element| root.contains(Some(element)))
        .and_then(|element| ui::focus_identity(&element));
    super::poster::discard_under(&root);
    root.set_text_content(None);
    if state.live_guide.panel == Some(Panel::Quick) {
        render_quick(&state, &root);
    } else {
        render_timeline(&state, &root);
    }
    if let Some((cmd, value)) = key
        && !focus_command(&state, &root, &cmd, &value)
        && let Ok(Some(next)) = root.query_selector(
            "button[data-cmd='live-guide-tune'], button[data-cmd='live-guide-programme']",
        )
    {
        focus(&state.document, &next);
    }
}

pub fn render_guide(state: &App, parent: &Element) {
    let header = state.header(parent, tr("Programmagids"), "");
    if !state.settings.source.configured() {
        state.button(&header, tr("Bron instellen"), "view", "settings", "primary");
        return;
    }
    state.button(&header, tr("Verversen"), "live-guide-refresh", "", "");
    if let Some(error) = &state.guide_error {
        state.placeholder(parent, error);
    }
    render_timeline(state, parent);
}

fn guide_channels<'a>(
    state: &'a App,
    parent: &Element,
) -> Option<impl ExactSizeIterator<Item = &'a Item>> {
    let channels = state
        .model
        .get(&Kind::Live)
        .map(|catalog| catalog.guide_channels())
        .filter(|items| items.len() > 0);
    if channels.is_none() {
        state.placeholder(
            parent,
            if state.pending.contains(&Kind::Live) {
                tr("Zenders laden…")
            } else {
                tr("Geen zenders beschikbaar.")
            },
        );
    }
    channels
}

fn render_quick(state: &App, parent: &Element) {
    let Some(channels) = guide_channels(state, parent) else {
        return;
    };
    let count = channels.len();
    let offset = state.live_guide.page * QUICK_CHANNELS;
    let tiles = state.node(parent, "div", "quick-channel-grid", "");
    let now = io::now();
    for item in channels.skip(offset).take(QUICK_CHANNELS) {
        let tile = tune_tile(state, &tiles, item, "quick-channel");
        let (current, next) = programmes_for(state, &item.id, &item.epg_id, now);
        if let Some(current) = current {
            state.node(&tile, "strong", "quick-programme-title", current.name());
            progress(state, &tile, current, now);
        } else {
            let message = if state.guide.is_none()
                && !state.guide_pending
                && !state.settings.source.playlist.is_empty()
            {
                tr("Programma-informatie via Hele gids.")
            } else {
                epg_message(state)
            };
            state.node(&tile, "span", "live-programme-time", message);
        }
        if let Some(next) = next {
            state.node(
                &tile,
                "span",
                "live-programme-time quick-next",
                &format!("{} · {}", time(next.start_unix), next.name()),
            );
        }
    }
    pages(state, parent, count);
}

fn tune_tile(state: &App, parent: &Element, item: &Item, class: &str) -> Element {
    let button = state.button(parent, "", "live-guide-tune", &item.id, class);
    let top = state.node(&button, "span", "guide-channel-heading", "");
    state.node(&top, "strong", "guide-channel-name", &item.title);
    if live_item(state).is_some_and(|active| active.id == item.id) {
        let _ = button.set_attribute("aria-current", "true");
    }
    button
}

fn render_timeline(state: &App, parent: &Element) {
    if let Some((id, start)) = &state.live_guide.selected {
        programme_detail(state, parent, id, *start);
    }
    let Some(channels) = guide_channels(state, parent) else {
        return;
    };
    let total = channels.len();
    let query = if state.live_guide.is_open() {
        &state.live_guide.query
    } else {
        &state.query
    };
    if !query.trim().is_empty() {
        programme_search(state, parent, query);
        return;
    }
    let start = state.live_guide.from();
    let end = start + WINDOW;
    let bar = state.node(parent, "div", "guide-toolbar", "");
    let clock = state.button(&bar, "", "live-guide-time", "now", "guide-window");
    for (prev, label, next) in [
        ("prev-day", day(start), "next-day"),
        ("prev", format!("{}–{}", time(start), time(end)), "next"),
    ] {
        let field = state.node(&clock, "span", "guide-window-field", "");
        let arrow = |value: &str| {
            let step = state.node(&field, "span", "guide-step", "");
            let _ = step.set_attribute("aria-hidden", "true");
            let _ = step.set_attribute("data-cmd", "live-guide-time");
            let _ = step.set_attribute("data-value", value);
        };
        arrow(prev);
        state.node(&field, "span", "live-programme-time", &label);
        arrow(next);
    }
    state.node(&clock, "span", "guide-now", &format!("OK · {}", tr("Nu")));
    let timeline = state.node(parent, "section", "programme-timeline", "");
    let heading = state.node(&timeline, "div", "guide-row guide-hours", "");
    state.node(&heading, "span", "", tr("Zender"));
    let ruler = state.node(&heading, "div", "guide-ruler", "");
    for timestamp in (start..end).step_by(TIME_STEP as usize) {
        state.node(&ruler, "time", "", &time(timestamp));
    }
    let now = io::now();
    let count = state.live_guide.page_size();
    for item in channels.skip(state.live_guide.page * count).take(count) {
        let row = state.node(&timeline, "div", "guide-row", "");
        tune_tile(state, &row, item, "guide-channel");
        let grid = state.node(&row, "div", "guide-track", "");
        let programmes = schedule(state, item);
        let mut visible = false;
        let first = programmes.partition_point(|entry| entry.start_unix < start - 43_200);
        for programme in programmes[first..]
            .iter()
            .take_while(|entry| entry.start_unix < end)
        {
            let Some((left, width)) = overlap(programme, start..end) else {
                continue;
            };
            visible = true;
            let tile = programme_tile(state, &grid, item, programme, "guide-programme");
            let _ = tile.set_attribute(
                "style",
                &format!("left:{:.3}%;width:{:.3}%", left * 100., width * 100.),
            );
            if (programme.start_unix..programme.stop_unix).contains(&now) {
                let _ = tile.set_attribute("aria-current", "time");
            }
        }
        if !visible {
            state.node(&grid, "p", "guide-missing", epg_message(state));
        }
        if (start..end).contains(&now) {
            let mark = state.node(&grid, "span", "guide-now-marker", "");
            let _ = mark.set_attribute(
                "style",
                &format!("left:{:.3}%", (now - start) as f64 / WINDOW as f64 * 100.),
            );
        }
    }
    pages(state, parent, total);
}

fn programme_tile(
    state: &App,
    parent: &Element,
    item: &Item,
    programme: &Programme,
    class: &str,
) -> Element {
    let key = format!("{}:{}", item.id, programme.start_unix);
    let button = state.button(parent, "", "live-guide-programme", &key, class);
    state.node(
        &button,
        "span",
        "live-programme-time",
        &format!(
            "{}–{}",
            time(programme.start_unix),
            time(programme.stop_unix)
        ),
    );
    state.node(&button, "strong", "", programme.name());
    if can_replay(item, programme, io::now()) {
        let _ = button.set_attribute("data-replay", "");
        let label = format!("{} · {}", programme.name(), tr("Terugkijken"));
        let _ = button.set_attribute("aria-label", &label);
    }
    button
}

fn programme_matches<'a>(
    state: &'a App,
    channels: impl Iterator<Item = &'a Item>,
    query: &str,
    limit: usize,
) -> Vec<(&'a Item, &'a Programme)> {
    let query = fold(query);
    if query.is_empty() {
        return Vec::new();
    }
    let words: Vec<_> = query.split_whitespace().collect();
    let now = io::now();
    let mut hits = Vec::new();
    for item in channels {
        for programme in schedule(state, item)
            .iter()
            .filter(|entry| entry.stop_unix > now || can_replay(item, entry, now))
        {
            let label = fold(programme.name());
            if words.iter().all(|word| label.contains(word)) {
                hits.push((item, programme));
                if hits.len() == limit {
                    return hits;
                }
            }
        }
    }
    hits
}

pub(super) fn programme_preview(state: &App, parent: &Element, limit: usize) {
    let hits = programme_matches(state, channels(state), &state.query, limit);
    if hits.is_empty() {
        let message = if state.guide_pending || state.pending.contains(&Kind::Live) {
            tr("Programma’s laden…")
        } else if let Some(error) = &state.guide_error {
            error.as_str()
        } else if state.query.trim().is_empty() {
            tr("Programma zoeken")
        } else {
            tr("Geen programma's gevonden.")
        };
        state.node(parent, "p", "muted", message);
    }
    for (item, programme) in hits {
        let key = format!("{}:{}", item.id, programme.start_unix);
        let meta = format!(
            "{} · {} · {}",
            item.title,
            day(programme.start_unix),
            time(programme.start_unix)
        );
        super::search_keyboard::preview_item(state, parent, &key, programme.name(), &meta);
    }
}

fn programme_search(state: &App, parent: &Element, query: &str) {
    let hits = programme_matches(state, channels(state), query, 60);
    if hits.is_empty() {
        state.placeholder(
            parent,
            if state.guide_pending {
                tr("Programma’s laden…")
            } else {
                tr("Geen programma's gevonden.")
            },
        );
        return;
    }
    let results = state.node(parent, "div", "guide-search-grid", "");
    for (item, programme) in hits {
        let tile = programme_tile(state, &results, item, programme, "guide-result-tile");
        state.node(
            &tile,
            "span",
            "live-programme-time",
            &format!("{} · {}", day(programme.start_unix), item.title),
        );
    }
}

fn programme_detail(state: &App, parent: &Element, id: &str, start: i64) {
    let Some(item) = channel(state, id) else {
        return;
    };
    let Some(programme) = schedule(state, &item)
        .iter()
        .find(|entry| entry.start_unix == start)
    else {
        return;
    };
    let card = state.node(parent, "article", "guide-detail", "");
    let info = state.node(&card, "div", "", "");
    state.node(
        &info,
        "span",
        "live-programme-time",
        &format!(
            "{} · {}–{}",
            item.title,
            time(start),
            time(programme.stop_unix)
        ),
    );
    state.node(&info, "h2", "", programme.name());
    if let Some(description) = programme.description.first() {
        state.node(&info, "p", "", description);
    }
    let actions = state.node(&card, "div", "actions", "");
    if can_replay(&item, programme, io::now()) {
        state.button(
            &actions,
            tr("Terugkijken"),
            "live-guide-archive",
            "",
            "primary",
        );
        let status = state.node(&card, "p", "notice archive-notice", "");
        let _ = status.set_attribute("role", "status");
    }
    state.button(&actions, tr("Kijk live"), "live-guide-tune", id, "primary");
    state.button(&actions, tr("Terug"), "live-guide-detail-back", "", "");
}

fn pages(state: &App, parent: &Element, count: usize) {
    let per_page = state.live_guide.page_size();
    if count <= per_page {
        return;
    }
    let bar = state.node(parent, "div", "pagination guide-pagination", "");
    state.node(
        &bar,
        "span",
        "live-programme-time",
        &message(
            "{page} van {total}",
            &[
                ("page", &(state.live_guide.page + 1).to_string()),
                ("total", &count.div_ceil(per_page).to_string()),
            ],
        ),
    );
}
