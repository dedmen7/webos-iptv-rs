use super::i18n::{message, tr};
use super::{
    App, BrowseCollection, PAGE_SIZE, Shared, SourceRefresh, View, discovery_item, focus,
    picker::Choice,
};
use crate::catalog::{BrowseFilter, Catalog, Item, Kind, ThumbSize};
use crate::movie_discovery::groups::{Group, SHELF_CARDS, Selection};
use crate::movie_discovery::{self, DiscoveryCollection, RatingOrder};

use wasm_bindgen::JsCast;
use web_sys::{Document, Element, HtmlInputElement};

mod discover;
pub(super) use discover::{Explore, explore};
pub(super) mod rails;

#[derive(Clone, Copy)]
pub(super) enum TitleIcon {
    Back,
    Play,
    Series,
    Info,
    Captions,
    Heart,
    Watched(bool),
    Follow,
    Dismiss(bool),
    Saved(bool),
    Kids,
}

impl TitleIcon {
    fn path(self) -> &'static str {
        match self {
            Self::Back => "M20 12H4m7-7-7 7 7 7",
            Self::Play => "M6 4.7Q6 2.7 7.8 3.7L21 11Q22.7 12 21 13L7.8 20.3Q6 21.3 6 19.3Z",
            Self::Series => {
                "M6 3h12M4 6h16M4 9h16a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2Z"
            }
            Self::Info => "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM12 11v6M12 7v.5",
            Self::Heart => "M12 21 3.8 13C-3 5.4 6.6 -1.3 12 5.6 17.4 -1.3 27 5.4 20.2 13Z",
            Self::Captions => {
                "M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2ZM6 12h2m4 0h6M6 16h6m4 0h2"
            }
            Self::Watched(false) => {
                "M2 12Q12 -3 22 12Q12 27 2 12ZM15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0"
            }
            Self::Watched(true) => "M4 4v6h6M4 10a9 9 0 1 1 1 7",
            Self::Follow => "M5 10a7 7 0 0 1 14 0v5l2 3H3l2-3ZM10 21h4",
            Self::Dismiss(false) => "M5 5l14 14M19 5L5 19",
            Self::Dismiss(true) => "M4 10V4m0 6h6M4 10a9 9 0 1 1 1 7",
            Self::Saved(false) => "M12 4v16M4 12h16",
            Self::Saved(true) => "M5 12l4.5 4.5L19 7",
            Self::Kids => {
                "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM8.5 10v.6m7-.6v.6M8 15q4 4 8 0"
            }
        }
    }
}

pub(super) fn set_discovery_filter(button: &Element, enabled: bool) {
    let sports = button.get_attribute("data-cmd").as_deref() == Some("show-sports");
    let label = match (sports, enabled) {
        (true, true) => tr("Sportuitzendingen verbergen bij Films"),
        (true, false) => tr("Sportuitzendingen tonen bij Films"),
        (false, true) => tr("Alleen Engels (Films & Series): Aan"),
        (false, false) => tr("Alleen Engels (Films & Series): Uit"),
    };
    button.set_text_content(Some(label));
    let _ = button.set_attribute("aria-pressed", if enabled { "true" } else { "false" });
}

pub(super) fn set_alternate_audio(button: &Element, enabled: bool) {
    let mode = if enabled {
        tr("Automatisch")
    } else {
        tr("Uit")
    };
    button.set_text_content(Some(&format!(
        "Dolby Digital 5.1 · {} · {mode}",
        tr("Andere versies")
    )));
    let _ = button.set_attribute("aria-pressed", if enabled { "true" } else { "false" });
}

fn rating_source() -> &'static str {
    crate::imdb::with_index(|source| {
        if source.is_some() {
            tr("IMDb · 7,0+ · 1.000+ stemmen")
        } else {
            tr("Aanbieder")
        }
    })
}

pub(super) fn rating_label(item: &Item, detailed: bool) -> Option<String> {
    crate::imdb::with_index(|source| {
        if let Some(index) = source {
            let score = index.lookup(item)?;
            let tenths = score.tenths();
            let mut label = format!("IMDb {}.{}", tenths / 10, tenths % 10);
            if detailed {
                label.push_str(" · ");
                label.push_str(&message(
                    "{count} stemmen",
                    &[("count", &super::i18n::grouped_count(score.votes()))],
                ));
            }
            return Some(label);
        }
        crate::catalog::format_rating(&item.rating).map(|rating| format!("★ {rating}"))
    })
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum LibrarySection {
    #[default]
    All,
    Movies,
    Series,
}

impl LibrarySection {
    const GROUPS: [Self; 2] = [Self::Movies, Self::Series];

    fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Movies => "movies",
            Self::Series => "series",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::All => tr("Alles"),
            Self::Movies => tr("Films"),
            Self::Series => tr("Series"),
        }
    }

    fn includes(self, kind: Kind) -> bool {
        match self {
            Self::All => !kind.is_live_stream(),
            Self::Movies => kind == Kind::Movie,
            Self::Series => matches!(kind, Kind::Series | Kind::Episode),
        }
    }
}

pub(super) fn select_library_section(app: &Shared, id: &str) {
    let Some(section) = std::iter::once(LibrarySection::All)
        .chain(LibrarySection::GROUPS)
        .find(|section| section.id() == id)
    else {
        return;
    };
    {
        let mut state = app.borrow_mut();
        if state.view != View::Library || state.detail.is_some() {
            return;
        }
        state.library_section = section;
        state.page = 0;
    }
    render_content(app);
}

fn episode_label(season: u32, episode: u32) -> String {
    format!("S{season:02}E{episode:02}")
}

