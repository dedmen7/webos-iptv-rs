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

    pub(super) fn follow_rows(&self, parent: &Element) {
        let (updates, followed) = discovery::followed(self);
        for (id, heading, items) in [
            (
                "followed-updates",
                "Nieuwe afleveringen van gevolgde series",
                updates,
            ),
            ("followed-titles", "Series die je volgt", followed),
        ] {
            if !items.is_empty() {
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
            self.render_poster_shelf(
                parent,
                "collection-titles",
                tr("In deze filmreeks"),
                Some(tr("Op releasedatum")),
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
