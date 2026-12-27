use super::{
    App, LIBRARY_KEY, Shared, WatchProfile, focus, io, message, phone, picker, poster, tr, ui,
};
use crate::catalog::{Item, Kind, ThumbSize};
use crate::movie_discovery::{
    self, Release,
    evening::{Mood, Opinion, Reaction, Request, Taste, choose, genres, runtime, watch_weight},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde::Deserialize;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, HtmlElement};

const OPINIONS_PER_PROFILE: usize = 100;
const RATINGS: [(Reaction, &str); 3] = [
    (Reaction::Pass, "Niks voor mij"),
    (Reaction::Like, "Leuk"),
    (Reaction::Love, "Geweldig"),
];
const MOODS: [(Mood, &str, &str); 6] = [
    (Mood::Personal, "Voor jou", "Jouw smaak en kijkgeschiedenis"),
    (
        Mood::Relax,
        "Even ontspannen",
        "Komedie, romantiek en familie",
    ),
    (Mood::Suspense, "Spanning", "Thriller, misdaad en mysterie"),
    (
        Mood::Cinema,
        "Thuisbioscoop",
        "4K en Dolby 5.1 volgens de titel",
    ),
    (
        Mood::Hidden,
        "Verborgen parels",
        "IMDb 7+ met 1.000 tot 50.000 stemmen",
    ),
    (Mood::Surprise, "Verras mij", "Eén keuze uit je beste tips"),
];

pub fn label(r: Reaction) -> &'static str {
    tr(RATINGS.iter().find(|(value, _)| *value == r).unwrap().1)
}

pub fn opinion(state: &App, item: &Item) -> Option<Reaction> {
    state
        .library
        .opinions
        .get(state.watch_source().as_ref())?
        .iter()
        .rev()
        .find(|v| v.matches(item))
        .map(|v| v.reaction)
}

fn rate(app: &Shared, value: &str) {
    let mut state = app.borrow_mut();
    let Some(detail) = state.detail.as_ref() else {
        return;
    };
    if state.family.locked || detail.item.id.is_empty() {
        return;
    }
    let scope = state.watch_source().into_owned();
    let mut votes = state
        .library
        .opinions
        .get(&scope)
        .cloned()
        .unwrap_or_default();
    let mut keys = std::collections::BTreeSet::from([detail.item.key()]);
    votes.retain(|v| {
        if v.matches(&detail.item) {
            keys.insert(v.key());
            return false;
        }
        true
    });
    if let Some(&(reaction, _)) = value.parse::<usize>().ok().and_then(|i| RATINGS.get(i)) {
        if votes.len() >= OPINIONS_PER_PROFILE {
            keys.extend(
                votes
                    .drain(..=votes.len() - OPINIONS_PER_PROFILE)
                    .map(|v| v.key()),
            );
        }
        votes.push(Opinion::new(&detail.item, reaction));
    } else if value != "clear" {
        return;
    }
    let stamps = keys
        .into_iter()
        .map(|key| {
            let stamp = format!("{scope}:vote:{key}");
            let before = state.library.stamp(&stamp);
            (stamp, before)
        })
        .collect::<Vec<_>>();
    let old = state.library.opinions.remove(&scope);
    if !votes.is_empty() {
        state.library.opinions.insert(scope.clone(), votes);
    }
    if !io::save_private(LIBRARY_KEY, &state.library) {
        for (stamp, before) in stamps {
            state.library.undo_stamp(&stamp, before);
        }
        state.library.opinions.remove(&scope);
        if let Some(old) = old {
            state.library.opinions.insert(scope, old);
        }
        state
            .element("evening-info")
            .set_text_content(Some(tr("Opslaan mislukt.")));
        return;
    }
    state.sync.soon();
    state.invalidate_watch_recommendations();
    drop(state);
    ui::render_content(app);
    close(app);
}

// This runs on a recommendation cache miss, never on a playback timer.
pub fn learned(state: &App, scope: &str) -> Option<Taste> {
    let mut taste = Taste::default();
    let mut any = false;
    if let Some(votes) = state.library.opinions.get(scope) {
        crate::imdb::with_index(|index| taste.rate(votes, index));
        any = true;
    }
    let prefix = format!("{scope}:Movie:");
    let offset = js_sys::Date::new_0().get_timezone_offset() as i64 * 60;
    let local_day = |time: i64| time.saturating_sub(offset).div_euclid(86400);
    let today = local_day(io::now());
    for (key, item) in &state.library.recent {
        if !key.starts_with(&prefix) {
            continue;
        }
        let Some(watch) = state.library.watching.get(key) else {
            continue;
        };
        let position = state
            .library
            .positions
            .get(key)
            .copied()
            .unwrap_or_default();
        let weight = watch_weight(position, watch.duration, today - local_day(watch.updated));
        if weight != 0 {
            taste.learn(item, weight);
            any = true;
        }
    }
    let series_prefix = format!("{scope}:Series:");
    for (key, progress) in &state.library.series {
        if key.starts_with(&series_prefix)
            && let Some(watch) = state.library.watching.get(key)
        {
            let position = if progress.finished {
                watch.duration
            } else {
                state.saved_episode_position(progress)
            };
            let weight = watch_weight(position, watch.duration, today - local_day(watch.updated));
            if weight != 0 {
                taste.learn(&progress.series, weight);
                any = true;
            }
        }
    }
    any.then_some(taste)
}

