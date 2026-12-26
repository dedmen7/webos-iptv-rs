use super::i18n::{message, tr};
use super::{App, LIBRARY_KEY, Shared, View, focus, io, set_search, ui};
use crate::catalog::{BrowseFilter, Item, Kind};
use crate::movie_discovery;
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, HtmlInputElement};

const MAX_RECENT_SEARCHES: usize = 3;
const PREVIEW_LIMIT: usize = 6;
const GROUP_LIMIT: usize = 3;
const GLOBAL_VIEWS: [View; 4] = [View::Movies, View::Series, View::Live, View::Radio];

#[derive(Default)]
pub(super) struct GlobalSearch {
    query: Rc<str>,
    ready: bool,
    groups: RefCell<HashMap<Kind, SearchGroup>>,
}

impl GlobalSearch {
    pub(super) fn has_query(&self) -> bool {
        searchable(&self.query)
    }
}

struct SearchGroup {
    items: Vec<Item>,
    total: Option<usize>,
}

pub(super) fn current_query(state: &App) -> &str {
    state
        .global_search
        .as_ref()
        .map_or(&state.query, |global| &global.query)
}

fn scope(state: &App) -> &'static str {
    if state.global_search.is_some() {
        "all"
    } else {
        state.view.id()
    }
}

fn searchable(query: &str) -> bool {
    query.trim().chars().nth(1).is_some()
}

pub(super) fn set_global_query(app: &Shared, query: String) {
    // Moving focus out of the text field can synchronously repeat its last input.
    if current_query(&app.borrow()) == query {
        return;
    }
    let query = Rc::<str>::from(query);
    {
        let mut state = app.borrow_mut();
        state.global_search = Some(GlobalSearch {
            query: query.clone(),
            ..Default::default()
        });
        if !searchable(&query) {
            let view = state.view;
            super::retain_view_catalogs(&mut state, view);
        }
        refresh(&state);
    }
    if !searchable(&query) {
        return;
    }
    let app = app.clone();
    wasm_bindgen_futures::spawn_local(async move {
        io::delay(160).await;
        {
            let mut state = app.borrow_mut();
            let Some(search) = state.global_search.as_mut() else {
                return;
            };
            if !Rc::ptr_eq(&search.query, &query) {
                return;
            }
            search.ready = true;
        }
        load_next(&app);
    });
}

// A catalog completion also wakes a search that was waiting for a refresh or an earlier session.
pub(super) fn load_next(app: &Shared) {
    let kind = {
        let state = app.borrow();
        let Some(search) = &state.global_search else {
            return;
        };
        if !search.ready || state.source_refresh_busy() {
            return;
        }
        let groups = search.groups.borrow();
        state.source_catalog_kinds().iter().copied().find(|kind| {
            !state.model.contains_key(kind)
                && !state.failures.contains_key(kind)
                && groups.get(kind).is_none_or(|group| group.total.is_none())
        })
    };
    if let Some(kind) = kind
        && let Some(job) = super::catalog_job(app, kind, false)
    {
        let app = app.clone();
        let revision = app.borrow().revision;
        wasm_bindgen_futures::spawn_local(async move {
            job.await;
            let mut state = app.borrow_mut();
            if state.revision == revision
                && state
                    .global_search
                    .as_ref()
                    .is_none_or(|search| !search.has_query())
            {
                let view = state.view;
                super::retain_view_catalogs(&mut state, view);
            }
        });
    }
}

const SCOPES: [View; 6] = [
    View::Live,
    View::Guide,
    View::Radio,
    View::Movies,
    View::Series,
    View::Library,
];

pub fn build(state: &App) {
    let scopes = state.element("search-scopes");
    state.button(&scopes, tr("Alles"), "search-scope", "all", "");
    for view in SCOPES {
        state.button(&scopes, view.name(), "search-scope", view.id(), "");
    }
    let keys = state.element("search-keyboard-keys");
    for letters in ["ABCDEF", "GHIJKL", "MNOPQR", "STUVWX", "YZ1234", "567890"] {
        let row = state.node(&keys, "div", "search-keyboard-row", "");
        for letter in letters.chars() {
            let letter = letter.to_string();
            state.button(&row, &letter, "search-key", &letter, "");
        }
    }
    let row = state.node(&keys, "div", "search-keyboard-row", "");
    state.button(&row, tr("Letter wissen"), "search-key", "delete", "");
    state.button(&row, tr("Spatie"), "search-key", "space", "");
    state.button(&row, tr("Wissen"), "search-key", "clear", "");
    state.button(
        &keys,
        tr("Resultaten tonen"),
        "search-key",
        "done",
        "primary",
    );
}

