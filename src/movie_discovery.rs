use crate::catalog::{
    Catalog, Genre, Item, Kind, Language, fold, language_tag, preferred_content, subtitle_title,
};
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub(crate) const SHELF_SIZE: usize = 6;

#[derive(Deserialize, Serialize)]
pub(crate) struct OnlineTitle {
    pub id: u64,
    #[serde(default, alias = "name")]
    pub title: String,
    #[serde(default, alias = "original_name")]
    pub original_title: String,
    #[serde(default, alias = "first_air_date")]
    pub release_date: String,
}

impl OnlineTitle {
    fn identity(&self) -> impl Iterator<Item = (String, i32)> {
        let year = release_field(&self.release_date).map(|release| release.year);
        [&self.title, &self.original_title]
            .into_iter()
            .filter_map(move |title| {
                (!title.trim().is_empty()).then_some(())?;
                Some((fold(title), year?))
            })
    }
}

pub(crate) fn exact_online_id(current: &Item, online: &[OnlineTitle]) -> Option<u64> {
    let (own_title, own_year) = identity(current);
    let own_year = own_year?;
    let mut exact = online.iter().filter(|candidate| {
        candidate
            .identity()
            .any(|id| id == (own_title.clone(), own_year))
    });
    let id = exact.next()?.id;
    (!exact.any(|candidate| candidate.id != id)).then_some(id)
}

#[derive(Default, Deserialize, PartialEq, Serialize)]
pub(crate) struct OnlineMatches {
    all: Vec<String>,
    preferred: Vec<String>,
}

impl OnlineMatches {
    pub(crate) fn ids(&self, preferred: bool) -> &[String] {
        if preferred {
            &self.preferred
        } else {
            &self.all
        }
    }
}