pub(super) fn playback_time(seconds: f64) -> String {
    let seconds = seconds as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn movie_metadata(item: &Item) -> String {
    let year = item.year.get(..4).filter(|year| {
        year.bytes().all(|byte| byte.is_ascii_digit()) && !item.title.contains(year)
    });
    [year.unwrap_or_default(), item.category.as_str()]
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

pub fn render(app: &Shared) {
    let state = app.borrow();
    let nav = state.element("navigation");
    let active_tab = if state.view == View::Guide {
        View::Live
    } else {
        state.view
    };
    for view in View::ALL {
        if let Ok(Some(link)) = nav.query_selector(&format!("[data-value='{}']", view.id())) {
            link.unchecked_ref::<web_sys::HtmlElement>()
                .set_hidden(!state.supports_view(view));
            let _ = link.set_attribute(
                "aria-current",
                if active_tab == view { "page" } else { "false" },
            );
        }
    }
    let searchable = !state.family.locked && state.view != View::Settings && state.detail.is_none();
    let search = state.element("search").unchecked_into::<HtmlInputElement>();
    search.set_hidden(!searchable);
    state
        .element("search-keys")
        .unchecked_into::<web_sys::HtmlElement>()
        .set_hidden(!searchable);
    search.set_placeholder(&message(
        "Zoeken in {section}",
        &[("section", state.view.name())],
    ));
    drop(state);
    render_content(app);
}

pub fn render_content(app: &Shared) {
    // A settings preload can finish after Back has returned to the profile picker.
    if app.borrow().choosing_at_startup() {
        return;
    }
    if super::search_keyboard::is_open(&app.borrow()) {
        super::search_keyboard::refresh(&app.borrow());
        return;
    }
    super::search_keyboard::update_label(&app.borrow());
    super::player::queue_live_preload(app);
    super::load_visible_live_programmes(app);
    super::discovery::refresh_weekly(app);
    let state = app.borrow();
    let content = state.element("content");
    let loading = state.waiting_for_dashboard();
    if loading
        && state
            .document
            .get_element_by_id("catalog-loading")
            .is_some_and(|loader| {
                loader.get_attribute("data-view").as_deref() == Some(state.view.id())
                    && loader.get_attribute("data-owner").as_deref()
                        == Some(state.watch_source().as_ref())
                    && (state
                        .document
                        .get_element_by_id("continue-watching")
                        .is_none()
                        || state.rails.borrow().has_continue_row())
            })
    {
        return;
    }
    let focus_key = state.document.active_element().and_then(|element| {
        if !content.contains(Some(&element)) {
            return None;
        }
        focus_identity(&element)
    });
    let waiting_for_guide = state.view == View::Guide
        && focus_key.is_some()
        && content
            .query_selector(".guide-channel")
            .ok()
            .flatten()
            .is_none();
    let rail = rails::Position::capture(&state);
    if let Some(position) = &rail {
        position.prepare(&state);
    }
    state.rails.borrow_mut().clear_rendered();
    super::poster::discard_under(&content);
    content.set_text_content(None);
    if let Some(detail) = &state.detail {
        state.render_detail(&content, detail);
    } else if state.family.locked {
        state.render_kids(&content);
    } else if loading {
        if let Some(row) = state.view.kind().and_then(|kind| state.continue_row(kind)) {
            let results = state.browse_results(&content);
            state.catalog_display(&results);
            state.render_continue(&results, row);
            state.render_dashboard_loading(&results);
        } else {
            state.render_dashboard_loading(&content);
        }
    } else {
        match state.view {
            View::Settings => state.render_settings(&content),
            View::Guide => super::live::render_guide(&state, &content),
            _ => state.render_browse(&content),
        }
    }
    super::picker::refresh(&state);
    if !loading
        || state
            .document
            .get_element_by_id("continue-watching")
            .is_some()
    {
        rails::restore_resume(&state);
    }
    if waiting_for_guide {
        super::live::focus_guide(&state);
        return;
    }
    if let Some(key) = focus_key {
        if rail.is_some_and(|position| rails::restore(&state.document, &position.id, &key.1)) {
            return;
        }
        if let Some(element) = find_control(&content, &key) {
            focus(&state.document, &element);
            return;
        }
        if matches!(
            key.0.as_str(),
            "continue-item"
                | "discover-movie"
                | "discover-series"
                | "recommend-movie"
                | "seasonal-movie"
                | "seasonal-series"
                | "because-movie"
                | "because-series"
                | "top-movie"
                | "top-series"
                | "hero-play"
                | "hero-info"
        ) && let Some(card) = content
            .query_selector(".continue-card")
            .ok()
            .flatten()
            .or_else(|| result_element(&state, None))
        {
            focus(&state.document, &card);
            return;
        }
        if state.view == View::Guide {
            super::live::focus_guide(&state);
            return;
        }
        if key.0 == "radio-favorite"
            && let Some(station) = result_element(&state, Some(&key.1))
        {
            focus(&state.document, &station);
            return;
        }
        let was_item = matches!(key.0.as_str(), "item" | "radio-favorite");
        if was_item
            && state.view == View::Radio
            && let Ok(Some(station)) = content.query_selector(".radio-card[data-recent]")
        {
            focus(&state.document, &station);
            return;
        }
        if (was_item || (key.0 == "id" && key.1 == Choice::Category.id()))
            && let Some(first) = result_element(&state, None).or_else(|| {
                state
                    .element("navigation")
                    .query_selector("[aria-current=page]")
                    .ok()
                    .flatten()
            })
        {
            focus(&state.document, &first);
        }
    }
}

pub(super) fn episode_arrived(state: &App, series: &Item, number: (u32, u32)) {
    update_episode_rows(state, Some((series, number)));
}

pub(super) fn finish_episode_rows(app: &Shared, focused: &Element) {
    let Ok(state) = app.try_borrow() else { return };
    if state.view != View::Series || state.detail.is_some() {
        return;
    }
    for id in ["episode-rows", "follow-rows"] {
        if let Some(row) = state.document.get_element_by_id(id)
            && row.has_attribute("data-pending")
            && !row.contains(Some(focused))
        {
            let _ = row.remove_attribute("data-pending");
            update_episode_rows(&state, None);
            return;
        }
    }
}

fn update_episode_rows(state: &App, arrival: Option<(&Item, (u32, u32))>) {
    let document = &state.document;
    let (Some(follows), Some(window)) = (
        document.get_element_by_id("follow-rows"),
        document.default_view(),
    ) else {
        return;
    };
    let results = state.element("search-results");
    let news = document
        .get_element_by_id("episode-rows")
        .unwrap_or_else(|| state.episode_container(&results));
    let height = document
        .document_element()
        .map_or(0, |el| el.client_height());
    let anchor = document
        .active_element()
        .filter(|el| results.contains(Some(el)))
        .map(|el| (el.get_bounding_client_rect().top(), el));
    if arrival.is_some()
        && let Some((_, el)) = &anchor
    {
        for row in [&news, &follows] {
            if row.contains(Some(el)) {
                let _ = row.set_attribute("data-pending", "");
            }
        }
    }
    state.episode_rows(&news, &follows);
    // Keep the focused tile at the same screen coordinate when a new row appears above it.
    if let Some((top, el)) = &anchor {
        let shift = el.get_bounding_client_rect().top() - top;
        if shift.abs() >= 1. {
            // A short catalog may lack enough scroll range to keep the last tile still.
            if let Some(root) = document.document_element() {
                let gap = window.scroll_y().unwrap_or_default() + shift
                    - f64::from(root.scroll_height() - height);
                if gap > 0. {
                    let space = state.node(&results, "div", "", "");
                    let _ = space.set_attribute("style", &format!("height:{}px", gap.ceil()));
                }
            }
            window.scroll_by_with_x_and_y(0., shift);
        }
    }
    if let Some(old) = document.get_element_by_id("episode-flash") {
        old.remove();
    }
    let Some((series, number)) = arrival else {
        return;
    };
    if news.get_bounding_client_rect().top() >= 0.
        && !anchor
            .as_ref()
            .is_some_and(|(_, el)| news.contains(Some(el)))
    {
        return;
    }
    let flash = state.node(&results, "div", "", "");
    flash.set_id("episode-flash");
    let _ = flash.set_attribute("role", "status");
    if anchor.is_some_and(|(top, _)| top > f64::from(height) / 2.) {
        let _ = flash.set_attribute("data-top", "");
    }
    state.node(&flash, "span", "", tr("Nieuwe aflevering"));
    state.node(
        &flash,
        "strong",
        "",
        &movie_discovery::lookup_title(&series.title),
    );
    state.node(&flash, "b", "", &episode_label(number.0, number.1));
    wasm_bindgen_futures::spawn_local(async move {
        super::io::delay(7000).await;
        flash.remove();
    });
}

pub fn render_search(app: &Shared) {
    super::search_keyboard::update_label(&app.borrow());
    super::player::queue_live_preload(app);
    super::load_visible_live_programmes(app);
    let state = app.borrow();
    if state.family.locked
        || state.view == View::Guide
        || state.waiting_for_dashboard()
        || state
            .document
            .get_element_by_id("catalog-loading")
            .is_some()
    {
        drop(state);
        render_content(app);
        return;
    }
    if let Some(results) = state.document.get_element_by_id("search-results") {
        state.rails.borrow_mut().clear_rendered();
        super::poster::discard_under(&results);
        results.set_text_content(None);
        state.render_results(&results);
        rails::restore_resume(&state);
    }
}

pub(super) fn find_control(content: &Element, key: &(String, String)) -> Option<Element> {
    let controls = content
        .query_selector_all("button:not([disabled]), input:not([disabled])")
        .ok()?;
    (0..controls.length())
        .filter_map(|index| controls.item(index)?.dyn_into::<Element>().ok())
        .find(|el| focus_identity(el).as_ref() == Some(key))
}

pub(super) fn focus_identity(element: &Element) -> Option<(String, String)> {
    if !element.id().is_empty() {
        return Some(("id".into(), element.id()));
    }
    let value = element.get_attribute("data-value").unwrap_or_default();
    // The same station can appear in the favorite shelf and the grid.
    if value.starts_with("Radio:") && element.matches(".fav-stream-card").unwrap_or(false) {
        return Some(("radio-favorite".into(), value));
    }
    Some((element.get_attribute("data-cmd")?, value))
}

impl App {
    pub(super) fn node(&self, parent: &Element, tag: &str, class: &str, text: &str) -> Element {
        let element = self.document.create_element(tag).expect("valid element");
        if !class.is_empty() {
            element.set_class_name(class);
        }
        if !text.is_empty() {
            element.set_text_content(Some(text));
        }
        parent.append_child(&element).expect("valid DOM parent");
        element
    }

    pub(super) fn button(
        &self,
        parent: &Element,
        label: &str,
        cmd: &str,
        value: &str,
        class: &str,
    ) -> Element {
        let button = self.node(parent, "button", class, label);
        let _ = button.set_attribute("type", "button");
        let _ = button.set_attribute("data-cmd", cmd);
        let _ = button.set_attribute("data-value", value);
        button
    }

    pub(super) fn entry_field(
        &self,
        parent: &Element,
        id: &str,
        caption: &str,
        value: &str,
        kind: &str,
    ) {
        let label = self.node(parent, "label", "field", caption);
        let input = self
            .node(&label, "input", "", "")
            .unchecked_into::<HtmlInputElement>();
        input.set_id(id);
        input.set_type(kind);
        input.set_value(value);
        input.set_autocomplete("off");
        let _ = input.set_attribute("spellcheck", "false");
    }

    pub(super) fn header(&self, parent: &Element, title: &str, caption: &str) -> Element {
        let header = self.node(parent, "div", "heading", "");
        let text = self.node(&header, "div", "heading-copy", "");
        if !caption.is_empty() {
            self.node(&text, "p", "eyebrow", caption);
        }
        self.node(&text, "h1", "", title);
        header
    }

    pub(super) fn placeholder(&self, parent: &Element, text: &str) {
        self.node(parent, "p", "empty", text);
    }

    pub(super) fn poster_sized(
        &self,
        parent: &Element,
        item: &Item,
        size: ThumbSize,
        priority: super::poster::Priority,
    ) {
        let artwork = self.node(parent, "span", "artwork", "");
        if item.kind == Kind::Radio {
            let mark = self.node(&artwork, "span", "radio-mark", "♫");
            let _ = mark.set_attribute("aria-hidden", "true");
        } else {
            let clean = movie_discovery::lookup_title(&item.title);
            let initials: String = clean
                .split_whitespace()
                .filter_map(|word| word.chars().find(|ch| ch.is_alphanumeric()))
                .take(2)
                .flat_map(char::to_uppercase)
                .collect();
            let mark = self.node(&artwork, "span", "artwork-monogram", &initials);
            let _ = mark.set_attribute("aria-hidden", "true");
        }
        let (url, fallback) = item.poster_urls_for(&self.settings.source, size);
        if let Some(url) = url {
            let preview = (size == ThumbSize::Detail)
                .then(|| {
                    item.poster_urls_for(&self.settings.source, ThumbSize::Grid)
                        .0
                })
                .flatten();
            let image = self.node(&artwork, "img", "", "");
            let _ = image.set_attribute("alt", "");
            let _ = image.set_attribute("decoding", "async");
            let _ = image.set_attribute("referrerpolicy", "no-referrer");
            super::poster::mount(&image, &url, fallback.as_ref(), preview.as_ref(), priority);
        }
    }

    fn channel_monogram(title: &str) -> String {
        let mut chars: Vec<char> = Vec::with_capacity(3);
        for word in title.split(|ch: char| !ch.is_alphanumeric()) {
            if word.is_empty()
                || matches!(
                    word.to_ascii_uppercase().as_str(),
                    "HD" | "FHD" | "UHD" | "4K" | "SD" | "NL" | "BE" | "UK" | "US" | "DE" | "VIP"
                )
            {
                continue;
            }
            if let Some(first) = word.chars().next() {
                chars.extend(first.to_uppercase());
            }
            if chars.len() >= 2 {
                break;
            }
        }
        if chars.len() < 2 {
            chars.clear();
            for ch in title.chars().filter(|ch| ch.is_alphanumeric()).take(2) {
                chars.extend(ch.to_uppercase());
            }
        }
        if chars.is_empty() {
            "TV".to_owned()
        } else {
            chars.into_iter().collect()
        }
    }

    fn render_stream_badge(&self, parent: &Element, item: &Item) {
        if item.kind == Kind::Radio {
            let badge = self.node(parent, "span", "channel-badge channel-badge--radio", "♫");
            let _ = badge.set_attribute("aria-hidden", "true");
        } else {
            let badge = self.node(
                parent,
                "span",
                "channel-badge",
                &Self::channel_monogram(&item.title),
            );
            let _ = badge.set_attribute("aria-hidden", "true");
        }
    }

    pub(super) fn item_is_uhd(item: &Item) -> bool {
        let upper = item.title.to_ascii_uppercase();
        upper.contains(" 4K")
            || upper.contains("(4K")
            || upper.contains("[4K")
            || upper.contains(" UHD")
            || upper.contains("2160P")
    }

    fn render_meta_pills(&self, parent: &Element, item: &Item, extra: &[String]) {
        let row = self.node(parent, "div", "meta-pills", "");
        if let Some(rating) = rating_label(item, true) {
            self.node(&row, "span", "meta-pill meta-pill--rating", &rating);
        }
        if let Some(rel) = movie_discovery::release(item) {
            self.node(&row, "span", "meta-pill", &rel.year.to_string());
        }
        for badge in extra {
            if !badge.is_empty() {
                self.node(&row, "span", "meta-pill", badge);
            }
        }
        if Self::item_is_uhd(item) {
            self.node(&row, "span", "meta-pill meta-pill--accent", "4K");
        }
        for &genre in item.genres.iter().take(3) {
            self.node(
                &row,
                "span",
                "meta-pill meta-pill--genre",
                tr(super::picker::genre_label(genre)),
            );
        }
        if row.child_element_count() == 0 {
            if !item.category.is_empty() {
                self.node(&row, "span", "meta-pill", &item.category);
            } else {
                row.remove();
            }
        }
    }

    fn episode_count(count: usize) -> String {
        if count == 1 {
            tr("1 aflevering").to_owned()
        } else {
            message("{count} afleveringen", &[("count", &count.to_string())])
        }
    }

    fn render_settings(&self, parent: &Element) {
        let first_run = !self.settings.source.configured();
        self.header(
            parent,
            if first_run {
                tr("SIERUS instellen")
            } else {
                tr("Instellingen")
            },
            "",
        );
        let form = self.node(
            parent,
            "section",
            if first_run {
                "settings-grid settings-grid--setup"
            } else {
                "settings-grid"
            },
            "",
        );
        let phone = super::phone::available();
        let offer = (first_run && phone).then(|| {
            form.set_class_name("settings-grid settings-grid--setup with-phone");
            let card = self.node(&form, "section", "phone-offer", "");
            self.node(&card, "div", "device-pair", "");
            self.node(&card, "h2", "", tr("Instellen met telefoon"));
            self.node(&card, "p", "", tr("Scan de QR-code en plak je M3U-link of vul je Xtream-account in op je telefoon."));
            card
        });
        // Keep setup in its original focus order. Configured sources can have any number of rows.
        let (connections, preferences) = if first_run {
            (form.clone(), form.clone())
        } else {
            (
                self.node(&form, "div", "settings-column", ""),
                self.node(&form, "div", "settings-column", ""),
            )
        };
        let card_class = if first_run {
            "settings-card setup-source"
        } else {
            "settings-card"
        };
        let source = self.node(&connections, "div", card_class, "");
        self.node(
            &source,
            "h2",
            "",
            if offer.is_some() {
                tr("Invoeren op de tv")
            } else {
                tr("Tv-bron")
            },
        );
        let source_actions = self.node(&source, "div", "actions settings-source-actions", "");
        source_actions.set_id("source-actions");
        let source_status = self.node(&source, "p", "notice", "");
        source_status.set_id("source-refresh-status");
        let _ = source_status.set_attribute("role", "status");
        if phone {
            let start = self.button(
                offer.as_ref().unwrap_or(&source),
                if first_run {
                    tr("QR-code tonen")
                } else {
                    tr("Instellen met telefoon")
                },
                "phone-start",
                "",
                "phone-start",
            );
            start.set_id("phone-start");
            let _ = start.set_attribute("aria-haspopup", "dialog");
            let _ = start.set_attribute("aria-controls", "phone-dialog");
        }
        if first_run {
            let _ = source_actions.set_attribute("hidden", "");
            self.node(
                &source,
                "p",
                "muted",
                tr("Kies wat je van je IPTV-aanbieder hebt gekregen."),
            );
            let methods = self.node(&source, "div", "actions setup-methods", "");
            self.button(&methods, tr("Xtream-account"), "setup-method", "xtream", "")
                .set_id("setup-xtream");
            self.button(&methods, tr("M3U-link"), "setup-method", "m3u", "")
                .set_id("setup-m3u");
        } else {
            refresh_source_actions(self);
        }
        let blank = crate::catalog::Source::default();
        let current = if self.adding_source {
            &blank
        } else {
            &self.settings.source
        };
        let name = if self.adding_source {
            ""
        } else {
            self.settings
                .active_profile()
                .map(|profile| profile.name.as_str())
                .unwrap_or_default()
        };
        self.entry_field(&source, "source-name", tr("Naam"), name, "text");
        self.entry_field(
            &source,
            "source-server",
            tr("Xtream-server"),
            &current.server,
            "url",
        );
        let pair = self.node(&source, "div", "field-pair", "");
        pair.set_id("source-credentials");
        self.entry_field(
            &pair,
            "source-user",
            tr("Gebruikersnaam"),
            &current.username,
            "text",
        );
        self.entry_field(
            &pair,
            "source-pass",
            tr("Wachtwoord"),
            &current.password,
            "password",
        );
        self.entry_field(
            &source,
            "source-m3u",
            tr("M3U-link"),
            &current.playlist,
            if current.playlist.is_empty() {
                "url"
            } else {
                "password"
            },
        );
        self.entry_field(
            &source,
            "source-epg",
            tr("XMLTV-link"),
            &current.guide,
            if current.guide.is_empty() {
                "url"
            } else {
                "password"
            },
        );
        let backup = self.node(&preferences, "section", "settings-card backup-card", "");
        self.node(&backup, "h2", "", tr("Naar een andere tv"));
        self.node(&backup,"p","muted",tr("Neem profielen, kijkgeschiedenis en IPTV-inloggegevens mee. API-sleutels en Home Assistant blijven op dit apparaat."));
        let group = |title: &str, commands: [(&str, &str); 2]| {
            if phone {
                self.node(&backup, "h3", "", tr(title));
            }
            let actions = self.node(&backup, "div", "actions settings-source-actions", "");
            for (command, label) in commands {
                let button = self.button(&actions, tr(label), command, "", "");
                button.set_id(command);
                let _ = button.set_attribute("aria-haspopup", "dialog");
                let _ = button.set_attribute("aria-controls", "phone-dialog");
            }
        };
        if phone {
            group(
                "Op hetzelfde netwerk",
                [
                    ("direct-send", "Versturen"),
                    ("direct-receive", "Ontvangen"),
                ],
            );
        }
        group(
            "Via een bestand",
            [
                ("backup-export", "Exporteren"),
                ("backup-import", "Importeren"),
            ],
        );
        let subtitles = self.node(&connections, "div", "settings-card", "");
        self.node(&subtitles, "h2", "", tr("Online ondertitels"));
        self.entry_field(
            &subtitles,
            "source-os",
            tr("OpenSubtitles API-sleutel"),
            &self.settings.opensubtitles,
            "password",
        );
        self.entry_field(
            &subtitles,
            "source-subdl",
            tr("SubDL API-sleutel"),
            &self.settings.subdl,
            "password",
        );
        let family = self.node(&preferences, "div", "settings-card", "");
        self.node(&family, "h2", "", tr("Kinderprofiel"));
        self.node(
            &family,
            "p",
            "muted",
            tr("Alleen films en series die je zelf toestaat. Live-tv en zoeken staan uit."),
        );
        self.family_settings(&family);
        super::home::family(self, &family);
        let discovery = self.node(&preferences, "div", "settings-card", "");
        self.node(&discovery, "h2", "", tr("Aanbevelingen"));
        let lang_row = self.node(&discovery, "div", "actions settings-source-actions", "");
        for (command, enabled) in [
            ("english-vod", self.settings.english_vod),
            ("show-sports", self.settings.show_sports),
        ] {
            let toggle = self.button(&lang_row, "", command, "", "");
            toggle.set_id(command);
            set_discovery_filter(&toggle, enabled);
        }
        self.entry_field(
            &discovery,
            "source-tmdb",
            tr("TMDB API-token (optioneel)"),
            &self.settings.tmdb_token,
            "password",
        );
        if !first_run && !self.settings.source.server.is_empty() {
            let audio = self.node(&connections, "div", "settings-card", "");
            self.node(&audio, "h2", "", tr("Audio"));
            let row = self.node(&audio, "div", "actions settings-source-actions", "");
            let toggle = self.button(&row, "", "alternate-audio", "", "");
            toggle.set_id("alternate-audio");
            set_alternate_audio(&toggle, self.settings.alternate_audio);
        }
        if !first_run && !self.settings.source.server.is_empty() {
            super::player::continuity::settings(self, &preferences);
        }
        if !first_run && !self.settings_from_startup {
            super::monitor::card(self, &preferences);
            super::home::card(self, &preferences);
            super::replica::card(self, &connections);
        }
        let home = self.node(&connections, "div", "settings-card", "");
        self.node(&home, "h2", "", "Home Assistant");
        self.entry_field(
            &home,
            "playback-webhook",
            tr("Webhooklink voor afspeelstatus"),
            &self.settings.playback_webhook,
            "password",
        );
        let groups = self.node(&preferences, "div", "settings-card", "");
        self.node(&groups, "h2", "", tr("Zendergroepen"));
        let editor = self.node(&groups, "div", "", "");
        editor.set_id("group-settings");
        if first_run {
            let _ = subtitles.set_attribute("hidden", "");
            let _ = discovery.set_attribute("hidden", "");
            let _ = home.set_attribute("hidden", "");
            let _ = groups.set_attribute("hidden", "");
            for optional in ["source-name", "source-epg"] {
                if let Some(label) = self.element(optional).parent_element() {
                    let _ = label.set_attribute("hidden", "");
                }
            }
            show_setup_fields(self);
        } else {
            refresh_group_editor(self);
        }
        self.render_privacy(&preferences);
        self.button(
            if offer.is_some() { &source } else { parent },
            tr("Opslaan"),
            "save",
            "",
            "primary settings-save",
        );
    }

    fn render_privacy(&self, parent: &Element) {
        let card = self.node(parent, "section", "settings-card", "");
        let button = self.button(&card, tr("Privacy"), "privacy", "", "");
        button.set_id("privacy-toggle");
        let _ = button.set_attribute("aria-controls", "privacy-policy");
        let _ = button.set_attribute("aria-expanded", "false");
        let policy = self.node(&card, "div", "muted", "");
        policy.set_id("privacy-policy");
        let _ = policy.set_attribute("hidden", "");
        if crate::imdb::with_index(|source| source.is_some()) {
            self.node(
                &card,
                "p",
                "muted",
                "Information courtesy of IMDb (https://www.imdb.com). Used with permission.",
            );
        }
        if !self.settings.tmdb_token.is_empty() {
            let credits = self.node(&card, "section", "tmdb-credit", "");
            let _ = credits.set_attribute("aria-label", tr("Bronvermelding"));
            let logo = self.node(&credits, "img", "", "");
            let _ = logo.set_attribute("src", "tmdb-logo.png");
            let _ = logo.set_attribute("alt", "TMDB");
            self.node(
                &credits,
                "p",
                "muted",
                "This product uses the TMDB API but is not endorsed or certified by TMDB.",
            );
        }
    }

    fn render_privacy_text(&self, policy: &Element) {
        for text in [
            "SIERUS bewaart je tv-bronnen, ondertitelsleutels en kijkgeschiedenis versleuteld op je tv. SIERUS gebruikt geen advertenties of gebruiksstatistieken.",
            "Je tv vraagt lijsten, programma’s, afbeeldingen en streams rechtstreeks op bij je aanbieder of de bijbehorende servers. Voor online ondertitels vraagt je tv met jouw sleutel een titel of aflevering op bij OpenSubtitles of SubDL.",
            "Met een ingestelde Home Assistant-webhook verstuurt SIERUS het afspeeltype en de status naar die koppeling.",
            "Met een TMDB-token zoekt SIERUS vergelijkbare titels bij de film of serie die je opent.",
            "Bij instellen met je telefoon ontvangt de tv je bron via een tijdelijke pagina op je thuisnetwerk. De tv bewaart de bron pas na bevestiging.",
            "Bij directe overdracht leest je telefoon de tweede QR-code lokaal. Na je bevestiging stuurt de oude tv de versleutelde kopie rechtstreeks naar de nieuwe tv.",
            "Onder Tv-bron kun je een bron verwijderen. Je kunt je ondertitelsleutels wissen onder Online ondertitels. Verwijder de appgegevens op je tv om ook lokaal opgeslagen kijkgegevens en caches te wissen.",
            "Voor vragen over privacy kun je contact opnemen met dedmen7 via GitHub.",
        ] {
            self.node(policy, "p", "", tr(text));
        }
    }

    fn render_kids(&self, parent: &Element) {
        let home = self.node(parent, "section", "", "");
        home.set_id("kids-home");
        let header = self.node(&home, "div", "kids-navigation", "");
        self.node(&header, "h1", "", tr("Kinderen"));
        let kind = self.view.kind().unwrap_or(Kind::Movie);
        for (tab, label, cmd) in [
            (Kind::Movie, tr("Films"), "kids-movies"),
            (Kind::Series, tr("Series"), "kids-series"),
        ] {
            let button = self.button(&header, label, cmd, "", "");
            button.set_id(cmd);
            let _ =
                button.set_attribute("aria-pressed", if tab == kind { "true" } else { "false" });
        }
        self.button(&header, tr("Profiel wisselen"), "kids-profiles", "", "");
        let results = self.node(&home, "div", "", "");
        results.set_id("search-results");
        if !self.child_titles(kind) {
            self.placeholder(
                &results,
                tr("Nog niets om te kijken. Vraag je ouders om een titel toe te voegen."),
            );
        } else if let Some(catalog) = self.model.get(&kind) {
            self.render_items(&results, catalog, false);
        } else if let Some(partial) = self
            .vod_partial
            .get(&kind)
            .filter(|catalog| !catalog.items.is_empty())
        {
            self.render_items(&results, partial, false);
        } else if self.failures.contains_key(&kind) {
            self.placeholder(&results, tr("Laden mislukt. Probeer het later opnieuw."));
        } else {
            self.placeholder(&results, tr("Laden…"));
        }
    }

    fn waiting_for_dashboard(&self) -> bool {
        !self.family.locked
            && self.detail.is_none()
            && matches!(self.view, View::Movies | View::Series)
            && self.page == 0
            && self.collection.is_none()
            && self.query.trim().is_empty()
            && self.catalog_filter.is_all()
            && !self.settings.source.server.trim().is_empty()
            && self.view.kind().is_some_and(|kind| {
                !self.model.contains_key(&kind) && !self.failures.contains_key(&kind)
            })
    }

    fn render_dashboard_loading(&self, parent: &Element) {
        let loader = self.node(parent, "div", "", "");
        loader.set_id("catalog-loading");
        let _ = loader.set_attribute("data-view", self.view.id());
        let _ = loader.set_attribute("role", "status");
        let _ = loader.set_attribute("data-owner", &self.watch_source());
        if parent.id() == "content" {
            self.node(&loader, "h1", "", self.view.name());
        }
        self.node(&loader, "p", "muted", tr("Catalogus laden…"));
        let progress = self.node(&loader, "span", "startup-progress", "");
        let _ = progress.set_attribute("aria-hidden", "true");
    }

    fn catalog_sections(&self, toolbar: &Element, kind: Kind) {
        let _ = toolbar.set_attribute("data-vod", "");
        let sections = self.node(toolbar, "div", "catalog-sections", "");
        let all = if kind == Kind::Series {
            tr("Alle series")
        } else {
            tr("Alle films")
        };
        let latest = if kind == Kind::Series {
            tr("Nieuwste series")
        } else {
            tr("Nieuwste releases")
        };
        self.button(&sections, tr("Voor jou"), "catalog-section", "home", "");
        if !self.family.locked {
            self.button(&sections, tr("Vanavond"), "evening", "tonight", "")
                .set_id("evening-open");
        }
        if let Some(options) = super::picker::browse_options(self, kind) {
            super::picker::trigger(self, &sections, Choice::Category, options.heading);
        }
        if super::picker::has_catalog_groups(self, kind) {
            super::picker::trigger(self, &sections, Choice::CatalogGroups, tr("Categorieën"));
        }
        for (value, label) in [
            ("all", all),
            ("latest", latest),
            ("top-rated", tr("Hoog gewaardeerd")),
        ] {
            self.button(&sections, label, "catalog-section", value, "");
        }
    }

    fn catalog_display(&self, parent: &Element) {
        let filter_tab = self
            .view
            .kind()
            .map(|kind| Choice::for_filter(self, kind).id());
        let selected = match &self.collection {
            Some(BrowseCollection::Latest) => "latest",
            Some(BrowseCollection::Rated(_)) => "top-rated",
            Some(BrowseCollection::All) => "all",
            None if !self.catalog_filter.is_all() => filter_tab.unwrap_or_default(),
            None if !self.query.trim().is_empty() => "",
            None => "home",
            _ => "",
        };
        let layout = if selected == "home" {
            "shelves"
        } else {
            "wall"
        };
        let _ = parent.set_attribute("data-layout", layout);
        if let Ok(Some(sections)) = self.element("content").query_selector(".catalog-sections") {
            let buttons = sections.children();
            for index in 0..buttons.length() {
                if let Some(button) = buttons.item(index) {
                    let value = button.get_attribute("data-value");
                    let active = value.as_deref() == Some(selected)
                        || (!self.catalog_filter.is_all() && value.as_deref() == filter_tab);
                    let _ =
                        button.set_attribute("aria-pressed", if active { "true" } else { "false" });
                }
            }
        }
    }

    fn catalog_art(&self, card: &Element, item: &Item) {
        if !item.poster.is_empty() || !item.poster_fallback.is_empty() {
            self.poster_sized(card, item, ThumbSize::Grid, super::poster::Priority::Normal);
            let _ = card.set_attribute("data-cover", "");
        }
    }

    fn backdrop(&self, parent: &Element, item: &Item) -> bool {
        let (url, fallback) = item.backdrop_url_for(&self.settings.source);
        let Some(url) = url else {
            return false;
        };
        let scene = self.node(parent, "div", "cinema-scene", "");
        let image = self.node(&scene, "img", "", "");
        let _ = image.set_attribute("alt", "");
        let _ = image.set_attribute("decoding", "async");
        let _ = image.set_attribute("referrerpolicy", "no-referrer");
        super::poster::mount(
            &image,
            &url,
            fallback.as_ref(),
            None,
            super::poster::Priority::High,
        );
        true
    }

    fn render_browse(&self, parent: &Element) {
        if self.view != View::Radio && !self.settings.source.configured() {
            let header = self.header(parent, self.view.name(), "");
            self.button(&header, tr("Bron instellen"), "view", "settings", "primary");
            return;
        }
        let results = self.browse_results(parent);
        self.render_results(&results);
    }

    fn browse_results(&self, parent: &Element) -> Element {
        let header = self.header(parent, self.view.name(), "");
        if self.view == View::Library {
            self.render_library_tabs(parent);
        }
        if let Some(kind) = self.view.kind() {
            let toolbar = self.node(&header, "div", "catalog-toolbar", "");
            if !self.can_change_watch_profile()
                && let Some(options) = super::picker::browse_options(self, kind)
            {
                let selected = options.label(self.catalog_filter.borrowed());
                let field = self.node(&toolbar, "div", "selector", "");
                super::picker::trigger(self, &field, super::picker::Choice::Category, selected);
            }
            if self.can_change_watch_profile() {
                self.catalog_sections(&toolbar, kind);
                let actions = self.node(&toolbar, "div", "catalog-actions", "");
                let field = self.node(&actions, "div", "selector", "");
                super::picker::trigger(
                    self,
                    &field,
                    Choice::Profile,
                    self.profile_label(self.settings.watch_profile),
                );
            }
            if kind == Kind::Live {
                let actions = self.node(&toolbar, "div", "catalog-actions", "");
                if let Some(channel) = super::live::remembered_channel(self) {
                    self.button(
                        &actions,
                        tr("Laatst bekeken"),
                        "live-resume",
                        &channel.id,
                        "catalog-resume",
                    );
                }
                self.button(&actions, tr("Zenders"), "live-tools", "", "");
                self.button(&actions, tr("Programmagids"), "open-guide", "", "");
            }
        }
        if matches!(self.view, View::Live | View::Radio) {
            let hints = self.node(parent, "div", "remote-bar", "");
            let green = self.node(&hints, "span", "remote-bar-item", "");
            self.node(&green, "span", "remote-dot remote-dot--green", "");
            self.node(&green, "span", "", tr("Groene knop: Favoriet"));
            if self.view == View::Live {
                self.node(
                    &hints,
                    "span",
                    "remote-bar-item muted",
                    tr("Tijdens kijken: ▲ Gids · CH+/− Zappen"),
                );
            }
        }
        let results = self.node(parent, "section", "", "");
        results.set_id("search-results");
        results
    }

    fn render_library_tabs(&self, parent: &Element) {
        let tabs = self.node(parent, "div", "library-tabs", "");
        for section in std::iter::once(LibrarySection::All).chain(LibrarySection::GROUPS) {
            let tab = self.button(&tabs, section.label(), "library-section", section.id(), "");
            let _ = tab.set_attribute(
                "aria-pressed",
                if self.library_section == section {
                    "true"
                } else {
                    "false"
                },
            );
        }
    }

    pub(super) fn library_catalog(&self) -> Catalog {
        let prefix = format!("{}:", self.watch_source());
        let mut seen = std::collections::HashSet::new();
        let mut items: Vec<_> = self
            .library
            .series
            .iter()
            .map(|(key, progress)| (key, &progress.series))
            .chain(&self.library.recent)
            .chain(&self.library.favorites)
            .filter(|(key, item)| {
                key.starts_with(&prefix)
                    && self.library_section.includes(item.kind)
                    && seen.insert(key.as_str())
            })
            .collect();
        let updated = |key: &str| {
            self.library
                .watching
                .get(key)
                .map_or(0, |watch| watch.updated)
        };
        items.sort_by(|(left_key, left), (right_key, right)| {
            updated(right_key)
                .cmp(&updated(left_key))
                .then_with(|| left.title.cmp(&right.title))
                .then_with(|| left_key.cmp(right_key))
        });
        Catalog::new(items.into_iter().map(|(_, item)| item.clone()).collect())
    }

    fn render_results(&self, parent: &Element) {
        if matches!(self.view, View::Movies | View::Series) {
            self.catalog_display(parent);
        }
        if self.view == View::Library {
            self.render_items(parent, &self.library_catalog(), false);
        } else if let Some(kind) = self.view.kind() {
            if matches!(kind, Kind::Live | Kind::Radio)
                && self.page == 0
                && self.query.trim().is_empty()
                && self.catalog_filter.is_all()
            {
                self.render_stream_favorites(parent, kind);
            }
            if matches!(kind, Kind::Movie | Kind::Series)
                && self.query.trim().is_empty()
                && let Some(collection) = self.collection.as_ref()
            {
                self.catalog_failure(parent, kind);
                self.render_collection(parent, kind, collection);
                return;
            }
            if matches!(kind, Kind::Movie | Kind::Series)
                && self.page == 0
                && self.query.trim().is_empty()
                && self.catalog_filter.is_all()
            {
                let lang = self.language_filter(kind);
                let mut shelves = super::discovery::shelves(self, kind);
                let groups = self
                    .browse_catalog(kind)
                    .map(|catalog| catalog.selections(kind, lang))
                    .unwrap_or_default();
                let mut ranked: Vec<_> = groups.iter().collect();
                let favorites = self.settings.watch_genres.get(&self.settings.watch_profile);
                ranked.sort_by_key(|row| match row.group {
                    Group::Genre(genre) => (
                        if favorites.is_some_and(|set| set.contains(&genre)) {
                            0
                        } else {
                            1
                        },
                        std::cmp::Reverse(row.indices.len()),
                    ),
                    Group::Category(_) => (2, std::cmp::Reverse(row.indices.len())),
                    Group::Year(_) => (3, std::cmp::Reverse(0)),
                });
                if let Some(row) = self.continue_row(kind) {
                    self.render_continue(parent, row);
                }
                if kind == Kind::Series {
                    let news = self.episode_container(parent);
                    let follows = self.node(parent, "div", "", "");
                    follows.set_id("follow-rows");
                    self.episode_rows(&news, &follows);
                }
                self.render_shortcuts(parent, kind, &ranked);
                if let (Some(catalog), Some(shelves)) =
                    (self.browse_catalog(kind), shelves.as_mut())
                    && let Some((badge, hero)) =
                        super::discovery::hero_pick(shelves, &shelves.latest, catalog, lang)
                {
                    self.render_hero_spotlight(parent, badge, hero, shelves.seasonal_theme);
                    for row in [
                        &mut shelves.recommended,
                        &mut shelves.top_rated,
                        &mut shelves.popular,
                        &mut shelves.latest,
                        &mut shelves.seasonal,
                        &mut shelves.seasonal_new,
                        &mut shelves.seasonal_classics,
                    ] {
                        if row.len() > SHELF_CARDS {
                            row.retain(|item| item.id != hero.id);
                        }
                    }
                }
                if let Some(shelves) = shelves {
                    self.editorial_rows(parent, kind, &shelves);
                    if !shelves.recommended.is_empty() {
                        let profile_note = message(
                            "Profiel: {profile}",
                            &[("profile", self.profile_label(self.settings.watch_profile))],
                        );
                        let cmd = if kind == Kind::Series {
                            "discover-series"
                        } else {
                            "recommend-movie"
                        };
                        self.render_poster_shelf(
                            parent,
                            "recommended-titles",
                            tr("Aanbevolen voor jou"),
                            Some(&profile_note),
                            false,
                            rails::Row::titles(cmd, shelves.recommended, None),
                        );
                    }
                    if shelves.seasonal_theme == movie_discovery::SeasonalTheme::Christmas {
                        let cmd = if kind == Kind::Series {
                            "seasonal-series"
                        } else {
                            "seasonal-movie"
                        };
                        if shelves.seasonal_new.len() > 1 {
                            let heading = if kind == Kind::Series {
                                tr("Kerstseries · Nieuw")
                            } else {
                                tr("Kerst · Nieuw uitgebracht")
                            };
                            self.render_poster_shelf(
                                parent,
                                "seasonal-new",
                                heading,
                                Some(tr("Seizoenstip")),
                                true,
                                rails::Row::titles(
                                    cmd,
                                    shelves.seasonal_new,
                                    Some(DiscoveryCollection::SeasonalNew),
                                ),
                            );
                        }
                        if shelves.seasonal_classics.len() > 1 {
                            let heading = if kind == Kind::Series {
                                tr("Winter- & Kerstklassiekers")
                            } else {
                                tr("Kerstklassiekers")
                            };
                            self.render_poster_shelf(
                                parent,
                                "seasonal-titles",
                                heading,
                                Some(tr("Klassiekers")),
                                true,
                                rails::Row::titles(
                                    cmd,
                                    shelves.seasonal_classics,
                                    Some(DiscoveryCollection::SeasonalClassics),
                                ),
                            );
                        }
                    } else if shelves.seasonal.len() > 1 {
                        let seasonal_heading = if kind == Kind::Series {
                            tr(shelves.seasonal_theme.series_heading())
                        } else {
                            tr(shelves.seasonal_theme.movie_heading())
                        };
                        let cmd = if kind == Kind::Series {
                            "seasonal-series"
                        } else {
                            "seasonal-movie"
                        };
                        self.render_poster_shelf(
                            parent,
                            "seasonal-titles",
                            seasonal_heading,
                            Some(tr("Seizoenstip")),
                            true,
                            rails::Row::titles(
                                cmd,
                                shelves.seasonal,
                                Some(DiscoveryCollection::Seasonal(shelves.seasonal_theme)),
                            ),
                        );
                    }
                    if let Some((heading, items)) = shelves.because {
                        let cmd = if kind == Kind::Series {
                            "because-series"
                        } else {
                            "because-movie"
                        };
                        self.render_poster_shelf(
                            parent,
                            "because-watched",
                            &heading,
                            None,
                            false,
                            rails::Row::titles(cmd, items, None),
                        );
                    }
                    for (id, heading, order, titles) in [
                        (
                            "top-rated-titles",
                            tr("Hoog gewaardeerd"),
                            RatingOrder::Score,
                            shelves.top_rated,
                        ),
                        (
                            "most-voted-titles",
                            tr("Publieksfavorieten"),
                            RatingOrder::Votes,
                            shelves.popular,
                        ),
                    ] {
                        if titles.is_empty() {
                            continue;
                        }
                        let cmd = if kind == Kind::Series {
                            "top-series"
                        } else {
                            "top-movie"
                        };
                        self.render_poster_shelf(
                            parent,
                            id,
                            heading,
                            Some(if order == RatingOrder::Votes {
                                tr("Meeste stemmen")
                            } else {
                                rating_source()
                            }),
                            false,
                            rails::Row::titles(
                                cmd,
                                titles,
                                Some(DiscoveryCollection::Rated(order)),
                            ),
                        );
                    }
                    if !shelves.latest.is_empty() {
                        let (id, heading, cmd) = if kind == Kind::Series {
                            ("series-releases", tr("Nieuwste series"), "discover-series")
                        } else {
                            ("movie-releases", tr("Nieuwste releases"), "discover-movie")
                        };
                        self.render_poster_shelf(
                            parent,
                            id,
                            heading,
                            None,
                            false,
                            rails::Row::titles(
                                cmd,
                                shelves.latest,
                                Some(DiscoveryCollection::Latest),
                            ),
                        );
                    }
                }
                self.render_category_browse(parent, kind, &ranked);
            }
            self.catalog_failure(parent, kind);
            if let Some(catalog) = self.browse_catalog(kind) {
                self.render_items(parent, catalog, false);
            } else {
                self.render_incomplete_catalog(parent, kind);
            }
        }
    }

    fn render_stream_favorites(&self, parent: &Element, kind: Kind) {
        let prefix = format!("{}:{:?}:", self.source_key, kind);
        let mut favs: Vec<&Item> = self
            .library
            .favorites
            .iter()
            .filter_map(|(key, item)| {
                (key.starts_with(&prefix) && item.kind == kind).then_some(item)
            })
            .collect();
        if favs.is_empty() {
            return;
        }
        if kind == Kind::Live && super::live::customized(self) {
            let Some(catalog) = self
                .browse_catalog(kind)
                .or_else(|| self.catalog_previews.get(&kind))
            else {
                return;
            };
            let ids: std::collections::HashSet<_> =
                favs.iter().map(|item| item.id.as_str()).collect();
            favs = catalog
                .guide_channels()
                .filter(|row| ids.contains(row.id.as_str()))
                .collect();
            if favs.is_empty() {
                return;
            }
        }
        favs.sort_by(|a, b| a.title.cmp(&b.title));
        let section = self.node(parent, "section", "continue-section", "");
        section.set_id("favorite-streams");
        let header = self.node(&section, "div", "shelf-header", "");
        self.node(
            &header,
            "h2",
            "",
            if kind == Kind::Radio {
                tr("Favoriete radiozenders")
            } else {
                tr("Favoriete zenders")
            },
        );
        let grid = self.node(&section, "div", "fav-stream-grid", "");
        let now = super::io::now();
        for item in favs.into_iter().take(8) {
            let card = self.button(&grid, "", "item", &item.key(), "fav-stream-card");
            let head = self.node(&card, "span", "fav-stream-head", "");
            self.render_stream_badge(&head, item);
            let copy = self.node(&head, "span", "fav-stream-copy", "");
            self.node(&copy, "span", "fav-stream-title", &item.title);
            let sub = if kind == Kind::Live {
                super::live::programmes_for(self, &item.id, &item.epg_id, now)
                    .0
                    .map(|p| p.name().to_owned())
                    .unwrap_or_else(|| item.category.clone())
            } else {
                item.category.clone()
            };
            if !sub.is_empty() {
                self.node(&copy, "span", "fav-stream-meta", &sub);
            }
            self.node(&head, "span", "saved-mark", "★");
        }
    }

    fn render_hero_spotlight(
        &self,
        parent: &Element,
        badge: &str,
        item: &Item,
        season: movie_discovery::SeasonalTheme,
    ) {
        let is_seasonal =
            badge == season.hero_badge() && season == movie_discovery::SeasonalTheme::Christmas;
        let hero = self.node(
            parent,
            "section",
            if is_seasonal {
                "hero-spotlight hero-spotlight--seasonal"
            } else {
                "hero-spotlight"
            },
            "",
        );
        hero.set_id("hero-spotlight");
        if !self.backdrop(&hero, item)
            && (!item.poster.is_empty() || !item.poster_fallback.is_empty())
        {
            self.poster_sized(&hero, item, ThumbSize::Card, super::poster::Priority::High);
        }
        let body = self.node(&hero, "div", "hero-content", "");
        let copy = self.node(&body, "div", "hero-copy", "");
        self.node(&copy, "p", "hero-badge", tr(badge));
        let clean_title = movie_discovery::lookup_title(&item.title);
        let heading = self.node(&copy, "h2", "hero-title", &clean_title);
        self.render_meta_pills(&copy, item, &[]);
        if !item.plot.trim().is_empty() {
            self.node(&copy, "p", "hero-plot", item.plot.trim());
        }
        let actions = self.node(&copy, "div", "actions title-actions hero-actions", "");
        if item.kind == Kind::Movie {
            self.movie_button(&actions, &heading, item, "hero-play", &item.key());
        } else {
            self.title_button(
                &actions,
                tr("Bekijk serie"),
                "hero-info",
                &item.key(),
                TitleIcon::Series,
            );
        }
        let tools = self.node(&actions, "div", "title-tools", "");
        if item.kind == Kind::Movie {
            self.title_button(
                &tools,
                tr("Meer info"),
                "hero-info",
                &item.key(),
                TitleIcon::Info,
            );
        }
        let saved = self.library.favorites.contains_key(&self.library_key(item));
        self.title_button(
            &tools,
            favorite_label(saved),
            "save-title",
            &item.key(),
            TitleIcon::Saved(saved),
        );
    }

    fn catalog_failure(&self, parent: &Element, kind: Kind) {
        if let Some(error) = self.failures.get(&kind) {
            self.placeholder(parent, error);
            if matches!(kind, Kind::Movie | Kind::Series) {
                self.button(parent, tr("Verversen"), "catalog-retry", "", "primary");
            }
        }
    }

    fn render_incomplete_catalog(&self, parent: &Element, kind: Kind) {
        let partial = self.vod_partial.get(&kind);
        let preview = self.catalog_previews.get(&kind);
        match (partial, preview) {
            (Some(partial), Some(preview))
                if !self.query.is_empty() || !self.catalog_filter.is_all() =>
            {
                let items = partial.search_with_preview_language(
                    preview,
                    &self.query,
                    self.catalog_filter.borrowed(),
                    self.language_filter(kind),
                    self.browse_page_size(),
                );
                if !items.is_empty() {
                    self.render_catalog_items(parent, &items, 0);
                } else if !self.catalog_loading(kind) {
                    self.placeholder(parent, tr("Geen resultaten gevonden."));
                }
            }
            _ => {
                if let Some(catalog) = preview.or(partial) {
                    self.render_items(parent, catalog, true);
                }
            }
        }
        if self.catalog_loading(kind) {
            self.placeholder(parent, tr("Catalogus laden…"));
        }
    }

    fn render_items(&self, parent: &Element, catalog: &Catalog, preview: bool) {
        let page_size = self.browse_page_size();
        let offset = self.page * page_size;
        let limit = offset + page_size;
        let lang = self
            .view
            .kind()
            .map_or(crate::catalog::LanguageFilter::All, |kind| {
                self.language_filter(kind)
            });
        let (hits, count) = catalog.search_window(
            &self.query,
            self.catalog_filter.borrowed(),
            lang,
            offset..limit,
        );
        if count == 0 {
            if preview
                && self
                    .view
                    .kind()
                    .is_some_and(|kind| self.catalog_loading(kind))
            {
                return;
            }
            self.placeholder(
                parent,
                if self.query.trim().is_empty() {
                    tr("Geen titels in deze lijst.")
                } else {
                    tr("Geen resultaten gevonden.")
                },
            );
            return;
        }
        let items: Vec<_> = hits.iter().map(|index| &catalog.items[*index]).collect();
        if self.view == View::Library {
            self.render_library_items(parent, &items);
        } else {
            self.render_catalog_items(parent, &items, if preview { 0 } else { count });
        }
        if !preview {
            self.pagination(parent, count, offset + items.len());
        }
    }

    fn render_library_items(&self, parent: &Element, items: &[&Item]) {
        for section in LibrarySection::GROUPS {
            let mut titles = items
                .iter()
                .copied()
                .filter(|item| section.includes(item.kind))
                .peekable();
            if titles.peek().is_none() {
                continue;
            }
            let shelf = self.node(parent, "section", "library-shelf", "");
            let _ = shelf.set_attribute("data-library-section", section.id());
            if self.library_section == LibrarySection::All {
                self.node(&shelf, "h2", "", section.label());
            }
            let grid = self.node(&shelf, "div", "library-grid", "");
            for item in titles {
                self.render_library_card(&grid, item);
            }
        }
    }

    fn render_library_card(&self, parent: &Element, item: &Item) {
        let key = self.library_key(item);
        let watch = self.library.watching.get(&key);
        let (episode, position) = if let Some(progress) = self.library.series.get(&key) {
            let code = episode_label(progress.season, progress.episode);
            if progress.finished {
                let has_next = watch.and_then(|watch| watch.has_next) != Some(false);
                let label = if has_next {
                    "Volgende aflevering · na {episode}"
                } else {
                    "Laatst bekeken · {episode}"
                };
                (message(label, &[("episode", &code)]), 0.)
            } else {
                (code, self.saved_episode_position(progress))
            }
        } else {
            let code = if item.kind == Kind::Episode {
                let episode = episode_label(item.season, item.episode);
                if item.series_title.is_empty() {
                    episode
                } else {
                    format!("{} · {episode}", item.series_title)
                }
            } else {
                String::new()
            };
            (code, self.position(item))
        };
        let in_progress = position.is_finite() && position > 0.;
        let watched = !in_progress && self.is_watched(item);
        let fraction = if watched {
            Some(1.)
        } else if in_progress {
            watch
                .map(|watch| watch.duration)
                .filter(|duration| duration.is_finite() && *duration > 0.)
                .map(|duration| (position / duration).clamp(0., 1.))
        } else {
            None
        };
        let card = self.button(parent, "", "item", &item.key(), "tile library-card");
        let content = self.node(&card, "span", "library-card-content", "");
        let header = self.node(&content, "span", "library-card-header", "");
        self.node(
            &header,
            "span",
            "library-card-title",
            &movie_discovery::lookup_title(&item.title),
        );
        if self.library.favorites.contains_key(&key) {
            let star = self.node(&header, "span", "saved-mark", "★");
            let _ = star.set_attribute("aria-hidden", "true");
        }
        let status = self.node(&content, "span", "library-card-status", "");
        let resume = if in_progress {
            message("Verder vanaf {time}", &[("time", &playback_time(position))])
        } else {
            String::new()
        };
        let metadata = match (episode.is_empty(), resume.is_empty()) {
            (false, false) => format!("{episode} · {resume}"),
            (false, true) => episode,
            (true, false) => resume,
            (true, true) => movie_metadata(item),
        };
        if !metadata.is_empty() {
            self.node(&status, "span", "library-card-meta", &metadata);
        }
        if watched {
            self.node(&status, "span", "library-card-badge", tr("Gezien"));
        } else if let Some(fraction) = fraction {
            let percent = format!("{:.0}%", fraction * 100.);
            self.node(&status, "span", "library-card-badge", &percent);
        }
        if let Some(fraction) = fraction {
            let track = super::live::progress_track(self, &content);
            let _ = track.set_attribute("aria-label", tr("Kijkvoortgang"));
            super::live::set_progress_fraction(&track, fraction);
        }
    }

    fn continue_row(&self, kind: Kind) -> Option<rails::Row> {
        let prefix = format!("{}:", self.watch_source());
        let mut items: Vec<_> = self
            .library
            .recent
            .iter()
            .chain(
                self.library
                    .series
                    .iter()
                    .map(|(key, progress)| (key, &progress.series)),
            )
            .filter(|(key, item)| {
                key.starts_with(&prefix)
                    && !self.library.hidden_resume.contains(*key)
                    && (item.kind == kind || (kind == Kind::Series && item.kind == Kind::Episode))
                    && (self.settings.show_sports || !crate::audience::broadcast(item))
            })
            .filter_map(|(key, item)| {
                if item.kind == Kind::Episode
                    && self.library.series.iter().any(|(key, progress)| {
                        key.starts_with(&prefix)
                            && if item.series_id.is_empty() {
                                !item.series_title.is_empty()
                                    && progress.series.title == item.series_title
                            } else {
                                progress.series.id == item.series_id
                            }
                    })
                {
                    return None;
                }
                let watch = self.library.watching.get(key);
                let (subtitle, position) = match self.library.series.get(key) {
                    Some(progress) if progress.finished => {
                        if watch.is_some_and(|watch| {
                            watch.has_next == Some(false) || watch.new_episode.is_some()
                        }) {
                            return None;
                        }
                        let episode = episode_label(progress.season, progress.episode);
                        (
                            message(
                                "Volgende aflevering · na {episode}",
                                &[("episode", &episode)],
                            ),
                            0.,
                        )
                    }
                    Some(progress) => (
                        episode_label(progress.season, progress.episode),
                        self.saved_episode_position(progress),
                    ),
                    None if item.kind == Kind::Episode && self.position(item) > 0. => (
                        episode_label(item.season, item.episode),
                        self.position(item),
                    ),
                    None => (String::new(), self.position(item)),
                };
                if (position <= 0. && subtitle.is_empty()) || !position.is_finite() {
                    return None;
                }
                let updated = watch.map_or(0, |watch| watch.updated);
                let duration = watch.map_or(0., |watch| watch.duration);
                Some((item, subtitle, position, duration, updated))
            })
            .collect();
        items.sort_by(|left, right| {
            right
                .4
                .cmp(&left.4)
                .then_with(|| {
                    (right.0.season, right.0.episode).cmp(&(left.0.season, left.0.episode))
                })
                .then_with(|| left.0.title.cmp(&right.0.title))
                .then_with(|| left.0.id.cmp(&right.0.id))
        });
        if items.is_empty() {
            return None;
        }
        let mut episode_parents = std::collections::HashSet::new();
        let visible = items.into_iter().filter(|(item, ..)| {
            item.kind != Kind::Episode
                || episode_parents.insert((
                    item.series_id.as_str(),
                    if item.series_id.is_empty() {
                        item.series_title.as_str()
                    } else {
                        ""
                    },
                    if item.series_id.is_empty() && item.series_title.is_empty() {
                        item.id.as_str()
                    } else {
                        ""
                    },
                ))
        });
        let entries = visible
            .map(|(item, subtitle, position, duration, _)| {
                (self.library_key(item), subtitle, position, duration)
            })
            .collect();
        Some(rails::Row::Continue(entries))
    }

    fn render_continue(&self, parent: &Element, row: rails::Row) {
        let section = self.node(parent, "section", "continue-section", "");
        let header = self.node(&section, "div", "shelf-header", "");
        self.node(&header, "h2", "", tr("Verder kijken"));
        section.set_id("continue-watching");
        self.mount_rail(&section, row);
    }

    pub(super) fn title_button(
        &self,
        parent: &Element,
        label: &str,
        command: &str,
        value: &str,
        icon: TitleIcon,
    ) -> Element {
        let class = match icon {
            TitleIcon::Play | TitleIcon::Series => "title-action primary",
            TitleIcon::Back => "title-action back-button",
            _ => "title-action",
        };
        let button = self.button(parent, "", command, value, class);
        if matches!(icon, TitleIcon::Saved(true) | TitleIcon::Watched(true)) {
            let _ = button.set_attribute("data-active", "");
        }
        let _ = button.set_attribute("aria-label", label);
        self.title_icon(&button, icon);
        self.node(&button, "span", "title-label", label);
        button
    }

    fn resume_icon(&self, parent: &Element) {
        self.title_icon(parent, TitleIcon::Play);
    }

    fn title_icon(&self, parent: &Element, symbol: TitleIcon) {
        let class = if matches!(symbol, TitleIcon::Play) {
            "resume-play"
        } else {
            "title-icon"
        };
        let slot = self.node(parent, "span", class, "");
        let svg = |tag| {
            self.document
                .create_element_ns(Some("http://www.w3.org/2000/svg"), tag)
        };
        if let (Ok(icon), Ok(path)) = (svg("svg"), svg("path")) {
            let _ = icon.set_attribute("viewBox", "0 0 24 24");
            let _ = icon.set_attribute("aria-hidden", "true");
            let _ = path.set_attribute("d", symbol.path());
            let _ = icon.append_child(&path);
            let _ = slot.append_child(&icon);
        }
    }

    fn render_continue_card(
        &self,
        cards: &Element,
        item: &Item,
        subtitle: &str,
        position: f64,
        duration: f64,
    ) {
        let card = self.button(
            cards,
            "",
            "continue-item",
            &item.key(),
            "continue-card poster-card",
        );
        self.catalog_art(&card, item);
        let top = self.node(&card, "span", "card-top", "");
        if !subtitle.is_empty() {
            self.node(&top, "span", "card-pill card-pill--accent", subtitle);
        }
        if Self::item_is_uhd(item) {
            self.node(&top, "span", "card-pill", "4K");
        }
        self.resume_icon(&top);
        let title = if item.kind == Kind::Episode && !item.series_title.is_empty() {
            movie_discovery::lookup_title(&item.series_title)
        } else {
            movie_discovery::lookup_title(&item.title)
        };
        self.node(&card, "span", "poster-card-title", &title);
        let meta = if position > 0. {
            message("Verder vanaf {time}", &[("time", &playback_time(position))])
        } else {
            subtitle.to_owned()
        };
        if !meta.is_empty() {
            self.node(&card, "span", "poster-card-meta", &meta);
        }
        if position > 0. && duration > 0. {
            let track = super::live::progress_track(self, &card);
            super::live::set_progress_fraction(&track, (position / duration).clamp(0., 1.));
        }
    }

    fn render_new_episodes(&self, parent: &Element) {
        let prefix = format!("{}:Series:", self.watch_source());
        let mut episodes: Vec<_> = self
            .library
            .series
            .iter()
            .filter_map(|(key, progress)| {
                if !key.starts_with(&prefix) || self.library.hidden_resume.contains(key) {
                    return None;
                }
                let watch = self.library.watching.get(key)?;
                Some((&progress.series, watch.new_episode?, watch.updated))
            })
            .collect();
        if episodes.is_empty() {
            return;
        }
        episodes.sort_unstable_by_key(|(series, _, updated)| {
            (
                std::cmp::Reverse(*updated),
                series.title.as_str(),
                series.id.as_str(),
            )
        });
        let section = self.node(parent, "section", "continue-section", "");
        section.set_id("new-episodes");
        let header = self.node(&section, "div", "shelf-header", "");
        self.node(&header, "h2", "", tr("Nieuwe afleveringen"));
        let entries = episodes
            .into_iter()
            .map(|(series, number, _)| (self.library_key(series), number))
            .collect();
        self.mount_rail(&section, rails::Row::Episodes(entries));
    }

    fn render_episode_card(&self, cards: &Element, series: &Item, (season, episode): (u32, u32)) {
        let resume = self.series_progress(series).is_some_and(|p| p.finished)
            && self
                .library
                .watching
                .get(&self.library_key(series))
                .is_some_and(|watch| watch.new_episode == Some((season, episode)));
        let card = self.button(
            cards,
            "",
            if resume { "continue-item" } else { "item" },
            &series.key(),
            "continue-card poster-card",
        );
        self.catalog_art(&card, series);
        let top = self.node(&card, "span", "card-top", "");
        self.node(
            &top,
            "span",
            "card-pill card-pill--accent",
            &episode_label(season, episode),
        );
        self.node(
            &card,
            "span",
            "poster-card-title",
            &movie_discovery::lookup_title(&series.title),
        );
        self.node(
            &card,
            "span",
            "poster-card-meta",
            tr(if resume { "Afspelen" } else { "Bekijk serie" }),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_collection(
        &self,
        parent: &Element,
        kind: Kind,
        collection: &super::BrowseCollection,
    ) {
        let heading = match collection {
            BrowseCollection::All => {
                if let Some(catalog) = self.browse_catalog(kind) {
                    self.render_items(parent, catalog, false);
                } else {
                    self.render_incomplete_catalog(parent, kind);
                }
                return;
            }
            super::BrowseCollection::SeasonalNew => {
                if kind == Kind::Series {
                    tr("Kerstseries · Nieuw").to_owned()
                } else {
                    tr("Kerst · Nieuw uitgebracht").to_owned()
                }
            }
            super::BrowseCollection::SeasonalClassics => {
                if kind == Kind::Series {
                    tr("Winter- & Kerstklassiekers").to_owned()
                } else {
                    tr("Kerstklassiekers").to_owned()
                }
            }
            super::BrowseCollection::Seasonal(theme) => {
                if kind == Kind::Series {
                    tr(theme.series_heading()).to_owned()
                } else {
                    tr(theme.movie_heading()).to_owned()
                }
            }
            BrowseCollection::Rated(_) => tr("Hoog gewaardeerd").to_owned(),
            super::BrowseCollection::Latest => {
                if kind == Kind::Series {
                    tr("Nieuwste series").to_owned()
                } else {
                    tr("Nieuwste releases").to_owned()
                }
            }
            super::BrowseCollection::Category(name) => clean_category_label(name).to_owned(),
        };
        let heading = match self.catalog_filter.borrowed() {
            BrowseFilter::Genre(genre) => {
                format!("{} · {heading}", tr(super::picker::genre_label(genre)))
            }
            BrowseFilter::Category(name) => format!("{name} · {heading}"),
            BrowseFilter::All => heading,
        };
        let bar = self.node(parent, "div", "collection-bar", "");
        self.button(
            &bar,
            &format!("← {}", tr("Terug")),
            "close-collection",
            "",
            "collection-back",
        );
        self.node(&bar, "h2", "collection-title", &heading);
        if matches!(collection, BrowseCollection::Rated(_)) {
            self.node(&bar, "span", "shelf-tag", rating_source());
        }
        let Some(catalog) = self.browse_catalog(kind) else {
            if self.catalog_loading(kind) {
                self.placeholder(parent, tr("Catalogus laden…"));
            }
            return;
        };
        let lang = self.language_filter(kind);
        let page_size = self.browse_page_size();
        let offset = self.page * page_size;
        let limit = offset + page_size;
        let today = chrono::DateTime::from_timestamp(super::io::now(), 0)
            .map(|dt| movie_discovery::Release::from_date(dt.date_naive()));
        let (hits, count) = match collection {
            super::BrowseCollection::Category(name) => catalog.search_window(
                "",
                crate::catalog::BrowseFilter::Category(name.as_str()),
                lang,
                offset..limit,
            ),
            other => {
                let Some(today) = today else {
                    return;
                };
                let target = match other {
                    super::BrowseCollection::SeasonalNew => {
                        movie_discovery::DiscoveryCollection::SeasonalNew
                    }
                    super::BrowseCollection::SeasonalClassics => {
                        movie_discovery::DiscoveryCollection::SeasonalClassics
                    }
                    super::BrowseCollection::Seasonal(theme) => {
                        movie_discovery::DiscoveryCollection::Seasonal(*theme)
                    }
                    BrowseCollection::Rated(order) => DiscoveryCollection::Rated(*order),
                    super::BrowseCollection::Latest => movie_discovery::DiscoveryCollection::Latest,
                    BrowseCollection::All | BrowseCollection::Category(_) => {
                        unreachable!()
                    }
                };
                movie_discovery::collection_page(
                    catalog,
                    kind,
                    today,
                    lang,
                    target,
                    &self.catalog_filter,
                    offset..limit,
                )
            }
        };
        self.catalog_total(&bar, count);
        if let BrowseCollection::Rated(active) = collection {
            let group = self.node(&bar, "div", "rating-sort", "");
            let _ = group.set_attribute("role", "group");
            let _ = group.set_attribute("aria-label", tr("Hoog gewaardeerd"));
            for (order, value, label) in [
                (RatingOrder::Score, "score", tr("Hoogste cijfer")),
                (RatingOrder::Votes, "votes", tr("Meeste stemmen")),
                (RatingOrder::Newest, "newest", tr("Nieuwste eerst")),
            ] {
                if order == RatingOrder::Votes && catalog.imdb_scores.is_none() {
                    continue;
                }
                let button = self.button(&group, label, "rating-sort", value, "");
                let _ = button.set_attribute(
                    "aria-pressed",
                    if *active == order { "true" } else { "false" },
                );
            }
        }
        if count == 0 {
            self.placeholder(parent, tr("Geen titels in deze lijst."));
            return;
        }
        let items: Vec<_> = hits.iter().map(|index| &catalog.items[*index]).collect();
        self.render_catalog_items(parent, &items, count);
        self.pagination(parent, count, offset + items.len());
    }

    fn catalog_total(&self, header: &Element, count: usize) {
        let label = if count == 1 {
            tr("1 titel").to_owned()
        } else {
            message("{total} titels", &[("total", &count.to_string())])
        };
        self.node(header, "span", "catalog-total", &label);
    }

    fn render_shortcuts(&self, parent: &Element, kind: Kind, rows: &[&Selection]) {
        let Some(options) = super::picker::browse_options(self, kind) else {
            return;
        };
        let genres = matches!(options.selections.first(), Some(BrowseFilter::Genre(_)));
        let strip = self.node(parent, "div", "browse-shortcuts", "");
        let _ = strip.set_attribute("role", "group");
        let _ = strip.set_attribute("aria-label", options.heading);
        for row in rows {
            let filter = match &row.group {
                Group::Genre(genre) if genres => BrowseFilter::Genre(*genre),
                Group::Category(name) if !genres => BrowseFilter::Category(name.as_str()),
                _ => continue,
            };
            let value = super::picker::filter_key(filter);
            let button = self.button(&strip, "", "browse-shortcut", &value, "");
            super::picker::genre_icon(self, &button, &value);
            self.node(&button, "span", "shortcut-name", options.label(filter));
            self.node(
                &button,
                "span",
                "shortcut-count",
                &row.indices.len().to_string(),
            );
        }
    }

    fn render_category_browse(&self, parent: &Element, kind: Kind, rows: &[&Selection]) {
        let mut shown: Vec<(String, &[usize])> = Vec::new();
        for row in rows {
            if shown.len() == 6 {
                break;
            }
            let count = row.indices.len();
            if count < SHELF_CARDS {
                continue;
            }
            let heading = match &row.group {
                Group::Genre(genre) => tr(super::picker::genre_label(*genre)).to_owned(),
                Group::Category(name) => clean_category_label(name).to_owned(),
                Group::Year(year) => year.to_string(),
            };
            if heading.is_empty()
                || shown.iter().any(|(label, hits)| {
                    label.eq_ignore_ascii_case(&heading) || *hits == row.indices.as_ref()
                })
            {
                continue;
            }
            let id = format!("category-rail-{}", shown.len());
            let count_tag = message("{total} titels", &[("total", &count.to_string())]);
            self.render_poster_shelf(
                parent,
                &id,
                &heading,
                Some(&count_tag),
                false,
                rails::Row::Category {
                    kind,
                    indices: row.indices.clone(),
                },
            );
            shown.push((heading, &row.indices));
        }
    }

    fn render_poster_shelf(
        &self,
        parent: &Element,
        id: &str,
        heading: &str,
        subtitle: Option<&str>,
        seasonal: bool,
        row: rails::Row,
    ) {
        let section = self.node(
            parent,
            "section",
            if seasonal {
                "continue-section continue-section--seasonal"
            } else {
                "continue-section"
            },
            "",
        );
        section.set_id(id);
        let header = self.node(&section, "div", "shelf-header", "");
        self.node(&header, "h2", "", heading);
        if let Some(sub) = subtitle {
            self.node(
                &header,
                "span",
                if seasonal {
                    "shelf-tag shelf-tag--seasonal"
                } else {
                    "shelf-tag"
                },
                sub,
            );
        }
        self.mount_rail(&section, row);
    }

    fn render_editorial_card(&self, parent: &Element, item: &Item, command: &str, class: &str) {
        if command == "discover-series"
            && parent
                .parent_element()
                .is_some_and(|row| row.id() == "followed-updates")
            && let Some(follow) = self.library.follows.get(&self.library_key(item))
        {
            self.render_episode_card(parent, item, follow.latest);
            return;
        }
        let card = self.button(parent, "", command, &item.key(), class);
        self.catalog_art(&card, item);
        let top = self.node(&card, "span", "card-top", "");
        if let Some(rating) = rating_label(item, false) {
            self.node(&top, "span", "card-pill card-pill--rating", &rating);
        }
        if let Some(rel) = movie_discovery::release(item) {
            self.node(&top, "span", "card-pill", &rel.year.to_string());
        }
        if Self::item_is_uhd(item) {
            self.node(&top, "span", "card-pill card-pill--accent", "4K");
        }
        let saved = !item.kind.is_live_stream()
            && self.library.favorites.contains_key(&self.library_key(item));
        let watched = self.is_watched(item);
        if watched {
            self.node(&top, "span", "card-pill card-pill--status", tr("Gezien"));
        } else if let Some(progress) = self.series_progress(item) {
            self.node(
                &top,
                "span",
                "card-pill card-pill--status",
                &episode_label(progress.season, progress.episode),
            );
        }
        if saved {
            let star = self.node(&top, "span", "card-saved", "★");
            let _ = star.set_attribute("aria-hidden", "true");
        }
        self.node(
            &card,
            "span",
            "poster-card-title",
            &movie_discovery::lookup_title(&item.title),
        );
        let mut meta_parts: Vec<String> = Vec::new();
        if (matches!(
            self.collection,
            Some(BrowseCollection::Rated(RatingOrder::Votes))
        ) || matches!(command, "top-movie" | "top-series")
            && parent
                .parent_element()
                .is_some_and(|section| section.id() == "most-voted-titles"))
            && let Some(score) = crate::imdb::with_index(|source| source?.lookup(item))
        {
            meta_parts.push(message(
                "{count} stemmen",
                &[("count", &super::i18n::grouped_count(score.votes()))],
            ));
        }
        for &genre in item.genres.iter().take(2) {
            meta_parts.push(tr(super::picker::genre_label(genre)).to_owned());
        }
        if meta_parts.is_empty() && !item.category.is_empty() {
            meta_parts.push(item.category.clone());
        }
        if !meta_parts.is_empty() {
            self.node(&card, "span", "poster-card-meta", &meta_parts.join(" · "));
        }
        if !watched && self.position(item) > 0. {
            let key = self.library_key(item);
            if let Some(watch) = self.library.watching.get(&key)
                && watch.duration > 0.
            {
                let track = super::live::progress_track(self, &card);
                super::live::set_progress_fraction(
                    &track,
                    (self.position(item) / watch.duration).clamp(0., 1.),
                );
            }
        }
    }

    fn render_catalog_items(&self, parent: &Element, items: &[&Item], count: usize) {
        if matches!(self.view, View::Movies | View::Series) {
            if matches!(self.collection, None | Some(BrowseCollection::All)) {
                let header = self.node(parent, "div", "shelf-header catalog-grid-header", "");
                let heading = if !self.query.trim().is_empty() {
                    message(
                        "Zoekresultaten voor “{query}”",
                        &[("query", self.query.trim())],
                    )
                } else if let crate::catalog::BrowseFilter::Genre(genre) = self.catalog_filter {
                    tr(super::picker::genre_label(genre)).to_owned()
                } else if let crate::catalog::BrowseFilter::Category(name) = &self.catalog_filter {
                    name.clone()
                } else if self.view == View::Series {
                    tr("Alle series").to_owned()
                } else {
                    tr("Alle films").to_owned()
                };
                self.node(&header, "h2", "", &heading);
                if count > 0 {
                    self.catalog_total(&header, count);
                }
            }
            let grid = self.node(parent, "div", "poster-grid", "");
            if self
                .view
                .kind()
                .and_then(|kind| self.browse_catalog(kind))
                .is_some_and(|catalog| catalog.has_posters)
            {
                let _ = grid.set_attribute("data-art", "");
            }
            for item in items {
                self.render_editorial_card(&grid, item, "item", "tile poster-card");
            }
            return;
        }
        if self.view == View::Radio {
            let grid = self.node(parent, "div", "radio-grid", "");
            let first_number = self.page * self.browse_page_size() + 1;
            let last = self.last_station();
            for (index, item) in items.iter().enumerate() {
                let card = self.button(&grid, "", "item", &item.key(), "tile radio-card");
                let recent = last == Some(item.id.as_str());
                if recent {
                    let _ = card.set_attribute("data-recent", "");
                }
                let head = self.node(&card, "span", "radio-card-head", "");
                self.node(
                    &head,
                    "span",
                    "radio-number",
                    &(first_number + index).to_string(),
                );
                if self.library.favorites.contains_key(&self.library_key(item)) {
                    let star = self.node(&head, "span", "saved-mark", "★");
                    let _ = star.set_attribute("aria-hidden", "true");
                }
                self.node(&card, "span", "radio-card-title", &item.title);
                let meta = if recent {
                    tr("Laatst bekeken")
                } else if !item.category.is_empty() {
                    item.category.as_str()
                } else {
                    tr("Radio")
                };
                self.node(&card, "span", "radio-card-meta", meta);
            }
            return;
        }
        let live = self.view == View::Live;
        if live {
            let columns = self.node(parent, "div", "programme-columns", "");
            for label in [tr("Zender"), tr("Nu"), tr("Straks")] {
                self.node(&columns, "span", "", label);
            }
        }
        let list = self.node(
            parent,
            "div",
            if live {
                "result-list live-results"
            } else {
                "result-list media-results"
            },
            "",
        );
        let now = super::io::now();
        for item in items {
            let row = self.button(&list, "", "item", &item.key(), "tile result-row");
            let title = self.node(&row, "span", "result-title", "");
            if live {
                self.render_stream_badge(&title, item);
            }
            self.node(&title, "span", "tile-title", &item.title);
            let saved = self.library.favorites.contains_key(&self.library_key(item));
            if saved {
                let star = self.node(&title, "span", "saved-mark", "★");
                let _ = star.set_attribute("aria-hidden", "true");
            }
            if live {
                let _ = row.set_attribute("data-epg-id", &item.epg_id);
                let _ = row.set_attribute("data-category", &item.category);
                let guide = programme_labels(self, &item.id, &item.epg_id, &item.category, now);
                let current = self.node(&row, "span", "result-current", "");
                self.node(&current, "span", "result-programme", guide.title);
                let timeline = self.node(&current, "span", "result-timeline", "");
                let track = super::live::progress_track(self, &timeline);
                super::live::update_progress(&track, guide.current, now);
                self.node(&timeline, "span", "result-meta result-time", &guide.times);
                self.node(&row, "span", "result-next", &guide.next);
            } else {
                let metadata = movie_metadata(item);
                self.node(&row, "span", "result-meta", &metadata);
                let status = if self.is_watched(item) {
                    tr("Gezien").to_owned()
                } else if let Some(progress) = self.series_progress(item) {
                    let episode = episode_label(progress.season, progress.episode);
                    let label = if progress.finished {
                        tr("Laatst bekeken")
                    } else {
                        tr("Verder kijken")
                    };
                    format!("{label} · {episode}")
                } else if self.position(item) > 0. {
                    message(
                        "Verder vanaf {time}",
                        &[("time", &playback_time(self.position(item)))],
                    )
                } else {
                    String::new()
                };
                self.node(&row, "span", "result-meta result-status", &status);
            }
        }
    }

    fn pagination(&self, parent: &Element, count: usize, end: usize) {
        let footer = self.node(parent, "div", "pagination", "");
        self.node(
            &footer,
            "span",
            "muted",
            &message(
                "{start}–{end} van {total}",
                &[
                    (
                        "start",
                        &(self.page * self.browse_page_size() + 1).to_string(),
                    ),
                    ("end", &end.to_string()),
                    ("total", &count.to_string()),
                ],
            ),
        );
        if end < count {
            let _ = footer.set_attribute("data-more", "");
        }
    }

    fn movie_button(
        &self,
        actions: &Element,
        heading: &Element,
        item: &Item,
        command: &str,
        value: &str,
    ) {
        let position = self.position(item);
        if position < 1. {
            self.title_button(actions, tr("Afspelen"), command, value, TitleIcon::Play);
            return;
        }
        let button = self.title_button(
            actions,
            tr("Verder kijken"),
            command,
            value,
            TitleIcon::Play,
        );
        button.set_id("resume-movie");
        // Clicking the title and pressing OK on the action both resume the same movie.
        let title = heading.text_content().unwrap_or_default();
        heading.set_text_content(None);
        let label = self.node(heading, "label", "resume-name", &title);
        let _ = label.set_attribute("for", "resume-movie");
        let time = playback_time(position);
        let _ = button.set_attribute(
            "aria-label",
            &message("Verder vanaf {time}", &[("time", &time)]),
        );
        self.node(&button, "span", "resume-clock", &time);
        if let Some(watch) = self.library.watching.get(&self.library_key(item))
            && watch.duration.is_finite()
            && watch.duration > 0.
        {
            let track = super::live::progress_track(self, &button);
            let _ = track.set_attribute("aria-hidden", "true");
            super::live::set_progress_fraction(&track, (position / watch.duration).clamp(0., 1.));
        }
    }

    fn render_detail(&self, parent: &Element, detail: &super::Detail) {
        let item = &detail.item;
        if self.family.locked && (item.adult || detail.loading) {
            self.button(parent, tr("Terug"), "back", "", "");
            self.placeholder(
                parent,
                if detail.loading {
                    tr("Laden…")
                } else {
                    tr("Deze titel is niet beschikbaar.")
                },
            );
            return;
        }
        if !self.family.locked
            && let Some(page) = &detail.extra
        {
            self.render_explore(parent, page);
            return;
        }
        let series = item.kind == Kind::Series;
        let has_poster = item.poster_urls(&self.settings.source).0.is_some();
        let hero = self.node(
            parent,
            "section",
            if has_poster {
                "detail"
            } else {
                "detail text-detail"
            },
            "",
        );
        self.backdrop(&hero, item);
        if has_poster {
            self.poster_sized(
                &hero,
                item,
                ThumbSize::Detail,
                super::poster::Priority::High,
            );
        }
        let copy = self.node(&hero, "div", "detail-copy", "");
        self.title_button(&copy, tr("Terug"), "back", "", TitleIcon::Back);
        let header = self.header(
            &copy,
            &movie_discovery::lookup_title(&item.title),
            if series { tr("Serie") } else { tr("Film") },
        );
        let season_count = if series && !detail.episodes.is_empty() {
            let mut seasons: Vec<u32> = detail.episodes.iter().map(|e| e.season).collect();
            seasons.sort_unstable();
            seasons.dedup();
            seasons.len()
        } else {
            0
        };
        let mut extra_pills: Vec<String> = Vec::new();
        if series && season_count > 0 {
            let s_label = if season_count == 1 {
                tr("1 seizoen").to_owned()
            } else {
                message("{count} seizoenen", &[("count", &season_count.to_string())])
            };
            let ep_label = Self::episode_count(detail.episodes.len());
            extra_pills.push(format!("{s_label} · {ep_label}"));
        }
        let duration = crate::catalog::format_duration(&item.duration);
        if !duration.is_empty() {
            if series {
                extra_pills.push(message(
                    "~{duration} per aflevering",
                    &[("duration", &duration)],
                ));
            } else {
                extra_pills.push(duration);
            }
        }
        if item.genres.is_empty() && !item.category.is_empty() {
            extra_pills.push(clean_category_label(&item.category).to_owned());
        }
        self.render_meta_pills(&copy, item, &extra_pills);
        if let Some(reason) = super::discovery::reason(self, item) {
            self.node(&copy, "p", "discovery-reason", &reason);
        }
        let summary = item.plot.trim();
        if !summary.is_empty() {
            let plot_box = self.node(&copy, "div", "detail-overview", "");
            if series {
                self.node(
                    &plot_box,
                    "p",
                    "detail-overview-label",
                    tr("Over deze serie"),
                );
            }
            self.node(&plot_box, "p", "plot", summary);
        }
        if !item.cast.is_empty() || !item.director.is_empty() {
            let credits = self.node(&copy, "div", "detail-credits", "");
            if !item.director.is_empty() {
                let row = self.node(&credits, "p", "detail-credit-line", "");
                self.node(
                    &row,
                    "strong",
                    "",
                    &format!("{}: ", if series { tr("Maker") } else { tr("Regie") }),
                );
                self.credit_names(&row, &item.director, "d");
            }
            if !item.cast.is_empty() {
                let row = self.node(&credits, "p", "detail-credit-line", "");
                self.node(&row, "strong", "", &format!("{}: ", tr("Cast")));
                self.credit_names(&row, &item.cast, "c");
            }
        }
        let actions = self.node(&copy, "div", "actions title-actions", "");
        let series_target = self.series_target(item, &detail.episodes);
        if item.kind == Kind::Movie {
            if let Ok(Some(heading)) = header.query_selector("h1") {
                self.movie_button(&actions, &heading, item, "watch", "");
            }
        } else if series_target.is_none()
            && let Some(first) = detail.episodes.first()
        {
            let label = episode_label(first.season, first.episode);
            self.title_button(
                &actions,
                &format!("{} · {label}", tr("Afspelen")),
                "series-start",
                "",
                TitleIcon::Play,
            );
        }
        let tools = self.node(&actions, "div", "title-tools", "");
        if item.kind == Kind::Movie {
            let watched = self.is_watched(item);
            let subtitles = self.title_button(
                &tools,
                tr("Ondertitels"),
                "watch-subtitles",
                "",
                TitleIcon::Captions,
            );
            if detail.loading {
                let _ = subtitles.set_attribute("disabled", "");
            }
            if !self.family.locked && !item.id.is_empty() {
                self.title_button(
                    &tools,
                    if watched {
                        tr("Markeer als ongezien")
                    } else {
                        tr("Markeer als gezien")
                    },
                    "toggle-watched",
                    "",
                    TitleIcon::Watched(watched),
                );
            }
            if watched {
                self.node(&copy, "p", "resume-time", tr("Gezien"));
            }
        }
        if !self.family.locked {
            let saved = self.library.favorites.contains_key(&self.library_key(item));
            self.title_button(
                &tools,
                favorite_label(saved),
                "save-title",
                &item.key(),
                TitleIcon::Saved(saved),
            );
            if !item.id.is_empty() && matches!(item.kind, Kind::Movie | Kind::Series) {
                let vote = super::evening::opinion(self, item);
                let label = vote
                    .map(super::evening::label)
                    .unwrap_or_else(|| tr("Beoordelen"));
                let button = self.title_button(&tools, label, "opinion", "", TitleIcon::Heart);
                button.set_id("opinion-open");
                if vote.is_some() {
                    let _ = button.set_attribute("data-active", "");
                }
            }
            if item
                .trailer
                .as_deref()
                .and_then(crate::catalog::trailer_id)
                .is_some()
            {
                self.title_button(&tools, tr("Trailer"), "show-trailer", "", TitleIcon::Play);
            }
            self.personal_actions(&tools, detail);
            self.approval_button(&tools, detail);
        }
        if item.kind == Kind::Series {
            if let Some((episode, false)) = series_target {
                let position = self.episode_position(detail, episode);
                if position >= 1. {
                    self.node(
                        &copy,
                        "p",
                        "resume-time",
                        &format!(
                            "{} · {}",
                            episode_label(episode.season, episode.episode),
                            message("Verder vanaf {time}", &[("time", &playback_time(position))])
                        ),
                    );
                }
            } else if !detail.loading
                && detail.error.is_none()
                && let Some(progress) = self.series_progress(item)
                && progress.finished
                && series_target.is_none()
            {
                let episode = episode_label(progress.season, progress.episode);
                self.node(
                    &copy,
                    "p",
                    "resume-time",
                    &message("Laatst bekeken · {episode}", &[("episode", &episode)]),
                );
            }
            if detail.loading {
                self.placeholder(parent, tr("Afleveringen laden…"));
            } else if let Some(error) = &detail.error {
                self.placeholder(parent, error);
                self.button(
                    parent,
                    tr("Opnieuw proberen"),
                    "retry-episodes",
                    "",
                    "primary",
                );
            } else if detail.episodes.is_empty() {
                self.placeholder(parent, tr("Geen afleveringen gevonden."));
            } else {
                let season = detail.season.unwrap_or(detail.episodes[0].season);
                let mut all_seasons: Vec<u32> = detail.episodes.iter().map(|e| e.season).collect();
                all_seasons.sort_unstable();
                all_seasons.dedup();
                let episodes: Vec<_> = detail
                    .episodes
                    .iter()
                    .filter(|item| detail.season.is_none_or(|season| item.season == season))
                    .collect();
                let watched_count = episodes.iter().filter(|ep| self.is_watched(ep)).count();
                let season_bar = self.node(parent, "div", "season-bar", "");
                if all_seasons.len() == 1 {
                    self.node(
                        &season_bar,
                        "h2",
                        "season-label",
                        &message("Seizoen {season}", &[("season", &season.to_string())]),
                    );
                } else if all_seasons.len() <= 6 {
                    let tabs = self.node(&season_bar, "div", "season-tabs", "");
                    for s in &all_seasons {
                        let btn = self.button(
                            &tabs,
                            &message("Seizoen {season}", &[("season", &s.to_string())]),
                            "select-season",
                            &s.to_string(),
                            "season-tab",
                        );
                        let _ = btn.set_attribute(
                            "aria-pressed",
                            if *s == season { "true" } else { "false" },
                        );
                    }
                } else {
                    let field = self.node(&season_bar, "div", "selector", "");
                    super::picker::trigger(
                        self,
                        &field,
                        super::picker::Choice::Season,
                        &message("Seizoen {season}", &[("season", &season.to_string())]),
                    );
                }
                let count_label = if watched_count == 1 && episodes.len() == 1 {
                    tr("Gezien").to_owned()
                } else if watched_count > 0 {
                    message(
                        "{watched} van {count} afleveringen gezien",
                        &[
                            ("watched", &watched_count.to_string()),
                            ("count", &episodes.len().to_string()),
                        ],
                    )
                } else {
                    Self::episode_count(episodes.len())
                };
                self.node(&season_bar, "span", "season-count", &count_label);
                if let Some(overview) = detail.season_overviews.get(&season) {
                    self.node(parent, "p", "season-overview", overview);
                }
                let list = self.node(parent, "div", "episode-list", "");
                for episode in episodes.iter().skip(self.page * PAGE_SIZE).take(PAGE_SIZE) {
                    let tile = self.button(&list, "", "episode", &episode.id, "episode");
                    let head = self.node(&tile, "span", "episode-head", "");
                    let code = episode_label(episode.season, episode.episode);
                    self.node(&head, "span", "episode-code", &code);
                    let ep_dur = crate::catalog::format_duration(&episode.duration);
                    if !ep_dur.is_empty() {
                        self.node(&head, "span", "episode-duration", &ep_dur);
                    }
                    let ep_pos = self.episode_position(detail, episode);
                    if self.is_watched(episode) {
                        self.node(&head, "span", "episode-badge", tr("Gezien"));
                    } else if ep_pos >= 1. {
                        self.node(
                            &head,
                            "span",
                            "episode-badge episode-badge--resume",
                            &message("Verder vanaf {time}", &[("time", &playback_time(ep_pos))]),
                        );
                    } else if series_target.is_some_and(|(target, _)| target.id == episode.id) {
                        self.node(
                            &head,
                            "span",
                            "episode-badge episode-badge--resume",
                            tr("Volgende"),
                        );
                    }
                    if !episode.title.is_empty() {
                        self.node(&tile, "span", "episode-title", &episode.title);
                    }
                    if !episode.plot.trim().is_empty() {
                        self.node(&tile, "span", "episode-plot", episode.plot.trim());
                    }
                    if ep_pos >= 1. {
                        let key = self.library_key(episode);
                        if let Some(watch) = self.library.watching.get(&key)
                            && watch.duration > 0.
                        {
                            let track = super::live::progress_track(self, &tile);
                            super::live::set_progress_fraction(
                                &track,
                                (ep_pos / watch.duration).clamp(0., 1.),
                            );
                        }
                    }
                    if series_target.is_some_and(|(target, _)| target.id == episode.id) {
                        let _ = tile.set_attribute("data-resume", "");
                    }
                }
                if episodes.len() > PAGE_SIZE {
                    self.pagination(
                        parent,
                        episodes.len(),
                        ((self.page + 1) * PAGE_SIZE).min(episodes.len()),
                    );
                }
            }
        }
        self.collection_row(parent, item);
        let related_items: Vec<&Item> = detail
            .suggested_titles
            .iter()
            .filter_map(|id| discovery_item(self, item.kind, id))
            .collect();
        if !self.family.locked && !related_items.is_empty() {
            let (id, label, cmd) = if series {
                (
                    "related-series",
                    tr("Vergelijkbare series"),
                    "discover-series",
                )
            } else {
                (
                    "related-movies",
                    tr("Vergelijkbare films"),
                    "discover-movie",
                )
            };
            self.render_poster_shelf(
                parent,
                id,
                label,
                None,
                false,
                rails::Row::titles(cmd, related_items, None),
            );
        }
    }
}

fn navigate_setup(state: &App, active: &Element, key: &str) -> bool {
    if key == "ArrowUp"
        && active.matches(".settings-save").unwrap_or(false)
        && state.document.get_element_by_id("setup-xtream").is_some()
    {
        let field = if state.setup_m3u {
            "source-m3u"
        } else {
            "source-pass"
        };
        focus(&state.document, &state.element(field));
        return true;
    }
    let (method, field) = if state.setup_m3u {
        ("setup-m3u", "source-m3u")
    } else {
        ("setup-xtream", "source-server")
    };
    let target = match (active.id().as_str(), key) {
        ("phone-start", "ArrowRight" | "ArrowDown")
        | ("source-server" | "source-m3u", "ArrowUp") => method,
        ("setup-xtream" | "setup-m3u", "ArrowDown") => field,
        ("setup-xtream", "ArrowRight") => "setup-m3u",
        ("setup-m3u", "ArrowLeft") => "setup-xtream",
        ("setup-xtream" | "setup-m3u", "ArrowUp") | ("setup-xtream", "ArrowLeft") => "phone-start",
        _ => return false,
    };
    let Some(button) = state.document.get_element_by_id(target) else {
        return false;
    };
    focus(&state.document, &button);
    true
}

pub(super) fn show_setup_fields(state: &App) {
    for (id, selected) in [
        ("setup-xtream", !state.setup_m3u),
        ("setup-m3u", state.setup_m3u),
    ] {
        let _ = state
            .element(id)
            .set_attribute("aria-pressed", if selected { "true" } else { "false" });
    }
    for (id, hidden) in [
        ("source-server", state.setup_m3u),
        ("source-m3u", !state.setup_m3u),
    ] {
        if let Some(label) = state.element(id).parent_element() {
            label
                .unchecked_into::<web_sys::HtmlElement>()
                .set_hidden(hidden);
        }
    }
    state
        .element("source-credentials")
        .unchecked_into::<web_sys::HtmlElement>()
        .set_hidden(state.setup_m3u);
}

fn live_rows(state: &App) -> impl Iterator<Item = Element> {
    let rows = state
        .element("content")
        .query_selector_all(".live-results .result-row")
        .ok();
    let len = rows.as_ref().map_or(0, web_sys::NodeList::length);
    (0..len).filter_map(move |index| rows.as_ref()?.item(index)?.dyn_into::<Element>().ok())
}

fn live_id(row: &Element) -> Option<String> {
    row.get_attribute("data-value")?
        .strip_prefix("Live:")
        .map(str::to_owned)
}

pub(super) fn visible_channels_needing_programmes(state: &App) -> Vec<String> {
    let height = state
        .document
        .default_view()
        .and_then(|window| window.inner_height().ok())
        .and_then(|height| height.as_f64())
        .unwrap_or(1080.);
    live_rows(state)
        .filter(|row| {
            let rect = row.get_bounding_client_rect();
            rect.bottom() > 0. && rect.top() < height
        })
        .filter_map(|row| {
            let id = live_id(&row)?;
            let epg_id = row.get_attribute("data-epg-id").unwrap_or_default();
            let (current, next) =
                super::live::programmes_for(state, &id, &epg_id, super::io::now());
            (current.is_none() || next.is_none()).then_some(id)
        })
        .collect()
}

pub(super) fn update_live_programme(state: &App, id: &str) {
    if let Some(row) = live_rows(state).find(|row| live_id(row).as_deref() == Some(id)) {
        show_programme(state, &row);
    }
}

pub(super) fn update_live_programmes(state: &App) {
    if super::live_list_visible(state) {
        for row in live_rows(state) {
            show_programme(state, &row);
        }
    }
}

struct ProgrammeLabels<'a> {
    current: Option<&'a crate::guide::Programme>,
    title: &'a str,
    times: String,
    next: String,
}

fn programme_labels<'a>(
    state: &'a App,
    id: &str,
    epg_id: &str,
    category: &'a str,
    now: i64,
) -> ProgrammeLabels<'a> {
    let (current, next) = super::live::programmes_for(state, id, epg_id, now);
    ProgrammeLabels {
        current,
        title: current.map_or(category, crate::guide::Programme::name),
        times: current.map_or_else(String::new, |programme| {
            format!(
                "{}–{}",
                super::live::time(programme.start_unix),
                super::live::time(programme.stop_unix)
            )
        }),
        next: next.map_or_else(String::new, |programme| {
            format!(
                "{} · {}",
                super::live::time(programme.start_unix),
                programme.name()
            )
        }),
    }
}

fn show_programme(state: &App, row: &Element) {
    let Some(id) = live_id(row) else { return };
    let epg_id = row.get_attribute("data-epg-id").unwrap_or_default();
    let category = row.get_attribute("data-category").unwrap_or_default();
    let now = super::io::now();
    let guide = programme_labels(state, &id, &epg_id, &category, now);
    set_result_text(row, ".result-programme", guide.title);
    set_result_text(row, ".result-time", &guide.times);
    set_result_text(row, ".result-next", &guide.next);
    if let Ok(Some(track)) = row.query_selector(".live-progress") {
        super::live::update_progress(&track, guide.current, now);
    }
}

fn set_result_text(row: &Element, selector: &str, value: &str) {
    if let Ok(Some(text)) = row.query_selector(selector)
        && text.text_content().as_deref() != Some(value)
    {
        text.set_text_content(Some(value));
    }
}

pub(super) fn clamp_library_page(state: &mut App) {
    if state.view == View::Library && state.page > 0 {
        let (_, count) = state.library_catalog().search(&state.query, "", false, 0);
        state.page = state.page.min(count.saturating_sub(1) / PAGE_SIZE);
    }
}

pub fn focus_catalog(app: &Shared) {
    let state = app.borrow();
    let content = state.element("content");
    let preferred = [
        "[data-cmd=retry-episodes]",
        "[data-cmd=watch]",
        ".episode[data-resume]",
        "[data-cmd=series-start]",
        "[data-cmd=continue-item]",
        "[data-cmd=hero-play]",
        "[data-cmd=hero-info]",
        "[data-cmd=episode]",
    ]
    .into_iter()
    .find_map(|selector| content.query_selector(selector).ok().flatten());
    let next = preferred
        .or_else(|| content.query_selector("button, input").ok().flatten())
        .or_else(|| {
            state
                .element("navigation")
                .query_selector("[aria-current=page]")
                .ok()
                .flatten()
        });
    if let Some(next) = next {
        focus(&state.document, &next);
    }
}

fn favorite_label(saved: bool) -> &'static str {
    if saved {
        tr("Verwijder uit mijn lijst")
    } else {
        tr("Bewaar in mijn lijst")
    }
}