pub fn is_open(state: &App) -> bool {
    !state
        .element("search-keyboard")
        .unchecked_into::<HtmlElement>()
        .hidden()
}

pub fn update_label(state: &App) {
    let query = state.query.trim();
    let label = if query.is_empty() {
        tr("Zoeken")
    } else {
        query
    };
    state.element("search-label").set_text_content(Some(label));
}

pub fn open_all(app: &Shared) {
    let state = app.borrow();
    if state
        .element("search")
        .unchecked_into::<HtmlInputElement>()
        .hidden()
    {
        return;
    }
    let configured = state.settings.source.configured();
    drop(state);
    if configured {
        app.borrow_mut().global_search = Some(GlobalSearch::default());
    }
    open(app);
}

pub(super) struct DetailOrigin {
    view: View,
    filter: BrowseFilter<String>,
    focus: Option<(String, String)>,
    query: String,
    collection: Option<super::BrowseCollection>,
    page: usize,
}

pub(super) fn remember_detail(app: &Shared) {
    let mut state = app.borrow_mut();
    let origin = DetailOrigin {
        view: state.view,
        filter: state.catalog_filter.clone(),
        focus: state
            .document
            .active_element()
            .as_ref()
            .and_then(ui::focus_identity),
        query: state.query.clone(),
        collection: state.collection.clone(),
        page: state.page,
    };
    if let Some(detail) = &mut state.detail {
        detail.resume_pending = false;
        detail.search_origin = Some(origin);
    }
}

pub fn open(app: &Shared) {
    let state = app.borrow();
    let input = state.element("search").unchecked_into::<HtmlInputElement>();
    if input.hidden() {
        if state
            .detail
            .as_ref()
            .is_none_or(|d| d.search_origin.is_none())
        {
            return;
        }
        input.set_hidden(false);
    }
    input.set_value(current_query(&state));
    state
        .element("search-keyboard")
        .unchecked_into::<HtmlElement>()
        .set_hidden(false);
    let _ = state
        .element("search-keys")
        .set_attribute("aria-expanded", "true");
    render_controls(&state);
    refresh(&state);
    focus_first_key(&state);
}

pub fn focus_first_key(state: &App) {
    if let Ok(Some(key)) = state
        .element("search-keyboard-keys")
        .query_selector("button")
    {
        focus(&state.document, &key);
    }
}

pub fn switch_scope(app: &Shared, id: &str) {
    if id == scope(&app.borrow()) {
        return;
    }
    if id == "all" {
        let query = app.borrow().query.clone();
        app.borrow_mut().global_search = Some(GlobalSearch::default());
        render_controls(&app.borrow());
        if query.is_empty() {
            refresh(&app.borrow());
        } else {
            set_global_query(app, query);
        }
        return;
    }
    if let Some(view) = SCOPES.into_iter().find(|view| view.id() == id) {
        use_global_query(&mut app.borrow_mut());
        switch_preview(app, view);
        render_controls(&app.borrow());
    }
}

// Changing tabs in the keyboard only previews results. The title still owns Back.
fn switch_preview(app: &Shared, view: View) {
    let detail = app.borrow_mut().detail.take();
    super::switch_view(app, view);
    app.borrow_mut().detail = detail;
}

fn use_global_query(state: &mut App) {
    if let Some(search) = state.global_search.take() {
        state.query = search.query.to_string();
    }
}

fn history_key(state: &App) -> String {
    format!("{}:{}", state.watch_source(), scope(state))
}