fn taste(state: &App, profile: WatchProfile, kind: Kind) -> Taste {
    let scope = profile.source(&state.source_key);
    let mut t = learned(state, &scope).unwrap_or_default();
    if let Some(genres) = state.settings.watch_genres.get(&profile) {
        for &g in genres {
            t.prefer(&[g], 3)
        }
    }
    let movie = format!("{scope}:Movie:");
    let series = format!("{scope}:Series:");
    let prefix = if kind == Kind::Movie { &movie } else { &series };
    t.seen.extend(
        state
            .library
            .watched
            .iter()
            .chain(state.library.positions.keys())
            .chain(state.library.series.keys())
            .filter_map(|k| k.strip_prefix(prefix).map(String::from)),
    );
    if let Some(seeds) = state.library.movie_seeds.get(scope.as_ref()) {
        for item in seeds {
            if state
                .library
                .watched
                .contains(&format!("{movie}{}", item.id))
            {
                t.learn(item, 2);
            }
        }
    }
    for (key, progress) in &state.library.series {
        if key.starts_with(&series)
            && (progress.finished || state.saved_episode_position(progress) >= 300.)
        {
            t.learn(&progress.series, 2);
        }
    }
    for (key, item) in &state.library.favorites {
        if key.starts_with(&movie) || key.starts_with(&series) {
            t.learn(item, 2);
        }
    }
    t
}

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Menu,
    Rate,
    First,
    Second,
    Picks,
    Ballot(usize),
    Handover,
    Results,
    History,
    Vote,
}

struct Card {
    item: Item,
    title: String,
    info: String,
    reason: String,
}

pub(super) struct Origin {
    panel: Panel,
    index: usize,
}

pub(super) fn restore(app: &Shared, origin: Origin) -> bool {
    let mut state = app.borrow_mut();
    let panel = origin.panel;
    if panel.profile != state.settings.watch_profile
        || panel.source != state.source_key
        || state.family.locked
    {
        return false;
    }
    state.evening = Some(panel);
    drop(state);
    render(app);
    let state = app.borrow();
    let key = ("choose".to_owned(), origin.index.to_string());
    if let Some(target) = ui::find_control(&state.element("evening"), &key) {
        focus(&state.document, &target);
    }
    true
}

pub(super) struct Panel {
    screen: Screen,
    limit: Option<u32>,
    first: Option<WatchProfile>,
    second: Option<WatchProfile>,
    mood: Mood,
    cards: Vec<Card>,
    token: Option<String>,
    matches: Vec<usize>,
    marked: [Vec<usize>; 2],
    source: String,
    profile: WatchProfile,
}

fn match_key(source: &str, kind: Kind) -> String {
    format!("{source}:{kind:?}")
}

fn remember_matches(state: &mut App, panel: &Panel) {
    if panel.matches.is_empty() || state.family.locked || panel.source != state.source_key {
        return;
    }
    let Some(kind) = state.view.kind() else {
        return;
    };
    let history = state
        .library
        .shared_matches
        .entry(match_key(&panel.source, kind))
        .or_default();
    for index in panel.matches.iter().rev() {
        let Some(card) = panel.cards.get(*index) else {
            continue;
        };
        if card.item.adult || card.item.id.is_empty() || card.item.kind != kind {
            continue;
        }
        history.retain(|entry| entry.id != card.item.id);
        history.insert(
            0,
            Item {
                id: card.item.id.clone(),
                kind,
                title: card.item.title.clone(),
                category: card.item.category.clone(),
                year: card.item.year.clone(),
                ..Default::default()
            },
        );
    }
    history.truncate(12);
    state.persist_progress();
}

