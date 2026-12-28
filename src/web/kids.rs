use super::{App, Shared, View, focus, i18n::tr, io, phone, profiles, ui, vault};
use crate::audience::{Allowed, Approval};
use crate::catalog::{Item, Kind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement};

const KEY: &str = "iptv-rs.family";
const DIGITS: usize = 4;
const KEYS: [&str; 12] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "back", "0", "erase",
];

#[derive(Clone, Serialize, Deserialize)]
struct Policy {
    salt: [u8; 16],
    verifier: [u8; 32],
    sources: HashMap<String, Allowed>,
    attempts: u8,
    blocked_until: i64,
}

fn verifier(salt: &[u8; 16], pin: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update(salt)
        .chain_update(pin.as_bytes())
        .finalize()
        .into()
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Unlock,
    Disable,
    Setup,
    Approve,
}

struct Entry {
    action: Action,
    first: Option<String>,
    digits: String,
    return_to: Option<Element>,
}

pub(super) struct Family {
    policy: Option<Policy>,
    pub(super) locked: bool,
    entry: Option<Entry>,
}

impl Family {
    pub(super) fn load() -> Result<Self, JsValue> {
        let policy: Option<Policy> = vault::load::<Option<Policy>>(KEY)
            .map_err(|_| JsValue::NULL)?
            .flatten();
        Ok(Self {
            locked: policy.is_some(),
            policy,
            entry: None,
        })
    }

    pub(super) fn enabled(&self) -> bool {
        self.policy.is_some()
    }
    pub(super) fn entering(&self) -> bool {
        self.entry.is_some()
    }
    pub(super) fn allows(&self, source: &str, item: &Item) -> bool {
        self.policy
            .as_ref()
            .and_then(|p| p.sources.get(source))
            .is_some_and(|list| list.contains(item))
    }

    fn set(&mut self, policy: Option<Policy>) -> bool {
        if !io::save_private(KEY, &policy) {
            return false;
        }
        self.policy = policy;
        true
    }
}

impl App {
    pub(super) fn child_titles(&self, kind: Kind) -> bool {
        self.family
            .policy
            .as_ref()
            .and_then(|p| p.sources.get(&self.source_key))
            .is_some_and(|list| list.any(kind))
    }

    pub(super) fn approved(&self, item: &Item, approval: &Approval) -> bool {
        self.family
            .policy
            .as_ref()
            .and_then(|p| p.sources.get(&self.source_key))
            .is_some_and(|list| list.approved(item.kind, &item.id, approval))
    }

    pub(super) fn child_playable(&self, item: &Item) -> bool {
        if !self.family.locked {
            return true;
        }
        if self.home.restricted() {
            return false;
        }
        let Some(detail) = &self.detail else {
            return false;
        };
        let Some(grant) = &detail.approval else {
            return false;
        };
        if detail.loading || detail.item.adult || item.adult || !self.approved(&detail.item, grant)
        {
            return false;
        }
        match item.kind {
            Kind::Movie => detail.item.kind == Kind::Movie && item == &detail.item,
            Kind::Episode => {
                detail.item.kind == Kind::Series
                    && item.series_id == detail.item.id
                    && detail.episodes.iter().any(|episode| episode == item)
            }
            _ => false,
        }
    }

    pub(super) fn family_settings(&self, parent: &Element) {
        let actions = self.node(parent, "div", "actions settings-source-actions", "");
        if self.family.enabled() {
            let review = self.button(&actions, tr("Toegestane titels"), "kids-approved", "", "");
            review.set_id("kids-approved");
            let _ = review.set_attribute("aria-expanded", "false");
            let list = self.node(parent, "div", "", "");
            list.set_id("kids-approvals");
            let _ = list.set_attribute("hidden", "");
            self.button(
                &actions,
                tr("Pincode en kinderlijst wissen"),
                "kids-disable",
                "",
                "",
            );
        } else {
            self.button(&actions, tr("Ouderpincode instellen"), "kids-setup", "", "");
        }
    }