pub(super) fn focus_shelf(app: &Shared, key: &str, command: &str) -> bool {
    let state = app.borrow();
    let Ok(cards) = state
        .element("content")
        .query_selector_all(".continue-card")
    else {
        return false;
    };
    for index in 0..cards.length() {
        let Some(card) = cards
            .item(index)
            .and_then(|node| node.dyn_into::<Element>().ok())
        else {
            continue;
        };
        if card.get_attribute("data-value").as_deref() == Some(key)
            && card.get_attribute("data-cmd").as_deref() == Some(command)
        {
            focus(&state.document, &card);
            return true;
        }
    }
    false
}

pub fn focus_result(app: &Shared, key: &str) -> bool {
    focus_search_result(app, Some(key))
}

pub(super) fn reveal_library_card(app: &Shared, key: &str) -> bool {
    {
        let mut state = app.borrow_mut();
        if state.view != View::Library || state.detail.is_some() {
            return false;
        }
        let catalog = state.library_catalog();
        let (matches, _) = catalog.search(&state.query, "", false, usize::MAX);
        let Some(position) = matches
            .into_iter()
            .position(|index| catalog.items[index].key() == key)
        else {
            return false;
        };
        let page = position / PAGE_SIZE;
        if state.page == page {
            return false;
        }
        state.page = page;
    }
    render_content(app);
    focus_result(app, key)
}