fn history(state: &App, panel: &mut Panel) {
    let Some(kind) = state.view.kind() else {
        return;
    };
    let Some(saved) = state
        .library
        .shared_matches
        .get(&match_key(&panel.source, kind))
    else {
        return;
    };
    panel.screen = Screen::History;
    panel.cards = saved
        .iter()
        .take(12)
        .filter_map(|entry| {
            let item = super::discovery_item(state, kind, &entry.id)?;
            if item.adult
                || item.kind != entry.kind
                || item.title != entry.title
                || item.category != entry.category
                || item.year != entry.year
            {
                return None;
            }
            Some(Card {
                title: movie_discovery::lookup_title(&item.title),
                info: item.year.clone(),
                reason: tr("Samen gekozen").into(),
                item: item.clone(),
            })
        })
        .collect();
    panel.matches = (0..panel.cards.len()).collect();
}

fn save_matches(state: &mut App, panel: &Panel, button: &Element) {
    for index in &panel.matches {
        let Some(card) = panel.cards.get(*index) else {
            continue;
        };
        if card.item.adult || card.item.id.is_empty() {
            continue;
        }
        let key = format!("{}:{}", panel.source, card.item.key());
        state
            .library
            .favorites
            .entry(key)
            .or_insert_with(|| card.item.clone());
    }
    state
        .recommendations
        .get_mut()
        .retain(|(profile, _), _| *profile != WatchProfile::Together);
    if state.persist_progress() {
        button.set_text_content(Some(tr("Opgeslagen")));
        let _ = button.set_attribute("aria-pressed", "true");
    } else {
        state
            .element("evening-info")
            .set_text_content(Some(tr("Opslaan mislukt.")));
    }
}

fn select(state: &App, panel: &mut Panel) {
    let Some(kind) = state.view.kind() else {
        return;
    };
    panel.screen = Screen::Picks;
    panel.cards.clear();
    let Some(catalog) = super::discovery_catalog(state, kind) else {
        return;
    };
    let Some(date) = chrono::DateTime::from_timestamp(io::now(), 0) else {
        return;
    };
    let a = taste(state, panel.first.unwrap_or(panel.profile), kind);
    let b = panel.second.map(|p| taste(state, p, kind));
    let indices = choose(
        catalog,
        Request {
            first: &a,
            second: b.as_ref(),
            kind,
            mood: panel.mood,
            limit: panel.limit,
            language: state.language_filter(kind),
            today: Release::from_date(date.date_naive()),
            seed: js_sys::Date::now() as u64 as u32,
        },
    );
    panel.cards = indices
        .into_iter()
        .map(|index| {
            let item = &catalog.items[index];
            let mut info = Vec::new();
            if let Some(release) = movie_discovery::release(item) {
                info.push(release.year.to_string());
            }
            let details = movie_discovery::imdb_score(catalog, index);
            if let Some(duration) = runtime(item, details) {
                info.push(format!("{duration} min"));
            }
            if let Some(rating) = ui::rating_label(item, false) {
                info.push(rating);
            }
            let genre = |g| tr(picker::genre_label(g));
            let ga = a.favorite(item, details);
            let gb = b.as_ref().and_then(|t| t.favorite(item, details));
            let connection = details
                .filter(|_| b.is_none())
                .and_then(|score| a.reason(score));
            let reason = if let Some((role, title)) = connection {
                let key = match role {
                    0 => "Dezelfde regisseur als {title}",
                    1 => "Dezelfde schrijver als {title}",
                    _ => "Ook iemand uit de cast van {title}",
                };
                message(key, &[("title", title)])
            } else {
                match (ga, gb) {
                    (Some(x), Some(y)) if x == y => {
                        message("Beide profielen houden van {genre}", &[("genre", genre(x))])
                    }
                    (Some(x), Some(y)) => format!("{} + {}", genre(x), genre(y)),
                    (Some(x), _) | (_, Some(x)) => {
                        message("Past bij je voorkeur voor {genre}", &[("genre", genre(x))])
                    }
                    _ => genres(item, details)
                        .take(2)
                        .map(genre)
                        .collect::<Vec<_>>()
                        .join(" · "),
                }
            };
            Card {
                item: item.clone(),
                title: movie_discovery::lookup_title(&item.title),
                info: info.join(" · "),
                reason,
            }
        })
        .collect();
}

pub fn open(app: &Shared, cmd: &str) {
    let mut state = app.borrow_mut();
    if state.family.locked
        || state.playback.is_some()
        || state.evening.is_some()
        || state.viewer_screen.is_some()
    {
        return;
    }
    let screen = if cmd == "opinion" && state.detail.is_some() {
        Screen::Rate
    } else if cmd == "evening" && state.can_change_watch_profile() {
        Screen::Menu
    } else {
        return;
    };
    state.evening = Some(Panel {
        screen,
        limit: None,
        first: None,
        second: None,
        mood: Mood::Personal,
        cards: vec![],
        token: None,
        matches: vec![],
        marked: Default::default(),
        source: state.source_key.clone(),
        profile: state.settings.watch_profile,
    });
    drop(state);
    render(app);
}