    pub(super) fn approval_button(&self, parent: &Element, detail: &super::Detail) {
        if !detail.loading
            && !detail.item.adult
            && let Some(grant) = &detail.approval
        {
            let yes = self.approved(&detail.item, grant);
            let label = if yes {
                tr("Uit kinderprofiel halen")
            } else if detail.item.kind == Kind::Series {
                tr("Hele serie toestaan voor kinderen")
            } else {
                tr("Toestaan voor kinderen")
            };
            let button = self.title_button(parent, label, "kids-allow", "", ui::TitleIcon::Kids);
            let _ = button.set_attribute("aria-pressed", if yes { "true" } else { "false" });
        }
    }

    fn pin_status(&self, text: &str) {
        self.element("pin-status").set_text_content(Some(tr(text)));
    }

    fn update_digits(&self) {
        let Some(entry) = self.family.entry.as_ref() else {
            return;
        };
        let title = match entry.action {
            Action::Unlock => tr("Pincode voor ouders"),
            Action::Disable => tr("Pincode en kinderlijst wissen"),
            _ if entry.first.is_some() => tr("Herhaal je pincode"),
            _ => tr("Kies een pincode"),
        };
        self.element("pin-title").set_text_content(Some(title));
        let hint = match entry.action {
            Action::Unlock => tr("Voer de ouderpincode in om verder te gaan."),
            Action::Disable => tr("Je verwijdert de pincode en de lijst met toegestane titels."),
            _ => tr(
                "Kinderen opent zonder code. Met deze vier cijfers open je de andere profielen en instellingen.",
            ),
        };
        self.element("pin-help").set_text_content(Some(hint));
        let dots = self.element("pin-dots").children();
        for index in 0..dots.length() {
            if let Some(dot) = dots.item(index) {
                dot.set_class_name(if (index as usize) < entry.digits.len() {
                    "filled"
                } else {
                    ""
                });
            }
        }
    }

    fn prompt(&mut self, action: Action) {
        self.family.entry = Some(Entry {
            action,
            first: None,
            digits: String::new(),
            return_to: self.document.active_element(),
        });
        self.element("parent-pin")
            .unchecked_into::<HtmlElement>()
            .set_hidden(false);
        self.pin_status("");
        self.update_digits();
        let keys = self.element("pin-keys");
        if !keys.has_child_nodes() {
            for digit in KEYS {
                let label = match digit {
                    "back" => tr("Terug"),
                    "erase" => tr("Wissen"),
                    _ => digit,
                };
                self.button(&keys, label, "pin-key", digit, "");
            }
        }
        focus(&self.document, &keys.first_element_child().unwrap());
    }

    fn dismiss_pin(&mut self) {
        self.element("parent-pin")
            .unchecked_into::<HtmlElement>()
            .set_hidden(true);
        if let Some(entry) = self.family.entry.take()
            && let Some(control) = entry.return_to.filter(|el| el.is_connected())
        {
            focus(&self.document, &control);
        }
    }
}

pub(super) fn start(app: &Shared) {
    if app.borrow().home.restricted() {
        profiles(app);
        super::home::explain(&app.borrow());
        return;
    }
    let view = {
        let mut state = app.borrow_mut();
        super::clear_catalogs(&mut state);
        state.family.locked = true;
        state.sidebar_origin.get_mut().take();
        let _ = state.element("app").set_attribute("data-kids", "");
        if !state.child_titles(Kind::Movie) && state.child_titles(Kind::Series) {
            View::Series
        } else {
            View::Movies
        }
    };
    open_tab(app, view);
}

fn open_tab(app: &Shared, view: View) {
    super::open_view(app, view);
    let state = app.borrow();
    let id = if view == View::Series {
        "kids-series"
    } else {
        "kids-movies"
    };
    if let Some(button) = state.document.get_element_by_id(id) {
        focus(&state.document, &button);
    }
}

