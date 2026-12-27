use super::{App, Element, Item, Kind, TitleIcon, movie_discovery, rails, tr};
use crate::web::{Detail, discovery, io};

impl App {
    pub(super) fn editorial_rows(
        &self,
        parent: &Element,
        kind: Kind,
        shelves: &discovery::DiscoveryShelves<'_>,
    ) {
        let command = if kind == Kind::Series {
            "discover-series"
        } else {
            "discover-movie"
        };
        let weekly = if shelves.weekly_tmdb {
            tr("TMDB · 7 dagen")
        } else {
            tr("Aanbieder · 7 dagen")
        };
        for (id, heading, hint, items) in [
            (
                "weekly-titles",
                "Populair deze week",
                Some(weekly),
                shelves.weekly.clone(),
            ),
            (
                "added-titles",
                "Nieuw toegevoegd",
                None,
                shelves.added.clone(),
            ),
            (
                "hidden-gems",
                "Verborgen parels",
                Some(tr("IMDb · 7,2+ · minder dan 50.000 stemmen")),
                shelves.gems.clone(),
            ),
            (
                "quick-titles",
                "Films onder 90 minuten",
                None,
                shelves.quick.clone(),
            ),
        ] {
            if !items.is_empty() {
                self.render_poster_shelf(
                    parent,
                    id,
                    tr(heading),
                    hint,
                    false,
                    rails::Row::titles(command, items, None),
                );
            }
        }
    }

    pub(super) fn episode_container(&self, parent: &Element) -> Element {
        let rows = self.document.create_element("div").expect("episode rows");
        rows.set_id("episode-rows");
        let _ = rows.set_attribute("aria-live", "polite");
        parent
            .insert_before(&rows, parent.first_child().as_ref())
            .expect("valid episode row parent");
        rows
    }

    pub(super) fn episode_rows(&self, news: &Element, follows: &Element) {
        let focused = self.document.active_element();
        let refresh = |row: &Element| {
            if focused.as_ref().is_some_and(|el| row.contains(Some(el))) {
                return false;
            }
            crate::web::poster::discard_under(row);
            row.set_text_content(None);
            true
        };
        let refresh_news = refresh(news);
        if refresh_news {
            self.render_new_episodes(news);
        }
        let (updates, followed) = discovery::followed(self);
        for (parent, visible, id, heading, items) in [
            (
                news,
                refresh_news,
                "followed-updates",
                "Nieuwe afleveringen van gevolgde series",
                updates,
            ),
            (
                follows,
                refresh(follows),
                "followed-titles",
                "Series die je volgt",
                followed,
            ),
        ] {
            if visible && !items.is_empty() {
                self.render_poster_shelf(
                    parent,
                    id,
                    tr(heading),
                    None,
                    false,
                    rails::Row::titles("discover-series", items, None),
                );
            }
        }
        if !news.has_child_nodes() {
            news.remove();
        }
    }

    pub(super) fn collection_row(&self, parent: &Element, item: &Item) {
        if self.family.locked || item.kind != Kind::Movie {
            return;
        }
        let Some(catalog) = self.browse_catalog(Kind::Movie) else {
            return;
        };
        let Some(now) = chrono::DateTime::from_timestamp(io::now(), 0) else {
            return;
        };
        let films = movie_discovery::collections::ordered(
            catalog,
            item,
            self.language_filter(Kind::Movie),
            movie_discovery::Release::from_date(now.date_naive()),
        );
        if !films.is_empty() {
            let gap = movie_discovery::collections::missing(&films).map(|n| {
                crate::web::message(
                    "Deel {n} ontbreekt in deze selectie",
                    &[("n", &n.to_string())],
                )
            });
            self.render_poster_shelf(
                parent,
                "collection-titles",
                tr("In deze filmreeks"),
                Some(gap.as_deref().unwrap_or_else(|| tr("Op releasedatum"))),
                false,
                rails::Row::titles("discover-movie", films, None),
            );
        }
    }

    pub(super) fn personal_actions(&self, tools: &Element, detail: &Detail) {
        let item = &detail.item;
        if item.id.is_empty() || self.family.locked {
            return;
        }
        let key = self.library_key(item);
        let pressed = |button: Element, active: bool| {
            let _ = button.set_attribute("aria-pressed", if active { "true" } else { "false" });
            if active {
                let _ = button.set_attribute("data-active", "");
            }
        };
        if item.kind == Kind::Series {
            let active = self.library.follows.contains_key(&key);
            if active || discovery::latest_episode(&detail.episodes).is_some() {
                let caption = if active {
                    tr("Serie niet meer volgen")
                } else {
                    tr("Serie volgen")
                };
                let button =
                    self.title_button(tools, caption, "follow-series", "", TitleIcon::Follow);
                pressed(button, active);
            }
        }
        if self.library.recent.contains_key(&key) || self.library.series.contains_key(&key) {
            let active = self.library.hidden_resume.contains(&key);
            let caption = if active {
                tr("Toon in Verder kijken")
            } else {
                tr("Verberg in Verder kijken")
            };
            let button = self.title_button(
                tools,
                caption,
                "resume-visibility",
                "",
                TitleIcon::Dismiss(active),
            );
            pressed(button, active);
        }
    }
}

