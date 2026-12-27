use super::{App, Shared, io, kids, picker, player, tr, vault};
use crate::{
    catalog::{Genre, Kind},
    stable_hash::StableHasher,
    viewing::{Meter, Plan, Year},
};
use js_sys::Date;
use std::hash::Hasher;
use web_sys::{Element, HtmlVideoElement};

const PLAN: &str = "iptv-rs.viewing-plan";
const TIMER: &[u32] = &[0, 15, 30, 60, 90, 120];

#[derive(Default)]
pub(super) struct Home {
    plan: Plan,
    unavailable: bool,
    sleep: Option<(u32, i64)>,
    volume: Option<(f64, f64)>,
    meter: Meter,
    recap: Option<Recap>,
    pending: u32,
}

struct Recap {
    year: u32,
    key: String,
    totals: Year,
    id: u64,
    show: bool,
    genres: Vec<Genre>,
}

fn calendar() -> (u32, u32) {
    let now = Date::new_0();
    let date = now.get_full_year() * 10000 + (now.get_month() + 1) * 100 + now.get_date();
    (date, now.get_hours())
}

fn key(state: &App, year: u32) -> String {
    format!("iptv-rs.year.{year}.{}", state.watch_source())
}

impl Home {
    pub fn load() -> Self {
        let saved = vault::load(PLAN);
        Self {
            unavailable: saved.is_err(),
            plan: saved.ok().flatten().unwrap_or_default(),
            ..Default::default()
        }
    }

    pub fn restricted(&self) -> bool {
        let (date, hour) = calendar();
        self.unavailable || self.plan.blocked(date, hour)
    }

    fn night(&mut self, video: &HtmlVideoElement, active: bool) {
        if active && self.volume.is_none() {
            let before = video.volume();
            let after = before * 0.6;
            if before > 0. && set_volume(video, after) {
                self.volume = Some((before, video.volume()));
            }
        } else if !active
            && let Some((before, after)) = self.volume.take()
            && (video.volume() - after).abs() < 0.001
        {
            set_volume(video, before);
        }
    }

    fn persist(&mut self) {
        if self.pending == 0 {
            return;
        }
        let ok = if let Some(r) = &self.recap {
            io::save_private(&r.key, &r.totals)
        } else {
            io::save_private(PLAN, &self.plan)
        };
        if ok {
            self.pending = 0;
        } else if self.recap.is_none() {
            self.unavailable = true;
        }
    }
}

fn set_volume(video: &HtmlVideoElement, target: f64) -> bool {
    js_sys::Reflect::set(video.as_ref(), &"volume".into(), &target.into()).unwrap_or(false)
}

pub fn flush(state: &mut App) {
    let video = state.video();
    let home = &mut state.home;
    home.night(&video, false);
    home.persist();
    home.pending = 0;
    home.meter = Meter::default();
    home.recap = None;
}

fn recap(state: &App, year: u32) -> Option<Recap> {
    let play = state.playback.as_ref()?;
    let item = play.series.as_ref().unwrap_or(&play.item);
    let mut hash = StableHasher::new();
    let id = if item.kind == Kind::Episode {
        &item.series_id
    } else {
        &item.id
    };
    if id.is_empty() {
        return None;
    }
    hash.write_text(id);
    let key = key(state, year);
    let totals = vault::load(&key).ok()?.unwrap_or_default();
    Some(Recap {
        year,
        key,
        totals,
        id: hash.finish(),
        show: item.kind != Kind::Movie,
        genres: item.genres.clone(),
    })
}

fn observe(state: &mut App, date: u32, hour: u32, now: i64) {
    let Some(play) = &state.playback else { return };
    let video = state.video();
    let visible = !state.document.hidden();
    let home = &mut state.home;
    if home.plan.night || home.volume.is_some() {
        home.night(
            &video,
            visible && home.plan.night && !(7..22).contains(&hour),
        );
    }
    if play.archive.is_some() || play.item.kind.is_live_stream() {
        return;
    }
    let position = (visible
        && play.started
        && !video.paused()
        && !video.seeking()
        && !video.ended()
        && video.ready_state() >= 2
        && play.resume.is_none()
        && !play.stream_failed)
        .then(|| video.current_time());
    let seconds = home.meter.observe(now, position);
    if seconds == 0 {
        return;
    }
    if state.family.locked {
        home.plan.add(date, seconds);
    } else {
        let year = date / 10000;
        if home.recap.as_ref().is_none_or(|r| r.year != year) {
            home.persist();
            state.home.recap = recap(state, year);
        }
        let Some(r) = &mut state.home.recap else {
            return;
        };
        r.totals.add(r.id, r.show, &r.genres, seconds);
    }
    state.home.pending += seconds;
    if state.home.pending >= 30 {
        state.home.persist();
    }
}