// Do not leave an unlocked adult session behind when the TV suspends the app.
pub(super) fn lock(state: &App) {
    super::live::dismiss_alert(state);
    if !state.family.enabled() || state.family.locked {
        return;
    }
    if state.playback.is_some() {
        let _ = state.video().pause();
    }
    let _ = state
        .document
        .document_element()
        .unwrap()
        .set_attribute("data-locking", "");
    if let Some(window) = state.document.default_view() {
        let _ = window.location().reload();
    }
}

pub(super) fn profiles(app: &Shared) {
    {
        let mut state = app.borrow_mut();
        super::clear_catalogs(&mut state);
        state.family.locked = state.family.enabled();
        state.detail = None;
        state.page = 0;
        state.view = if state.settings.source.configured() {
            View::Live
        } else {
            View::Settings
        };
        super::poster::discard_under(&state.element("content"));
        state.element("content").set_text_content(None);
        let _ = state.element("app").remove_attribute("data-kids");
    }
    profiles::open(app, profiles::Origin::Startup);
    let state = app.borrow();
    if let Some(tile) = state.document.get_element_by_id("viewer-kids") {
        focus(&state.document, &tile);
    }
}

pub(super) fn request_parent(app: &Shared, button: Element) {
    let mut state = app.borrow_mut();
    state.prompt(Action::Unlock);
    if let Some(entry) = state.family.entry.as_mut() {
        entry.return_to = Some(button);
    }
}

fn toggle_permission(state: &App, policy: &mut Policy) -> bool {
    let Some(detail) = &state.detail else {
        return false;
    };
    if detail.loading || detail.item.adult {
        return false;
    }
    let Some(approval) = detail.approval.clone() else {
        return false;
    };
    policy
        .sources
        .entry(state.source_key.clone())
        .or_default()
        .toggle(detail.item.kind, detail.item.id.clone(), approval);
    true
}

fn enter(app: &Shared, value: &str) {
    let mut state = app.borrow_mut();
    let Some(entry) = state.family.entry.as_mut() else {
        return;
    };
    match value {
        "back" => {
            state.dismiss_pin();
            return;
        }
        "erase" => {
            entry.digits.pop();
            state.update_digits();
            return;
        }
        v if v.len() == 1 && v.as_bytes()[0].is_ascii_digit() => entry.digits.push_str(v),
        _ => return,
    }
    if entry.digits.len() < DIGITS {
        state.update_digits();
        return;
    }
    let action = entry.action;
    let digits = std::mem::take(&mut entry.digits);
    let first = entry.first.take();
    state.update_digits();
    state.pin_status("");
    let policy = if matches!(action, Action::Unlock | Action::Disable) {
        let Some(mut policy) = state.family.policy.clone() else {
            return;
        };
        if policy.blocked_until > io::now() {
            state.pin_status("Probeer het over een minuut opnieuw.");
            return;
        }
        if policy.verifier != verifier(&policy.salt, &digits) {
            policy.attempts += 1;
            if policy.attempts >= 5 {
                policy.attempts = 0;
                policy.blocked_until = io::now() + 60;
                state.pin_status("Probeer het over een minuut opnieuw.");
            } else {
                state.pin_status("Onjuiste pincode.");
            }
            if !state.family.set(Some(policy.clone())) {
                state.family.policy = Some(policy);
            }
            return;
        }
        policy.attempts = 0;
        policy.blocked_until = 0;
        (action == Action::Unlock).then_some(policy)
    } else {
        let Some(first) = first else {
            state.family.entry.as_mut().unwrap().first = Some(digits);
            state.update_digits();
            return;
        };
        if first != digits {
            state.pin_status("De codes verschillen. Kies opnieuw.");
            return;
        }
        let Some(salt) = phone::random() else {
            state.pin_status("Opslaan mislukt.");
            return;
        };
        let mut policy = Policy {
            salt,
            verifier: verifier(&salt, &digits),
            sources: HashMap::new(),
            attempts: 0,
            blocked_until: 0,
        };
        if action == Action::Approve && !toggle_permission(&state, &mut policy) {
            return;
        }
        Some(policy)
    };
    if !state.family.set(policy) {
        state.pin_status("Opslaan mislukt.");
        return;
    }
    let target = state
        .family
        .entry
        .as_ref()
        .and_then(|entry| entry.return_to.clone());
    state.dismiss_pin();
    if action == Action::Unlock {
        if let Some(button) = target.filter(|button| button.is_connected()) {
            state.family.locked = false;
            drop(state);
            profiles::click(app, &button);
        }
        return;
    }
    drop(state);
    ui::render_content(app);
    if action != Action::Approve {
        focus_settings(app);
    }
}

