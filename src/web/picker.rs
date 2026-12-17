use super::i18n::{message, tr};
use super::{App, Shared, focus, profiles, ui};
use crate::catalog::{BrowseFilter, Genre, Kind};
use std::collections::BTreeSet;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, KeyboardEvent};

// Whole rows at every supported grid width (two, three or four columns).
const GROUP_PAGE: usize = 24;

struct Options {
    selected: String,
    choices: Vec<(String, String)>,
    start: usize,
    total: usize,
}

impl Options {
    fn list(selected: String, choices: Vec<(String, String)>) -> Self {
        Self {
            selected,
            total: choices.len(),
            choices,
            start: 0,
        }
    }
}

pub(super) struct BrowseOptions<'a> {
    pub heading: &'static str,
    all_label: &'static str,
    pub selections: Vec<BrowseFilter<&'a str>>,
}

impl BrowseOptions<'_> {
    pub fn label<'a>(&self, selection: BrowseFilter<&'a str>) -> &'a str {
        match selection {
            BrowseFilter::All => self.all_label,
            BrowseFilter::Category(name) => name,
            BrowseFilter::Genre(genre) => tr(genre_label(genre)),
        }
    }
}

pub(super) fn browse_options(state: &App, kind: Kind) -> Option<BrowseOptions<'_>> {
    Choice::Category.browse(state, kind)
}

pub(super) fn has_catalog_groups(state: &App, kind: Kind) -> bool {
    if !matches!(kind, Kind::Movie | Kind::Series) {
        return false;
    }
    let lang = state.language_filter(kind);
    state.browse_catalog(kind).is_some_and(|catalog| {
        catalog.genres_for(lang).len() > 1 && catalog.categories_for(lang).len() > 1
    })
}

impl Choice {
    pub(super) fn for_filter(state: &App, kind: Kind) -> Self {
        if matches!(state.catalog_filter, BrowseFilter::Category(_))
            && has_catalog_groups(state, kind)
        {
            Self::CatalogGroups
        } else {
            Self::Category
        }
    }

    pub(super) fn browse(self, state: &App, kind: Kind) -> Option<BrowseOptions<'_>> {
        let catalog = state.browse_catalog(kind)?;
        let lang = state.language_filter(kind);
        let genres = catalog.genres_for(lang);
        let categories = catalog.categories_for(lang);
        let vod = matches!(kind, Kind::Movie | Kind::Series);
        if matches!(self, Self::CatalogGroups) && !has_catalog_groups(state, kind) {
            return None;
        }
        if matches!(self, Self::Category)
            && genres.len() > 1
            && (vod || categories.len() < 2 || catalog.genre_covers_at_least_half_for(lang))
        {
            let mut selections: Vec<_> = genres.iter().copied().collect();
            selections.sort_by_key(|&genre| tr(genre_label(genre)));
            return Some(BrowseOptions {
                heading: if vod { tr("Genres") } else { tr("Genre") },
                all_label: tr("Alle genres"),
                selections: selections.into_iter().map(BrowseFilter::Genre).collect(),
            });
        }

        let groups = (kind == Kind::Live).then(|| state.live_groups()).flatten();
        let names = if let Some(groups) = groups {
            groups
                .ordered(categories)
                .into_iter()
                .filter(|name| !groups.hidden.contains(*name))
                .collect::<Vec<_>>()
        } else {
            categories.iter().map(String::as_str).collect()
        };
        (names.len() > 1).then(|| BrowseOptions {
            heading: if vod {
                tr("Categorieën")
            } else {
                tr("Categorie")
            },
            all_label: tr("Alle categorieën"),
            selections: names.into_iter().map(BrowseFilter::Category).collect(),
        })
    }
}

pub(super) fn genre_label(genre: Genre) -> &'static str {
    match genre {
        Genre::Action => "Actie",
        Genre::Adventure => "Avontuur",
        Genre::Animation => "Animatie",
        Genre::Comedy => "Komedie",
        Genre::Crime => "Misdaad",
        Genre::Documentary => "Documentaire",
        Genre::Drama => "Drama",
        Genre::Family => "Familie",
        Genre::Fantasy => "Fantasy",
        Genre::History => "Geschiedenis",
        Genre::Horror => "Horror",
        Genre::Mystery => "Mysterie",
        Genre::Romance => "Romantiek",
        Genre::ScienceFiction => "Sciencefiction",
        Genre::Thriller => "Thriller",
        Genre::War => "Oorlog",
        Genre::Western => "Western",
    }
}