pub fn close(app: &Shared) {
    let Some(panel) = app.borrow_mut().evening.take() else {
        return;
    };
    if let Some(token) = panel.token {
        phone::stop(token);
    }
    let state = app.borrow();
    let root = state.element("evening");
    let _ = root.set_attribute("hidden", "");
    root.set_text_content(None);
    let trigger = if panel.screen == Screen::Rate {
        "opinion-open"
    } else {
        "evening-open"
    };
    if !state.document.hidden()
        && let Some(button) = state.document.get_element_by_id(trigger)
    {
        focus(&state.document, &button)
    }
}

pub fn click(app: &Shared, target: &Element) {
    if target.id() == "evening" {
        close(app);
        return;
    }
    if let Ok(Some(button)) = target.closest("#evening button") {
        activate(app, &button);
    }
}

pub fn key(app: &Shared, key: &str, back: bool) {
    if back {
        navigate_back(app);
        return;
    }
    let state = app.borrow();
    let active = state.document.active_element();
    if matches!(key, "Enter" | " ") {
        if let Some(button) = active.filter(|b| b.matches("#evening button").unwrap_or(false)) {
            drop(state);
            activate(app, &button);
        }
    } else if key.starts_with("Arrow") || key == "Tab" {
        ui::navigate_panel(&state, active.as_ref(), key, "evening");
    }
}

fn navigate_back(app: &Shared) {
    let mut state = app.borrow_mut();
    let Some(p) = state.evening.as_mut() else {
        return;
    };
    p.screen = match p.screen {
        Screen::Rate | Screen::Menu => {
            drop(state);
            close(app);
            return;
        }
        Screen::First => Screen::Menu,
        Screen::Second => Screen::First,
        Screen::Picks | Screen::History => Screen::Menu,
        Screen::Ballot(_) | Screen::Handover | Screen::Results | Screen::Vote => {
            p.marked = Default::default();
            if let Some(token) = p.token.take() {
                phone::stop(token);
            }
            p.matches.clear();
            Screen::Picks
        }
    };
    drop(state);
    render(app);
}

fn activate(app: &Shared, button: &Element) {
    let cmd = button.get_attribute("data-cmd").unwrap_or_default();
    let val = button.get_attribute("data-value").unwrap_or_default();
    let index = val.parse::<usize>().unwrap_or(usize::MAX);
    let mut state = app.borrow_mut();
    let Some(mut p) = state.evening.take() else {
        return;
    };
    if state.family.locked
        || p.profile != state.settings.watch_profile
        || p.source != state.source_key
    {
        state.evening = Some(p);
        drop(state);
        close(app);
        return;
    }
    match cmd.as_str() {
        "dismiss" => {
            state.evening = Some(p);
            drop(state);
            navigate_back(app);
            return;
        }
        "rate" => {
            state.evening = Some(p);
            drop(state);
            rate(app, &val);
            return;
        }
        "time" => {
            p.limit = val.parse::<u32>().ok().filter(|n| *n > 0);
        }
        "mood" | "tv-mood" if index < MOODS.len() => {
            p.first = None;
            p.second = None;
            p.mood = MOODS[index].0;
            select(&state, &mut p);
            if cmd == "tv-mood" && !p.cards.is_empty() {
                p.screen = Screen::Ballot(0);
            }
        }
        "weekend" if p.screen == Screen::Menu => {
            p.first = None;
            p.second = None;
            p.mood = Mood::Personal;
            select(&state, &mut p);
            let take = p.cards.len().min(6);
            if take > 0 {
                let offset = (io::now().div_euclid(86400) + 3).div_euclid(7) as usize % take;
                p.cards[..take].rotate_left(offset);
                p.cards.truncate(3);
                for card in &mut p.cards {
                    card.reason = format!("{} · {}", tr("Dit weekend"), card.reason);
                }
            }
        }
        "past-matches" if p.screen == Screen::Menu => history(&state, &mut p),
        "save-matches" if matches!(p.screen, Screen::Results | Screen::History) => {
            save_matches(&mut state, &p, button);
            state.evening = Some(p);
            return;
        }
        "pair-viewers" => {
            p.first = None;
            p.second = None;
            p.mood = Mood::Personal;
            p.screen = Screen::First;
        }
        "viewer" => {
            if let Some(id) = state.settings.viewers.iter().nth(index) {
                if p.screen == Screen::First {
                    p.first = Some(id);
                    p.screen = Screen::Second;
                } else if p.screen == Screen::Second && p.first != Some(id) {
                    p.second = Some(id);
                    select(&state, &mut p);
                }
            }
        }
        "tv-vote" | "retry-vote"
            if matches!(p.screen, Screen::Picks | Screen::Results) && !p.cards.is_empty() =>
        {
            p.marked = Default::default();
            p.matches.clear();
            p.screen = Screen::Ballot(0);
        }
        "toggle-pick"
            if let Screen::Ballot(turn) = p.screen
                && index < p.cards.len() =>
        {
            let votes = &mut p.marked[turn];
            let selected = if let Some(i) = votes.iter().position(|&n| n == index) {
                votes.swap_remove(i);
                false
            } else {
                votes.push(index);
                true
            };
            let _ = button.set_attribute("aria-pressed", if selected { "true" } else { "false" });
            state
                .element("turn-count")
                .set_text_content(Some(&count_label(votes.len())));
            state.evening = Some(p);
            return;
        }
        "finish-turn" if p.screen == Screen::Ballot(0) => {
            p.screen = Screen::Handover;
        }
        "accept-remote" if p.screen == Screen::Handover => {
            p.screen = Screen::Ballot(1);
        }
        "finish-turn" if p.screen == Screen::Ballot(1) => {
            p.matches = (0..p.cards.len())
                .filter(|i| p.marked.iter().all(|votes| votes.contains(i)))
                .collect();
            p.marked = Default::default();
            p.screen = Screen::Results;
            remember_matches(&mut state, &p);
        }
        "choose"
            if index < p.cards.len()
                && (p.screen == Screen::Picks || p.matches.contains(&index)) =>
        {
            let item = p.cards[index].item.clone();
            if let Some(token) = p.token.take() {
                phone::stop(token);
            }
            if p.screen == Screen::Vote {
                p.screen = Screen::Results;
                remember_matches(&mut state, &p);
            }
            let root = state.element("evening");
            let _ = root.set_attribute("hidden", "");
            root.set_text_content(None);
            drop(state);
            super::open_item(app, item, "hero-info");
            if let Some(detail) = app.borrow_mut().detail.as_mut() {
                detail.evening_origin = Some(Box::new(Origin { panel: p, index }));
            }
            return;
        }
        "vote" if p.screen == Screen::Picks && !p.cards.is_empty() && phone::available() => {
            p.screen = Screen::Vote;
            state.evening = Some(p);
            drop(state);
            render(app);
            start_vote(app);
            return;
        }
        _ => {}
    }
    state.evening = Some(p);
    drop(state);
    render(app);
}