fn focus_settings(app: &Shared) {
    let state = app.borrow();
    if let Ok(Some(button)) = state
        .element("content")
        .query_selector("[data-cmd=kids-setup], [data-cmd=kids-disable]")
    {
        focus(&state.document, &button);
    }
}

pub(super) fn pin_click(app: &Shared, target: &Element) {
    if let Ok(Some(button)) = target.closest("#pin-keys button")
        && let Some(value) = button.get_attribute("data-value")
    {
        enter(app, &value);
    }
}

pub(super) fn pin_key(app: &Shared, key: &str, back: bool, shift: bool) {
    if back {
        enter(app, "back");
        return;
    }
    if key == "Backspace" {
        enter(app, "erase");
        return;
    }
    if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() {
        enter(app, key);
        return;
    }
    let state = app.borrow();
    let controls = state.element("pin-keys").children();
    let current = state.document.active_element();
    let i = (0..controls.length())
        .find(|&n| controls.item(n) == current)
        .unwrap_or(0);
    let next = match key {
        "ArrowUp" if i >= 3 => i - 3,
        "ArrowDown" if i < 9 => i + 3,
        "ArrowLeft" if i % 3 != 0 => i - 1,
        "ArrowRight" if i % 3 != 2 => i + 1,
        "Tab" => (i + if shift { 11 } else { 1 }) % 12,
        "Enter" => {
            drop(state);
            enter(app, KEYS[i as usize]);
            return;
        }
        _ => i,
    };
    if let Some(control) = controls.item(next) {
        focus(&state.document, &control);
    }
}

fn render_approved(state: &App, root: &Element, offset: usize) {
    const PAGE: usize = 5;
    root.set_text_content(None);
    let list = state
        .family
        .policy
        .as_ref()
        .and_then(|p| p.sources.get(&state.source_key));
    let mut titles = list.map(Allowed::titles).unwrap_or_default();
    if titles.is_empty() {
        state.node(root, "p", "muted", tr("Nog geen titels goedgekeurd."));
        focus(&state.document, &state.element("kids-approved"));
        return;
    }
    titles.sort_unstable_by_key(|(_, id, title)| (*title, *id));
    let start = offset.min((titles.len() - 1) / PAGE * PAGE);
    let _ = root.set_attribute("data-offset", &start.to_string());
    let mut first = None;
    state.node(
        root,
        "p",
        "muted",
        tr("Kies een titel om de toestemming in te trekken."),
    );
    for &(kind, id, title) in titles.iter().skip(start).take(PAGE) {
        let label = if kind == Kind::Series {
            tr("Serie")
        } else {
            tr("Film")
        };
        let button = state.button(
            root,
            "",
            "kids-revoke",
            &format!("{kind:?}:{id}"),
            "kids-entry",
        );
        state.node(&button, "span", "", label);
        state.node(&button, "strong", "", title);
        first.get_or_insert(button);
    }
    if titles.len() > PAGE {
        let actions = state.node(root, "div", "actions settings-source-actions", "");
        if start > 0 {
            state.button(
                &actions,
                tr("Vorige"),
                "kids-approved",
                &(start - PAGE).to_string(),
                "",
            );
        }
        if start + PAGE < titles.len() {
            state.button(
                &actions,
                tr("Volgende"),
                "kids-approved",
                &(start + PAGE).to_string(),
                "",
            );
        }
    }
    if let Some(first) = first {
        focus(&state.document, &first);
    }
}