pub fn focus_first_result(app: &Shared) -> bool {
    focus_search_result(app, None)
}

fn focus_search_result(app: &Shared, key: Option<&str>) -> bool {
    let state = app.borrow();
    let result = result_element(&state, key);
    let document = state.document.clone();
    drop(state);
    if let Some(result) = result {
        focus(&document, &result);
        return true;
    }
    false
}

pub(super) fn result_element(state: &App, key: Option<&str>) -> Option<Element> {
    let matches = state
        .element("content")
        .query_selector_all("#search-results .tile, .guide-result-tile")
        .ok()?;
    for index in 0..matches.length() {
        let Some(element) = matches
            .item(index)
            .and_then(|item| item.dyn_into::<Element>().ok())
        else {
            continue;
        };
        if key.is_none_or(|key| element.get_attribute("data-value").as_deref() == Some(key)) {
            return Some(element);
        }
    }
    None
}

pub fn refresh_group_editor(state: &App) {
    let Some(editor) = state.document.get_element_by_id("group-settings") else {
        return;
    };
    let active = state
        .document
        .active_element()
        .filter(|element| editor.contains(Some(element)))
        .map(|element| element.id());
    editor.set_text_content(None);
    let Some(catalog) = state.model.get(&Kind::Live) else {
        if state.settings.source.configured() {
            state.placeholder(&editor, tr("Zenders laden…"));
        }
        return;
    };
    if state.adding_source || catalog.categories(false).is_empty() {
        return;
    }
    let prefs = state.live_groups().cloned().unwrap_or_default();
    let groups = prefs.ordered(catalog.categories(false));
    let selection = groups.iter().position(|name| *name == state.editing_group);
    let label = selection.map_or(tr("Zendergroep kiezen"), |index| groups[index]);
    let row = state.node(&editor, "div", "actions settings-source-actions", "");
    super::picker::trigger(state, &row, Choice::Group, label);
    if let Some(index) = selection {
        let toggle = if prefs.hidden.contains(label) {
            tr("Tonen")
        } else {
            tr("Verbergen")
        };
        for (cmd, name, disabled) in [
            ("group-toggle", toggle, false),
            ("group-up", tr("Hoger"), index == 0),
            ("group-down", tr("Lager"), index + 1 == groups.len()),
        ] {
            let button = state.button(&row, name, cmd, "", "");
            button.set_id(cmd);
            if disabled {
                let _ = button.set_attribute("disabled", "");
            }
        }
    }
    if let Some(active) = active {
        let target = state
            .document
            .get_element_by_id(&active)
            .filter(|target| !target.has_attribute("disabled"))
            .unwrap_or_else(|| state.element("group-edit"));
        focus(&state.document, &target);
    }
}

