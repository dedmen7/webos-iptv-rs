use super::i18n::{message, tr};
use super::{App, Shared, WatchProfile, focus, ui};
use crate::catalog::{BrowseFilter, Genre, Kind};
use std::collections::BTreeSet;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, KeyboardEvent};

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
    let catalog = state.browse_catalog(kind)?;
    let lang = state.language_filter(kind);
    let genres = catalog.genres_for(lang);
    let categories = catalog.categories_for(lang);
    if genres.len() > 1 && (categories.len() < 2 || catalog.genre_covers_at_least_half_for(lang)) {
        let mut selections: Vec<_> = genres.iter().copied().collect();
        selections.sort_by_key(|&genre| tr(genre_label(genre)));
        return Some(BrowseOptions {
            heading: tr("Genre"),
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
        heading: tr("Categorie"),
        all_label: tr("Alle categorieën"),
        selections: names.into_iter().map(BrowseFilter::Category).collect(),
    })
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

fn filter_key(filter: BrowseFilter<&str>) -> String {
    match filter {
        BrowseFilter::All => String::new(),
        BrowseFilter::Category(name) => name.to_owned(),
        BrowseFilter::Genre(genre) => format!("genre:{}", genre_label(genre)),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Choice {
    Category,
    Season,
    Group,
    Profile,
    Taste,
}

impl Choice {
    pub(super) fn from_id(id: &str) -> Option<Self> {
        match id {
            "category" => Some(Self::Category),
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

    fn options(self, state: &App) -> Option<(String, Vec<(String, String)>)> {
        match self {
            Self::Category => {
                let browse = browse_options(state, state.view.kind()?)?;
                let options = std::iter::once(BrowseFilter::All)
                    .chain(browse.selections.iter().copied())
                    .map(|filter| (filter_key(filter), browse.label(filter).to_owned()))
                    .collect();
                Some((filter_key(state.catalog_filter.borrowed()), options))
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
                Some((detail.season.unwrap_or(first).to_string(), options))
            }
            Self::Group => {
                let catalog = state.model.get(&crate::catalog::Kind::Live)?;
                let groups = state.live_groups().cloned().unwrap_or_default();
                let options = groups
                    .ordered(catalog.categories(false))
                    .into_iter()
                    .map(|name| (name.to_owned(), name.to_owned()))
                    .collect();
                Some((state.editing_group.clone(), options))
            }
            Self::Profile => state.can_change_watch_profile().then(|| {
                let options = WatchProfile::ALL
                    .into_iter()
                    .map(|profile| (profile.id().to_owned(), profile_label(profile).to_owned()))
                    .chain(std::iter::once((
                        "edit-genres".into(),
                        tr("Favoriete genres").into(),
                    )))
                    .collect();
                (state.settings.watch_profile.id().to_owned(), options)
            }),
            Self::Taste => None,
        }
    }
}

pub(super) fn profile_label(profile: WatchProfile) -> &'static str {
    match profile {
        WatchProfile::Together => tr("Samen"),
        WatchProfile::Tom => "Tom",
        WatchProfile::Partner => tr("Vriendin"),
    }
}

fn dialog(state: &App) -> HtmlElement {
    state.element("catalog-picker").unchecked_into()
}

pub(super) struct TasteDraft {
    genres: BTreeSet<Genre>,
    first_time: bool,
}

fn open_taste(app: &Shared, first_time: bool) {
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
    let _ = button.set_attribute("aria-controls", "catalog-picker");
    let expanded = dialog(state)
        .get_attribute("data-trigger")
        .as_deref()
        .and_then(Choice::from_id)
        .is_some_and(|open| open.trigger_id() == choice.id());
    let _ = button.set_attribute("aria-expanded", if expanded { "true" } else { "false" });
}

pub fn open(app: &Shared, id: &str) {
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
    let picker = dialog(state);
    let Some(id) = picker.get_attribute("data-trigger") else {
        return;
    };
    let Some(choice) = Choice::from_id(&id) else {
        return;
    };
    let Some(trigger) = state.document.get_element_by_id(choice.trigger_id()) else {
        hide(state);
        if matches!(choice, Choice::Category)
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
    let Some((selected, choices)) = choice.options(state) else {
        hide(state);
        focus(&state.document, &trigger);
        return;
    };
    let _ = trigger.set_attribute("aria-expanded", "true");
    let options = state.element("catalog-picker-options");
    let existing = options.children();
    if existing.length() as usize == choices.len()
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
    state
        .element("catalog-picker-title")
        .set_text_content(Some(choice.title(state)));
    let mut current = None;
    let mut fallback = None;
    for (value, label) in choices {
        let option = state.button(&options, &label, "picker-select", &value, "");
        let selected = value == selected;
        if value != "edit-genres" {
            let _ = option.set_attribute("aria-pressed", if selected { "true" } else { "false" });
        }
        if focused_value.as_ref() == Some(&value) {
            current = Some(option.clone());
        }
        if selected || fallback.is_none() {
            fallback = Some(option);
        }
    }
    if !keep_close && let Some(option) = current.or(fallback) {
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
    picker.set_hidden(true);
    state
        .element("catalog-picker-options")
        .set_text_content(None);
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
    if matches!(choice, Choice::Taste) {
        select_taste(app, value);
        return;
    }
    let setup_genres = {
        let mut state = app.borrow_mut();
        let changed = match choice {
            Choice::Category => {
                let next = if value.is_empty() {
                    BrowseFilter::All
                } else {
                    let Some(options) = state
                        .view
                        .kind()
                        .and_then(|kind| browse_options(&state, kind))
                    else {
                        return;
                    };
                    match options
                        .selections
                        .into_iter()
                        .find(|&filter| filter_key(filter) == value)
                    {
                        Some(BrowseFilter::Category(name)) => {
                            BrowseFilter::Category(name.to_owned())
                        }
                        Some(BrowseFilter::Genre(genre)) => BrowseFilter::Genre(genre),
                        _ => return,
                    }
                };
                let left_collection = state.collection.take().is_some();
                let changed = left_collection || state.catalog_filter != next;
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
            Choice::Profile => {
                if value != "edit-genres" {
                    state.change_watch_profile(value);
                }
                false
            }
            Choice::Taste => return,
        };
        hide(&state);
        if changed {
            state.page = 0;
        }
        let profile = state.settings.watch_profile;
        (matches!(choice, Choice::Profile)
            && profile != WatchProfile::Together
            && profile.id() == value
            && !state.settings.watch_genres.contains_key(&profile))
        .then_some(true)
        .or_else(|| (matches!(choice, Choice::Profile) && value == "edit-genres").then_some(false))
    };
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
    if let Some(first_time) = setup_genres {
        open_taste(app, first_time);
    }
    if matches!(choice, Choice::Profile | Choice::Category) {
        super::discovery::check_series(app);
    }
}

pub fn move_focus(app: &Shared, event: &KeyboardEvent, key: &str) {
    let state = app.borrow();
    let close = state.element("catalog-picker-close");
    let options = state.element("catalog-picker-options");
    let backwards = key == "ArrowUp" || (key == "Tab" && event.shift_key());
    let active = state.document.active_element();
    if key.starts_with("Arrow")
        && dialog(&state).get_attribute("data-trigger").as_deref() == Some(Choice::Taste.id())
    {
        if let Some(target) = taste_direction(&options, &close, active.as_ref(), key) {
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

fn taste_direction(
    options: &Element,
    close: &Element,
    active: Option<&Element>,
    key: &str,
) -> Option<Element> {
    let buttons = options.children();
    let save = buttons.length().checked_sub(1)?;
    if active == Some(close) {
        return (key == "ArrowDown").then(|| buttons.item(0)).flatten();
    }
    let Some(index) = (0..=save).find(|&index| buttons.item(index).as_ref() == active) else {
        return buttons.item(0);
    };
    const COLUMNS: u32 = 3;
    if index == save {
        return (key == "ArrowUp")
            .then(|| buttons.item(save.saturating_sub(1)))
            .flatten();
    }
    match key {
        "ArrowUp" => index
            .checked_sub(COLUMNS)
            .and_then(|next| buttons.item(next))
            .or_else(|| Some(close.clone())),
        "ArrowDown" if index / COLUMNS == (save - 1) / COLUMNS => buttons.item(save),
        "ArrowDown" => buttons.item((index + COLUMNS).min(save - 1)),
        "ArrowLeft" if !index.is_multiple_of(COLUMNS) => buttons.item(index - 1),
        "ArrowRight" if !(index + 1).is_multiple_of(COLUMNS) && index + 1 < save => {
            buttons.item(index + 1)
        }
        _ => None,
    }
}