pub(super) fn genre_icon(state: &App, button: &Element, value: &str) {
    let genre = value.strip_prefix("genre:").and_then(|name| {
        Genre::ALL
            .into_iter()
            .find(|&genre| genre_label(genre) == name)
    });
    let path = match genre {
        Some(Genre::Action) => "M14 2 4 14h7l-1 8 10-13h-7z",
        Some(Genre::Adventure) => "M3 19 11 4l8 15H3ZM7.5 11l3.5 2 3.5-2M15 12l2-3 5 10h-3",
        Some(Genre::Animation) => "M4 20c1-5 3-10 9-14l8-3-3 8c-3 6-7 7-14 9ZM3 21l11-11M10 14h5",
        Some(Genre::Comedy) => {
            "M21.5 12a9.5 9.5 0 1 1-19 0 9.5 9.5 0 1 1 19 0M8 9v1m8-1v1M7.5 14q4.5 6 9 0"
        }
        Some(Genre::Crime) => {
            "M4 11V9a8 7 0 0 1 16 0v5M6 17c3-4-1-11 6-11 5 0 4 5 4 7 0 3 1 5 2 6M12 10c0 5-1 8-3 10m5-3 1 4"
        }
        Some(Genre::Documentary) => {
            "M21.5 12a9.5 9.5 0 1 1-19 0 9.5 9.5 0 1 1 19 0M2.5 12h19M12 2.5q-8 9.5 0 19 8-9.5 0-19Z"
        }
        Some(Genre::Drama) => {
            "M4 3q8 4 16 0v8c0 5-4 9-8 11-4-2-8-6-8-11ZM7.5 9l2 1m5 0 2-1M9 16q3-3 6 0"
        }
        Some(Genre::Family) => "M2 11 12 3l10 8M5 9v12h14V9M10 21v-7h4v7",
        Some(Genre::Fantasy) => {
            "M10 4q1 8 8 9-7 1-8 9-1-8-8-9 7-1 8-9ZM19 2v6m-3-3h6m-3 12v4m-2-2h4"
        }
        Some(Genre::History) => "M2 8l10-6 10 6H2ZM5 11v7m5-7v7m4-7v7m5-7v7M2 21h20",
        Some(Genre::Horror) => "M4 21V10a8 8 0 1 1 16 0v11l-4-3-4 3-4-3ZM9 10v2m6-2v2",
        Some(Genre::Mystery) => "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0Zm-2 5 6 6",
        Some(Genre::Romance) => "M12 21 4 13C-2 6 6 0 12 7c6-7 14-1 8 6Z",
        Some(Genre::ScienceFiction) => {
            "M5 14A8 8 0 0 1 19 8M19 11A8 8 0 0 1 6 17M4 12C-6 24 30 8 20 7M17 5l1-2m3 16h-2m1-1v2"
        }
        Some(Genre::Thriller) => "M2 12h5l3-9 4 18 3-9h5",
        Some(Genre::War) => "M12 2 4 5v6q0 6 8 11 8-5 8-11V5ZM12 6v11",
        Some(Genre::Western) => "M3 16c5 3 13 3 18 0M6 16l2-10q4 3 8 0l2 10M7 13h10",
        None => "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
    };
    let svg = |tag| {
        state
            .document
            .create_element_ns(Some("http://www.w3.org/2000/svg"), tag)
    };
    if let (Ok(icon), Ok(shape)) = (svg("svg"), svg("path")) {
        let _ = icon.set_attribute("viewBox", "0 0 24 24");
        let _ = icon.set_attribute("aria-hidden", "true");
        let _ = shape.set_attribute("d", path);
        let _ = icon.append_child(&shape);
        let _ = button.insert_before(&icon, button.first_child().as_ref());
    }
}

