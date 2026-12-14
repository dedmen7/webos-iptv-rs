use super::i18n::{message, tr};
use super::{App, LIBRARY_KEY, Shared, View, focus, io, set_search, ui};
use crate::catalog::{BrowseFilter, Kind};
use crate::movie_discovery;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, HtmlInputElement};

const MAX_RECENT_SEARCHES: usize = 3;
const PREVIEW_LIMIT: usize = 6;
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

pub fn open(app: &Shared) {
    let state = app.borrow();
    let input = state.element("search").unchecked_into::<HtmlInputElement>();
    if input.hidden() {
        return;
    }
    input.set_value(&state.query);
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
    let Some(view) = SCOPES.into_iter().find(|view| view.id() == id) else {
        return;
    };
    if app.borrow().view != view {
        super::switch_view(app, view);
        render_controls(&app.borrow());
    }
}

fn history_key(state: &App) -> String {
    format!("{}:{}", state.watch_source(), state.view.id())
}

fn render_controls(state: &App) {
    let scopes = state.element("search-scopes").children();
    for index in 0..scopes.length() {
        if let Some(button) = scopes.item(index) {
            let id = button.get_attribute("data-value").unwrap_or_default();
            let _ = button.set_attribute(
                "aria-pressed",
                if id == state.view.id() {
                    "true"
                } else {
                    "false"
                },
            );
            button
                .unchecked_into::<HtmlElement>()
                .set_hidden(id != "radio" && !state.settings.source.configured());
        }
    }
    let container = state.element("search-keyboard-chips");
    container.set_text_content(None);
    let suggestions = if matches!(state.view, View::Movies | View::Series) {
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

pub fn hide(state: &App) {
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
    }
    hide(&app.borrow());
    ui::render_content(app);
    super::discovery::check_series(app);
    if !show_results || !ui::focus_first_result(app) {
        let state = app.borrow();
        focus(&state.document, &state.element("search-keys"));
    }
}

fn remember_current_query(app: &Shared) {
    let mut state = app.borrow_mut();
    let query = state.query.trim().to_owned();
    if query.len() < 2 {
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
        .query_selector("button")
    {
        focus(&state.document, &first_hit);
    }
}

pub fn pick_result(app: &Shared, key: &str) {
    remember_current_query(app);
    hide(&app.borrow());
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
            .query_selector("button")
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
        (Some("search-pick"), "ArrowDown") => active.next_element_sibling(),
        (Some("search-pick"), "ArrowUp") => {
            active.previous_element_sibling().or_else(selected_scope)
        }
        (Some("search-scope"), "ArrowRight") => active
            .next_element_sibling()
            .filter(|next| !next.has_attribute("hidden"))
            .or_else(|| {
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
        (Some("search-key" | "search-scope" | "search-chip"), "ArrowLeft") => active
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
        .and_then(|active| active.get_attribute("data-value"));
    results.set_text_content(None);
    render_results(state);
    if let Some(previous) = previous {
        let options = results.children();
        if let Some(hit) = (0..options.length())
            .filter_map(|index| options.item(index))
            .find(|hit| hit.get_attribute("data-value").as_ref() == Some(&previous))
            .or_else(|| results.query_selector("button").ok().flatten())
        {
            focus(&state.document, &hit);
        } else {
            focus_first_key(state);
        }
    }
}

fn render_results(state: &App) {
    let count_el = state.element("search-keyboard-count");
    let results_el = state.element("search-keyboard-results");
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
        let title = if matches!(item.kind, Kind::Movie | Kind::Series) {
            movie_discovery::lookup_title(&item.title)
        } else {
            item.title.clone()
        };
        let mut meta_parts: Vec<String> = Vec::new();
        if let Some(rating) = crate::catalog::format_rating(&item.rating) {
            meta_parts.push(format!("★ {rating}"));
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
            &results_el,
            &item.key(),
            &title,
            &meta_parts.join(" · "),
        );
    }
}

pub(super) fn preview_item(state: &App, parent: &Element, key: &str, title: &str, meta: &str) {
    let button = state.button(parent, "", "search-pick", key, "search-preview-item");
    let body = state.node(&button, "span", "search-preview-copy", "");
    state.node(&body, "span", "search-preview-title", title);
    if !meta.is_empty() {
        state.node(&body, "span", "search-preview-meta", meta);
    }
}