pub fn refresh_source_actions(state: &App) {
    let Some(actions) = state.document.get_element_by_id("source-actions") else {
        return;
    };
    actions.set_text_content(None);
    if state.adding_source {
        state.button(&actions, tr("Annuleren"), "source-cancel", "", "");
        update_source_refresh(state);
        return;
    }
    if !state.settings.source.configured() {
        return;
    }
    let add = state.button(&actions, tr("Bron toevoegen"), "source-new", "", "");
    add.set_id("source-new");
    state
        .button(&actions, tr("Verversen"), "source-refresh", "", "")
        .set_id("source-refresh");
    for profile in &state.settings.sources {
        let id = profile.id.to_string();
        let row = state.node(&actions, "div", "actions source-profile", "");
        if Some(profile.id) == state.settings.active_source {
            state.node(&row, "span", "active-source", &profile.name);
        } else {
            state.button(&row, &profile.name, "source-switch", &id, "");
        }
        let remove = state.button(&row, tr("Verwijderen"), "source-remove", &id, "");
        let _ = remove.set_attribute(
            "aria-label",
            &message("Verwijder {name}", &[("name", &profile.name)]),
        );
    }
    update_source_refresh(state);
}

pub(super) fn update_source_refresh(state: &App) {
    let Some(status) = state.document.get_element_by_id("source-refresh-status") else {
        return;
    };
    let message = if let Some(button) = state.document.get_element_by_id("source-refresh") {
        let running = state.source_refresh_busy();
        let _ = button.set_attribute("aria-disabled", if running { "true" } else { "false" });
        if running {
            tr("Catalogus laden…")
        } else {
            match &state.source_refresh {
                SourceRefresh::Finished(Ok(())) => tr("Catalogus bijgewerkt."),
                SourceRefresh::Finished(Err(error)) => error,
                _ => "",
            }
        }
    } else {
        ""
    };
    if status.text_content().as_deref() != Some(message) {
        status.set_text_content(Some(message));
    }
}