pub(super) fn filter_key(filter: BrowseFilter<&str>) -> String {
    match filter {
        BrowseFilter::All => String::new(),
        BrowseFilter::Category(name) => name.to_owned(),
        BrowseFilter::Genre(genre) => format!("genre:{}", genre_label(genre)),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Choice {
    Category,
    CatalogGroups,
    Season,
    Group,
    Profile,
    Taste,
}

impl Choice {
    pub(super) fn from_id(id: &str) -> Option<Self> {
        match id {
            "category" => Some(Self::Category),
            "catalog-groups" => Some(Self::CatalogGroups),
            "series-season" => Some(Self::Season),
            "group-edit" => Some(Self::Group),
            "watch-profile" => Some(Self::Profile),
            "profile-genres" => Some(Self::Taste),
            _ => None,
        }
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Category => "category",
            Self::CatalogGroups => "catalog-groups",
            Self::Season => "series-season",
            Self::Group => "group-edit",
            Self::Profile => "watch-profile",
            Self::Taste => "profile-genres",
        }
    }

    fn trigger_id(self) -> &'static str {
        if matches!(self, Self::Taste) {
            Self::Profile.id()
        } else {
            self.id()
        }
    }

    fn title(self, state: &App) -> &'static str {
        match self {
            Self::CatalogGroups => tr("Categorieën"),
            Self::Category => state
                .view
                .kind()
                .and_then(|kind| browse_options(state, kind))
                .map_or(tr("Categorie"), |options| options.heading),
            Self::Season => tr("Seizoen"),
            Self::Group => tr("Zendergroepen"),
            Self::Profile => tr("Kijkprofiel"),
            Self::Taste => tr("Favoriete genres"),
        }
    }

    fn options(self, state: &App, target: Option<usize>) -> Option<Options> {
        match self {
            Self::Category | Self::CatalogGroups => {
                let browse = self.browse(state, state.view.kind()?)?;
                let active = state.catalog_filter.borrowed();
                let selected_index = browse.selections.iter().position(|&group| group == active);
                let selected = selected_index.map_or_else(String::new, |_| filter_key(active));
                let total = browse.selections.len() + 1;
                let start = if state.can_change_watch_profile() {
                    let index = target.unwrap_or_else(|| selected_index.map_or(0, |i| i + 1));
                    index.min(total - 1) / GROUP_PAGE * GROUP_PAGE
                } else {
                    0
                };
                let end = if state.can_change_watch_profile() {
                    (start + GROUP_PAGE).min(total)
                } else {
                    total
                };
                let choices = (start..end)
                    .map(|index| {
                        let filter = if index == 0 {
                            BrowseFilter::All
                        } else {
                            browse.selections[index - 1]
                        };
                        (filter_key(filter), browse.label(filter).to_owned())
                    })
                    .collect();
                Some(Options {
                    selected,
                    choices,
                    start,
                    total,
                })
            }
            Self::Season => {
                let detail = state.detail.as_ref()?;
                let first = detail.episodes.first()?.season;
                let mut seasons: Vec<_> = detail
                    .episodes
                    .iter()
                    .map(|episode| episode.season)
                    .collect();
                seasons.dedup();
                let options = seasons
                    .into_iter()
                    .map(|season| {
                        (
                            season.to_string(),
                            message("Seizoen {season}", &[("season", &season.to_string())]),
                        )
                    })
                    .collect();
                Some(Options::list(
                    detail.season.unwrap_or(first).to_string(),
                    options,
                ))
            }
            Self::Group => {
                let catalog = state.model.get(&crate::catalog::Kind::Live)?;
                let groups = state.live_groups().cloned().unwrap_or_default();
                let options = groups
                    .ordered(catalog.categories(false))
                    .into_iter()
                    .map(|name| (name.to_owned(), name.to_owned()))
                    .collect();
                Some(Options::list(state.editing_group.clone(), options))
            }
            Self::Profile | Self::Taste => None,
        }
    }
}

fn dialog(state: &App) -> HtmlElement {
    state.element("catalog-picker").unchecked_into()
}

pub(super) struct TasteDraft {
    genres: BTreeSet<Genre>,
    first_time: bool,
}

pub(super) fn open_taste(app: &Shared, first_time: bool) {
    {
        let mut state = app.borrow_mut();
        let genres = state
            .settings
            .watch_genres
            .get(&state.settings.watch_profile)
            .cloned()
            .unwrap_or_default();
        state.taste_draft = Some(TasteDraft { genres, first_time });
    }
    open(app, Choice::Taste.id());
}

