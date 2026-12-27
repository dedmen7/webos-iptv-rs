use super::{
    App, CONFIG_KEY, Shared, View, WatchProfile, discovery, focus, i18n::tr, io, open_view, picker,
    platform_back, sidebar, ui,
};
use crate::watch_profile::{AddProfileError, Viewers};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, HtmlInputElement, KeyboardEvent};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Origin {
    Startup,
    Catalog,
    Sidebar,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Pick,
    Manage,
    Add,
    Rename(WatchProfile),
}

#[derive(Clone, Copy)]
pub(super) struct Screen {
    origin: Origin,
    mode: Mode,
}

impl App {
    pub(super) fn choosing_at_startup(&self) -> bool {
        self.viewer_screen
            .is_some_and(|screen| screen.origin == Origin::Startup)
    }

    pub(super) fn profile_label(&self, profile: WatchProfile) -> &str {
        if let Some(name) = self.settings.viewers.name(profile) {
            return name;
        }
        match profile {
            WatchProfile::Together => tr("Samen"),
            WatchProfile::Tom => "Tom",
            WatchProfile::Partner => tr("Vriendin"),
            WatchProfile::Local(_) => "",
        }
    }

    pub(super) fn update_viewer_label(&self) {
        let name = self.profile_label(self.settings.watch_profile);
        self.element("sidebar-profile-name")
            .set_text_content(Some(name));
        let _ = self.element("sidebar-profile").set_attribute(
            "aria-label",
            &format!("{} · {name}", tr("Profiel wisselen")),
        );
        if let Some(trigger) = self.document.get_element_by_id("watch-profile") {
            let note = super::message("Profiel: {profile}", &[("profile", name)]);
            trigger.set_text_content(Some(name));
            let _ = trigger.set_attribute("aria-label", &note);
            if let Ok(Some(badge)) = self
                .document
                .query_selector("#recommended-titles .shelf-tag")
            {
                badge.set_text_content(Some(&note));
            }
        }
    }

    fn viewer_element(&self, id: &str) -> HtmlElement {
        self.element(id).unchecked_into()
    }

    fn viewer_name(&self) -> HtmlInputElement {
        self.element("viewer-name").unchecked_into()
    }

    fn viewer_error(&self, text: &str) {
        self.element("viewer-error")
            .set_text_content(Some(tr(text)));
    }
}

pub(super) fn open(app: &Shared, origin: Origin) {
    let mut state = app.borrow_mut();
    if (state.family.locked && origin != Origin::Startup)
        || state.viewer_screen.is_some()
        || (origin == Origin::Catalog && !state.can_change_watch_profile())
    {
        return;
    }
    super::live::dismiss_alert(&state);
    state.viewer_screen = Some(Screen {
        origin,
        mode: Mode::Pick,
    });
    sidebar::hide(&state);
    let _ = state.element("app").set_attribute("data-choosing", "");
    state.viewer_element("viewer-screen").set_hidden(false);
    if let Some(trigger) = state.document.get_element_by_id("watch-profile") {
        let _ = trigger.set_attribute("aria-expanded", "true");
    }
    let _ = state
        .element("sidebar-profile")
        .set_attribute("aria-expanded", "true");
    if state.storage.recovery {
        state.show_recovery();
    } else {
        choices(&mut state, false, None);
    }
}