pub(super) fn toggle_privacy(state: &App) {
    if let Some(policy) = state.document.get_element_by_id("privacy-policy") {
        let policy: web_sys::HtmlElement = policy.unchecked_into();
        let expanded = policy.hidden();
        if expanded && policy.child_element_count() == 0 {
            state.render_privacy_text(&policy);
        }
        policy.set_hidden(!expanded);
        let _ = state
            .element("privacy-toggle")
            .set_attribute("aria-expanded", if expanded { "true" } else { "false" });
    }
}

#[derive(Default)]
pub(super) struct LiveListFocus {
    last_row: Option<String>,
    pointer: Option<(i32, i32)>,
}

fn live_row(node: &Element) -> Option<Element> {
    node.closest(".live-results .result-row").ok()?
}

pub(super) fn track_live_list_focus(app: &Shared, event: &web_sys::Event, pointer: bool) {
    let Ok(state) = app.try_borrow() else { return };
    if !super::live_list_visible(&state)
        || super::picker::is_open(&state)
        || super::search_keyboard::is_open(&state)
    {
        return;
    }
    let mut navigation = state.live_list_focus.borrow_mut();
    if pointer {
        navigation.pointer = event
            .dyn_ref::<web_sys::MouseEvent>()
            .map(|event| (event.client_x(), event.client_y()));
    } else {
        navigation.pointer = None;
        let key = event
            .target()
            .and_then(|node| node.dyn_into::<Element>().ok())
            .and_then(|node| live_row(&node))
            .and_then(|row| row.get_attribute("data-value"));
        if key.is_some() {
            navigation.last_row = key;
        }
    }
}

