use super::i18n::{message, tr};
use super::{App, LIBRARY_KEY, Shared, View, discovery, focus, io, set_search, ui};
use crate::catalog::{BrowseFilter, Kind};
use crate::movie_discovery;
use wasm_bindgen::JsCast;
use web_sys::{Document, Element, HtmlElement, HtmlInputElement};

const MAX_RECENT_SEARCHES: usize = 3;
const PREVIEW_LIMIT: usize = 6;

pub fn build(state: &App) {
    let keys = state.element("search-keyboard-keys");
    for letters in ["1234567890", "QWERTYUIOP", "ASDFGHJKL", "ZXCVBNM"] {
        let row = state.node(&keys, "div", "search-keyboard-row", "");
        for letter in letters.chars() {
            let letter = letter.to_string();
            state.button(&row, &letter, "search-key", &letter, "");
        }
    }
    let row = state.node(&keys, "div", "search-keyboard-row", "");
    state.button(&row, "⌫", "search-key", "delete", "");
    state.button(&row, tr("Spatie"), "search-key", "space", "");
    state.button(&row, tr("Wissen"), "search-key", "clear", "");
    state.button(
        &row,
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

pub fn open(app: &Shared) {
    let state = app.borrow();
    let input = state.element("search").unchecked_into::<HtmlInputElement>();
    let document = state.document.clone();
    let panel = state
        .element("search-keyboard")
        .unchecked_into::<HtmlElement>();
    let trigger = state.element("search-keys");
    let title = state.element("search-keyboard-title");
    let first = panel
        .query_selector("[data-cmd=search-key][data-value=Q]")
        .ok()
        .flatten();
    drop(state);
    if input.hidden() {
        return;
    }
    let _ = input.blur();
    title.set_text_content(Some(&input.placeholder()));
    panel.set_hidden(false);
    let _ = trigger.set_attribute("aria-expanded", "true");
    render_chips(app);
    update_query(app);
    if let Some(first) = first {
        focus_key(&document, &first);
    }
}

pub fn hide(state: &App) {
    let results = state.element("search-keyboard-results");
    super::poster::discard_under(&results);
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
    state
        .library
        .recent_searches
        .retain(|existing| crate::catalog::fold(existing) != folded);
    state.library.recent_searches.insert(0, query);
    state.library.recent_searches.truncate(MAX_RECENT_SEARCHES);
    io::save_private(LIBRARY_KEY, &state.library);
}

fn render_chips(app: &Shared) {
    let state = app.borrow();
    let container = state.element("search-keyboard-chips");
    container.set_text_content(None);
    let mut seen = std::collections::HashSet::new();
    let mut add_chip = |label: &str, value: &str, class: &str| {
        let folded = crate::catalog::fold(value);
        if folded.is_empty() || !seen.insert(folded) {
            return;
        }
        state.button(&container, label, "search-chip", value, class);
    };
    if matches!(state.view, View::Movies | View::Series) {
        let season = discovery::current_season();
        for &term in season.quick_chips() {
            add_chip(term, term, "search-chip search-chip--seasonal");
        }
    }
    for term in &state.library.recent_searches {
        add_chip(term, term, "search-chip search-chip--recent");
    }
    let suggestions: &[&str] = match state.view {
        View::Movies | View::Series => &["4K", "Action", "Comedy", "Thriller", "Sci-Fi", "Family"],
        View::Live | View::Guide => &["NPO", "RTL", "SBS", "ESPN", "Film", "Nieuws", "Kinderen"],
        View::Radio => &["NPO", "538", "Qmusic", "Sky", "Classic"],
        View::Library | View::Settings => &["4K", "Christmas", "Action", "Comedy"],
    };
    for &term in suggestions {
        add_chip(term, term, "search-chip");
    }
}

pub fn apply_chip(app: &Shared, value: &str) {
    let input = app
        .borrow()
        .element("search")
        .unchecked_into::<HtmlInputElement>();
    input.set_value(value);
    set_search(app, value.to_owned());
    update_query(app);
    let state = app.borrow();
    if let Ok(Some(first_hit)) = state
        .element("search-keyboard-results")
        .query_selector("button")
    {
        focus_key(&state.document, &first_hit);
    }
}

pub fn pick_result(app: &Shared, key: &str) {
    remember_current_query(app);
    hide(&app.borrow());
    super::select_item(app, key, "item");
}

pub fn cycle(app: &Shared, backward: bool) {
    let state = app.borrow();
    let Ok(keys) = state
        .element("search-keyboard")
        .query_selector_all("button")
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
        focus_key(&state.document, &key);
    }
}

pub fn focus_key(document: &Document, key: &Element) {
    mark_key(document, key);
    focus(document, key);
}

pub fn mark_key(document: &Document, key: &Element) {
    if let Ok(Some(previous)) = document.query_selector("#search-keyboard [data-key-focused]") {
        let _ = previous.remove_attribute("data-key-focused");
    }
    let _ = key.set_attribute("data-key-focused", "");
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
    update_query(app);
}

pub fn handle_physical_key(app: &Shared, key: &str) -> bool {
    if key == "Backspace" {
        press(app, "delete");
        return true;
    }
    if key == " " {
        let active = app.borrow().document.active_element();
        if active.is_none_or(|el| el.tag_name() != "BUTTON") {
            press(app, "space");
            return true;
        }
        return false;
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

fn update_query(app: &Shared) {
    let state = app.borrow();
    let query_el = state.element("search-keyboard-query");
    if state.query.is_empty() {
        query_el.set_text_content(Some(tr("Typ een titel of kies een suggestie…")));
        let _ = query_el.set_attribute("data-empty", "");
    } else {
        query_el.set_text_content(Some(&state.query));
        let _ = query_el.remove_attribute("data-empty");
    }
    let count_el = state.element("search-keyboard-count");
    let results_el = state.element("search-keyboard-results");
    super::poster::discard_under(&results_el);
    results_el.set_text_content(None);

    let lang = state
        .view
        .kind()
        .map_or(crate::catalog::LanguageFilter::All, |kind| {
            state.language_filter(kind)
        });
    let query = state.query.trim();
    let owned_library = (state.view == View::Library).then(|| state.library_catalog());
    let catalog = if let Some(lib) = owned_library.as_ref() {
        Some(lib)
    } else {
        state
            .view
            .kind()
            .and_then(|kind| super::discovery_catalog(&state, kind))
    };

    let Some(catalog) = catalog else {
        count_el.set_text_content(Some(""));
        state.node(&results_el, "p", "muted", tr("Catalogus laden…"));
        return;
    };

    let (hits, total) =
        catalog.search_filtered_language(query, BrowseFilter::All, lang, PREVIEW_LIMIT);
    if query.is_empty() {
        let text = if total == 1 {
            tr("1 titel").to_owned()
        } else {
            message("{total} titels", &[("total", &total.to_string())])
        };
        count_el.set_text_content(Some(&text));
    } else {
        let text = if total == 1 {
            tr("1 resultaat").to_owned()
        } else {
            message("{total} resultaten", &[("total", &total.to_string())])
        };
        count_el.set_text_content(Some(&text));
    }
    if hits.is_empty() {
        state.node(&results_el, "p", "muted", tr("Geen resultaten gevonden."));
        return;
    }
    for index in hits {
        let item = &catalog.items[index];
        let btn = state.button(
            &results_el,
            "",
            "search-pick",
            &item.key(),
            "search-preview-item",
        );
        if matches!(item.kind, Kind::Movie | Kind::Series) {
            state.poster_sized(
                &btn,
                item,
                crate::catalog::ThumbSize::Small,
                super::poster::Priority::High,
            );
        }
        let body = state.node(&btn, "span", "search-preview-copy", "");
        let title = if matches!(item.kind, Kind::Movie | Kind::Series) {
            movie_discovery::lookup_title(&item.title)
        } else {
            item.title.clone()
        };
        state.node(&body, "span", "search-preview-title", &title);
        let mut meta_parts: Vec<String> = Vec::new();
        if let Some(rating) = crate::catalog::format_rating(&item.rating) {
            meta_parts.push(format!("★ {rating}"));
        }
        if let Some(rel) = movie_discovery::release(item) {
            meta_parts.push(rel.year.to_string());
        }
        if !item.category.is_empty() {
            meta_parts.push(item.category.clone());
        }
        if !meta_parts.is_empty() {
            state.node(
                &body,
                "span",
                "search-preview-meta",
                &meta_parts.join(" · "),
            );
        }
    }
}