fn render_controls(state: &App) {
    let global = state.global_search.is_some();
    let keyboard = state.element("search-keyboard");
    let (label, action) = if global {
        let _ = keyboard.set_attribute("data-global", "");
        (tr("Zoeken in alles").to_owned(), tr("Naar resultaten"))
    } else {
        let _ = keyboard.remove_attribute("data-global");
        (
            message("Zoeken in {section}", &[("section", state.view.name())]),
            tr("Resultaten tonen"),
        )
    };
    let input = state.element("search").unchecked_into::<HtmlInputElement>();
    input.set_placeholder(&label);
    let _ = input.set_attribute("aria-label", &label);
    if let Some(done) = state.element("search-keyboard-keys").last_element_child() {
        done.set_text_content(Some(action));
    }
    let scopes = state.element("search-scopes").children();
    for index in 0..scopes.length() {
        if let Some(button) = scopes.item(index) {
            let id = button.get_attribute("data-value").unwrap_or_default();
            let _ = button.set_attribute(
                "aria-pressed",
                if id == scope(state) { "true" } else { "false" },
            );
            let hidden = if state.settings.source.configured() {
                SCOPES
                    .iter()
                    .any(|view| view.id() == id && !state.supports_view(*view))
            } else {
                id != "radio"
            };
            button.unchecked_into::<HtmlElement>().set_hidden(hidden);
        }
    }
    let container = state.element("search-keyboard-chips");
    container.set_text_content(None);
    let suggestions = if !global && matches!(state.view, View::Movies | View::Series) {
        super::discovery::current_season().quick_chips()
    } else {
        &[]
    };
    let mut seen = std::collections::HashSet::new();
    for term in state
        .library
        .searches_by_view
        .get(&history_key(state))
        .into_iter()
        .flatten()
        .map(String::as_str)
        .chain(suggestions.iter().copied())
        .filter(|term| seen.insert(crate::catalog::fold(term)))
        .take(MAX_RECENT_SEARCHES)
    {
        state.button(&container, term, "search-chip", term, "search-chip");
    }
}

pub fn hide(state: &mut App) {
    if state.global_search.take().is_some() {
        state
            .element("search")
            .unchecked_into::<HtmlInputElement>()
            .set_value(&state.query);
        super::retain_view_catalogs(state, state.view);
    }
    let _ = state
        .element("search-keyboard")
        .remove_attribute("data-global");
    state
        .element("search-keyboard-results")
        .set_text_content(None);
    state
        .element("search-keyboard")
        .unchecked_into::<HtmlElement>()
        .set_hidden(true);
    let _ = state
        .element("search-keys")
        .set_attribute("aria-expanded", "false");
}

pub fn close(app: &Shared, show_results: bool) {
    if show_results {
        remember_current_query(app);
        let state = app.borrow();
        if state.global_search.is_some() {
            if let Ok(Some(hit)) = state
                .element("search-keyboard-results")
                .query_selector("[data-cmd=search-pick]")
            {
                let _ = state
                    .element("search-keyboard-keys")
                    .set_attribute("data-return", "done");
                focus(&state.document, &hit);
            } else {
                focus_first_key(&state);
            }
            return;
        }
    }
    let mut state = app.borrow_mut();
    hide(&mut state);
    let origin = state.detail.as_mut().and_then(|d| d.search_origin.take());
    if let Some(origin) = origin {
        if !show_results {
            if state.view != origin.view {
                drop(state);
                switch_preview(app, origin.view);
                state = app.borrow_mut();
            }
            state.catalog_filter = origin.filter;
            state.page = origin.page;
            state.collection = origin.collection;
            state.query = origin.query;
            state
                .element("search")
                .unchecked_into::<HtmlInputElement>()
                .set_value(&state.query);
            drop(state);
            ui::render(app);
            let state = app.borrow();
            if let Some(target) = origin
                .focus
                .and_then(|key| ui::find_control(&state.element("content"), &key))
            {
                focus(&state.document, &target);
            } else {
                ui::focus_catalog(app);
            }
            return;
        }
        state.detail = None;
    }
    drop(state);
    ui::render(app);
    super::discovery::check_series(app);
    if !show_results || !ui::focus_first_result(app) {
        let state = app.borrow();
        focus(&state.document, &state.element("search-keys"));
    }
}