pub(super) fn focus_pointed_live_row(app: &Shared) {
    let Ok(state) = app.try_borrow() else { return };
    if state.live_list_focus.borrow().pointer.is_none()
        || !super::live_list_visible(&state)
        || state.keyboard_visible.get()
        || super::picker::is_open(&state)
        || super::search_keyboard::is_open(&state)
    {
        return;
    }
    let Some((x, y)) = state.live_list_focus.borrow_mut().pointer.take() else {
        return;
    };
    if state
        .document
        .active_element()
        .is_some_and(|active| active.tag_name() == "INPUT")
    {
        return;
    }
    let pointed = state
        .document
        .element_from_point(x as f32, y as f32)
        .and_then(|node| live_row(&node));
    let document = state.document.clone();
    drop(state);
    if let Some(row) = pointed {
        focus(&document, &row);
    }
}

const PAGE_ITEMS: &str = "#search-results .tile, .episode-list > .episode";

pub(super) fn edge_card(
    root: &Element,
    selector: &str,
    first: bool,
    column: Option<f64>,
) -> Option<Element> {
    let cards = root.query_selector_all(selector).ok()?;
    let at = |i| cards.item(i)?.dyn_into::<Element>().ok();
    let mut index = if first {
        0
    } else {
        cards.length().checked_sub(1)?
    };
    let mut best = at(index)?;
    let Some(center) = column else {
        return Some(best);
    };
    let top = best.get_bounding_client_rect().top();
    let mut distance = f64::INFINITY;
    while let Some(card) = at(index) {
        let rect = card.get_bounding_client_rect();
        if rect.top() != top {
            break;
        }
        let offset = (rect.left() + rect.width() / 2. - center).abs();
        if offset < distance {
            best = card;
            distance = offset;
        }
        if first {
            index += 1;
        } else if index > 0 {
            index -= 1;
        } else {
            break;
        }
    }
    Some(best)
}

#[derive(Clone, Copy)]
enum PageFocus {
    Start,
    Edge,
    Column(f64),
}

fn turn_page(app: &Shared, forward: bool, anchor: PageFocus) -> bool {
    {
        let mut state = app.borrow_mut();
        if state.playback.is_some() || state.viewer_screen.is_some() || state.view == View::Guide {
            return false;
        }
        let Ok(Some(range)) = state.element("content").query_selector(".pagination") else {
            return false;
        };
        if forward {
            if !range.has_attribute("data-more") {
                return false;
            }
            state.page += 1;
        } else if state.page > 0 {
            state.page -= 1;
        } else {
            return false;
        }
        *state.live_list_focus.get_mut() = LiveListFocus::default();
    }
    render_content(app);
    let state = app.borrow();
    let column = match anchor {
        PageFocus::Column(x) => Some(x),
        _ => None,
    };
    let first = forward || matches!(anchor, PageFocus::Start);
    if let Some(target) = edge_card(&state.element("content"), PAGE_ITEMS, first, column) {
        focus(&state.document, &target);
    } else {
        drop(state);
        focus_catalog(app);
    }
    true
}

fn next_card(active: &Element, forward: bool) -> Option<Element> {
    let sibling = |node: &Element| {
        if forward {
            node.next_element_sibling()
        } else {
            node.previous_element_sibling()
        }
    };
    sibling(active).or_else(|| {
        let shelf = active.closest(".library-shelf").ok()??;
        edge_card(&sibling(&shelf)?, ".library-card", forward, None)
    })
}

fn navigate_page(app: &Shared, key: &str) -> bool {
    let state = app.borrow();
    if state.playback.is_some() || state.live_guide.is_open() {
        return false;
    }
    let Some(active) = state
        .document
        .active_element()
        .filter(|el| el.matches(PAGE_ITEMS).unwrap_or(false))
    else {
        return false;
    };
    let horizontal = matches!(key, "ArrowLeft" | "ArrowRight");
    let page_key = matches!(key, "ChannelUp" | "ChannelDown");
    let forward = matches!(key, "ArrowDown" | "ArrowRight" | "ChannelDown");
    let list = active.matches(".result-row").unwrap_or(false);
    if key == "ArrowLeft" && (list || state.view == View::Radio) {
        if !list
            && let Some(left) = active.previous_element_sibling()
            && left.get_bounding_client_rect().top() == active.get_bounding_client_rect().top()
        {
            focus(&state.document, &left);
            return true;
        }
        return super::sidebar::open(&state);
    }
    let along_list = if list { !horizontal } else { horizontal };
    if !page_key
        && along_list
        && let Some(next) = next_card(&active, forward)
    {
        focus(&state.document, &next);
        return true;
    }
    if list
        && key == "ArrowUp"
        && state.page == 0
        && state.view == View::Live
        && let Ok(Some(guide)) = state
            .element("content")
            .query_selector("[data-cmd=open-guide]")
    {
        focus(&state.document, &guide);
        return true;
    }
    let anchor = if list && (page_key || horizontal) {
        PageFocus::Start
    } else if list || horizontal {
        PageFocus::Edge
    } else {
        let rect = active.get_bounding_client_rect();
        if !page_key
            && edge_card(&state.element("content"), PAGE_ITEMS, !forward, None)
                .is_some_and(|edge| edge.get_bounding_client_rect().top() != rect.top())
        {
            return false;
        }
        PageFocus::Column(rect.left() + rect.width() / 2.)
    };
    drop(state);
    if turn_page(app, forward, anchor) {
        return true;
    }
    if horizontal && !forward {
        return super::sidebar::open(&app.borrow());
    }
    page_key || horizontal || (list && forward)
}

fn enter_live_list(app: &Shared, key: &str) -> bool {
    let state = app.borrow();
    if !super::live_list_visible(&state) {
        return false;
    }
    let active = state.document.active_element();
    let lost_focus = active
        .as_ref()
        .is_none_or(|element| element.matches("body, html").unwrap_or(false));
    if lost_focus {
        let remembered = state.live_list_focus.borrow().last_row.clone();
        if let Some(row) = remembered
            .as_deref()
            .and_then(|key| result_element(&state, Some(key)))
        {
            let document = state.document.clone();
            drop(state);
            focus(&document, &row);
            return false;
        }
    } else if key != "ArrowDown"
        || active.as_ref().is_none_or(|element| {
            !element
                .matches("#navigation [data-value='live'][aria-current='page']")
                .unwrap_or(false)
        })
    {
        return false;
    }
    let first = result_element(&state, None);
    let document = state.document.clone();
    drop(state);
    if let Some(first) = first {
        focus(&document, &first);
        return true;
    }
    false
}