pub(crate) fn available_online(
    catalog: &Catalog,
    current: &Item,
    online: &[OnlineTitle],
) -> OnlineMatches {
    let by_name: HashMap<_, _> = online
        .iter()
        .enumerate()
        .flat_map(|(rank, film)| film.identity().map(move |identity| (identity, rank)))
        .collect();
    if by_name.is_empty() {
        return OnlineMatches::default();
    }
    let wanted_years: HashSet<_> = by_name.keys().map(|(_, year)| *year).collect();
    let own_identity = identity(current);
    let mut available = vec![(None, None); online.len()];
    for (_, item) in title_rows(catalog, current.kind) {
        if item.id == current.id
            || (!current.imdb.is_empty() && item.imdb == current.imdb)
            || release(item).is_none_or(|date| !wanted_years.contains(&date.year))
        {
            continue;
        }
        let (title, year) = identity(item);
        if let Some(year) = year
            && (title.as_str(), Some(year)) != (own_identity.0.as_str(), own_identity.1)
            && let Some(&rank) = by_name.get(&(title, year))
        {
            let (all, preferred) = &mut available[rank];
            all.get_or_insert(item);
            if preferred.is_none() && preferred_content(item) {
                *preferred = Some(item);
            }
        }
    }
    OnlineMatches {
        all: available
            .iter()
            .filter_map(|(all, _)| all.map(|item| item.id.clone()))
            .collect(),
        preferred: available
            .iter()
            .filter_map(|(_, preferred)| preferred.map(|item| item.id.clone()))
            .collect(),
    }
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Release {
    pub year: i32,
    month: u32,
    day: u32,
}

impl Release {
    pub(crate) fn from_date(date: NaiveDate) -> Self {
        Self {
            year: date.year(),
            month: date.month(),
            day: date.day(),
        }
    }
}

fn release_field(value: &str) -> Option<Release> {
    let value = value.trim();
    if let Some(date) = value.get(..10)
        && let Ok(date) = NaiveDate::parse_from_str(date, "%Y-%m-%d")
        && date.year() >= 1888
    {
        return Some(Release::from_date(date));
    }
    let year = value
        .parse::<i32>()
        .ok()
        .filter(|year| (1888..=9999).contains(year))?;
    Some(Release {
        year,
        month: 0,
        day: 0,
    })
}

pub(crate) fn release_metadata(fields: [String; 3]) -> String {
    fields
        .into_iter()
        .filter_map(|field| Some((release_field(&field)?.month != 0, field)))
        .max_by_key(|(has_day, _)| *has_day)
        .map_or_else(String::new, |(_, value)| value)
}

pub(crate) fn release(item: &Item) -> Option<Release> {
    release_field(&item.release_date)
        .or_else(|| release_field(&item.year))
        .or_else(|| {
            item.title.match_indices('(').rev().find_map(|(i, _)| {
                let year = item.title.get(i + 1..i + 5)?;
                (item.title.as_bytes().get(i + 5) == Some(&b')')).then_some(())?;
                release_field(year)
            })
        })
}

pub(crate) fn lookup_title(value: &str) -> String {
    let value = if let Some((prefix, title)) = value.split_once(" - ")
        && !prefix.bytes().any(|byte| byte.is_ascii_lowercase())
        && language_tag(value) != Language::Unspecified
    {
        title
    } else {
        value
    };
    let name = subtitle_title(value);
    let mut name = name.as_str();
    while let Some((head, tail)) = name.rsplit_once(' ')
        && matches!(
            tail.to_ascii_lowercase().as_str(),
            "4k" | "uhd" | "2160p" | "1080p" | "720p" | "hd" | "fhd"
        )
    {
        name = head.trim_end();
    }
    subtitle_title(name)
}

fn identity(item: &Item) -> (String, Option<i32>) {
    (
        fold(&lookup_title(&item.title)),
        release(item).map(|date| date.year),
    )
}

fn title_rows(catalog: &Catalog, kind: Kind) -> impl Iterator<Item = (usize, &Item)> {
    let mut ids = HashSet::new();
    catalog
        .items
        .iter()
        .enumerate()
        .filter(move |(_, item)| item.kind == kind && ids.insert(item.id.as_str()))
}

struct Ranked<S> {
    entries: Vec<(S, usize, (String, Option<i32>))>,
}

impl<S: Ord> Ranked<S> {
    fn new() -> Self {
        Self {
            entries: Vec::with_capacity(SHELF_SIZE + 1),
        }
    }

    fn push(&mut self, score: S, index: usize, item: &Item) {
        if !self.accepts(&score) {
            return;
        }
        let key = identity(item);
        if let Some(known) = self.entries.iter().position(|row| row.2 == key) {
            if self.entries[known].0 >= score {
                return;
            }
            self.entries.remove(known);
        }
        let insert = self.entries.partition_point(|entry| entry.0 >= score);
        self.entries.insert(insert, (score, index, key));
        self.entries.truncate(SHELF_SIZE);
    }

    fn accepts(&self, score: &S) -> bool {
        self.entries.len() < SHELF_SIZE || self.entries.last().is_some_and(|last| &last.0 < score)
    }

    fn indices(self) -> Vec<usize> {
        self.entries
            .into_iter()
            .map(|(_, index, _)| index)
            .collect()
    }
}

pub(crate) struct LatestMovies {
    date: Release,
    preferred: bool,
    indices: Vec<usize>,
}

pub(crate) fn latest(catalog: &Catalog, today: Release, preferred: bool) -> Vec<&Item> {
    let Ok(mut cached) = catalog.latest_movies.lock() else {
        return Vec::new();
    };
    if cached
        .as_ref()
        .is_none_or(|last| last.date != today || last.preferred != preferred)
    {
        let mut ranked = Ranked::new();
        for (index, item) in title_rows(catalog, Kind::Movie) {
            if (!preferred || preferred_content(item))
                && let Some(date) = release(item).filter(|date| *date <= today)
            {
                ranked.push(date, index, item);
            }
        }
        *cached = Some(LatestMovies {
            date: today,
            preferred,
            indices: ranked.indices(),
        });
    }
    cached
        .as_ref()
        .into_iter()
        .flat_map(|last| &last.indices)
        .map(|&index| &catalog.items[index])
        .collect()
}

pub(crate) fn related(catalog: &Catalog, current: &Item, preferred: bool) -> Vec<String> {
    if current.genres.is_empty() {
        return Vec::new();
    }
    let own_identity = identity(current);
    let year = release(current).map(|date| date.year);
    let mut ranked = Ranked::new();
    for (index, item) in title_rows(catalog, current.kind) {
        if item.id == current.id
            || (preferred && !preferred_content(item))
            || (!current.imdb.is_empty() && item.imdb == current.imdb)
        {
            continue;
        }
        let common = item
            .genres
            .iter()
            .filter(|genre| current.genres.contains(genre))
            .count();
        if common == 0 || identity(item) == own_identity {
            continue;
        }
        let distance = year
            .zip(release(item))
            .map_or(i32::MAX, |(year, date)| (year - date.year).abs());
        ranked.push(
            (
                common,
                Reverse(item.genres.len() - common),
                Reverse(distance),
            ),
            index,
            item,
        );
    }
    ranked
        .indices()
        .into_iter()
        .map(|index| catalog.items[index].id.clone())
        .collect()
}

pub(crate) struct RecommendationQuery<'a> {
    pub kind: Kind,
    pub preferred: bool,
    pub today: Release,
    pub seen: &'a HashSet<&'a str>,
    pub favorite_genres: Option<&'a BTreeSet<Genre>>,
    pub source: &'a str,
    pub related: &'a [RelatedTitles],
}