pub(super) fn review(app: &Shared, cmd: &str, value: &str) {
    let mut state = app.borrow_mut();
    if state.view != View::Settings
        || state.family.locked
        || state.family.entering()
        || !state.family.enabled()
    {
        return;
    }
    let Some(root) = state.document.get_element_by_id("kids-approvals") else {
        return;
    };
    let toggle = state.element("kids-approved");
    if cmd == "kids-approved" {
        if value.is_empty() && !root.has_attribute("hidden") {
            let _ = root.set_attribute("hidden", "");
            root.set_text_content(None);
            let _ = toggle.set_attribute("aria-expanded", "false");
            focus(&state.document, &toggle);
        } else {
            let _ = root.remove_attribute("hidden");
            let _ = toggle.set_attribute("aria-expanded", "true");
            render_approved(&state, &root, value.parse().unwrap_or_default());
        }
        return;
    }
    let Some((kind, id)) = value.split_once(':') else {
        return;
    };
    let kind = match kind {
        "Movie" => Kind::Movie,
        "Series" => Kind::Series,
        _ => return,
    };
    if root.has_attribute("hidden") {
        return;
    }
    let Some(mut policy) = state.family.policy.clone() else {
        return;
    };
    if !policy
        .sources
        .get_mut(&state.source_key)
        .is_some_and(|titles| titles.revoke(kind, id))
    {
        return;
    }
    if !state.family.set(Some(policy)) {
        state.note(tr("Opslaan mislukt."));
        return;
    }
    state.note(tr("Toestemming ingetrokken."));
    let start = root
        .get_attribute("data-offset")
        .and_then(|n| n.parse().ok())
        .unwrap_or_default();
    render_approved(&state, &root, start);
}

pub(super) fn command(app: &Shared, cmd: &str) {
    let mut state = app.borrow_mut();
    if state.family.locked {
        match cmd {
            "kids-profiles" => {
                drop(state);
                profiles(app);
            }
            "kids-series" | "kids-movies" => {
                let view = if cmd == "kids-series" {
                    View::Series
                } else {
                    View::Movies
                };
                drop(state);
                open_tab(app, view);
            }
            _ => {}
        }
        return;
    }
    match cmd {
        "kids-setup" if !state.family.enabled() => state.prompt(Action::Setup),
        "kids-disable" if state.family.enabled() => state.prompt(Action::Disable),
        "kids-allow" if state.detail.is_some() => {
            let Some(mut policy) = state.family.policy.clone() else {
                state.prompt(Action::Approve);
                return;
            };
            if toggle_permission(&state, &mut policy) && state.family.set(Some(policy)) {
                drop(state);
                ui::render_content(app);
            } else {
                state.note(tr("Opslaan mislukt."));
            }
        }
        _ => {}
    }
}

pub(super) fn accepts(state: &App, cmd: &str, value: &str) -> bool {
    if !state.family.locked {
        return true;
    }
    if state.playback.is_some() {
        return matches!(
            cmd,
            "stop"
                | "pause"
                | "rewind"
                | "forward"
                | "subs"
                | "subs-close"
                | "subs-search"
                | "subs-language"
                | "subs-best"
                | "subs-english-cc"
                | "subs-dutch"
                | "subs-current"
                | "subtitle-size"
                | "subs-pick"
                | "sidecar"
                | "track"
                | "track-off"
                | "sync-toggle"
                | "offset"
                | "audio"
                | "audio-open"
                | "audio-close"
                | "skip-intro"
        );
    }
    if state.detail.is_some() {
        return matches!(
            cmd,
            "back"
                | "series-start"
                | "retry-episodes"
                | "watch"
                | "watch-subtitles"
                | "episode"
                | "select-season"
                | "picker-close"
                | "picker-select"
        ) || (cmd == "picker-open" && value == "series-season");
    }
    matches!(
        cmd,
        "kids-profiles" | "kids-series" | "kids-movies" | "item"
    )
}