fn choices(state: &mut App, manage: bool, target: Option<WatchProfile>) {
    let Some(screen) = state.viewer_screen.as_mut() else {
        return;
    };
    screen.mode = if manage { Mode::Manage } else { Mode::Pick };
    let origin = screen.origin;
    if !manage && origin == Origin::Startup {
        state.family.locked = state.family.enabled();
    }
    state.viewer_name().set_value("");
    let _ = state
        .element("viewer-screen")
        .set_attribute("aria-labelledby", "viewer-title");
    state
        .element("viewer-title")
        .set_text_content(Some(tr(if manage {
            "Welk profiel wil je hernoemen?"
        } else {
            "Wie kijkt er?"
        })));
    let grid = state.element("viewer-grid");
    grid.set_text_content(None);
    let mut selected = None;
    for profile in state.settings.viewers.iter() {
        let button = state.button(
            &grid,
            "",
            "viewer-select",
            &String::from(profile),
            "viewer-tile",
        );
        let art = state.node(&button, "span", "viewer-art", "");
        let _ = art.set_attribute("aria-hidden", "true");
        let name = state.profile_label(profile);
        let label;
        let name = if Viewers::kids_name(name) {
            label = format!("{} · {name}", tr("Volledig"));
            &label
        } else {
            name
        };
        state.node(&button, "span", "viewer-label", name);
        if !manage && !state.family.locked && super::discovery::updates(state, profile) > 0 {
            state.node(&button, "span", "fresh-episode", tr("Nieuwe afleveringen"));
        }
        if state.settings.watch_profile == profile {
            let _ = button.set_attribute("aria-pressed", "true");
        }
        if target.unwrap_or(state.settings.watch_profile) == profile {
            selected = Some(button);
        }
    }
    if !manage {
        let tile = state.button(&grid, "", "viewer-kids", "kids", "viewer-tile");
        tile.set_id("viewer-kids");
        let art = state.node(&tile, "span", "viewer-art", "");
        let _ = art.set_attribute("aria-hidden", "true");
        state.node(&tile, "span", "viewer-label", tr("Kinderen"));
    }
    if !manage && !state.settings.viewers.is_full() {
        let add = state.button(&grid, "", "viewer-add", "", "viewer-tile");
        add.set_id("viewer-add");
        let plus = state.node(&add, "span", "viewer-art", "");
        let _ = plus.set_attribute("aria-hidden", "true");
        state.node(&add, "span", "viewer-label", tr("Profiel toevoegen"));
    }
    state.viewer_element("viewer-rename").set_hidden(manage);
    state
        .viewer_element("viewer-settings")
        .set_hidden(manage || origin != Origin::Startup);
    state
        .viewer_element("viewer-genres")
        .set_hidden(manage || origin != Origin::Catalog);
    state
        .viewer_element("viewer-back")
        .set_hidden(!manage && origin == Origin::Startup);
    state.viewer_element("viewer-choices").set_hidden(false);
    state.viewer_element("viewer-editor").set_hidden(true);
    state.viewer_error("");
    if let Some(target) = selected.or_else(|| grid.first_element_child()) {
        focus(&state.document, &target);
    }
}

fn editor(state: &mut App, profile: Option<WatchProfile>) {
    let Some(screen) = state.viewer_screen.as_mut() else {
        return;
    };
    screen.mode = profile.map_or(Mode::Add, Mode::Rename);
    state.viewer_error("");
    state.viewer_element("viewer-choices").set_hidden(true);
    state.viewer_element("viewer-editor").set_hidden(false);
    state
        .element("viewer-create-title")
        .set_text_content(Some(tr(if profile.is_some() {
            "Naam wijzigen"
        } else {
            "Profiel toevoegen"
        })));
    let input = state.viewer_name();
    input.set_value(profile.map_or("", |id| state.profile_label(id)));
    let _ = state
        .element("viewer-screen")
        .set_attribute("aria-labelledby", "viewer-create-title");
    focus(&state.document, &input);
    input.select();
}

fn close(state: &mut App) {
    let sidebar = state
        .viewer_screen
        .is_some_and(|screen| screen.origin == Origin::Sidebar);
    state.viewer_screen = None;
    state.viewer_name().set_value("");
    state.viewer_element("viewer-screen").set_hidden(true);
    state.element("viewer-grid").set_text_content(None);
    let _ = state
        .element("viewer-screen")
        .set_attribute("aria-labelledby", "viewer-title");
    let _ = state.element("app").remove_attribute("data-choosing");
    if let Some(trigger) = state.document.get_element_by_id("watch-profile") {
        let _ = trigger.set_attribute("aria-expanded", "false");
        if !sidebar {
            focus(&state.document, &trigger);
        }
    }
    state.update_viewer_label();
    let button = state.element("sidebar-profile");
    let _ = button.set_attribute("aria-expanded", "false");
    if sidebar {
        let _ = state.element("sidebar").set_attribute("data-open", "keys");
        focus(&state.document, &button);
    }
}