use super::{Shared, focus};

pub(in crate::web) struct Explore {
    pub(in crate::web) origin: (String, String),
    name: String,
    trailer: Option<Box<str>>,
    titles: Vec<Item>,
}
fn names(credits: &str) -> impl Iterator<Item = &str> {
    credits
        .split([',', ';', '|'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 160)
}
pub(in crate::web) fn explore(app: &Shared, cmd: &str, value: &str) {
    let mut state = app.borrow_mut();
    let Some(detail) = state.detail.as_ref().filter(|d| d.extra.is_none()) else {
        return;
    };
    if state.family.locked || state.playback.is_some() {
        return;
    }
    let item = &detail.item;
    let mut page = Explore {
        origin: (cmd.into(), value.into()),
        name: item.title.clone(),
        trailer: None,
        titles: Vec::new(),
    };
    if cmd == "show-trailer" {
        let Some(id) = item.trailer.as_deref().and_then(crate::catalog::trailer_id) else {
            return;
        };
        page.trailer = Some(id);
    } else {
        let Some((role, at)) = value.split_once(':') else {
            return;
        };
        let Ok(at) = at.parse::<usize>() else { return };
        let Some(name) = names(if role == "d" {
            &item.director
        } else {
            &item.cast
        })
        .nth(at) else {
            return;
        };
        page.name = name.into();
        let wanted = name.to_lowercase();
        for kind in [Kind::Movie, Kind::Series] {
            let Some(catalog) = crate::web::discovery_catalog(&state, kind) else {
                continue;
            };
            let lang = state.language_filter(kind);
            page.titles.extend(
                catalog
                    .unique_titles(kind)
                    .filter(|(index, other)| {
                        (other.kind != item.kind || other.id != item.id)
                            && catalog.matches_language(*index, lang)
                            && names(&other.director)
                                .chain(names(&other.cast))
                                .any(|s| s.to_lowercase() == wanted)
                            && !crate::audience::restricted(other)
                            && !crate::audience::broadcast(other)
                    })
                    .take(24)
                    .map(|(_, i)| i.clone()),
            );
        }
    }
    state.detail.as_mut().unwrap().extra = Some(page);
    drop(state);
    super::render_content(app);
    let state = app.borrow();
    let root = state.element("content");
    if let Some(el) = root
        .query_selector(".poster-card")
        .ok()
        .flatten()
        .or_else(|| root.query_selector("button").ok().flatten())
    {
        focus(&state.document, &el)
    }
}

impl App {
    pub(super) fn credit_names(&self, row: &Element, credits: &str, role: &str) {
        if self.family.locked {
            self.node(row, "span", "", credits);
            return;
        }
        for (i, name) in names(credits)
            .take(if role == "d" { 2 } else { 4 })
            .enumerate()
        {
            self.button(
                row,
                name,
                "credit-person",
                &format!("{role}:{i}"),
                "credit-link",
            );
        }
    }
    pub(super) fn render_explore(&self, parent: &Element, page: &Explore) {
        let banner = self.node(parent, "section", "explore-heading", "");
        self.button(&banner, tr("Terug"), "back", "", "");
        self.node(&banner, "h1", "", &page.name);
        if let Some(id) = &page.trailer {
            let row = self.node(parent, "section", "trailer-preview", "");
            let clip = self.node(&row, "iframe", "", "");
            for (attr, value) in [
                ("title", tr("Trailer")),
                ("tabindex", "-1"),
                ("referrerpolicy", "strict-origin-when-cross-origin"),
                ("allow", "autoplay; encrypted-media; fullscreen"),
                (
                    "src",
                    &format!("https://www.youtube-nocookie.com/embed/{id}?autoplay=1&rel=0"),
                ),
            ] {
                let _ = clip.set_attribute(attr, value);
            }
            let card = self.node(&row, "aside", "", "");
            self.node(&card, "h2", "", tr("Bekijk op YouTube"));
            if let Some(code) = crate::web::phone::qr(self, &format!("https://youtu.be/{id}")) {
                let _ = card.append_child(&code);
            }
            return;
        }
        if page.titles.is_empty() {
            self.placeholder(parent, tr("Geen andere titels in de geladen catalogus."));
        }
        for (kind, label, cmd) in [
            (Kind::Movie, "Films", "discover-movie"),
            (Kind::Series, "Series", "discover-series"),
        ] {
            let list: Vec<_> = page.titles.iter().filter(|i| i.kind == kind).collect();
            if !list.is_empty() {
                self.render_poster_shelf(
                    parent,
                    cmd,
                    tr(label),
                    None,
                    false,
                    rails::Row::titles(cmd, list, None),
                );
            }
        }
    }
}