fn render_taste(state: &App, trigger: &Element) {
    let Some(draft) = state
        .taste_draft
        .as_ref()
        .filter(|_| state.can_change_watch_profile())
    else {
        hide(state);
        focus(&state.document, trigger);
        return;
    };
    let options = state.element("catalog-picker-options");
    let _ = trigger.set_attribute("aria-expanded", "true");
    let opening = options.children().length() == 0;
    if opening {
        state
            .element("catalog-picker-title")
            .set_text_content(Some(Choice::Taste.title(state)));
        let mut genres = Genre::ALL;
        genres.sort_by_key(|&genre| tr(genre_label(genre)));
        for genre in genres {
            state.button(
                &options,
                tr(genre_label(genre)),
                "picker-select",
                genre_label(genre),
                "",
            );
        }
        state.button(&options, "", "picker-select", "save-genres", "primary");
        options.set_scroll_top(0);
    }
    let buttons = options.children();
    for index in 0..buttons.length().saturating_sub(1) {
        if let Some(button) = buttons.item(index) {
            let value = button.get_attribute("data-value");
            let selected = draft
                .genres
                .iter()
                .any(|&genre| value.as_deref() == Some(genre_label(genre)));
            let _ = button.set_attribute("aria-pressed", if selected { "true" } else { "false" });
        }
    }
    if let Some(save) = options.last_element_child() {
        save.set_text_content(Some(if draft.first_time && draft.genres.is_empty() {
            tr("Overslaan")
        } else {
            tr("Opslaan")
        }));
    }
    if opening
        && let Some(target) = options
            .query_selector("[aria-pressed=true]")
            .ok()
            .flatten()
            .or_else(|| options.first_element_child())
    {
        focus(&state.document, &target);
    }
}

fn select_taste(app: &Shared, value: &str) {
    let mut state = app.borrow_mut();
    if !state.can_change_watch_profile() {
        return;
    }
    let Some(draft) = state.taste_draft.as_mut() else {
        return;
    };
    if value == "save-genres" {
        let genres = draft.genres.clone();
        if !state.save_watch_genres(genres) {
            state.note(tr("Instellingen opslaan mislukt op dit apparaat."));
            return;
        }
        state.taste_draft = None;
        state.note("");
        hide(&state);
        drop(state);
        ui::render_content(app);
        let state = app.borrow();
        if let Some(trigger) = state.document.get_element_by_id(Choice::Profile.id()) {
            focus(&state.document, &trigger);
        }
    } else if let Some(genre) = Genre::ALL
        .into_iter()
        .find(|&genre| genre_label(genre) == value)
    {
        if !draft.genres.remove(&genre) {
            draft.genres.insert(genre);
        }
        refresh(&state);
    }
}

pub fn is_open(state: &App) -> bool {
    !dialog(state).hidden()
}

pub fn owns(state: &App, button: &Element) -> bool {
    dialog(state).contains(Some(button))
}

pub(super) fn trigger(state: &App, parent: &Element, choice: Choice, label: &str) {
    let button = state.button(parent, label, "picker-open", choice.id(), "");
    button.set_id(choice.id());
    if matches!(choice, Choice::Profile) {
        let _ = button.set_attribute(
            "aria-label",
            &message("Profiel: {profile}", &[("profile", label)]),
        );
    }
    let _ = button.set_attribute("aria-haspopup", "dialog");
    let _ = button.set_attribute(
        "aria-controls",
        if matches!(choice, Choice::Profile) {
            "viewer-screen"
        } else {
            "catalog-picker"
        },
    );
    let expanded = dialog(state)
        .get_attribute("data-trigger")
        .as_deref()
        .and_then(Choice::from_id)
        .is_some_and(|open| open.trigger_id() == choice.id());
    let _ = button.set_attribute("aria-expanded", if expanded { "true" } else { "false" });
}

pub fn open(app: &Shared, id: &str) {
    if id == Choice::Profile.id() {
        profiles::open(app, profiles::Origin::Catalog);
        return;
    }
    let state = app.borrow();
    if Choice::from_id(id).is_none() {
        return;
    }
    let picker = dialog(&state);
    let _ = picker.set_attribute("data-trigger", id);
    picker.set_hidden(false);
    refresh(&state);
}

pub(super) fn refresh(state: &App) {
    render_options(state, None);
}