#[derive(Deserialize, Serialize)]
pub(crate) struct RelatedTitles {
    pub source: String,
    pub kind: Kind,
    pub seed: String,
    pub matches: OnlineMatches,
}

fn known_imdb(item: &Item) -> Option<&str> {
    let id = item.imdb.trim();
    let digits = id.strip_prefix("tt").unwrap_or(id);
    (digits.len() >= 7
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && digits.bytes().any(|byte| byte != b'0'))
    .then_some(digits)
}

pub(crate) fn recommended<'a>(
    catalog: &Catalog,
    history: impl IntoIterator<Item = &'a Item>,
    query: RecommendationQuery<'_>,
) -> Vec<usize> {
    let mut weights = BTreeMap::<Genre, usize>::new();
    for &genre in query.favorite_genres.into_iter().flatten() {
        weights.insert(genre, 2);
    }
    let mut online_weights = HashMap::<&str, usize>::new();
    let mut viewed_titles = HashSet::new();
    let mut viewed_imdb = HashSet::new();
    for item in history {
        let fresh_title = viewed_titles.insert((item.kind, identity(item)));
        let fresh_imdb = known_imdb(item).is_none_or(|id| viewed_imdb.insert((item.kind, id)));
        if !fresh_title || !fresh_imdb {
            continue;
        }
        if item.kind == query.kind
            && let Some(matches) = query.related.iter().find(|row| {
                row.source == query.source && row.kind == item.kind && row.seed == item.id
            })
        {
            for id in matches.matches.ids(query.preferred) {
                *online_weights.entry(id).or_default() += 2;
            }
        }
        for genre in &item.genres {
            *weights.entry(*genre).or_default() += 1;
        }
    }
    if weights.is_empty() && online_weights.is_empty() {
        return Vec::new();
    }
    for item in &catalog.items {
        if item.kind == query.kind && query.seen.contains(item.id.as_str()) {
            viewed_titles.insert((item.kind, identity(item)));
            if let Some(id) = known_imdb(item) {
                viewed_imdb.insert((item.kind, id));
            }
        }
    }
    let mut ranked = Ranked::new();
    let mut ids = HashSet::new();
    for (index, item) in catalog.items.iter().enumerate() {
        if item.kind != query.kind
            || query.seen.contains(item.id.as_str())
            || (query.preferred && !preferred_content(item))
            || known_imdb(item).is_some_and(|id| viewed_imdb.contains(&(item.kind, id)))
        {
            continue;
        }
        let genre_score: usize = item
            .genres
            .iter()
            .filter_map(|genre| weights.get(genre))
            .sum();
        let score = genre_score
            + online_weights
                .get(item.id.as_str())
                .copied()
                .unwrap_or_default();
        if score == 0 {
            continue;
        }
        let date = release(item);
        let ranking = (score, date);
        if !ranked.accepts(&ranking)
            || date.is_some_and(|date| date > query.today)
            || !ids.insert(item.id.as_str())
            || viewed_titles.contains(&(item.kind, identity(item)))
        {
            continue;
        }
        ranked.push(ranking, index, item);
    }
    ranked.indices().into_iter().take(3).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Genre;

    fn movie(id: &str, title: &str, date: &str, genres: Vec<Genre>) -> Item {
        Item {
            id: id.into(),
            title: title.into(),
            release_date: date.into(),
            genres,
            ..Item::default()
        }
    }

    #[test]
    fn release_shelf_uses_dates_and_years_without_upcoming_titles_or_duplicates() {
        let catalog = Catalog::new(vec![
            movie("1", "Backdrop (2025)", "", vec![]),
            movie("2", "EN - Blue Hour 4K (2026)", "2026-03-12", vec![]),
            movie("3", "NL - Blue Hour (2026)", "2026-03-12", vec![]),
            movie("4", "Landing (2026)", "2026-02-13", vec![]),
            movie("5", "Later", "2027-01-03", vec![]),
            movie("6", "FR - Skies", "2026-05-01", vec![]),
            movie("7", "1917", "", vec![]),
        ]);
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 6, 1).unwrap());
        let ids = |preferred| {
            latest(&catalog, today, preferred)
                .into_iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(true), ["2", "4", "1"]);
        assert_eq!(ids(false), ["6", "2", "4", "1"]);
    }

    #[test]
    fn related_titles_prefer_more_shared_genres_and_exclude_other_editions_of_the_same_film() {
        use Genre::{Adventure, Comedy, ScienceFiction};
        let current = movie("1", "Beacon (2025)", "", vec![Adventure, ScienceFiction]);
        let catalog = Catalog::new(vec![
            movie("2", "Beacon 4K (2025)", "", vec![Adventure, ScienceFiction]),
            movie("3", "Something Else (2026)", "", vec![Adventure]),
            movie("4", "Relay (2024)", "", vec![Adventure, ScienceFiction]),
            movie("5", "The Stage (2025)", "", vec![Comedy]),
        ]);
        assert_eq!(related(&catalog, &current, true), ["4", "3"]);
    }

    #[test]
    fn online_matches_require_the_same_title_and_year_and_an_available_stream() {
        let current = movie("1", "Beacon (2025)", "", vec![]);
        let catalog = Catalog::new(vec![
            movie("2", "Relay (1997)", "", vec![]),
            movie("3", "Relay 4K (2025)", "", vec![]),
            movie("4", "The Stage (2024)", "", vec![]),
        ]);
        let external: Vec<OnlineTitle> = serde_json::from_str(
            r#"[
            {"id": 9, "title":"Missing", "release_date":"2025-01-03"},
            {"id": 8, "title":"Relais", "original_title":"Relay", "release_date":"2025-01-03"},
            {"id": 7, "title":"The Stage", "release_date":"2024-01-03"}
        ]"#,
        )
        .unwrap();
        assert_eq!(
            available_online(&catalog, &current, &external).ids(true),
            ["3", "4"]
        );
        assert_eq!(exact_online_id(&catalog.items[1], &external), Some(8));
        assert_eq!(exact_online_id(&catalog.items[0], &external), None);
    }

    #[test]
    fn full_release_dates_win_over_aliases_with_only_a_year() {
        assert_eq!(
            release_metadata(["2025".into(), "0000-00-00".into(), "2025-11-15".into()]),
            "2025-11-15"
        );
    }

    #[test]
    fn discovery_matches_the_same_unique_stream_row_the_user_can_open() {
        let current = movie("1", "Beacon (2025)", "", vec![]);
        let catalog = Catalog::new(vec![
            movie("2", "A Different Film (1997)", "", vec![]),
            movie("2", "Relay (2025)", "", vec![]),
            movie("3", "FR - Relay (2025)", "", vec![]),
        ]);
        let remote = OnlineTitle {
            id: 8,
            title: "Relay".into(),
            original_title: String::new(),
            release_date: "2025-01-03".into(),
        };
        assert_eq!(
            available_online(&catalog, &current, &[remote]).ids(false),
            ["3"]
        );
    }

    #[test]
    fn recommendations_use_viewing_genres_and_leave_watched_films_and_variants_out() {
        use Genre::{Adventure, Comedy, ScienceFiction};
        let mut watched = movie("1", "Beacon (2025)", "", vec![Adventure, ScienceFiction]);
        watched.imdb = "tt0001327".into();
        let mut translated = movie("7", "Lookout (2025)", "", vec![Adventure, ScienceFiction]);
        translated.imdb = "0001327".into();
        let catalog = Catalog::new(vec![
            watched,
            movie("2", "Beacon 4K (2025)", "", vec![Adventure, ScienceFiction]),
            movie("3", "The Stage (2026)", "", vec![Comedy]),
            movie("4", "The Relay (2024)", "", vec![Adventure, ScienceFiction]),
            movie("5", "Distant (2025)", "", vec![ScienceFiction]),
            movie("6", "Soon", "2099-01-03", vec![Adventure, ScienceFiction]),
            translated,
        ]);
        let seen = HashSet::from(["1"]);
        let query = RecommendationQuery {
            kind: Kind::Movie,
            preferred: true,
            today: Release::from_date(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()),
            seen: &seen,
            source: "1234",
            favorite_genres: None,
            related: &[],
        };
        assert_eq!(recommended(&catalog, [&catalog.items[0]], query), [3, 4]);
    }

    #[test]
    fn favorite_genres_seed_recommendations_until_viewing_history_adds_stronger_signals() {
        let catalog = Catalog::new(vec![
            movie("1", "Beacon", "2025", vec![Genre::ScienceFiction]),
            movie("2", "Relay", "2025", vec![Genre::Comedy]),
            movie("3", "Future", "2099", vec![Genre::ScienceFiction]),
        ]);
        let favorites = BTreeSet::from([Genre::ScienceFiction]);
        let seen = HashSet::new();
        let rank = |history: &[&Item], favorite_genres| {
            recommended(
                &catalog,
                history.iter().copied(),
                RecommendationQuery {
                    kind: Kind::Movie,
                    preferred: true,
                    today: Release::from_date(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()),
                    seen: &seen,
                    source: "1234",
                    favorite_genres,
                    related: &[],
                },
            )
        };
        let watched = [
            movie("4", "The Stage", "2025", vec![Genre::Comedy]),
            movie("5", "The Theater", "2025", vec![Genre::Comedy]),
            movie("6", "The Show", "2025", vec![Genre::Comedy]),
        ];
        assert_eq!(rank(&[], Some(&favorites)), [0]);
        assert!(rank(&[], None).is_empty());
        assert_eq!(
            rank(&watched.iter().collect::<Vec<_>>(), Some(&favorites)),
            [1, 0]
        );
    }

    #[test]
    fn online_series_boost_applies_to_the_profiles_that_watched_the_matched_title() {
        let series = |id: &str, title: &str, genres| Item {
            kind: Kind::Series,
            ..movie(id, title, "2024", genres)
        };
        let catalog = Catalog::new(vec![
            series("1", "Beacon", vec![Genre::Adventure]),
            series("2", "Relay", vec![Genre::Comedy]),
            series("3", "Harbor", vec![Genre::Adventure]),
        ]);
        let online = serde_json::from_str::<Vec<OnlineTitle>>(
            r#"[{"id":9,"name":"Localized Relay","original_name":"Relay","first_air_date":"2024-02-13"},{"id":10,"name":"Missing","first_air_date":"2024-05-04"}]"#,
        ).unwrap();
        let matches = available_online(&catalog, &catalog.items[0], &online);
        assert_eq!(matches.ids(true), ["2"]);
        let related = [RelatedTitles {
            source: "1234".into(),
            kind: Kind::Series,
            seed: "1".into(),
            matches,
        }];
        let rank = |history, seen| {
            recommended(
                &catalog,
                history,
                RecommendationQuery {
                    kind: Kind::Series,
                    preferred: true,
                    today: Release::from_date(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()),
                    seen,
                    source: "1234",
                    favorite_genres: None,
                    related: &related,
                },
            )
        };
        let first_viewer = HashSet::from(["1"]);
        let second_viewer = HashSet::from(["2"]);
        assert_eq!(rank([&catalog.items[0]], &first_viewer), [1, 2]);
        assert!(rank([&catalog.items[1]], &second_viewer).is_empty());
    }
}