pub fn tick(app: &Shared) {
    let mut state = app.borrow_mut();
    let now = io::now();
    let expired = state.home.sleep.is_some_and(|(_, until)| now >= until);
    if expired {
        state.home.sleep = None;
        paint(&state, "home-sleep");
    }
    let playing = state.playback.is_some();
    let child = state.family.locked && state.element("app").has_attribute("data-kids");
    if !playing && !child {
        return;
    }
    let (date, hour) = calendar();
    if playing {
        observe(&mut state, date, hour, now);
    }
    let blocked = child && (state.home.unavailable || state.home.plan.blocked(date, hour));
    if !blocked && !expired {
        return;
    }
    drop(state);
    if playing {
        player::stop(app);
    }
    if child {
        kids::profiles(app);
        if blocked {
            explain(&app.borrow());
        }
    } else {
        app.borrow()
            .note(tr("De slaaptimer heeft het afspelen gestopt."));
    }
}

pub fn explain(state: &App) {
    let reason = if state.home.unavailable {
        "Opslaan mislukt."
    } else {
        "De kijktijd is voorbij."
    };
    state
        .element("viewer-error")
        .set_text_content(Some(tr(reason)));
}

fn cycle(value: u32, choices: &[u32]) -> u32 {
    choices
        .iter()
        .copied()
        .find(|&v| v > value)
        .unwrap_or_default()
}

pub fn command(app: &Shared, cmd: &str) {
    let mut state = app.borrow_mut();
    if state.family.locked || state.view != super::View::Settings {
        return;
    }
    let mut plan = state.home.plan.clone();
    match cmd {
        "home-sleep" => {
            let minutes = cycle(state.home.sleep.map_or(0, |(m, _)| m), TIMER);
            state.home.sleep =
                (minutes > 0).then(|| (minutes, io::now() + i64::from(minutes) * 60));
        }
        "home-night" => plan.night = !plan.night,
        "home-limit" if state.family.enabled() => {
            plan.minutes = cycle(plan.minutes, &[0, 30, 60, 90, 120, 180])
        }
        "home-bed" if state.family.enabled() => {
            plan.bedtime = cycle(plan.bedtime, &[0, 18, 19, 20, 21, 22])
        }
        _ => return,
    }
    if cmd != "home-sleep" {
        if !io::save_private(PLAN, &plan) {
            state.note(tr("Opslaan mislukt."));
            return;
        }
        state.home.plan = plan;
        state.home.unavailable = false;
    }
    paint(&state, cmd);
}

fn paint(state: &App, cmd: &str) {
    let Some(button) = state.document.get_element_by_id(cmd) else {
        return;
    };
    let plan = &state.home.plan;
    let minutes = |n| {
        if n == 0 {
            tr("Uit").to_owned()
        } else {
            format!("{n} min")
        }
    };
    let (title, value) = match cmd {
        "home-sleep" => (
            "Slaaptimer",
            minutes(state.home.sleep.map_or(0, |(m, _)| m)),
        ),
        "home-limit" => ("Kijktijd per dag", minutes(plan.minutes)),
        "home-bed" => (
            "Bedtijd",
            if plan.bedtime == 0 {
                tr("Uit").to_owned()
            } else {
                format!("{}:00 – 07:00", plan.bedtime)
            },
        ),
        _ => (
            "Nachtvolume",
            tr(if plan.night { "Aan" } else { "Uit" }).to_owned(),
        ),
    };
    button.set_text_content(Some(&format!("{} · {value}", tr(title))));
}

fn controls(state: &App, parent: &Element, commands: &[&str]) {
    let row = state.node(parent, "div", "actions settings-source-actions", "");
    for cmd in commands {
        state.button(&row, "", cmd, "", "").set_id(cmd);
        paint(state, cmd);
    }
}

pub fn family(state: &App, parent: &Element) {
    if state.family.enabled() && !state.family.locked {
        controls(state, parent, &["home-limit", "home-bed"]);
    }
}

pub fn card(state: &App, parent: &Element) {
    let card = state.node(parent, "section", "settings-card", "");
    state.node(&card, "h2", "", tr("Avondinstellingen"));
    controls(state, &card, &["home-sleep", "home-night"]);
    state.node(&card,"p","muted",tr("De timer stopt de speler. Nachtvolume dempt de app van 22:00 tot 07:00 als je tv dit ondersteunt."));
    let year = calendar().0 / 10000;
    let Ok(Some(stats)) = vault::load::<Year>(&key(state, year)) else {
        return;
    };
    let recap = state.node(parent, "section", "settings-card year-card", "");
    recap.set_id("year-review");
    state.node(
        &recap,
        "h2",
        "",
        &format!("{} · {year}", tr("Jouw kijkjaar")),
    );
    let minutes = stats.seconds.div_ceil(60);
    state.node(
        &recap,
        "p",
        "notice",
        &format!(
            "{minutes} min · {} {} · {} {}",
            tr("Films"),
            stats.films.len(),
            tr("Series"),
            stats.shows.len()
        ),
    );
    let mut genres = stats.genres.into_iter().collect::<Vec<_>>();
    genres.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
    for (genre, seconds) in genres.into_iter().take(3) {
        let row = state.node(&recap, "div", "year-genre", tr(picker::genre_label(genre)));
        let bar = state.node(&row, "progress", "", "");
        let _ = bar.set_attribute("max", &stats.seconds.to_string());
        let _ = bar.set_attribute("value", &seconds.to_string());
        let _ = bar.set_attribute("aria-label", tr(picker::genre_label(genre)));
    }
}