fn render_options(state: &App, target: Option<usize>) {
    let picker = dialog(state);
    let Some(id) = picker.get_attribute("data-trigger") else {
        return;
    };
    let Some(choice) = Choice::from_id(&id) else {
        return;
    };
    let Some(trigger) = state.document.get_element_by_id(choice.trigger_id()) else {
        hide(state);
        if matches!(choice, Choice::Category | Choice::CatalogGroups)
            && let Some(target) = super::ui::result_element(state, None).or_else(|| {
                state
                    .element("navigation")
                    .query_selector("[aria-current=page]")
                    .ok()
                    .flatten()
            })
        {
            focus(&state.document, &target);
        }
        return;
    };
    if matches!(choice, Choice::Taste) {
        render_taste(state, &trigger);
        return;
    }
    let options = state.element("catalog-picker-options");
    let previous = options
        .get_attribute("data-start")
        .and_then(|start| start.parse().ok());
    let Some(Options {
        selected,
        choices,
        start,
        total,
    }) = choice.options(state, target.or(previous))
    else {
        hide(state);
        focus(&state.document, &trigger);
        return;
    };
    let _ = trigger.set_attribute("aria-expanded", "true");
    let existing = options.children();
    let paged = total > choices.len();
    let same_page = !paged
        || (previous == Some(start)
            && options.get_attribute("data-total") == Some(total.to_string()));
    if target.is_none()
        && same_page
        && existing.length() as usize == choices.len()
        && choices.iter().enumerate().all(|(index, (value, _))| {
            existing.item(index as u32).is_some_and(|button| {
                button.get_attribute("data-value").as_deref() == Some(value.as_str())
            })
        })
    {
        return;
    }
    let active = state.document.active_element();
    let focused_value = active
        .as_ref()
        .filter(|element| options.contains(Some(element)))
        .and_then(|element| element.get_attribute("data-value"));
    let keep_close = active.is_some_and(|element| element.id() == "catalog-picker-close");
    options.set_text_content(None);
    if paged {
        let _ = options.set_attribute("data-start", &start.to_string());
        let _ = options.set_attribute("data-total", &total.to_string());
    } else {
        let _ = options.remove_attribute("data-start");
        let _ = options.remove_attribute("data-total");
    }
    let title = state.element("catalog-picker-title");
    title.set_text_content(None);
    let grid = matches!(choice, Choice::Category | Choice::CatalogGroups)
        && state.can_change_watch_profile();
    if grid {
        let _ = picker.set_attribute("data-layout", "genres");
        let context = if paged {
            format!(
                "{} · {}–{} / {}",
                state.view.name(),
                start + 1,
                start + choices.len(),
                total
            )
        } else {
            state.view.name().to_owned()
        };
        state.node(&title, "span", "genre-context", &context);
    }
    state.node(&title, "span", "", choice.title(state));
    let mut current = None;
    let mut fallback = None;
    for (offset, (value, label)) in choices.into_iter().enumerate() {
        let option = state.button(&options, &label, "picker-select", &value, "");
        if paged {
            let _ = option.set_attribute("data-index", &(start + offset).to_string());
        }
        if grid {
            genre_icon(state, &option, &value);
        }
        let selected = value == selected;
        let _ = option.set_attribute("aria-pressed", if selected { "true" } else { "false" });
        if target.map_or_else(
            || focused_value.as_ref() == Some(&value),
            |i| i == start + offset,
        ) {
            current = Some(option.clone());
        }
        if selected || fallback.is_none() {
            fallback = Some(option);
        }
    }
    if (!keep_close || target.is_some())
        && let Some(option) = current.or(fallback)
    {
        focus(&state.document, &option);
    }
}

pub fn hide(state: &App) {
    let picker = dialog(state);
    if let Some(choice) = picker
        .get_attribute("data-trigger")
        .as_deref()
        .and_then(Choice::from_id)
        && let Some(trigger) = state.document.get_element_by_id(choice.trigger_id())
    {
        let _ = trigger.set_attribute("aria-expanded", "false");
    }
    let _ = picker.remove_attribute("data-trigger");
    let _ = picker.remove_attribute("data-layout");
    picker.set_hidden(true);
    let options = state.element("catalog-picker-options");
    let _ = options.remove_attribute("data-start");
    let _ = options.remove_attribute("data-total");
    options.set_text_content(None);
}