fn remember_current_query(app: &Shared) {
    let mut state = app.borrow_mut();
    let query = current_query(&state).trim().to_owned();
    if !searchable(&query) {
        return;
    }
    let folded = crate::catalog::fold(&query);
    let key = history_key(&state);
    let history = state.library.searches_by_view.entry(key).or_default();
    history.retain(|existing| crate::catalog::fold(existing) != folded);
    history.insert(0, query);
    history.truncate(MAX_RECENT_SEARCHES);
    io::save_private(LIBRARY_KEY, &state.library);
}

pub fn apply_chip(app: &Shared, value: &str) {
    let input = app
        .borrow()
        .element("search")
        .unchecked_into::<HtmlInputElement>();
    input.set_value(value);
    set_search(app, value.to_owned());
    let state = app.borrow();
    if let Ok(Some(first_hit)) = state
        .element("search-keyboard-results")
        .query_selector("[data-cmd=search-pick]")
    {
        focus(&state.document, &first_hit);
    }
}

pub(super) fn show_group(app: &Shared, id: &str) {
    if app.borrow().global_search.is_none() {
        return;
    }
    remember_current_query(app);
    switch_scope(app, id);
    close(app, true);
}

pub fn pick_result(app: &Shared, key: &str) {
    remember_current_query(app);
    if app.borrow().global_search.is_some() {
        let picked = {
            let state = app.borrow();
            state.global_search.as_ref().and_then(|search| {
                let groups = search.groups.borrow();
                GLOBAL_VIEWS.into_iter().find_map(|view| {
                    let group = groups.get(&view.kind()?)?;
                    group
                        .items
                        .iter()
                        .find(|item| item.key() == key)
                        .map(|item| (view, item.clone()))
                })
            })
        };
        let Some((view, item)) = picked else { return };
        use_global_query(&mut app.borrow_mut());
        hide(&mut app.borrow_mut());
        super::switch_view(app, view);
        super::open_item(app, item, "item");
        return;
    }
    {
        let mut state = app.borrow_mut();
        hide(&mut state);
        if state
            .detail
            .as_ref()
            .is_some_and(|d| d.search_origin.is_some())
        {
            state.detail = None;
        }
    }
    if app.borrow().view == View::Guide {
        super::live::dispatch(app, "live-guide-programme", key);
        return;
    }
    super::select_item(app, key, "item");
    if app.borrow().detail.is_none() && app.borrow().playback.is_none() {
        ui::render_content(app);
        ui::focus_first_result(app);
    }
}

pub fn cycle(app: &Shared, backward: bool) {
    let state = app.borrow();
    let Ok(keys) = state
        .element("search-keyboard")
        .query_selector_all("button:not([hidden]), input:not([hidden]):not([disabled])")
    else {
        return;
    };
    let active = state.document.active_element();
    let count = keys.length();
    let current =
        (0..count).find(|&index| keys.item(index).and_then(|node| node.dyn_into().ok()) == active);
    let index = match (current, backward) {
        (Some(index), false) => (index + 1) % count,
        (Some(index), true) => (index + count - 1) % count,
        (None, false) => 0,
        (None, true) => count.saturating_sub(1),
    };
    if let Some(key) = keys.item(index).and_then(|node| node.dyn_into().ok()) {
        focus(&state.document, &key);
    }
}

fn adjacent_scope(active: &Element, right: bool) -> Option<Element> {
    let mut button = active.clone();
    loop {
        button = if right {
            button.next_element_sibling()?
        } else {
            button.previous_element_sibling()?
        };
        if !button.has_attribute("hidden") {
            return Some(button);
        }
    }
}

fn adjacent_row(active: &Element, down: bool) -> Option<Element> {
    let row = active.parent_element()?;
    let next = if down {
        row.next_element_sibling()?
    } else {
        row.previous_element_sibling()?
    };
    if next.tag_name() == "BUTTON" {
        return Some(next);
    }
    let buttons = row.children();
    let column =
        (0..buttons.length()).find(|&index| buttons.item(index).as_ref() == Some(active))?;
    let targets = next.children();
    targets.item(column * targets.length() / buttons.length())
}

fn adjacent_result(active: &Element, down: bool) -> Option<Element> {
    let mut next = active.clone();
    loop {
        next = if down {
            next.next_element_sibling()?
        } else {
            next.previous_element_sibling()?
        };
        if next.tag_name() == "BUTTON" {
            return Some(next);
        }
    }
}