fn row(state: &App, parent: &Element, class: &str) -> Element {
    let container = state.node(parent, "div", class, "");
    let _ = container.set_attribute("data-subtitle-row", "");
    container
}

fn count_label(count: usize) -> String {
    message("{n} gekozen", &[("n", &count.to_string())])
}

fn render_cards(state: &App, panel: &Panel, parent: &Element) -> Option<Element> {
    let grid = state.node(parent, "div", "evening-results", "");
    let voting = matches!(panel.screen, Screen::Ballot(_));
    let mut target = None;
    let mut choices = grid.clone();
    let cards = panel
        .cards
        .iter()
        .enumerate()
        .filter(|(i, _)| panel.screen != Screen::Results || panel.matches.contains(i));
    for (position, (index, card)) in cards.enumerate() {
        if position % 3 == 0 {
            choices = row(state, &grid, "evening-options");
            if voting {
                let _ = choices.set_attribute("data-multiple", "");
            }
        }
        let cmd = if voting { "toggle-pick" } else { "choose" };
        let button = state.button(&choices, "", cmd, &index.to_string(), "evening-card");
        state.poster_sized(
            &button,
            &card.item,
            ThumbSize::Grid,
            poster::Priority::Normal,
        );
        let copy = state.node(&button, "div", "evening-copy", "");
        state.node(&copy, "strong", "", &card.title);
        state.node(&copy, "small", "", &card.info);
        if let Screen::Ballot(turn) = panel.screen {
            let selected = panel.marked[turn].contains(&index);
            let _ = button.set_attribute("aria-pressed", if selected { "true" } else { "false" });
            let check = state.node(&button, "span", "turn-check", "");
            let _ = check.set_attribute("aria-hidden", "true");
        } else {
            state.node(&copy, "span", "", &card.reason);
        }
        target.get_or_insert(button);
    }
    target
}