pub fn close(app: &Shared) {
    let mut state = app.borrow_mut();
    let choice = dialog(&state)
        .get_attribute("data-trigger")
        .as_deref()
        .and_then(Choice::from_id);
    if matches!(choice, Some(Choice::Taste))
        && state
            .taste_draft
            .take()
            .is_some_and(|draft| draft.first_time)
        && !state.save_watch_genres(BTreeSet::new())
    {
        state.note(tr("Instellingen opslaan mislukt op dit apparaat."));
    }
    let trigger = choice.and_then(|choice| state.document.get_element_by_id(choice.trigger_id()));
    hide(&state);
    if let Some(trigger) = trigger {
        focus(&state.document, &trigger);
    }
}

pub fn restore_focus(app: &Shared) -> bool {
    let state = app.borrow();
    if state
        .document
        .active_element()
        .is_some_and(|element| owns(&state, &element))
    {
        return false;
    }
    let options = state.element("catalog-picker-options");
    let next = options
        .query_selector("[aria-pressed=true]")
        .ok()
        .flatten()
        .or_else(|| options.first_element_child())
        .unwrap_or_else(|| state.element("catalog-picker-close"));
    focus(&state.document, &next);
    true
}

pub fn select(app: &Shared, value: &str) {
    let choice = {
        let state = app.borrow();
        dialog(&state)
            .get_attribute("data-trigger")
            .as_deref()
            .and_then(Choice::from_id)
    };
    let Some(choice) = choice else { return };
    apply_selection(app, choice, value);
}

pub(super) fn shortcut(app: &Shared, value: &str) {
    if app.borrow().can_change_watch_profile() {
        apply_selection(app, Choice::Category, value);
    }
}

fn apply_selection(app: &Shared, choice: Choice, value: &str) {
    if matches!(choice, Choice::Taste) {
        select_taste(app, value);
        return;
    }
    {
        let mut state = app.borrow_mut();
        let changed = match choice {
            Choice::Category | Choice::CatalogGroups => {
                let next = if value.is_empty() {
                    BrowseFilter::All
                } else {
                    let Some(options) = state
                        .view
                        .kind()
                        .and_then(|kind| choice.browse(&state, kind))
                    else {
                        return;
                    };
                    match options.selections.into_iter().find(|&filter| match filter {
                        BrowseFilter::Category(name) => name == value,
                        _ => filter_key(filter) == value,
                    }) {
                        Some(BrowseFilter::Category(name)) => {
                            BrowseFilter::Category(name.to_owned())
                        }
                        Some(BrowseFilter::Genre(genre)) => BrowseFilter::Genre(genre),
                        _ => return,
                    }
                };
                let left_collection =
                    !state.ranked_collection() && state.collection.take().is_some();
                let clear_search = state.can_change_watch_profile() && !state.query.is_empty();
                if clear_search {
                    state.query.clear();
                    state
                        .element("search")
                        .unchecked_into::<web_sys::HtmlInputElement>()
                        .set_value("");
                }
                let changed = left_collection || clear_search || state.catalog_filter != next;
                state.catalog_filter = next;
                changed
            }
            Choice::Season => {
                let Some(detail) = state.detail.as_mut() else {
                    return;
                };
                let Ok(season) = value.parse() else {
                    return;
                };
                let changed = detail.season != Some(season);
                detail.season = Some(season);
                changed
            }
            Choice::Group => {
                state.editing_group = value.to_owned();
                false
            }
            Choice::Profile | Choice::Taste => return,
        };
        hide(&state);
        if changed {
            state.page = 0;
        }
    }
    if matches!(choice, Choice::Group) {
        ui::refresh_group_editor(&app.borrow());
    } else {
        ui::render_content(app);
    }
    let state = app.borrow();
    if let Some(target) = ui::first_below_picker(&state, choice)
        .or_else(|| state.document.get_element_by_id(choice.id()))
    {
        focus(&state.document, &target);
    }
    drop(state);
    if matches!(choice, Choice::Category | Choice::CatalogGroups) {
        super::discovery::check_series(app);
    }
}

fn grid_columns(options: &Element) -> Option<usize> {
    let width = options
        .first_element_child()?
        .get_bounding_client_rect()
        .width();
    Some((options.client_width() as f64 / width).round().max(1.) as usize)
}