pub fn navigate(app: &Shared, key: &str) -> bool {
    if matches!(key, "ChannelUp" | "ChannelDown") {
        return !super::search_keyboard::is_open(&app.borrow()) && navigate_page(app, key);
    }
    let direction = match key {
        "ArrowLeft" => (-1., 0.),
        "ArrowRight" => (1., 0.),
        "ArrowUp" => (0., -1.),
        "ArrowDown" => (0., 1.),
        _ => return false,
    };
    if super::search_keyboard::is_open(&app.borrow()) {
        super::search_keyboard::navigate(&app.borrow(), key);
        return true;
    }
    if matches!(key, "ArrowUp" | "ArrowDown") {
        focus_pointed_live_row(app);
        if enter_live_list(app, key) {
            return true;
        }
    }
    if navigate_page(app, key) {
        return true;
    }
    let state = app.borrow();
    let doc: &Document = &state.document;
    let active = doc.active_element();
    if state.family.locked
        && matches!(key, "ArrowLeft" | "ArrowRight")
        && let Some(button) = &active
        && button.matches(".kids-navigation button").unwrap_or(false)
    {
        let adjacent = if key == "ArrowRight" {
            button.next_element_sibling()
        } else {
            button.previous_element_sibling()
        };
        if let Some(target) = adjacent.filter(|el| el.tag_name() == "BUTTON") {
            focus(doc, &target);
        }
        return true;
    }
    if state.view == View::Settings
        && !state.settings.source.configured()
        && let Some(element) = &active
        && navigate_setup(&state, element, key)
    {
        return true;
    }
    if matches!(key, "ArrowLeft" | "ArrowRight")
        && let Some(card) = &active
        && card
            .matches("#search-results .poster-card, .poster-rail > .poster-card")
            .unwrap_or(false)
    {
        let adjacent = if key == "ArrowRight" {
            card.next_element_sibling()
        } else {
            card.previous_element_sibling()
        };
        if adjacent.is_none() && rails::shift(&state, card, key == "ArrowRight") {
            return true;
        }
        if let Some(next) = adjacent
            && next.get_bounding_client_rect().top() == card.get_bounding_client_rect().top()
        {
            focus(doc, &next);
        } else if key == "ArrowLeft" {
            return super::sidebar::open(&state);
        }
        return true;
    }
    if let Some(active) = &active
        && let Some(target) = picker_boundary(&state, active, key)
    {
        if target.is_same_node(Some(active)) && key == "ArrowLeft"
            || target.matches("#navigation button").unwrap_or(false)
        {
            return super::sidebar::open(&state);
        }
        focus(doc, &target);
        return true;
    }
    if state.playback.is_some()
        && !state.live_guide.is_open()
        && let Some(control) = active.as_ref()
        && state.element("player-actions").contains(Some(control))
    {
        let seek = state.element("player-seek");
        if key == "ArrowUp"
            && control.tag_name() == "BUTTON"
            && seek.get_bounding_client_rect().width() > 0.
            && !seek.has_attribute("disabled")
        {
            let _ = seek.set_attribute("data-return", &control.id());
            focus(doc, &seek);
            return true;
        }
        if key == "ArrowDown" && control.id() == "player-seek" {
            let target = seek
                .get_attribute("data-return")
                .and_then(|id| doc.get_element_by_id(&id))
                .filter(|button| {
                    button.get_bounding_client_rect().width() > 0.
                        && !button.has_attribute("disabled")
                })
                .unwrap_or_else(|| state.element("player-play"));
            let _ = seek.remove_attribute("data-return");
            focus(doc, &target);
            return true;
        }
    }
    // Keep the original up/down shortcut alongside left/right in the action row.
    if state.playback.is_none()
        && state.detail.is_some()
        && let Some(button) = &active
    {
        let shortcut = match key {
            "ArrowDown" if button.id() == "resume-movie" => {
                Some("[data-cmd=watch-subtitles]:enabled")
            }
            "ArrowUp"
                if button
                    .matches("[data-cmd=watch-subtitles]")
                    .unwrap_or(false) =>
            {
                Some("#resume-movie")
            }
            _ => None,
        };
        if let Some(selector) = shortcut
            && let Ok(Some(target)) = doc.query_selector(selector)
        {
            focus(doc, &target);
            return true;
        }
    }
    let current = active
        .as_ref()
        .filter(|element| matches!(element.tag_name().as_str(), "BUTTON" | "INPUT"))
        .map(Element::get_bounding_client_rect);
    let root = if state.live_guide.is_open() {
        state.element("live-guide-modal")
    } else if state.playback.as_ref().is_some_and(|p| p.audio.open) {
        return navigate_panel(&state, active.as_ref(), key, "audio-panel");
    } else if state.playback.as_ref().is_some_and(|play| play.panel) {
        if key == "ArrowRight"
            && let Some(button) = active.as_ref()
            && (button.id() == "subtitle-search-button" || button.has_attribute("data-lang"))
            && !state
                .element("subtitle-search-button")
                .has_attribute("hidden")
        {
            let language = button.get_attribute("data-lang").unwrap_or_default();
            drop(state);
            super::player::dispatch(app, "subs-search", &language);
            return true;
        }
        if matches!(key, "ArrowLeft" | "ArrowRight")
            && active
                .as_ref()
                .is_some_and(|button| state.element("subtitle-versions").contains(Some(button)))
        {
            drop(state);
            super::player::switch_subtitle_language(
                app,
                if key == "ArrowRight" { "1" } else { "0" },
            );
            return true;
        }
        return navigate_panel(&state, active.as_ref(), key, "subtitle-panel");
    } else if state.playback.is_some() {
        state.element("player-actions")
    } else {
        state.element("content")
    };
    let Ok(candidates) = root.query_selector_all("button:not([disabled]), input:not([disabled])")
    else {
        return false;
    };
    let towards_menu =
        key == "ArrowLeft" && state.playback.is_none() && !state.live_guide.is_open();
    if towards_menu && current.is_none() {
        return super::sidebar::open(&state);
    }
    let horizontal_actions = direction.0 != 0.
        && state.playback.is_none()
        && active
            .as_ref()
            .is_some_and(|el| el.matches(".title-actions button").unwrap_or(false));
    let settings_column = active
        .as_ref()
        .filter(|_| state.view == View::Settings)
        .and_then(|el| el.closest(".settings-column").ok().flatten())
        .map(|column| column.get_bounding_client_rect());
    // A series can have a partial last row directly above aligned recommendations.
    let series_rows = direction.1 != 0.
        && state.playback.is_none()
        && state
            .detail
            .as_ref()
            .is_some_and(|detail| detail.item.kind == Kind::Series);
    let up_from_save = state.view == View::Settings
        && state.settings.source.configured()
        && key == "ArrowUp"
        && active
            .as_ref()
            .is_some_and(|el| el.matches(".settings-save").unwrap_or(false));
    let mut best: Option<(Element, (f64, f64))> = None;
    for index in 0..candidates.length() {
        let Some(element) = candidates
            .item(index)
            .and_then(|node| node.dyn_into::<Element>().ok())
        else {
            continue;
        };
        if active.as_ref() == Some(&element) {
            continue;
        }
        if state.playback.is_some() && direction.1 == 0. && element.id() == "player-seek" {
            continue;
        }
        let rect = element.get_bounding_client_rect();
        if rect.width() <= 0. || rect.height() <= 0. {
            continue;
        }
        let score = if let Some(current) = &current {
            let same_row = rect.top() < current.bottom() && rect.bottom() > current.top();
            if (towards_menu && settings_column.is_none() || horizontal_actions) && !same_row {
                continue;
            }
            let x = rect.x() + rect.width() / 2. - current.x() - current.width() / 2.;
            let y = rect.y() + rect.height() / 2. - current.y() - current.height() / 2.;
            let forward = x * direction.0 + y * direction.1;
            if forward <= 2. {
                continue;
            }
            let across = (x * direction.1 - y * direction.0).abs();
            if let Some(column) = &settings_column {
                // Step through rows in this column, then cross only at a horizontal edge.
                let same_column = rect.left() < column.right() && rect.right() > column.left();
                if direction.0 == 0. {
                    if same_row
                        || (!same_column && !element.matches(".settings-save").unwrap_or(false))
                    {
                        continue;
                    }
                    (forward, across)
                } else if same_column {
                    if !same_row {
                        continue;
                    }
                    (0., forward)
                } else {
                    (1. + across, forward)
                }
            } else if up_from_save || series_rows {
                (forward, across)
            } else {
                (forward + across * 3., 0.)
            }
        } else {
            (index as f64, 0.)
        };
        if best
            .as_ref()
            .is_none_or(|(_, best_score)| score < *best_score)
        {
            best = Some((element, score));
        }
    }
    if let Some((element, _)) = best {
        focus(doc, &element);
        return true;
    }
    towards_menu && super::sidebar::open(&state)
}

pub(super) fn navigate_panel(state: &App, active: Option<&Element>, key: &str, id: &str) -> bool {
    let root = state.element(id);
    let Ok(controls) = root.query_selector_all("button:not([disabled])") else {
        return false;
    };
    let mut rows: Vec<(Element, Vec<Element>)> = Vec::new();
    for index in 0..controls.length() {
        let Some(element) = controls
            .item(index)
            .and_then(|node| node.dyn_into::<Element>().ok())
        else {
            continue;
        };
        let rect = element.get_bounding_client_rect();
        if rect.width() <= 0. || rect.height() <= 0. {
            continue;
        }
        let row = element
            .closest("[data-subtitle-row]")
            .ok()
            .flatten()
            .unwrap_or_else(|| element.clone());
        if let Some((last_row, buttons)) = rows.last_mut()
            && *last_row == row
        {
            buttons.push(element);
        } else {
            rows.push((row, vec![element]));
        }
    }
    let position = rows.iter().enumerate().find_map(|(row, (_, controls))| {
        controls
            .iter()
            .position(|control| Some(control) == active)
            .map(|column| (row, column))
    });
    let target = if let Some((row, column)) = position {
        let controls = &rows[row].1;
        let adjacent = |previous| {
            if previous {
                row.checked_sub(1)
            } else {
                Some(row + 1)
            }
        };
        match key {
            "ArrowLeft" => column.checked_sub(1).and_then(|index| controls.get(index)),
            "ArrowRight" => controls.get(column + 1),
            _ => adjacent(key == "ArrowUp")
                .and_then(|index| rows.get(index))
                .and_then(|(row, next)| {
                    if !row.has_attribute("data-multiple")
                        && let Some(selected) = next.iter().find(|button| {
                            button.get_attribute("aria-pressed").as_deref() == Some("true")
                        })
                    {
                        return Some(selected);
                    }
                    let center = |element: &Element| {
                        let rect = element.get_bounding_client_rect();
                        rect.x() + rect.width() / 2.
                    };
                    let origin = center(&controls[column]);
                    next.iter().min_by(|a, b| {
                        (center(a) - origin)
                            .abs()
                            .total_cmp(&(center(b) - origin).abs())
                    })
                }),
        }
    } else {
        rows.first().and_then(|(_, controls)| controls.first())
    };
    if let Some(target) = target {
        focus(&state.document, target);
    }
    true
}

pub(super) fn first_below_picker(state: &App, choice: Choice) -> Option<Element> {
    match choice {
        Choice::Category | Choice::CatalogGroups => state
            .element("content")
            .query_selector(".rating-sort [aria-pressed=true], .browse-shortcuts button, #hero-spotlight button, .continue-card, #search-results .tile")
            .ok()
            .flatten(),
        Choice::Season => state.element("content").query_selector(".episode").ok()?,
        Choice::Group | Choice::Profile | Choice::Taste => None,
    }
}

fn picker_boundary(state: &App, active: &Element, key: &str) -> Option<Element> {
    if state.can_change_watch_profile() {
        let toolbar = state
            .element("content")
            .query_selector(".catalog-toolbar")
            .ok()??;
        let profile = state.document.get_element_by_id(Choice::Profile.id())?;
        if key == "ArrowDown" && active.matches("#navigation [aria-current=page]").ok()? {
            return Some(profile);
        }
        if active.matches(".rating-sort button").ok()? {
            return match key {
                "ArrowUp" => toolbar.query_selector("[data-value=top-rated]").ok()?,
                "ArrowDown" => result_element(state, None).or_else(|| Some(active.clone())),
                "ArrowLeft" => active.previous_element_sibling().or_else(|| {
                    state
                        .element("content")
                        .query_selector(".collection-back")
                        .ok()
                        .flatten()
                }),
                "ArrowRight" => active
                    .next_element_sibling()
                    .or_else(|| Some(active.clone())),
                _ => None,
            };
        }
        if key == "ArrowRight" && active.matches(".collection-back").ok()? {
            return state
                .element("content")
                .query_selector(".rating-sort button")
                .ok()?;
        }
        if active.matches(".browse-shortcuts button").ok()? {
            return match key {
                "ArrowUp" => active
                    .parent_element()?
                    .previous_element_sibling()
                    .and_then(|row| row.query_selector("button").ok().flatten())
                    .or_else(|| {
                        toolbar
                            .query_selector(".catalog-sections [aria-pressed=true]")
                            .ok()
                            .flatten()
                    }),
                "ArrowDown" => state
                    .element("content")
                    .query_selector(".browse-shortcuts ~ * button")
                    .ok()?,
                "ArrowLeft" => active
                    .previous_element_sibling()
                    .or_else(|| Some(active.clone())),
                "ArrowRight" => active
                    .next_element_sibling()
                    .or_else(|| Some(active.clone())),
                _ => None,
            };
        }
        if toolbar.contains(Some(active)) {
            let sections = toolbar.query_selector(".catalog-sections").ok()??;
            let stacked = sections.get_bounding_client_rect().top()
                >= profile.get_bounding_client_rect().bottom();
            let in_sections = sections.contains(Some(active));
            return match key {
                "ArrowUp" if stacked && in_sections => Some(profile),
                "ArrowDown" if stacked && !in_sections => sections
                    .query_selector("[aria-pressed=true]")
                    .ok()?
                    .or_else(|| sections.first_element_child()),
                "ArrowUp" => state
                    .element("navigation")
                    .query_selector("[aria-current=page]")
                    .ok()?,
                "ArrowDown" => first_below_picker(state, Choice::Category),
                "ArrowLeft" | "ArrowRight" => {
                    let row = if !stacked {
                        "button"
                    } else if in_sections {
                        ".catalog-sections button"
                    } else {
                        ".catalog-actions button"
                    };
                    let buttons = toolbar.query_selector_all(row).ok()?;
                    let index = (0..buttons.length()).find(|&i| {
                        buttons
                            .item(i)
                            .is_some_and(|button| button.is_same_node(Some(active)))
                    })?;
                    let next = if key == "ArrowRight" {
                        (index + 1).min(buttons.length() - 1)
                    } else {
                        index.saturating_sub(1)
                    };
                    buttons.item(next)?.dyn_into().ok()
                }
                _ => None,
            };
        }
    }
    if key == "ArrowDown" && state.view == View::Library && state.detail.is_none() {
        match active.get_attribute("data-cmd").as_deref() {
            Some("view") if active.get_attribute("data-value").as_deref() == Some("library") => {
                return state
                    .element("content")
                    .query_selector(".library-tabs button[aria-pressed=true]")
                    .ok()
                    .flatten();
            }
            Some("library-section") => return result_element(state, None),
            _ => {}
        }
    }
    match key {
        "ArrowDown" => {
            let choice = Choice::from_id(&active.id())?;
            if matches!(choice, Choice::Profile) {
                first_below_picker(state, Choice::Category)
            } else {
                first_below_picker(state, choice)
            }
        }
        "ArrowUp" => {
            let choice = match active.get_attribute("data-cmd")?.as_str() {
                "episode" => Choice::Season,
                "item" => Choice::Category,
                _ => return None,
            };
            let first_tile = active.parent_element()?.first_element_child()?;
            let first_y = first_tile.get_bounding_client_rect().y();
            let active_y = active.get_bounding_client_rect().y();
            if (first_y - active_y).abs() >= 2. {
                return None;
            }
            if matches!(choice, Choice::Category)
                && state
                    .element("content")
                    .query_selector(
                        ".browse-shortcuts button, .continue-card, #hero-spotlight button",
                    )
                    .ok()
                    .flatten()
                    .is_some()
            {
                return None;
            }
            if matches!(choice, Choice::Category) && state.can_change_watch_profile() {
                if let Some(active_order) = state
                    .element("content")
                    .query_selector(".rating-sort [aria-pressed=true]")
                    .ok()?
                {
                    return Some(active_order);
                }
                let sections = state
                    .element("content")
                    .query_selector(".catalog-sections")
                    .ok()??;
                return sections
                    .query_selector("[aria-pressed=true]")
                    .ok()?
                    .or_else(|| sections.first_element_child());
            }
            state.document.get_element_by_id(choice.id()).or_else(|| {
                matches!(choice, Choice::Category)
                    .then(|| state.document.get_element_by_id(Choice::Profile.id()))
                    .flatten()
            })
        }
        _ => None,
    }
}

fn clean_category_label(raw: &str) -> &str {
    let mut trimmed = raw.trim();
    for sep in [" | ", " - ", ": ", "|", "—"] {
        if let Some((prefix, rest)) = trimmed.split_once(sep) {
            let p = prefix.trim();
            if p.len() <= 8
                && !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b' ')
                && !rest.trim().is_empty()
            {
                trimmed = rest.trim();
                break;
            }
        }
    }
    trimmed
}