pub fn navigate(state: &App, key: &str) {
    let Some(active) = state.document.active_element() else {
        focus_first_key(state);
        return;
    };
    let keys = state.element("search-keyboard-keys");
    let scopes = state.element("search-scopes");
    let selected_scope = || scopes.query_selector("[aria-pressed=true]").ok().flatten();
    let first_result = || {
        state
            .element("search-keyboard-results")
            .query_selector("[data-cmd=search-pick]")
            .ok()
            .flatten()
    };
    let done = || keys.last_element_child();
    let value = active.get_attribute("data-value").unwrap_or_default();
    let target = match (active.get_attribute("data-cmd").as_deref(), key) {
        (Some("search-key"), "ArrowRight") => active.next_element_sibling().or_else(|| {
            let _ = keys.set_attribute("data-return", &value);
            first_result()
        }),
        (Some("search-key"), "ArrowLeft") if value == "done" => None,
        (Some("search-key"), "ArrowUp") if value == "done" => {
            keys.query_selector("[data-value=space]").ok().flatten()
        }
        (Some("search-key"), "ArrowDown") if value == "done" => {
            state.element("search-keyboard-chips").first_element_child()
        }
        (Some("search-key"), "ArrowUp") => adjacent_row(&active, false).or_else(selected_scope),
        (Some("search-key"), "ArrowDown") => adjacent_row(&active, true),
        (Some("search-pick"), "ArrowLeft") => {
            let last = keys
                .get_attribute("data-return")
                .unwrap_or_else(|| "F".into());
            keys.query_selector(&format!("[data-value='{last}']"))
                .ok()
                .flatten()
        }
        (Some("search-pick"), "ArrowRight") => {
            let mut previous = active.previous_element_sibling();
            while previous
                .as_ref()
                .is_some_and(|el| el.tag_name() == "BUTTON")
            {
                previous = previous.and_then(|el| el.previous_element_sibling());
            }
            previous.and_then(|heading| {
                heading
                    .query_selector("[data-cmd=search-more]")
                    .ok()
                    .flatten()
            })
        }
        (Some("search-more"), "ArrowLeft" | "ArrowDown") => active
            .parent_element()
            .and_then(|heading| heading.next_element_sibling()),
        (Some("search-more"), "ArrowUp") => selected_scope(),
        (Some("search-pick"), "ArrowDown") => adjacent_result(&active, true),
        (Some("search-pick"), "ArrowUp") => adjacent_result(&active, false).or_else(selected_scope),
        (Some("search-scope"), "ArrowLeft") => adjacent_scope(&active, false),
        (Some("search-scope"), "ArrowRight") => adjacent_scope(&active, true).or_else(|| {
            state
                .element("search-keyboard")
                .query_selector("[data-cmd=search-close]")
                .ok()
                .flatten()
        }),
        (Some("search-scope"), "ArrowDown") => keys.query_selector("button").ok().flatten(),
        (Some("search-close"), "ArrowLeft") => selected_scope(),
        (Some("search-close"), "ArrowDown") => first_result().or_else(selected_scope),
        (Some("search-chip"), "ArrowUp") => done(),
        (Some("search-chip"), "ArrowRight") => active.next_element_sibling().or_else(first_result),
        (Some("search-key" | "search-chip"), "ArrowLeft") => active
            .previous_element_sibling()
            .filter(|prev| !prev.has_attribute("hidden")),
        (None, _) => {
            focus_first_key(state);
            return;
        }
        _ => None,
    };
    if let Some(target) = target {
        focus(&state.document, &target);
    }
}

pub fn press(app: &Shared, key: &str) {
    if key == "done" {
        close(app, true);
        return;
    }
    let input = app
        .borrow()
        .element("search")
        .unchecked_into::<HtmlInputElement>();
    let mut query = input.value();
    match key {
        "delete" => {
            query.pop();
        }
        "clear" => {
            query.clear();
        }
        "space" => query.push(' '),
        character => query.push_str(character),
    }
    input.set_value(&query);
    set_search(app, query);
}