fn back(app: &Shared) {
    let mut state = app.borrow_mut();
    let Some(screen) = state.viewer_screen else {
        return;
    };
    match screen.mode {
        Mode::Rename(profile) => choices(&mut state, true, Some(profile)),
        Mode::Manage => choices(&mut state, false, None),
        Mode::Add => {
            choices(&mut state, false, None);
            focus(&state.document, &state.element("viewer-add"));
        }
        Mode::Pick if screen.origin == Origin::Startup => {
            drop(state);
            platform_back();
        }
        Mode::Pick => close(&mut state),
    }
}

fn select(app: &Shared, existing: Option<&str>) {
    let mut state = app.borrow_mut();
    let Some(Screen { origin, mode }) = state.viewer_screen else {
        return;
    };
    if mode == Mode::Add && state.settings.viewers.is_full() {
        state.viewer_error("Je kunt geen profielen meer toevoegen.");
        return;
    }
    let mut settings = state.settings.clone();
    let profile = if let Some(value) = existing {
        let Some(profile) = settings
            .viewers
            .iter()
            .find(|&id| String::from(id) == value)
        else {
            return;
        };
        if mode == Mode::Manage {
            editor(&mut state, Some(profile));
            return;
        }
        profile
    } else {
        let name = state.viewer_name().value();
        let result = match mode {
            Mode::Rename(profile) => settings.viewers.rename(profile, &name).map(|_| profile),
            Mode::Add => settings.viewers.add(&name),
            _ => return,
        };
        match result {
            Ok(id) => id,
            Err(error) => {
                state.viewer_error(match error {
                    AddProfileError::Invalid => "Vul een naam van 1 tot 20 tekens in.",
                    AddProfileError::Duplicate => {
                        "Deze naam is al in gebruik. Kies een andere naam."
                    }
                    AddProfileError::LimitReached => "Je kunt geen profielen meer toevoegen.",
                });
                focus(&state.document, &state.element("viewer-name"));
                return;
            }
        }
    };
    if matches!(mode, Mode::Rename(_)) {
        if !io::save_private(CONFIG_KEY, &settings) {
            state.viewer_error("Instellingen opslaan mislukt op dit apparaat.");
            return;
        }
        state.settings = settings;
        state.update_viewer_label();
        choices(&mut state, false, Some(profile));
        return;
    }
    let changed = settings.watch_profile != profile;
    if changed {
        settings.watch_profile = profile;
        if !io::save_private(CONFIG_KEY, &settings) {
            state.viewer_error("Instellingen opslaan mislukt op dit apparaat.");
            return;
        }
        discovery::cancel_series(&mut state);
        *state.rails.get_mut() = Default::default();
        if !state.query.is_empty() {
            state.query.clear();
            state.page = 0;
            state
                .element("search")
                .unchecked_into::<HtmlInputElement>()
                .set_value("");
        }
        state.settings = settings;
        state.note("");
    }
    state.sync.soon();
    let view = state.view;
    let ask_genres =
        profile != WatchProfile::Together && !state.settings.watch_genres.contains_key(&profile);
    close(&mut state);
    drop(state);
    if origin == Origin::Sidebar {
        if changed && view != View::Settings {
            open_view(app, view);
        }
        sidebar::enter_content(&app.borrow());
    } else if origin == Origin::Startup {
        open_view(app, view);
        let state = app.borrow();
        let target = if view == View::Settings {
            state
                .document
                .get_element_by_id("phone-start")
                .or_else(|| state.document.get_element_by_id("setup-xtream"))
        } else {
            state
                .element("navigation")
                .query_selector("[aria-current=page]")
                .ok()
                .flatten()
        };
        if let Some(button) = target {
            focus(&state.document, &button);
        }
    } else {
        ui::render_content(app);
        if ask_genres {
            picker::open_taste(app, true);
        }
        discovery::check_series(app);
    }
}