fn render(app: &Shared) {
    let state = app.borrow();
    let Some(p) = state.evening.as_ref() else {
        return;
    };
    let root = state.element("evening").unchecked_into::<HtmlElement>();
    root.set_text_content(None);
    root.set_hidden(false);
    let box_el = state.node(&root, "div", "evening-panel", "");
    let voter = |turn: usize| {
        let profile = if turn == 0 { p.first } else { p.second };
        profile
            .map(|id| state.profile_label(id))
            .unwrap_or_else(|| {
                if turn == 0 {
                    tr("Kijker 1")
                } else {
                    tr("Kijker 2")
                }
            })
    };
    let heading = match p.screen {
        Screen::Menu => tr("Wat kijken we vanavond?").into(),
        Screen::Rate => tr("Wat vond je ervan?").into(),
        Screen::First => tr("Kies het eerste profiel").into(),
        Screen::Second => tr("Kies het tweede profiel").into(),
        Screen::Vote => "SIERUS Match".into(),
        Screen::Ballot(turn) => message("{name}, wat wil je kijken?", &[("name", voter(turn))]),
        Screen::Handover => message(
            "Geef de afstandsbediening aan {name}",
            &[("name", voter(1))],
        ),
        Screen::Results => tr("Jullie matches").into(),
        Screen::History => tr("Eerdere matches").into(),
        Screen::Picks => match (p.first, p.second) {
            (Some(a), Some(b)) => {
                format!("{} + {}", state.profile_label(a), state.profile_label(b))
            }
            _ => tr(MOODS.iter().find(|row| row.0 == p.mood).unwrap().1).to_owned(),
        },
    };
    let top = row(&state, &box_el, "evening-top");
    let header = state.node(&top, "div", "evening-title", "");
    let context = if p.screen == Screen::Rate {
        state
            .detail
            .as_ref()
            .map(|d| movie_discovery::lookup_title(&d.item.title))
            .unwrap_or_default()
    } else if let Screen::Ballot(turn) = p.screen {
        format!(
            "SIERUS Match  /  {}  /  {} / 2",
            state.view.name(),
            turn + 1
        )
    } else if matches!(
        p.screen,
        Screen::First | Screen::Second | Screen::Handover | Screen::Results
    ) || p.second.is_some()
    {
        format!("SIERUS Match  /  {}", state.view.name())
    } else {
        format!(
            "{}  /  {}",
            state.profile_label(p.profile),
            state.view.name()
        )
    };
    state.node(&header, "p", "evening-kicker", &context);
    state
        .node(&header, "h2", "", &heading)
        .set_id("evening-heading");
    let mut target = None;
    if p.screen == Screen::Picks && !p.cards.is_empty() {
        let tv = state.button(&top, tr("Stem op tv"), "tv-vote", "", "evening-vote");
        if p.second.is_some() {
            target = Some(tv);
        }
        if phone::available() {
            state.button(&top, tr("Stem met twee telefoons"), "vote", "", "");
        }
    }
    if p.screen == Screen::Menu
        && let Some(kind) = state.view.kind()
        && state
            .library
            .shared_matches
            .get(&match_key(&p.source, kind))
            .is_some_and(|items| !items.is_empty())
    {
        state.button(
            &top,
            tr("Eerdere matches"),
            "past-matches",
            "",
            "evening-vote",
        );
    }
    if matches!(p.screen, Screen::Results | Screen::History) && !p.matches.is_empty() {
        let label = message(
            "Bewaar in {profile}",
            &[("profile", state.profile_label(WatchProfile::Together))],
        );
        state.button(&top, &label, "save-matches", "", "evening-vote");
    }
    let back = state.button(&top, tr("Terug"), "dismiss", "", "");
    let info = state.node(&box_el, "p", "evening-info", "");
    info.set_id("evening-info");
    match p.screen {
        Screen::Menu => {
            let time = row(&state, &box_el, "evening-times");
            for n in [0, 45, 90, 120] {
                let label = if n == 0 {
                    tr("Alle lengtes").into()
                } else {
                    message("Tot {n} min", &[("n", &n.to_string())])
                };
                let button = state.button(&time, &label, "time", &n.to_string(), "");
                if p.limit.unwrap_or_default() == n {
                    let _ = button.set_attribute("aria-pressed", "true");
                }
            }
            if state.view.kind() == Some(Kind::Series) {
                state.node(&time, "span", "", tr("Per aflevering"));
            }
            let mut options: Vec<_> = MOODS
                .iter()
                .enumerate()
                .filter(|(_, (m, ..))| {
                    *m != Mood::Hidden || crate::imdb::with_index(|source| source.is_some())
                })
                .map(|(i, (_, label, desc))| ("mood", i.to_string(), tr(label), tr(desc)))
                .collect();
            if state.settings.viewers.iter().nth(1).is_some() {
                options.insert(
                    0,
                    (
                        "pair-viewers",
                        String::new(),
                        "SIERUS Match",
                        tr("Combineer twee profielen"),
                    ),
                );
            } else {
                options.insert(0, ("tv-mood", "0".into(), "SIERUS Match", tr("Stem op tv")));
            }
            options.insert(
                2,
                (
                    "weekend",
                    String::new(),
                    tr("Dit weekend"),
                    tr("Drie tips voor jou"),
                ),
            );
            for group in options.chunks(3) {
                let choices = row(&state, &box_el, "evening-options");
                for (cmd, id, caption, description) in group {
                    let button = state.button(&choices, "", cmd, id, "evening-option");
                    state.node(&button, "strong", "", caption);
                    state.node(&button, "span", "", description);
                    target.get_or_insert(button);
                }
            }
        }
        Screen::Rate => {
            let choices = row(&state, &box_el, "evening-options");
            let current = state.detail.as_ref().and_then(|d| opinion(&state, &d.item));
            let prompt = message(
                "Voor de aanbevelingen van {profile}",
                &[("profile", state.profile_label(p.profile))],
            );
            let why = state
                .detail
                .as_ref()
                .and_then(|d| super::discovery::reason(&state, &d.item));
            info.set_text_content(Some(
                &why.map(|why| format!("{prompt} · {why}")).unwrap_or(prompt),
            ));
            for (index, &(r, _)) in RATINGS.iter().enumerate() {
                let button = state.button(
                    &choices,
                    label(r),
                    "rate",
                    &index.to_string(),
                    "evening-option",
                );
                if current == Some(r) {
                    let _ = button.set_attribute("aria-pressed", "true");
                    target = Some(button);
                } else if current.is_none() && r == Reaction::Like {
                    target = Some(button);
                }
            }
            if current.is_some() {
                state.button(
                    &box_el,
                    tr("Beoordeling wissen"),
                    "rate",
                    "clear",
                    "evening-clear",
                );
            }
        }
        Screen::First | Screen::Second => {
            let viewers: Vec<_> = state
                .settings
                .viewers
                .iter()
                .enumerate()
                .filter(|(_, id)| p.screen == Screen::First || Some(*id) != p.first)
                .collect();
            for group in viewers.chunks(3) {
                let choices = row(&state, &box_el, "evening-options");
                for &(index, id) in group {
                    let button = state.button(
                        &choices,
                        state.profile_label(id),
                        "viewer",
                        &index.to_string(),
                        "evening-option",
                    );
                    target.get_or_insert(button);
                }
            }
        }
        Screen::Picks => {
            if p.cards.is_empty() {
                info.set_text_content(Some(tr(
                    "Geen passende titels. Kies een andere sfeer of speelduur.",
                )));
            }
            target = target.or(render_cards(&state, p, &box_el));
        }
        Screen::Ballot(turn) => {
            box_el.set_class_name("evening-panel turn-panel");
            target = render_cards(&state, p, &box_el);
            let footer = row(&state, &box_el, "turn-footer");
            state.node(
                &footer,
                "span",
                "",
                tr("Kies met OK. Druk nog eens om te wissen."),
            );
            let count = state.node(&footer, "strong", "", &count_label(p.marked[turn].len()));
            count.set_id("turn-count");
            let _ = count.set_attribute("role", "status");
            let next = if turn == 0 {
                tr("Geef door")
            } else {
                tr("Bekijk matches")
            };
            state.button(&footer, next, "finish-turn", "", "evening-vote");
        }
        Screen::Handover => {
            box_el.set_class_name("evening-panel turn-handover");
            info.set_text_content(Some(tr(
                "De eerste keuzes zijn verborgen. Kies nu zelf wat je wilt kijken.",
            )));
            target = Some(state.button(
                &box_el,
                tr("Ik ben aan de beurt"),
                "accept-remote",
                "",
                "evening-vote",
            ));
        }
        Screen::History => {
            if p.cards.is_empty() {
                info.set_text_content(Some(tr("Deze matches zijn niet meer beschikbaar.")));
            } else {
                target = render_cards(&state, p, &box_el);
            }
        }
        Screen::Results => {
            if p.matches.is_empty() {
                info.set_text_content(Some(tr(
                    "Geen overlap deze keer. Probeer het nog eens of ga terug naar alle tips.",
                )));
                target = Some(state.button(
                    &box_el,
                    tr("Opnieuw kiezen"),
                    "retry-vote",
                    "",
                    "evening-vote",
                ));
            } else {
                target = render_cards(&state, p, &box_el);
            }
        }
        Screen::Vote => {
            let body = state.node(&box_el, "div", "evening-room", "");
            state
                .node(&body, "div", "", tr("Even geduld…"))
                .set_id("match-code");
            let details = state.node(&body, "div", "evening-details", "");
            state.node(
                &details,
                "p",
                "",
                tr("Scan allebei de code op dezelfde wifi. Kies je favorieten binnen 10 minuten."),
            );
            state.node(
                &details,
                "p",
                "",
                tr("Alleen gedeelde likes verschijnen hier. Je profiel blijft ongewijzigd."),
            );
            let status = state.node(&details, "p", "evening-kicker", "");
            status.set_id("match-status");
            let _ = status.set_attribute("role", "status");
            state.node(&details, "div", "", "").set_id("match-list");
        }
    }
    focus(&state.document, &target.unwrap_or(back));
}