pub fn handle_physical_key(app: &Shared, key: &str) -> bool {
    if key == "Backspace" {
        press(app, "delete");
        return true;
    }
    if key == " " {
        press(app, "space");
        return true;
    }
    let mut chars = key.chars();
    if let (Some(ch), None) = (chars.next(), chars.next())
        && (ch.is_alphanumeric() || matches!(ch, '-' | '\''))
    {
        press(app, &ch.to_string());
        return true;
    }
    false
}

pub fn refresh(state: &App) {
    let results = state.element("search-keyboard-results");
    let previous = state
        .document
        .active_element()
        .filter(|active| results.contains(Some(active)))
        .and_then(|active| ui::focus_identity(&active));
    results.set_text_content(None);
    render_results(state);
    if let Some(previous) = previous {
        if let Some(hit) = ui::find_control(&results, &previous).or_else(|| {
            results
                .query_selector("[data-cmd=search-pick]")
                .ok()
                .flatten()
        }) {
            focus(&state.document, &hit);
        } else {
            focus_first_key(state);
        }
    }
}

fn render_results(state: &App) {
    let count_el = state.element("search-keyboard-count");
    let results_el = state.element("search-keyboard-results");
    if let Some(search) = &state.global_search {
        render_global(state, search, &results_el, &count_el);
        return;
    }
    let kind = state.view.kind();
    let loading = kind.is_some_and(|kind| state.catalog_loading(kind));
    let filter = state.catalog_filter.borrowed();
    let heading = match filter {
        BrowseFilter::Category(category) => category,
        BrowseFilter::Genre(genre) => tr(super::picker::genre_label(genre)),
        BrowseFilter::All
            if state.view == View::Library && state.library_section != ui::LibrarySection::All =>
        {
            state.library_section.label()
        }
        BrowseFilter::All => tr("Directe resultaten"),
    };
    state
        .element("search-preview-heading")
        .set_text_content(Some(heading));
    if state.view == View::Guide {
        count_el.set_text_content(None);
        super::live::programme_preview(state, &results_el, PREVIEW_LIMIT);
        return;
    }
    let lang = kind.map_or(crate::catalog::LanguageFilter::All, |kind| {
        state.language_filter(kind)
    });
    let query = state.query.trim();
    let owned_library = (state.view == View::Library).then(|| state.library_catalog());
    let complete = owned_library
        .as_ref()
        .or_else(|| kind.and_then(|k| state.browse_catalog(k)));
    let partial = kind.and_then(|k| state.vod_partial.get(&k));
    let preview = kind.and_then(|k| state.catalog_previews.get(&k));
    let (hits, total) = if complete.is_none()
        && let (Some(partial), Some(preview)) = (partial, preview)
        && (!query.is_empty() || !filter.is_all())
    {
        (
            partial.search_with_preview_language(preview, query, filter, lang, PREVIEW_LIMIT),
            None,
        )
    } else if let Some(catalog) = complete.or(preview).or(partial) {
        let (indices, count) = catalog.search_filtered_language(query, filter, lang, PREVIEW_LIMIT);
        (
            indices
                .into_iter()
                .map(|index| &catalog.items[index])
                .collect(),
            Some(count),
        )
    } else {
        (Vec::new(), Some(0))
    };
    let count = match (loading, total, query.is_empty()) {
        (true, _, _) => tr("Catalogus laden…").to_owned(),
        (_, None, _) => String::new(),
        (_, Some(1), true) => tr("1 titel").to_owned(),
        (_, Some(1), false) => tr("1 resultaat").to_owned(),
        (_, Some(total), true) => message("{total} titels", &[("total", &total.to_string())]),
        (_, Some(total), false) => message("{total} resultaten", &[("total", &total.to_string())]),
    };
    count_el.set_text_content(Some(&count));
    if hits.is_empty() {
        if !loading {
            let reason = kind
                .and_then(|kind| state.failures.get(&kind))
                .map_or(tr("Geen resultaten gevonden."), String::as_str);
            state.node(&results_el, "p", "muted", reason);
        }
        return;
    }
    for item in hits {
        title_preview(state, &results_el, item);
    }
}