pub(super) fn click(app: &Shared, target: &Element) {
    let Ok(Some(button)) = target.closest("#viewer-screen button") else {
        return;
    };
    if button.get_bounding_client_rect().width() == 0. {
        return;
    }
    if app.borrow().storage.recovery {
        if button.id() == "storage-retry" {
            if let Some(window) = web_sys::window() {
                let _ = window.location().reload();
            }
        } else if button.id() == "backup-import" {
            if app.borrow().family.locked {
                super::kids::request_parent(app, button);
            } else {
                super::phone::transfer(app, false);
                if app.borrow().phone.is_some() {
                    close(&mut app.borrow_mut());
                }
            }
        }
        return;
    }
    if button.id() == "viewer-kids" {
        close(&mut app.borrow_mut());
        super::kids::start(app);
        return;
    }
    if app.borrow().family.locked {
        super::kids::request_parent(app, button);
        return;
    }
    match button.get_attribute("data-cmd").as_deref() {
        Some("viewer-select") => select(app, button.get_attribute("data-value").as_deref()),
        Some("viewer-add") => editor(&mut app.borrow_mut(), None),
        Some("viewer-rename") => choices(&mut app.borrow_mut(), true, None),
        Some("viewer-settings") => {
            close(&mut app.borrow_mut());
            open_view(app, View::Settings);
            app.borrow_mut().settings_from_startup = true;
            sidebar::enter_content(&app.borrow());
        }
        Some("viewer-save") => select(app, None),
        Some("viewer-back") => back(app),
        Some("viewer-genres") => {
            close(&mut app.borrow_mut());
            picker::open_taste(app, false);
        }
        _ => {}
    }
}

fn navigate(state: &App, key: &str, shift: bool) {
    let editing = !state.viewer_element("viewer-editor").hidden();
    let panel = state.element(if editing {
        "viewer-editor"
    } else {
        "viewer-choices"
    });
    let Ok(nodes) = panel.query_selector_all("button, input") else {
        return;
    };
    let controls: Vec<HtmlElement> = (0..nodes.length())
        .filter_map(|index| nodes.item(index)?.dyn_into::<HtmlElement>().ok())
        .filter(|el| el.offset_width() > 0)
        .collect();
    let active = state.document.active_element();
    let Some(index) = controls
        .iter()
        .position(|el| active.as_ref() == Some(el.as_ref()))
    else {
        if let Some(first) = controls.first() {
            focus(&state.document, first);
        }
        return;
    };
    let current = &controls[index];
    let length = controls.len();
    let same_row = |a: &HtmlElement, b: &HtmlElement| {
        a.parent_element() == b.parent_element() && a.offset_top() == b.offset_top()
    };
    let next = match key {
        "Tab" if shift => controls.get((index + length - 1) % length),
        "Tab" => controls.get((index + 1) % length),
        "ArrowDown" if editing && index == 0 => controls.get(1),
        "ArrowRight" => controls.get(index + 1).filter(|el| same_row(el, current)),
        "ArrowLeft" => index
            .checked_sub(1)
            .and_then(|i| controls.get(i))
            .filter(|el| same_row(el, current)),
        "ArrowUp" | "ArrowDown" => {
            // The footer follows all rows in DOM order, including those outside the scroll window.
            let adjacent = if key == "ArrowUp" {
                controls[..index]
                    .iter()
                    .rev()
                    .find(|el| !same_row(el, current))
            } else {
                controls[index + 1..]
                    .iter()
                    .find(|el| !same_row(el, current))
            };
            let center = |el: &HtmlElement| el.offset_left() + el.offset_width() / 2;
            adjacent.and_then(|row| {
                controls
                    .iter()
                    .filter(|el| same_row(el, row))
                    .min_by_key(|el| center(el).abs_diff(center(current)))
            })
        }
        _ => None,
    };
    if let Some(target) = next {
        focus(&state.document, target);
    }
}

pub(super) fn key(app: &Shared, event: &KeyboardEvent, key: &str, back_key: bool) {
    let state = app.borrow();
    let input = state
        .document
        .active_element()
        .is_some_and(|el| el.id() == "viewer-name");
    if input
        && (event.is_composing()
            || state.keyboard_visible.get()
            || (!back_key && !matches!(key, "Enter" | "ArrowDown" | "ArrowUp" | "Tab")))
    {
        return;
    }
    if back_key {
        event.prevent_default();
        drop(state);
        if !event.repeat() {
            back(app);
        }
    } else if key == "Enter" {
        event.prevent_default();
        let target = state.document.active_element();
        drop(state);
        if !event.repeat()
            && let Some(target) = target
        {
            if input {
                select(app, None);
            } else {
                click(app, &target);
            }
        }
    } else if key.starts_with("Arrow") || key == "Tab" {
        event.prevent_default();
        navigate(&state, key, event.shift_key());
    } else {
        event.prevent_default();
    }
}