#[derive(Deserialize, PartialEq)]
struct Ballot {
    matched: Vec<usize>,
    counts: Vec<usize>,
}

fn current(state: &App, token: &str) -> bool {
    state.evening.as_ref().is_some_and(|p| {
        p.token.as_deref() == Some(token)
            && p.screen == Screen::Vote
            && !state.family.locked
            && !state.document.hidden()
            && state.source_key == p.source
            && state.settings.watch_profile == p.profile
    })
}

fn start_vote(app: &Shared) {
    let Some(random) = phone::random::<24>() else {
        unavailable(&app.borrow());
        return;
    };
    let token = B64.encode(random);
    let mut state = app.borrow_mut();
    let Some(p) = state.evening.as_mut() else {
        return;
    };
    p.token = Some(token.clone());
    let cards: Vec<_> = p
        .cards
        .iter()
        .map(|c| {
            [
                c.title.chars().take(105).collect::<String>(),
                c.info.clone(),
            ]
        })
        .collect();
    let input = format!(
        "match:{}",
        serde_json::to_string(&cards).unwrap_or_default()
    );
    let app = app.clone();
    spawn_local(async move {
        poll(&app, &token, &input).await;
        let mut state = app.borrow_mut();
        if current(&state, &token) {
            if let Some(p) = &mut state.evening {
                p.token = None;
            }
            phone::stop(token);
            unavailable(&state);
        }
    });
}