fn global_group(state: &App, kind: Kind, query: &str) -> SearchGroup {
    let lang = state.language_filter(kind);
    // The built-in radio list is provisional until the provider's live catalog is known.
    if kind == Kind::Radio
        && !state.model.contains_key(&Kind::Live)
        && !state.failures.contains_key(&Kind::Live)
    {
        return SearchGroup {
            items: Vec::new(),
            total: None,
        };
    }
    let complete = state.browse_catalog(kind);
    let preview = state.catalog_previews.get(&kind);
    let partial = state.vod_partial.get(&kind);
    if complete.is_none()
        && let (Some(partial), Some(preview)) = (partial, preview)
    {
        let hits = partial.search_with_preview_language(
            preview,
            query,
            BrowseFilter::All,
            lang,
            GROUP_LIMIT,
        );
        return SearchGroup {
            items: hits.into_iter().cloned().collect(),
            total: None,
        };
    }
    let Some(catalog) = complete.or(partial).or(preview) else {
        return SearchGroup {
            items: Vec::new(),
            total: None,
        };
    };
    let (indices, total) =
        catalog.search_filtered_language(query, BrowseFilter::All, lang, GROUP_LIMIT);
    SearchGroup {
        items: indices
            .into_iter()
            .map(|index| catalog.items[index].clone())
            .collect(),
        total: (complete.is_some() && !state.catalog_loading(kind)).then_some(total),
    }
}

fn render_global(state: &App, search: &GlobalSearch, results: &Element, count: &Element) {
    state
        .element("search-preview-heading")
        .set_text_content(Some(tr("Directe resultaten")));
    count.set_text_content(None);
    let query = search.query.trim();
    if !searchable(query) {
        state.node(results, "p", "muted", tr("Typ minstens twee tekens."));
        return;
    }
    // Keep only the displayed hits when the normal memory budget evicts a catalog.
    let mut groups = search.groups.borrow_mut();
    let mut loading = false;
    for view in GLOBAL_VIEWS {
        let Some(kind) = view.kind() else { continue };
        let available = state.source_catalog_kinds().contains(&kind);
        if groups.get(&kind).is_none_or(|group| group.total.is_none()) {
            groups.insert(kind, global_group(state, kind, query));
        }
        let group = &groups[&kind];
        if available && let Some(reason) = state.failures.get(&kind) {
            state.node(
                results,
                "p",
                "muted",
                &format!("{} · {reason}", view.name()),
            );
        } else if available && group.total.is_none() {
            loading = true;
        }
        if group.items.is_empty() {
            continue;
        }
        let heading = state.node(results, "h4", "search-group", view.name());
        if let Some(total) = group.total {
            state.node(&heading, "span", "", &total.to_string());
            if total > group.items.len() {
                state.button(&heading, tr("Alles bekijken"), "search-more", view.id(), "");
            }
        }
        for item in &group.items {
            title_preview(state, results, item);
        }
    }
    if loading {
        count.set_text_content(Some(tr("Catalogus laden…")));
    } else if results.first_element_child().is_none() {
        state.node(results, "p", "muted", tr("Geen resultaten gevonden."));
    }
}

fn title_preview(state: &App, results_el: &Element, item: &Item) {
    let title = if matches!(item.kind, Kind::Movie | Kind::Series) {
        movie_discovery::lookup_title(&item.title)
    } else {
        item.title.clone()
    };
    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(rating) = ui::rating_label(item, false) {
        meta_parts.push(rating);
    }
    if let Some(rel) = movie_discovery::release(item) {
        meta_parts.push(rel.year.to_string());
    }
    if !item.genres.is_empty() {
        meta_parts.extend(
            item.genres
                .iter()
                .take(2)
                .map(|genre| tr(super::picker::genre_label(*genre)).to_owned()),
        );
    } else if !item.category.is_empty() {
        meta_parts.push(item.category.clone());
    }
    preview_item(
        state,
        results_el,
        &item.key(),
        &title,
        &meta_parts.join(" · "),
    );
}

pub(super) fn preview_item(state: &App, parent: &Element, key: &str, title: &str, meta: &str) {
    let button = state.button(parent, "", "search-pick", key, "search-preview-item");
    let body = state.node(&button, "span", "search-preview-copy", "");
    state.node(&body, "span", "search-preview-title", title);
    if !meta.is_empty() {
        state.node(&body, "span", "search-preview-meta", meta);
    }
}
