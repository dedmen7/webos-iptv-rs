use super::{
    App, Item, Kind, Programme, Shared, View, channel, day, focus, io, player, spawn_local, time,
    tr, ui,
};
use crate::catalog::{
    Catalog,
    channels::{Layout, Metadata},
    http_url,
};
use crate::web::{live_preview, load_visible_live_programmes};
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlInputElement, KeyboardEvent};

const PAGE: usize = 8;
const RECENT: usize = 12;

#[derive(Clone, Deserialize, Serialize)]
struct Reminder {
    id: String,
    title: String,
    start: i64,
    stop: i64,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub(in crate::web) struct Prefs {
    revision: u64,
    layout: Layout,
    recent: Vec<String>,
    reminders: Vec<Reminder>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    habits: Vec<Habit>,
}

fn prefs(state: &App) -> Option<&Prefs> {
    state.library.channels.get(&state.source_key)
}

fn prefs_mut(state: &mut App) -> &mut Prefs {
    state
        .library
        .channels
        .entry(state.source_key.clone())
        .or_default()
}

pub(in crate::web) fn revision(state: &App) -> u64 {
    prefs(state).map_or(0, |p| p.revision)
}

pub(in crate::web) fn preferred(state: &App, id: &str) -> bool {
    prefs(state).is_some_and(|p| p.layout.preferred.contains(id))
}

pub(in crate::web) fn arrange(state: &App, catalog: &mut Catalog) {
    if let Some(p) = prefs(state).filter(|p| p.revision != 0) {
        catalog.apply_channels(state.live_groups(), &p.layout);
    } else if let Some(groups) = state.live_groups() {
        catalog.apply_live_groups(groups);
    }
}

pub(super) fn record(state: &mut App, item: &Item) {
    let recent = &mut prefs_mut(state).recent;
    recent.retain(|id| id != &item.id);
    recent.insert(0, item.id.clone());
    recent.truncate(RECENT);
}

pub(super) fn reminder_active(state: &App, id: &str, start: i64) -> bool {
    prefs(state).is_some_and(|p| p.reminders.iter().any(|r| r.id == id && r.start == start))
}

pub(super) fn toggle_reminder(state: &mut App, id: &str, programme: &Programme) {
    let reminders = &mut prefs_mut(state).reminders;
    let now = io::now();
    if let Some(index) = reminders
        .iter()
        .position(|r| r.id == id && r.start == programme.start_unix)
    {
        reminders.remove(index);
    } else if programme.start_unix > now {
        reminders.push(Reminder {
            id: id.into(),
            title: programme.name().chars().take(180).collect(),
            start: programme.start_unix,
            stop: programme.stop_unix,
        });
        reminders.sort_by_key(|r| r.start);
    }
    state.persist_progress();
}

impl Reminder {
    fn key(&self) -> String {
        format!("{}:{}", self.id, self.start)
    }
}

fn remove_reminder(state: &mut App, index: usize) -> Option<(String, String)> {
    let visible = state
        .channel_panel
        .as_ref()
        .is_some_and(|panel| panel.tab == Tab::Alerts && matches!(panel.mode, Mode::Browse));
    let focused = state
        .document
        .active_element()
        .as_ref()
        .and_then(ui::focus_identity);
    let list = &mut prefs_mut(state).reminders;
    list.remove(index);
    let last = list.len().saturating_sub(1);
    let mut position = None;
    let target = match focused {
        Some((cmd, key)) if cmd == "manage-remove" && !list.is_empty() => {
            let next = list
                .iter()
                .position(|r| r.key() == key)
                .unwrap_or(index.min(last));
            position = Some(next / PAGE);
            (cmd, list[next].key())
        }
        Some(focus) if focus.0 != "manage-remove" => focus,
        _ => ("manage-tab".into(), "alerts".into()),
    };
    state.persist_progress();
    if !visible {
        return None;
    }
    let panel = state.channel_panel.as_mut()?;
    panel.page = position.unwrap_or(panel.page).min(last / PAGE);
    Some(target)
}

pub(in crate::web) fn reminders(app: &Shared) {
    let owner = std::rc::Rc::downgrade(app);
    spawn_local(async move {
        loop {
            let wait = {
                let Some(app) = owner.upgrade() else { return };
                let mut state = app.borrow_mut();
                let now = io::now();
                match prefs(&state).and_then(|p| p.reminders.first()) {
                    None => 5000,
                    Some(r) if r.start > now => (r.start - now).min(5) as i32 * 1000,
                    Some(_)
                        if state.document.hidden()
                            || state.viewer_screen.is_some()
                            || state.family.locked =>
                    {
                        5000
                    }
                    Some(reminder) => {
                        let reminder = reminder.clone();
                        let target = remove_reminder(&mut state, 0);
                        let wait = if reminder.stop > now
                            && now - reminder.start < 120
                            && let Some(root) = state.document.body()
                        {
                            let name = channel(&state, &reminder.id)
                                .map(|row| row.title)
                                .unwrap_or_default();
                            let toast = state.node(
                                &root,
                                "aside",
                                "channel-alert",
                                &format!("{} · {}  {}", time(reminder.start), name, reminder.title),
                            );
                            let _ = toast.set_attribute("role", "status");
                            spawn_local(async move {
                                io::delay(8000).await;
                                toast.remove();
                            });
                            8100
                        } else {
                            200
                        };
                        drop(state);
                        if let Some((cmd, key)) = target {
                            render(&app, Some((&cmd, key)));
                        }
                        wait
                    }
                }
            };
            io::delay(wait).await;
        }
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    All,
    Recent,
    Usual,
    Hidden,
    Alerts,
}

#[derive(Clone)]
enum Mode {
    Browse,
    Edit(String),
    Quality(String),
    Fields(String),
}

pub(in crate::web) struct Panel {
    origin: Option<(String, String)>,
    tab: Tab,
    page: usize,
    mode: Mode,
    shortcut: bool,
}

impl Panel {
    fn current(&self) -> Option<&str> {
        match &self.mode {
            Mode::Edit(id) | Mode::Fields(id) | Mode::Quality(id) => Some(id),
            Mode::Browse => None,
        }
    }
}

pub(in crate::web) fn edit_focused(app: &Shared) -> bool {
    let id = {
        let state = app.borrow();
        let Some(active) = state.document.active_element() else {
            return false;
        };
        let Some(value) = active.get_attribute("data-value") else {
            return false;
        };
        if active.matches(".live-results .result-row").unwrap_or(false) {
            value.strip_prefix("Live:").map(str::to_owned)
        } else if active.matches(".guide-channel").unwrap_or(false) {
            Some(value)
        } else {
            None
        }
    };
    id.is_some_and(|id| open(app, Some(id)))
}

pub(super) fn open(app: &Shared, id: Option<String>) -> bool {
    let mut state = app.borrow_mut();
    if state.channel_panel.is_some()
        || state.playback.is_some()
        || state.family.locked
        || !matches!(state.view, View::Live | View::Guide)
        || state.viewer_screen.is_some()
        || state.detail.is_some()
    {
        return false;
    }
    let Some(body) = state.document.body() else {
        return false;
    };
    let root = state.node(&body, "div", "channel-shade", "");
    root.set_id("channel-tools");
    let _ = root.set_attribute("role", "dialog");
    let _ = root.set_attribute("aria-modal", "true");
    let _ = root.set_attribute("aria-label", tr("Zenders"));
    state.channel_panel = Some(Panel {
        origin: state
            .document
            .active_element()
            .as_ref()
            .and_then(ui::focus_identity),
        tab: Tab::All,
        page: 0,
        shortcut: id.is_some(),
        mode: id.map_or(Mode::Browse, Mode::Edit),
    });
    drop(state);
    render(app, None);
    true
}

fn close(app: &Shared) {
    let Some(panel) = app.borrow_mut().channel_panel.take() else {
        return;
    };
    let state = app.borrow();
    state.element("channel-tools").remove();
    let content = state.element("content");
    if let Some(target) = panel
        .origin
        .and_then(|key| ui::find_control(&content, &key))
        .or_else(|| {
            content
                .query_selector(".result-row,.guide-channel,[data-cmd=live-tools]")
                .ok()
                .flatten()
        })
    {
        focus(&state.document, &target);
    } else {
        ui::focus_catalog(app)
    }
}

fn back(app: &Shared) {
    let mut state = app.borrow_mut();
    let Some(panel) = &mut state.channel_panel else {
        return;
    };
    let mut next = None;
    match &panel.mode {
        Mode::Quality(id) | Mode::Fields(id) => panel.mode = Mode::Edit(id.clone()),
        Mode::Edit(id) if !panel.shortcut => {
            next = Some(("manage-edit", id.clone()));
            panel.mode = Mode::Browse;
        }
        _ => {
            drop(state);
            close(app);
            return;
        }
    }
    drop(state);
    render(app, next);
}

fn rows(state: &App, tab: Tab) -> Vec<&Item> {
    let Some(catalog) = state.model.get(&Kind::Live) else {
        return vec![];
    };
    let p = prefs(state);
    match tab {
        Tab::All => catalog.guide_channels().collect(),
        Tab::Hidden => catalog
            .items
            .iter()
            .filter(|row| p.is_some_and(|p| p.layout.hidden.contains(&row.id)))
            .collect(),
        Tab::Recent => p
            .into_iter()
            .flat_map(|p| p.recent.iter().take(RECENT))
            .filter_map(|id| catalog.guide_channels().find(|row| row.id == *id))
            .collect(),
        Tab::Usual => {
            let scope = state.watch_source();
            let slot = js_sys::Date::new_0().get_hours() / 4;
            let mut rows: Vec<_> = p
                .into_iter()
                .flat_map(|p| &p.habits)
                .filter(|r| r.viewer == scope && r.slot == slot)
                .filter_map(|r| {
                    catalog
                        .guide_channels()
                        .find(|c| c.id == r.id)
                        .map(|item| (std::cmp::Reverse((r.count, r.last)), item))
                })
                .collect();
            rows.sort_by_key(|r| r.0);
            rows.into_iter().take(12).map(|(_, item)| item).collect()
        }
        Tab::Alerts => vec![],
    }
}

fn total(state: &App, tab: Tab) -> usize {
    match tab {
        Tab::All => state
            .model
            .get(&Kind::Live)
            .map_or(0, |catalog| catalog.guide_channels().len()),
        Tab::Alerts => prefs(state).map_or(0, |p| p.reminders.len()),
        _ => rows(state, tab).len(),
    }
}

fn list(state: &App, root: &Element, panel: &Panel) {
    let merge = prefs(state).is_some_and(|p| p.layout.merge);
    let grouping = state.button(
        root,
        tr("Dubbele zenders bundelen"),
        "manage-merge",
        "",
        "channel-switch",
    );
    let _ = grouping.set_attribute("aria-pressed", if merge { "true" } else { "false" });
    state.node(
        &grouping,
        "span",
        "",
        if merge { tr("Aan") } else { tr("Uit") },
    );
    let tabs = state.node(root, "div", "channel-tabs", "");
    for (tab, label, value) in [
        (Tab::All, tr("Alles"), "all"),
        (Tab::Recent, tr("Recent bekeken"), "recent"),
        (Tab::Usual, tr("Rond deze tijd"), "usual"),
        (Tab::Hidden, tr("Verborgen"), "hidden"),
        (Tab::Alerts, tr("Herinneringen"), "alerts"),
    ] {
        let button = state.button(&tabs, label, "manage-tab", value, "");
        let _ = button.set_attribute(
            "aria-pressed",
            if panel.tab == tab { "true" } else { "false" },
        );
    }
    let count = total(state, panel.tab);
    if count == 0 {
        state.node(
            root,
            "p",
            "muted",
            if panel.tab == Tab::Alerts {
                tr("Nog geen herinneringen.")
            } else {
                tr("Geen zenders beschikbaar.")
            },
        );
        return;
    }
    let from = panel.page * PAGE;
    if panel.tab == Tab::Alerts {
        state.node(
            root,
            "p",
            "muted",
            tr("Meldingen verschijnen alleen als SIERUS open is."),
        );
        for r in prefs(state)
            .into_iter()
            .flat_map(|p| p.reminders.iter())
            .skip(from)
            .take(PAGE)
        {
            let title = format!("{} · {}  {}", day(r.start), time(r.start), r.title);
            let button = state.button(root, &title, "manage-remove", &r.key(), "channel-option");
            state.node(&button, "span", "", tr("Verwijderen"));
        }
    } else {
        let show = |row: &Item| {
            let play = matches!(panel.tab, Tab::Recent | Tab::Usual);
            let button = state.button(
                root,
                "",
                if play { "manage-play" } else { "manage-edit" },
                &row.id,
                "channel-option",
            );
            state.node(&button, "strong", "", &row.title);
            state.node(&button, "span", "", &row.category);
        };
        if let Some(catalog) = state
            .model
            .get(&Kind::Live)
            .filter(|_| panel.tab == Tab::All)
        {
            catalog
                .guide_channels()
                .skip(from)
                .take(PAGE)
                .for_each(show);
        } else {
            rows(state, panel.tab)
                .into_iter()
                .skip(from)
                .take(PAGE)
                .for_each(show);
        }
    }
    if count > PAGE {
        let pages = state.node(root, "div", "channel-paging", "");
        if from > 0 {
            state.button(&pages, tr("Vorige"), "manage-page", "prev", "");
        }
        state.node(
            &pages,
            "span",
            "",
            &format!("{} / {}", panel.page + 1, count.div_ceil(PAGE)),
        );
        if from + PAGE < count {
            state.button(&pages, tr("Volgende"), "manage-page", "next", "");
        }
    }
}

pub(super) fn refresh(app: &Shared) {
    let state = app.borrow();
    if state.channel_panel.is_some()
        && state.element("channel-tools").has_attribute("data-waiting")
        && (state.model.contains_key(&Kind::Live) || !state.pending.contains(&Kind::Live))
    {
        drop(state);
        render(app, None);
    }
}

fn render(app: &Shared, target: Option<(&str, String)>) {
    let state = app.borrow();
    let Some(panel) = &state.channel_panel else {
        return;
    };
    let root = state.element("channel-tools");
    root.set_text_content(None);
    let card = state.node(&root, "section", "channel-panel", "");
    let heading = state.node(&card, "div", "channel-heading", "");
    state.node(&heading, "h2", "", tr("Zenders"));
    let back = state.button(&heading, tr("Terug"), "manage-back", "", "");
    if !state.model.contains_key(&Kind::Live) {
        let _ = root.set_attribute("data-waiting", "");
        let message = if state.pending.contains(&Kind::Live) {
            tr("Zenders laden…")
        } else {
            tr("Geen zenders beschikbaar.")
        };
        state.node(&card, "p", "muted", message);
        focus(&state.document, &back);
        return;
    }
    let _ = root.remove_attribute("data-waiting");
    if let Some(id) = panel.current() {
        if let Some(row) = channel(&state, id) {
            state.node(&card, "h3", "", &row.title);
            editor(&state, &card, panel, &row);
        } else {
            state.node(&card, "p", "muted", tr("Zender niet gevonden"));
        }
    } else {
        list(&state, &card, panel);
    }
    let status = state.node(&card, "p", "notice", "");
    status.set_id("channel-notice");
    let _ = status.set_attribute("role", "status");
    let preferred = target.and_then(|(cmd, value)| ui::find_control(&card, &(cmd.into(), value)));
    let selected=preferred.or_else(||card.query_selector(".channel-tabs [aria-pressed=true],.channel-form input,.channel-option[aria-pressed=true],.channel-edit button").ok().flatten())
        .or_else(||card.query_selector("button").ok().flatten());
    if let Some(el) = selected {
        focus(&state.document, &el)
    }
}

fn editor(state: &App, root: &Element, panel: &Panel, item: &Item) {
    let p = prefs(state);
    let layout = p.map(|p| &p.layout);
    let hidden = layout.is_some_and(|l| l.hidden.contains(&item.id));
    if matches!(panel.mode, Mode::Fields(_)) {
        let form = state.node(root, "section", "channel-form", "");
        let meta = layout.and_then(|l| l.overrides.get(&item.id));
        for (id, label, value, example, max) in [
            (
                "channel-title",
                tr("Zendernaam"),
                meta.map(|m| &m.title),
                &item.title,
                "80",
            ),
            (
                "channel-guide",
                tr("Gids-ID"),
                meta.map(|m| &m.guide),
                &item.epg_id,
                "160",
            ),
            (
                "channel-logo",
                tr("Logo-URL"),
                meta.map(|m| &m.logo),
                &String::new(),
                "2048",
            ),
        ] {
            state.entry_field(&form, id, label, value.map_or("", String::as_str), "text");
            let input = state.element(id);
            let _ = input.set_attribute("placeholder", example);
            let _ = input.set_attribute("maxlength", max);
        }
        state.node(
            root,
            "p",
            "muted",
            tr("Laat velden leeg om de originele gegevens te gebruiken."),
        );
        state.button(root, tr("Opslaan"), "manage-save", "", "primary");
        return;
    }
    if matches!(panel.mode, Mode::Quality(_)) {
        let Some(catalog) = state.model.get(&Kind::Live) else {
            return;
        };
        let empty = std::collections::HashSet::new();
        let feeds = catalog.variants(
            &item.id,
            layout.map_or(&empty, |l| &l.hidden),
            state.live_groups(),
        );
        let auto = state.button(root, tr("Automatisch"), "manage-feed", "", "channel-option");
        let chosen = feeds
            .iter()
            .find(|row| preferred(state, &row.id))
            .map(|row| row.id.as_str());
        let _ = auto.set_attribute(
            "aria-pressed",
            if chosen.is_none() { "true" } else { "false" },
        );
        for row in &feeds {
            let option = state.button(root, &row.title, "manage-feed", &row.id, "channel-option");
            let _ = option.set_attribute(
                "aria-pressed",
                if Some(&*row.id) == chosen {
                    "true"
                } else {
                    "false"
                },
            );
            state.node(&option, "span", "", &row.category);
        }
        if feeds.len() < 2 {
            state.node(
                root,
                "p",
                "muted",
                tr("Geen andere versie met dezelfde zendernaam en gids."),
            );
        }
        return;
    }
    let actions = state.node(root, "div", "channel-edit", "");
    if !hidden {
        state.button(&actions, tr("Kijk live"), "manage-play", &item.id, "");
        if let Some(catalog) = state.model.get(&Kind::Live)
            && let Some(pos) = catalog.guide_channels().position(|row| row.id == item.id)
        {
            if pos > 0 {
                state.button(&actions, tr("Omhoog"), "manage-shift", "up", "");
            }
            if pos + 1 < catalog.guide_channels().len() {
                state.button(&actions, tr("Omlaag"), "manage-shift", "down", "");
            }
        }
        state.button(&actions, tr("Voorkeurskwaliteit"), "manage-quality", "", "");
    }
    state.button(&actions, tr("Naam, logo en gids"), "manage-fields", "", "");
    state.button(
        &actions,
        if hidden {
            tr("Weergeven")
        } else {
            tr("Verbergen")
        },
        "manage-hide",
        "",
        "",
    );
}

fn apply(app: &Shared, mut state: std::cell::RefMut<'_, App>) {
    prefs_mut(&mut state).revision = js_sys::Date::now() as u64;
    state.persist_progress();
    if let Some(mut catalog) = state.model.remove(&Kind::Live) {
        arrange(&state, &mut catalog);
        state.model.insert(Kind::Live, catalog);
        state.sync_browse_filter(Kind::Live);
        state.live_programmes.clear();
        state.playlist_update_after = 0;
        if let Some(timestamp) = state.live_preview.timestamp()
            && let Some(source) = state.settings.active_source
        {
            let key = format!("{}:first:{source}", state.catalog_key(Kind::Live));
            live_preview::rebuild(app, &mut state, &key, timestamp);
        }
    }
    drop(state);
    ui::render_content(app);
    load_visible_live_programmes(app);
}

fn act(app: &Shared, command: &str, value: &str) {
    let mut state = app.borrow_mut();
    let Some(panel) = state.channel_panel.as_ref() else {
        return;
    };
    let id = panel.current().map(str::to_owned).unwrap_or_default();
    let mut change = false;
    let mut target = None;
    match command {
        "manage-back" => {
            drop(state);
            back(app);
            return;
        }
        "manage-tab" => {
            let panel = state.channel_panel.as_mut().unwrap();
            panel.tab = match value {
                "hidden" => Tab::Hidden,
                "recent" => Tab::Recent,
                "usual" => Tab::Usual,
                "alerts" => Tab::Alerts,
                _ => Tab::All,
            };
            panel.page = 0;
        }
        "manage-page" => {
            let count = total(&state, panel.tab);
            let panel = state.channel_panel.as_mut().unwrap();
            if value == "prev" && panel.page > 0 {
                panel.page -= 1;
            } else if value == "next" && (panel.page + 1) * PAGE < count {
                panel.page += 1;
            } else {
                return;
            }
        }
        "manage-merge" => {
            let layout = &mut prefs_mut(&mut state).layout;
            layout.merge = !layout.merge;
            state.channel_panel.as_mut().unwrap().page = 0;
            change = true;
            target = Some(("manage-merge", String::new()));
        }
        "manage-edit" => state.channel_panel.as_mut().unwrap().mode = Mode::Edit(value.into()),
        "manage-play" => {
            let row = state
                .model
                .get(&Kind::Live)
                .and_then(|c| c.guide_channels().find(|r| r.id == value))
                .cloned();
            drop(state);
            if let Some(row) = row {
                close(app);
                player::start(app, row, false);
            }
            return;
        }
        "manage-remove" => {
            let Some(index) = prefs(&state)
                .and_then(|prefs| prefs.reminders.iter().position(|r| r.key() == value))
            else {
                return;
            };
            let next = remove_reminder(&mut state, index);
            drop(state);
            render(
                app,
                next.as_ref().map(|(cmd, key)| (cmd.as_str(), key.clone())),
            );
            return;
        }
        "manage-quality" => state.channel_panel.as_mut().unwrap().mode = Mode::Quality(id),
        "manage-fields" => state.channel_panel.as_mut().unwrap().mode = Mode::Fields(id),
        "manage-save" => {
            let input = |field: &str| {
                state
                    .element(field)
                    .unchecked_into::<HtmlInputElement>()
                    .value()
                    .trim()
                    .to_owned()
            };
            let meta = Metadata {
                title: input("channel-title"),
                guide: input("channel-guide"),
                logo: input("channel-logo"),
            };
            if !meta.logo.is_empty() && http_url(&meta.logo).is_none() {
                state
                    .element("channel-notice")
                    .set_text_content(Some(tr("Ongeldige logo-URL.")));
                focus(&state.document, &state.element("channel-logo"));
                return;
            }
            let overrides = &mut prefs_mut(&mut state).layout.overrides;
            if meta == Metadata::default() {
                overrides.remove(&id);
            } else {
                overrides.insert(id.clone(), meta);
            }
            state.channel_panel.as_mut().unwrap().mode = Mode::Edit(id);
            target = Some(("manage-fields", String::new()));
            change = true;
        }
        "manage-feed" => {
            let Some(catalog) = state.model.get(&Kind::Live) else {
                return;
            };
            let empty = std::collections::HashSet::new();
            let hidden = prefs(&state).map_or(&empty, |p| &p.layout.hidden);
            let choices: Vec<_> = catalog
                .variants(&id, hidden, state.live_groups())
                .into_iter()
                .map(|row| row.id.clone())
                .collect();
            if !value.is_empty() && !choices.iter().any(|id| id == value) {
                return;
            }
            let layout = &mut prefs_mut(&mut state).layout;
            layout.preferred.retain(|entry| !choices.contains(entry));
            let next = if !value.is_empty() {
                layout.preferred.insert(value.to_owned());
                value.to_owned()
            } else if layout.merge {
                choices.into_iter().next().unwrap_or_else(|| id.clone())
            } else {
                id.clone()
            };
            if next != id
                && let Some(pos) = layout.order.remove(&id)
            {
                layout.order.insert(next.clone(), pos);
            }
            state.channel_panel.as_mut().unwrap().mode = Mode::Edit(next);
            target = Some(("manage-quality", String::new()));
            change = true;
        }
        "manage-hide" => {
            let hidden = &mut prefs_mut(&mut state).layout.hidden;
            if !hidden.remove(&id) {
                hidden.insert(id);
            }
            let panel = state.channel_panel.as_mut().unwrap();
            panel.mode = Mode::Browse;
            panel.page = 0;
            let shortcut = panel.shortcut;
            apply(app, state);
            if shortcut {
                close(app);
            } else {
                render(app, None);
            }
            return;
        }
        "manage-shift" => {
            let Some(catalog) = state.model.get(&Kind::Live) else {
                return;
            };
            let Some(pos) = catalog.guide_channels().position(|row| row.id == id) else {
                return;
            };
            let Some(other) = pos.checked_add_signed(if value == "up" { -1 } else { 1 }) else {
                return;
            };
            if other >= catalog.guide_channels().len() {
                return;
            }
            let order = catalog.shifted_channels(
                prefs(&state).map_or(&Default::default(), |p| &p.layout.order),
                pos,
                other,
            );
            prefs_mut(&mut state).layout.order = order;
            state.channel_panel.as_mut().unwrap().page = other / PAGE;
            target = Some(("manage-shift", value.into()));
            change = true;
        }
        _ => return,
    }
    if change {
        apply(app, state);
    } else {
        drop(state);
    }
    render(app, target);
    if command == "manage-page" {
        let state = app.borrow();
        let card = state.element("channel-tools");
        if let Ok(rows) = card.query_selector_all(".channel-option") {
            let pos = if value == "prev" {
                rows.length().saturating_sub(1)
            } else {
                0
            };
            if let Some(el) = rows.item(pos) {
                focus(&state.document, &el.unchecked_into());
            }
        }
    }
}

pub(in crate::web) fn click(app: &Shared, target: &Element) {
    if target.id() == "channel-tools" {
        close(app);
        return;
    }
    if let Ok(Some(button)) = target.closest("#channel-tools button")
        && let Some(cmd) = button.get_attribute("data-cmd")
    {
        act(
            app,
            &cmd,
            &button.get_attribute("data-value").unwrap_or_default(),
        );
    }
}

pub(in crate::web) fn key(app: &Shared, event: &KeyboardEvent, key: &str, back_key: bool) {
    let state = app.borrow();
    let active = state.document.active_element();
    let input = active.as_ref().is_some_and(|el| el.tag_name() == "INPUT");
    if input
        && (event.is_composing()
            || state.keyboard_visible.get()
            || (!back_key && !matches!(key, "ArrowDown" | "ArrowUp" | "Tab" | "Enter")))
    {
        return;
    }
    if key == "Enter" && !input {
        return;
    }
    event.prevent_default();
    event.stop_propagation();
    if back_key {
        drop(state);
        if !event.repeat() {
            back(app);
        }
        return;
    }
    if matches!(key, "ChannelUp" | "ChannelDown") {
        if state
            .channel_panel
            .as_ref()
            .is_some_and(|panel| matches!(panel.mode, Mode::Browse))
        {
            drop(state);
            act(
                app,
                "manage-page",
                if key == "ChannelUp" { "prev" } else { "next" },
            );
        }
        return;
    }
    if !matches!(
        key,
        "ArrowDown" | "ArrowUp" | "ArrowLeft" | "ArrowRight" | "Tab" | "Enter"
    ) {
        return;
    }
    let root = state.element("channel-tools");
    let Ok(buttons) = root.query_selector_all("button:enabled,input:enabled") else {
        return;
    };
    let controls: Vec<_> = (0..buttons.length())
        .filter_map(|i| buttons.item(i)?.dyn_into::<Element>().ok())
        .collect();
    let forward =
        matches!(key, "ArrowDown" | "ArrowRight" | "Enter") || key == "Tab" && !event.shift_key();
    let current = controls
        .iter()
        .position(|control| Some(control) == active.as_ref())
        .unwrap_or_default();
    if active
        .as_ref()
        .is_some_and(|el| el.matches(".channel-tabs button").unwrap_or(false))
        && matches!(key, "ArrowDown" | "ArrowUp")
    {
        let selector = if forward {
            ".channel-option"
        } else {
            ".channel-switch"
        };
        if let Ok(Some(next)) = root.query_selector(selector) {
            focus(&state.document, &next);
            return;
        }
    }
    if let Some(el) = active
        .as_ref()
        .filter(|el| el.matches(".channel-option").unwrap_or(false))
        && matches!(key, "ArrowDown" | "ArrowUp")
        && state
            .channel_panel
            .as_ref()
            .is_some_and(|p| matches!(p.mode, Mode::Browse))
    {
        let sibling = if forward {
            el.next_element_sibling()
        } else {
            el.previous_element_sibling()
        };
        if !sibling.is_some_and(|el| el.matches(".channel-option").unwrap_or(false)) {
            if !forward && state.channel_panel.as_ref().is_some_and(|p| p.page == 0) {
                if let Ok(Some(selected)) = root.query_selector(".channel-tabs [aria-pressed=true]")
                {
                    focus(&state.document, &selected);
                }
            } else {
                drop(state);
                act(app, "manage-page", if forward { "next" } else { "prev" });
            }
            return;
        }
    }
    if let Some(next) = controls.get(if forward {
        current + 1
    } else {
        current.saturating_sub(1)
    }) {
        focus(&state.document, next);
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Habit {
    viewer: String,
    id: String,
    slot: u32,
    count: u16,
    last: i64,
}

pub(in crate::web) fn habit(state: &mut App) {
    let Some(play) = state.playback.as_ref().filter(|p| {
        p.item.kind == Kind::Live && p.archive.is_none() && p.started && !p.stream_failed
    }) else {
        return;
    };
    if state.family.locked || state.document.hidden() || state.monitor.habit_recorded {
        return;
    }
    let video = state.video();
    if video.paused() || video.ready_state() < 2 {
        return;
    }
    let at = video.current_time();
    if let Some(last) = state.monitor.habit_clock.replace(at)
        && (0.25..=3.).contains(&(at - last))
    {
        state.monitor.habit_seconds += 1;
    }
    if state.monitor.habit_seconds < 30 {
        return;
    }
    state.monitor.habit_recorded = true;
    let id = play.item.id.clone();
    let viewer = state.watch_source().into_owned();
    let slot = js_sys::Date::new_0().get_hours() / 4;
    let now = io::now();
    let list = &mut prefs_mut(state).habits;
    list.retain(|h| h.last > now - 60 * 86400);
    let count = if let Some(i) = list
        .iter()
        .position(|h| h.viewer == viewer && h.slot == slot && h.id == id)
    {
        if now - list[i].last < 600 {
            return;
        }
        list.remove(i).count.saturating_add(1)
    } else {
        1
    };
    list.push(Habit {
        viewer,
        id,
        slot,
        count,
        last: now,
    });
    if list.len() > 96 {
        list.remove(0);
    }
    state.persist_progress();
}