fn unavailable(state: &App) {
    state
        .element("match-code")
        .set_text_content(Some(tr("Sessie gesloten")));
    state.element("match-status").set_text_content(Some(tr(
        "Ga terug en start een nieuwe ronde op dezelfde wifi.",
    )));
}

async fn poll(app: &Shared, token: &str, input: &str) -> Option<()> {
    let url = phone::send("begin", token, input).await?.url?;
    {
        let state = app.borrow();
        if !current(&state, token) {
            phone::stop(token.into());
            return None;
        }
        let code = phone::qr(&state, &url)?;
        let slot = state.element("match-code");
        slot.set_text_content(None);
        slot.append_child(&code).ok()?;
    }
    let mut previous = None;
    while current(&app.borrow(), token) {
        let data = phone::send("take", token, "").await?.data?;
        let ballot = serde_json::from_str::<Ballot>(&data).ok()?;
        if previous.as_ref() != Some(&ballot) {
            let mut state = app.borrow_mut();
            if !current(&state, token) {
                return None;
            }
            update(&mut state, &ballot);
            previous = Some(ballot);
        }
        io::delay(1000).await;
    }
    None
}

fn update(state: &mut App, ballot: &Ballot) {
    let Some(panel) = state.evening.as_mut() else {
        return;
    };
    let done = ballot.counts.len() == 2 && ballot.counts.iter().all(|n| *n == panel.cards.len());
    let status = if done && ballot.matched.is_empty() {
        tr("Geen match. Pas je keuzes aan op je telefoon.").into()
    } else {
        message(
            "{count}/2 telefoons · {votes} van {total} stemmen",
            &[
                ("count", &ballot.counts.len().to_string()),
                ("votes", &ballot.counts.iter().sum::<usize>().to_string()),
                ("total", &(panel.cards.len() * 2).to_string()),
            ],
        )
    };
    let changed = panel.matches != ballot.matched;
    panel.matches.clone_from(&ballot.matched);
    state
        .element("match-status")
        .set_text_content(Some(&status));
    if done && let Some(panel) = state.evening.take() {
        remember_matches(state, &panel);
        state.evening = Some(panel);
    }
    if !changed {
        return;
    }
    let Some(p) = &state.evening else { return };
    let list = state.element("match-list");
    let selected = state
        .document
        .active_element()
        .filter(|el| list.contains(Some(el)))
        .and_then(|el| el.get_attribute("data-value"));
    list.set_text_content(None);
    let mut restore = None;
    for &index in &p.matches {
        if let Some(card) = p.cards.get(index) {
            let id = index.to_string();
            let button = state.button(&list, &card.title, "choose", &id, "");
            if selected.as_ref() == Some(&id) {
                restore = Some(button);
            }
        }
    }
    if selected.is_some()
        && let Some(el) = restore.or_else(|| list.first_element_child()).or_else(|| {
            state
                .element("evening")
                .query_selector("button")
                .ok()
                .flatten()
        })
    {
        focus(&state.document, &el);
    }
}