fn page_target(options: &Element, active: &Element, key: &str, backwards: bool) -> Option<usize> {
    let index: usize = active.get_attribute("data-index")?.parse().ok()?;
    let total: usize = options.get_attribute("data-total")?.parse().ok()?;
    let next = match key {
        "ChannelDown" => (index + GROUP_PAGE).min(total - 1),
        "ChannelUp" => index.saturating_sub(GROUP_PAGE),
        "ArrowUp" => index.checked_sub(grid_columns(options)?)?,
        "ArrowDown" => (index + grid_columns(options)?).min(total - 1),
        "Tab" if backwards => index.checked_sub(1)?,
        "Tab" if index + 1 < total => index + 1,
        _ => return None,
    };
    (index / GROUP_PAGE != next / GROUP_PAGE).then_some(next)
}

pub(super) fn scroll(state: &App, event: &web_sys::WheelEvent) {
    let options = state.element("catalog-picker-options");
    let Some(start) = options
        .get_attribute("data-start")
        .and_then(|v| v.parse::<usize>().ok())
    else {
        return;
    };
    let delta = event.delta_y();
    let top = options.scroll_top();
    let bottom = options.scroll_height() - options.client_height();
    let target = if delta > 0.
        && top >= bottom - 1
        && options.child_element_count() as usize == GROUP_PAGE
    {
        let next = start + GROUP_PAGE;
        if options
            .get_attribute("data-total")
            .and_then(|v| v.parse::<usize>().ok())
            .is_none_or(|total| total <= next)
        {
            return;
        }
        next
    } else if delta < 0. && top <= 0 && start > 0 {
        start - 1
    } else {
        return;
    };
    event.prevent_default();
    render_options(state, Some(target));
}

pub fn move_focus(app: &Shared, event: &KeyboardEvent, key: &str) {
    let state = app.borrow();
    let close = state.element("catalog-picker-close");
    let options = state.element("catalog-picker-options");
    let backwards = key == "ArrowUp" || (key == "Tab" && event.shift_key());
    let active = state.document.active_element();
    let picker = dialog(&state);
    let taste = picker.get_attribute("data-trigger").as_deref() == Some(Choice::Taste.id());
    if let Some(target) = active
        .as_ref()
        .and_then(|button| page_target(&options, button, key, backwards))
    {
        render_options(&state, Some(target));
        return;
    }
    if matches!(key, "ChannelUp" | "ChannelDown") {
        return;
    }
    if key.starts_with("Arrow") && (taste || picker.has_attribute("data-layout")) {
        if let Some(target) = grid_direction(&options, &close, active.as_ref(), key, taste) {
            focus(&state.document, &target);
        }
        return;
    }
    if matches!(key, "ArrowLeft" | "ArrowRight") {
        return;
    }
    let next = match active {
        Some(active) if active == close && backwards && key == "Tab" => {
            options.last_element_child()
        }
        Some(active) if active == close && backwards => None,
        Some(active) if active == close => options.first_element_child(),
        Some(active) if options.contains(Some(&active)) && backwards => {
            active.previous_element_sibling().or(Some(close))
        }
        Some(active) if options.contains(Some(&active)) => active
            .next_element_sibling()
            .or_else(|| (key == "Tab").then_some(close)),
        _ => Some(close),
    };
    if let Some(target) = next {
        focus(&state.document, &target);
    }
}

fn grid_direction(
    options: &Element,
    close: &Element,
    active: Option<&Element>,
    key: &str,
    has_save: bool,
) -> Option<Element> {
    let buttons = options.children();
    let count = buttons.length().checked_sub(u32::from(has_save))?;
    if active == Some(close) {
        return (key == "ArrowDown").then(|| buttons.item(0)).flatten();
    }
    let Some(index) = (0..buttons.length()).find(|&index| buttons.item(index).as_ref() == active)
    else {
        return buttons.item(0);
    };
    if index == count {
        return (key == "ArrowUp")
            .then(|| buttons.item(count.saturating_sub(1)))
            .flatten();
    }
    // Read the rendered width so remote navigation follows the responsive grid.
    let columns = grid_columns(options)? as u32;
    match key {
        "ArrowUp" => index
            .checked_sub(columns)
            .and_then(|next| buttons.item(next))
            .or_else(|| Some(close.clone())),
        "ArrowDown" if index / columns == (count - 1) / columns => buttons.item(count),
        "ArrowDown" => buttons.item((index + columns).min(count - 1)),
        "ArrowLeft" if !index.is_multiple_of(columns) => buttons.item(index - 1),
        "ArrowRight" if !(index + 1).is_multiple_of(columns) && index + 1 < count => {
            buttons.item(index + 1)
        }
        _ => None,
    }
}
