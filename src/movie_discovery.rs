use crate::catalog::{
    BrowseFilter, Catalog, Genre, Item, Kind, Language, LanguageFilter, english_content, fold,
    language_tag, preferred_content, rating_tenths, subtitle_title,
};
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub(crate) mod collections;
pub(crate) mod evening;
pub(crate) mod groups;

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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    english: Vec<String>,
}

impl OnlineMatches {
    pub(crate) fn for_storage(mut self, previous: Option<&Self>, english_subset: bool) -> Self {
        if english_subset && let Some(previous) = previous {
            self.all.clone_from(&previous.all);
            self.preferred.clone_from(&previous.preferred);
        }
        self
    }

    pub(crate) fn ids(&self, preferred: bool) -> &[String] {
        if preferred {
            &self.preferred
        } else {
            &self.all
        }
    }

    pub(crate) fn ids_for(&self, lang: LanguageFilter) -> &[String] {
        match lang {
            LanguageFilter::All => &self.all,
            LanguageFilter::Preferred => &self.preferred,
            LanguageFilter::English => {
                if self.english.is_empty() {
                    &self.preferred
                } else {
                    &self.english
                }
            }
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
    let mut available = vec![(None, None, None); online.len()];
    for (_, item) in catalog.unique_titles(current.kind) {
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
            let (all, preferred, english) = &mut available[rank];
            all.get_or_insert(item);
            if preferred.is_none() && preferred_content(item) {
                *preferred = Some(item);
            }
            if english.is_none() && english_content(item) {
                *english = Some(item);
            }
        }
    }
    OnlineMatches {
        all: available
            .iter()
            .filter_map(|(all, _, _)| all.map(|item| item.id.clone()))
            .collect(),
        preferred: available
            .iter()
            .filter_map(|(_, preferred, _)| preferred.map(|item| item.id.clone()))
            .collect(),
        english: available
            .iter()
            .filter_map(|(_, _, english)| english.map(|item| item.id.clone()))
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

fn parse_ascii_digits(bytes: &[u8]) -> Option<u32> {
    let mut value = 0u32;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value * 10 + u32::from(byte - b'0');
    }
    Some(value)
}

pub(crate) fn release_field(value: &str) -> Option<Release> {
    let value = value.trim();
    let bytes = value.as_bytes();
    if bytes.len() >= 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && let (Some(year), Some(month), Some(day)) = (
            parse_ascii_digits(&bytes[0..4]),
            parse_ascii_digits(&bytes[5..7]),
            parse_ascii_digits(&bytes[8..10]),
        )
        && year >= 1888
        && NaiveDate::from_ymd_opt(year as i32, month, day).is_some()
    {
        return Some(Release {
            year: year as i32,
            month,
            day,
        });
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

#[derive(Eq, PartialEq, Hash)]
enum TitleKey {
    Name((String, Option<i32>)),
    Imdb(u32),
}

fn ranked_key(item: &Item, score: Option<&crate::imdb::Score>) -> TitleKey {
    score.map_or_else(|| TitleKey::Name(identity(item)), |s| TitleKey::Imdb(s.id))
}

struct Ranked<S> {
    limit: usize,
    entries: Vec<(S, usize, TitleKey)>,
}

impl<S: Ord> Ranked<S> {
    fn new() -> Self {
        Self::with_limit(SHELF_SIZE)
    }

    fn with_limit(limit: usize) -> Self {
        Self {
            limit,
            entries: Vec::with_capacity(limit + 1),
        }
    }

    fn push(&mut self, score: S, index: usize, item: &Item) {
        self.push_rating(score, index, item, None);
    }

    fn push_rating(
        &mut self,
        score: S,
        index: usize,
        item: &Item,
        imdb: Option<&crate::imdb::Score>,
    ) {
        if !self.accepts(&score) {
            return;
        }
        let key = ranked_key(item, imdb);
        self.insert(score, index, key, |_, _| false);
    }

    fn insert(
        &mut self,
        score: S,
        index: usize,
        key: TitleKey,
        same_copy: impl Fn(usize, &TitleKey) -> bool,
    ) {
        if let Some(known) = self
            .entries
            .iter()
            .position(|row| row.2 == key || same_copy(row.1, &row.2))
        {
            if self.entries[known].0 >= score {
                return;
            }
            self.entries.remove(known);
        }
        let insert = self.entries.partition_point(|entry| entry.0 >= score);
        self.entries.insert(insert, (score, index, key));
        self.entries.truncate(self.limit);
    }

    fn accepts(&self, score: &S) -> bool {
        self.entries.len() < self.limit || self.entries.last().is_some_and(|last| &last.0 < score)
    }

    fn indices(self) -> Vec<usize> {
        self.entries
            .into_iter()
            .map(|(_, index, _)| index)
            .collect()
    }
}

#[cfg(test)]
pub(crate) struct LatestMovies {
    date: Release,
    preferred: bool,
    indices: Vec<usize>,
}

#[cfg(test)]
pub(crate) fn latest(catalog: &Catalog, today: Release, preferred: bool) -> Vec<&Item> {
    let Ok(mut cached) = catalog.latest_movies.lock() else {
        return Vec::new();
    };
    if cached
        .as_ref()
        .is_none_or(|last| last.date != today || last.preferred != preferred)
    {
        let mut ranked = Ranked::new();
        for (index, item) in catalog.unique_titles(Kind::Movie) {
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

pub(crate) fn latest_indices_for_kind(
    catalog: &Catalog,
    kind: Kind,
    today: Release,
    lang: LanguageFilter,
) -> Vec<usize> {
    let lang = catalog.effective_language(lang);
    let mut ranked = Ranked::new();
    for (index, item) in catalog.unique_titles(kind) {
        if catalog.matches_language(index, lang)
            && let Some(date) = release(item).filter(|date| *date <= today)
        {
            let score = (date, quality(catalog, index).0);
            ranked.push(score, index, item);
        }
    }
    ranked.indices()
}

#[cfg(test)]
pub(crate) fn latest_for_kind(
    catalog: &Catalog,
    kind: Kind,
    today: Release,
    lang: LanguageFilter,
) -> Vec<&Item> {
    let lang = catalog.effective_language(lang);
    if kind == Kind::Movie && lang != LanguageFilter::English {
        return latest(catalog, today, lang == LanguageFilter::Preferred);
    }
    latest_indices_for_kind(catalog, kind, today, lang)
        .into_iter()
        .map(|index| &catalog.items[index])
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SeasonalTheme {
    Christmas,
    Valentine,
    Spring,
    Summer,
    Halloween,
}

impl SeasonalTheme {
    pub(crate) fn for_date(today: Release) -> Self {
        match (today.month, today.day) {
            (11, 15..=31) | (12, _) | (1, 1..=6) => Self::Christmas,
            (2, 1..=18) => Self::Valentine,
            (6..=9, _) => Self::Summer,
            (10, _) | (11, 1..=14) => Self::Halloween,
            _ => Self::Spring,
        }
    }

    pub(crate) fn movie_heading(self) -> &'static str {
        match self {
            Self::Christmas => "Kerstfilms & Winterspecials",
            Self::Valentine => "Romantiek & Valentijn",
            Self::Spring => "Lente & Feelgood",
            Self::Summer => "Zomerhits & Avontuur",
            Self::Halloween => "Halloween & Griezelavonden",
        }
    }

    pub(crate) fn series_heading(self) -> &'static str {
        match self {
            Self::Christmas => "Winter- & Kerstseries",
            Self::Valentine => "Romantische series",
            Self::Spring => "Lenteseries & Feelgood",
            Self::Summer => "Zomerseries & Avontuur",
            Self::Halloween => "Spannende herfstseries",
        }
    }

    pub(crate) fn hero_badge(self) -> &'static str {
        match self {
            Self::Christmas => "Kersttip",
            Self::Valentine => "Valentijntip",
            Self::Spring => "Lentetip",
            Self::Summer => "Zomertip",
            Self::Halloween => "Halloweentip",
        }
    }

    pub(crate) fn quick_chips(self) -> &'static [&'static str] {
        match self {
            Self::Christmas => &["Kerst", "Christmas", "Winter"],
            Self::Valentine => &["Love", "Romantiek"],
            Self::Spring => &["Familie", "Komedie"],
            Self::Summer => &["Summer", "Avontuur"],
            Self::Halloween => &["Halloween", "Horror"],
        }
    }
}

fn has_word(folded: &str, word: &str) -> bool {
    folded.split(' ').any(|token| token == word)
}

fn has_prefix_term(folded: &str, prefix: &str) -> bool {
    folded.split(' ').any(|token| token.starts_with(prefix))
}

fn has_phrase(folded: &str, phrase: &str) -> bool {
    if !phrase.contains(' ') {
        return has_word(folded, phrase);
    }
    let mut start = 0;
    while let Some(offset) = folded[start..].find(phrase) {
        let pos = start + offset;
        let end = pos + phrase.len();
        let left_ok = pos == 0 || folded.as_bytes()[pos - 1] == b' ';
        let right_ok = end == folded.len() || folded.as_bytes()[end] == b' ';
        if left_ok && right_ok {
            return true;
        }
        start = pos + 1;
    }
    false
}

fn winter_terms(text: &str) -> (bool, bool) {
    let mut holiday = false;
    let mut winter = false;
    let mut previous = "";
    let mut before = "";
    for word in text.split_ascii_whitespace() {
        winter |= matches!(
            word,
            "winter" | "sneeuw" | "snow" | "snowman" | "december" | "advent"
        );
        holiday |= matches!(
            word,
            "xmas"
                | "santa"
                | "claus"
                | "grinch"
                | "scrooge"
                | "nutcracker"
                | "notenkraker"
                | "noel"
                | "rudolph"
                | "jingle"
                | "mistletoe"
                | "pakjesavond"
                | "noordpool"
                | "krampus"
                | "frosty"
                | "klaus"
                | "elf"
                | "feestdagen"
        ) || word.starts_with("kerst")
            || word.starts_with("christmas")
            || word.starts_with("weihnacht")
            || word.starts_with("sinterklaas")
            || matches!(
                (previous, word),
                ("home", "alone")
                    | ("polar", "express")
                    | ("north", "pole")
                    | ("love", "actually")
                    | ("the", "holiday")
                    | ("die", "hard")
                    | ("wonderful", "life")
            )
            || (before, previous, word) == ("miracle", "on", "34th");
        if holiday && winter {
            break;
        }
        before = previous;
        previous = word;
    }
    (holiday, winter)
}

fn christmas_score(title: &str, category: &str, plot: &str) -> u16 {
    let (title_match, title_winter) = winter_terms(title);
    let (category_match, category_winter) = winter_terms(category);
    let (plot_match, plot_winter) = winter_terms(plot);
    let mut score = u16::from(title_match) * 10 + u16::from(category_match) * 9;
    if score == 0 && plot_match {
        score = 6;
    }
    score
        + if title_winter || category_winter {
            4
        } else if plot_winter {
            2
        } else {
            0
        }
}

fn seasonal_item_score(theme: SeasonalTheme, catalog: &Catalog, index: usize) -> u16 {
    let item = &catalog.items[index];
    let title = catalog.folded_title(index);
    let category = catalog.folded_category(index);
    match theme {
        SeasonalTheme::Christmas => {
            let mut score = christmas_score(title, category, &fold(&item.plot));
            if score > 0
                && item.genres.iter().any(|g| {
                    matches!(
                        g,
                        Genre::Family | Genre::Comedy | Genre::Animation | Genre::Fantasy
                    )
                })
            {
                score += 2;
            }
            score
        }
        SeasonalTheme::Halloween => {
            const TERMS: &[&str] = &[
                "halloween",
                "horror",
                "spook",
                "ghost",
                "witch",
                "heks",
                "vampire",
                "vampier",
                "zombie",
                "dracula",
                "haunted",
                "nightmare",
                "scream",
                "conjuring",
                "griezel",
            ];
            let mut score = 0u16;
            if TERMS
                .iter()
                .any(|t| has_prefix_term(title, t) || has_prefix_term(category, t))
            {
                score += 9;
            }
            if item.genres.contains(&Genre::Horror) {
                score += 6;
            } else if item.genres.contains(&Genre::Mystery)
                || item.genres.contains(&Genre::Thriller)
            {
                score += 2;
            }
            score
        }
        SeasonalTheme::Valentine => {
            const TERMS: &[&str] = &[
                "valentine",
                "valentijn",
                "love",
                "liefde",
                "romance",
                "romantiek",
                "wedding",
                "bruiloft",
            ];
            let mut score = 0u16;
            if TERMS
                .iter()
                .any(|t| has_word(title, t) || has_word(category, t))
            {
                score += 8;
            }
            if item.genres.contains(&Genre::Romance) {
                score += 6;
            }
            score
        }
        SeasonalTheme::Summer => {
            const TERMS: &[&str] = &[
                "summer",
                "zomer",
                "beach",
                "strand",
                "vacation",
                "vakantie",
                "island",
                "eiland",
                "roadtrip",
                "road trip",
                "surf",
            ];
            let mut score = 0u16;
            if TERMS
                .iter()
                .any(|t| has_phrase(title, t) || has_phrase(category, t))
            {
                score += 8;
            }
            if item
                .genres
                .iter()
                .any(|g| matches!(g, Genre::Adventure | Genre::Comedy | Genre::Action))
            {
                score += 4;
            }
            score
        }
        SeasonalTheme::Spring => {
            const TERMS: &[&str] = &["spring", "lente", "feelgood", "nature", "natuur", "familie"];
            let mut score = 0u16;
            if TERMS
                .iter()
                .any(|t| has_word(title, t) || has_word(category, t))
            {
                score += 7;
            }
            if item.genres.iter().any(|g| {
                matches!(
                    g,
                    Genre::Family | Genre::Comedy | Genre::Romance | Genre::Adventure
                )
            }) {
                score += 4;
            }
            score
        }
    }
}

pub(crate) fn seasonal(
    catalog: &Catalog,
    kind: Kind,
    today: Release,
    lang: LanguageFilter,
    seen: &HashSet<&str>,
) -> (SeasonalTheme, Vec<usize>) {
    let lang = catalog.effective_language(lang);
    let theme = SeasonalTheme::for_date(today);
    let mut ranked = Ranked::new();
    for (index, item) in catalog.unique_titles(kind) {
        if !catalog.matches_language(index, lang) {
            continue;
        }
        let date = release(item);
        if date.is_some_and(|date| date > today) {
            continue;
        }
        let theme_score = seasonal_item_score(theme, catalog, index);
        if theme_score == 0 {
            continue;
        }
        let unseen = u8::from(!seen.contains(item.id.as_str()));
        let has_poster = u8::from(!item.poster.is_empty() || !item.poster_fallback.is_empty());
        let rating = quality(catalog, index).0;
        ranked.push((theme_score, unseen, rating, has_poster, date), index, item);
    }
    (theme, ranked.indices())
}

pub(crate) fn seasonal_christmas_split(
    catalog: &Catalog,
    kind: Kind,
    today: Release,
    lang: LanguageFilter,
    seen: &HashSet<&str>,
) -> (Vec<usize>, Vec<usize>) {
    let lang = catalog.effective_language(lang);
    let recent_cutoff = today.year - 3;
    let mut recent_ranked = Ranked::new();
    let mut classic_ranked = Ranked::new();
    for (index, item) in catalog.unique_titles(kind) {
        if !catalog.matches_language(index, lang) {
            continue;
        }
        let date = release(item);
        if date.is_some_and(|date| date > today) {
            continue;
        }
        let theme_score = seasonal_item_score(SeasonalTheme::Christmas, catalog, index);
        if theme_score == 0 {
            continue;
        }
        let unseen = u8::from(!seen.contains(item.id.as_str()));
        let has_poster = u8::from(!item.poster.is_empty() || !item.poster_fallback.is_empty());
        let rating = quality(catalog, index).0;
        if date.is_some_and(|d| d.year >= recent_cutoff) {
            recent_ranked.push((unseen, date, theme_score, rating, has_poster), index, item);
        } else {
            classic_ranked.push((theme_score, rating, unseen, has_poster, date), index, item);
        }
    }
    (recent_ranked.indices(), classic_ranked.indices())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RatingOrder {
    Score,
    Votes,
    Newest,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DiscoveryCollection {
    SeasonalNew,
    SeasonalClassics,
    Seasonal(SeasonalTheme),
    Rated(RatingOrder),
    Latest,
}

pub(crate) struct CollectionOrder {
    kind: Kind,
    today: Release,
    lang: LanguageFilter,
    collection: DiscoveryCollection,
    filter: BrowseFilter<String>,
    indices: Vec<usize>,
}

pub(crate) fn collection_page(
    catalog: &Catalog,
    kind: Kind,
    today: Release,
    lang: LanguageFilter,
    collection: DiscoveryCollection,
    filter: &BrowseFilter<String>,
    page: std::ops::Range<usize>,
) -> (Vec<usize>, usize) {
    let lang = catalog.effective_language(lang);
    // Keep only the active ordering. A page copies at most one screen of indices.
    let mut slot = catalog
        .collection_order
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(order) = slot.as_ref()
        && order.kind == kind
        && order.today == today
        && order.lang == lang
        && order.collection == collection
        && order.filter == *filter
    {
        return order.page(page);
    }
    let order = CollectionOrder {
        kind,
        today,
        lang,
        collection,
        filter: filter.clone(),
        indices: collection_cursor(
            catalog,
            kind,
            today,
            lang,
            collection,
            filter.borrowed(),
            &[],
        )
        .unique(catalog)
        .collect(),
    };
    let result = order.page(page);
    *slot = Some(order);
    result
}

impl CollectionOrder {
    fn page(&self, range: std::ops::Range<usize>) -> (Vec<usize>, usize) {
        let total = self.indices.len();
        let indices = self
            .indices
            .get(range.start..range.end.min(total))
            .unwrap_or_default();
        (indices.to_vec(), total)
    }
}

pub(crate) struct CollectionCursor {
    candidates: std::vec::IntoIter<usize>,
    seen: HashSet<TitleKey>,
    imdb: bool,
}

impl CollectionCursor {
    // Normalize only as many titles as the row needs, including duplicates at page boundaries.
    pub(crate) fn unique<'a>(
        &'a mut self,
        catalog: &'a Catalog,
    ) -> impl Iterator<Item = usize> + 'a {
        self.candidates.by_ref().filter(|&index| {
            let score = if self.imdb {
                catalog
                    .imdb_scores
                    .as_ref()
                    .and_then(|scores| scores.get(index))
            } else {
                None
            };
            catalog
                .items
                .get(index)
                .is_some_and(|item| self.seen.insert(ranked_key(item, score)))
        })
    }
}

pub(crate) fn imdb_score(catalog: &Catalog, index: usize) -> Option<&crate::imdb::Score> {
    catalog
        .imdb_scores
        .as_ref()?
        .get(index)
        .filter(|s| s.id != 0)
}

fn quality(catalog: &Catalog, index: usize) -> (u16, u32) {
    if catalog.imdb_scores.is_some() {
        imdb_score(catalog, index).map_or((0, 0), |score| (score.tenths(), score.votes()))
    } else {
        (
            rating_tenths(&catalog.items[index].rating).unwrap_or_default(),
            0,
        )
    }
}

fn top_score(catalog: &Catalog, index: usize) -> Option<(u16, u32)> {
    let (rating, votes) = quality(catalog, index);
    (rating >= 70).then_some((rating, votes))
}

pub(crate) fn collection_cursor(
    catalog: &Catalog,
    kind: Kind,
    today: Release,
    lang: LanguageFilter,
    collection: DiscoveryCollection,
    filter: BrowseFilter<&str>,
    preview: &[Item],
) -> CollectionCursor {
    let lang = catalog.effective_language(lang);
    type CollectionScore = (u32, u32, Option<Release>, u16);
    let recent_cutoff = today.year - 3;
    let mut scored: Vec<(CollectionScore, usize)> = Vec::new();
    // A provider can list one ID in multiple groups. Filter before taking its first match.
    let mut ids = HashSet::new();
    let candidates: Box<dyn Iterator<Item = (usize, &Item)> + '_> = if filter.is_all() {
        Box::new(
            catalog
                .unique_titles(kind)
                .filter(|(index, _)| catalog.matches_language(*index, lang)),
        )
    } else {
        Box::new(catalog.items.iter().enumerate().filter(|(index, item)| {
            item.kind == kind
                && catalog.matches_language(*index, lang)
                && filter.matches(item)
                && ids.insert(item.id.as_str())
        }))
    };
    for (index, item) in candidates {
        let date = release(item);
        if date.is_some_and(|d| d > today) {
            continue;
        }
        let (rating, votes) = if matches!(collection, DiscoveryCollection::Rated(_)) {
            let Some(score) = top_score(catalog, index) else {
                continue;
            };
            score
        } else {
            quality(catalog, index)
        };
        let key = match collection {
            DiscoveryCollection::SeasonalNew => {
                let theme_score = seasonal_item_score(SeasonalTheme::Christmas, catalog, index);
                if theme_score == 0 || date.is_none_or(|d| d.year < recent_cutoff) {
                    continue;
                }
                (u32::from(theme_score), 0, date, rating)
            }
            DiscoveryCollection::SeasonalClassics => {
                let theme_score = seasonal_item_score(SeasonalTheme::Christmas, catalog, index);
                if theme_score == 0 || date.is_some_and(|d| d.year >= recent_cutoff) {
                    continue;
                }
                (u32::from(theme_score * 100 + rating), 0, date, rating)
            }
            DiscoveryCollection::Seasonal(theme) => {
                let theme_score = seasonal_item_score(theme, catalog, index);
                if theme_score == 0 {
                    continue;
                }
                (u32::from(theme_score * 100 + rating), 0, date, rating)
            }
            DiscoveryCollection::Rated(RatingOrder::Score) => (u32::from(rating), votes, date, 0),
            DiscoveryCollection::Rated(RatingOrder::Votes) => {
                if votes == 0 {
                    continue;
                }
                (votes, u32::from(rating), date, 0)
            }
            DiscoveryCollection::Rated(RatingOrder::Newest) => (0, 0, date, rating),
            DiscoveryCollection::Latest => {
                let Some(d) = date else {
                    continue;
                };
                (0, 0, Some(d), rating)
            }
        };
        scored.push((key, index));
    }
    scored.sort_unstable_by(|(left_key, left_idx), (right_key, right_idx)| {
        right_key
            .cmp(left_key)
            .then_with(|| left_idx.cmp(right_idx))
    });
    let mut indices: Vec<_> = scored.into_iter().map(|(_, index)| index).collect();
    indices.shrink_to_fit();
    let imdb = matches!(collection, DiscoveryCollection::Rated(_)) && catalog.imdb_scores.is_some();
    let seen = preview
        .iter()
        .map(|item| {
            let score = if imdb {
                catalog
                    .items
                    .iter()
                    .position(|row| row.kind == item.kind && row.id == item.id)
                    .and_then(|i| catalog.imdb_scores.as_ref()?.get(i))
            } else {
                None
            };
            ranked_key(item, score)
        })
        .collect();
    CollectionCursor {
        candidates: indices.into_iter(),
        seen,
        imdb,
    }
}

pub(crate) struct RatedShelves {
    pub highest: Vec<usize>,
    pub popular: Vec<usize>,
    pub added: Vec<usize>,
    pub weekly: Vec<usize>,
    pub short: Vec<usize>,
    pub gems: Vec<usize>,
    seen_imdb: HashSet<u32>,
}

impl RatedShelves {
    pub(crate) fn continue_row(
        &self,
        cursor: &mut CollectionCursor,
        catalog: &Catalog,
        order: RatingOrder,
    ) {
        cursor
            .seen
            .extend(self.seen_imdb.iter().copied().map(TitleKey::Imdb));
        if order == RatingOrder::Votes {
            cursor.seen.extend(
                self.highest
                    .iter()
                    .filter_map(|&i| imdb_score(catalog, i).map(|score| TitleKey::Imdb(score.id))),
            );
        }
    }
}

pub(crate) fn rated_shelves(
    catalog: &Catalog,
    kind: Kind,
    today: Release,
    lang: LanguageFilter,
    seen: &HashSet<&str>,
) -> RatedShelves {
    let lang = catalog.effective_language(lang);
    let mut ranked = Ranked::new();
    // Keep at most six extra candidates to replace overlaps, independent of library size.
    let mut popular = Ranked::with_limit(SHELF_SIZE * 2);
    let mut added = Ranked::with_limit(24);
    let mut weekly = Ranked::with_limit(20);
    let mut short = Ranked::with_limit(24);
    let mut gems = Ranked::with_limit(18);
    let tomorrow = NaiveDate::from_ymd_opt(today.year, today.month, today.day)
        .and_then(|date| date.succ_opt())
        .map_or(0, |date| {
            date.and_time(chrono::NaiveTime::MIN).and_utc().timestamp()
        });
    let mut seen_imdb = HashSet::new();
    if let Some(scores) = &catalog.imdb_scores
        && !seen.is_empty()
    {
        for (item, score) in catalog.items.iter().zip(scores) {
            if item.kind == kind && score.id != 0 && seen.contains(item.id.as_str()) {
                seen_imdb.insert(score.id);
            }
        }
    }
    for (index, item) in catalog.unique_titles(kind) {
        if !catalog.matches_language(index, lang) || seen.contains(item.id.as_str()) {
            continue;
        }
        let imdb = imdb_score(catalog, index);
        if imdb.is_some_and(|score| seen_imdb.contains(&score.id)) {
            continue;
        }
        let (rating, votes) = quality(catalog, index);
        let fresh = item.added_at > 0 && i64::from(item.added_at) < tomorrow;
        let quick =
            kind == Kind::Movie && evening::runtime(item, imdb).is_some_and(|minutes| minutes < 90);
        if rating < 70 && !quick && !fresh && item.weekly_views == 0 {
            continue;
        }
        let date = release(item);
        if date.is_some_and(|date| date > today) {
            continue;
        }
        if fresh {
            added.push_rating(item.added_at, index, item, imdb);
        }
        if item.weekly_views > 0 {
            weekly.push_rating((item.weekly_views, rating), index, item, imdb);
        }
        if quick {
            short.push_rating((rating, votes, date), index, item, imdb);
        }
        if rating >= 72 && (crate::imdb::MIN_VOTES..50_000).contains(&votes) {
            gems.push_rating((rating, Reverse(votes), date), index, item, imdb);
        }
        if rating < 70 {
            continue;
        }
        let prefer_poster =
            votes == 0 && (!item.poster.is_empty() || !item.poster_fallback.is_empty());
        ranked.push_rating((rating, votes, prefer_poster, date), index, item, imdb);
        if votes > 0 {
            popular.push_rating((votes, rating, date), index, item, imdb);
        }
    }
    let highest = ranked.indices();
    let mut popular = popular.indices();
    popular.retain(|i| !highest.contains(i));
    popular.truncate(SHELF_SIZE);
    if popular.len() < 2 {
        popular.clear();
    }
    RatedShelves {
        highest,
        popular,
        added: added.indices(),
        weekly: weekly.indices(),
        short: short.indices(),
        gems: gems.indices(),
        seen_imdb,
    }
}

pub(crate) struct SimilarTitles<'a> {
    pub today: Release,
    pub language: LanguageFilter,
    pub exclude: &'a HashSet<&'a str>,
    pub online: &'a [String],
    pub taste: Option<&'a evening::Taste>,
}

// Online matches and catalog neighbors compete for the same six places, after viewer filtering.
pub(crate) fn similar_titles(
    catalog: &Catalog,
    seed: &Item,
    query: SimilarTitles<'_>,
) -> Vec<usize> {
    let lang = catalog.effective_language(query.language);
    let own_identity = identity(seed);
    let own_imdb = known_imdb(seed);
    let year = release(seed).map(|date| date.year);
    let category = fold(&seed.category);
    let online: HashMap<_, _> = query
        .online
        .iter()
        .enumerate()
        .map(|(rank, id)| (id.as_str(), query.online.len() - rank))
        .collect();
    let seed_score = catalog.imdb_scores.as_ref().and_then(|_| {
        let index = catalog
            .items
            .iter()
            .position(|item| item.kind == seed.kind && item.id == seed.id)?;
        imdb_score(catalog, index)
    });
    let genres: Vec<_> = evening::genres(seed, seed_score).collect();
    let mut ranked = Ranked::new();
    for (index, item) in catalog.unique_titles(seed.kind) {
        if item.id == seed.id
            || !catalog.matches_language(index, lang)
            || query.exclude.contains(item.id.as_str())
            || own_imdb.is_some_and(|id| known_imdb(item) == Some(id))
        {
            continue;
        }
        let rating = imdb_score(catalog, index);
        if rating.zip(seed_score).is_some_and(|(a, b)| a.id == b.id) {
            continue;
        }
        let online_rank = online.get(item.id.as_str()).copied().unwrap_or_default();
        let common = evening::genres(item, rating)
            .filter(|genre| genres.contains(genre))
            .count();
        let fallback =
            genres.is_empty() && !category.is_empty() && catalog.folded_category(index) == category;
        if online_rank == 0 && common == 0 && !fallback {
            continue;
        }
        let date = release(item);
        if date.is_some_and(|d| d > query.today) {
            continue;
        }
        let affinity = query.taste.map_or(0, |t| t.boost(item, rating));
        let distance = year.zip(date).map_or(i32::MAX, |(y, d)| (y - d.year).abs());
        let score = (
            online_rank,
            common,
            affinity,
            quality(catalog, index),
            Reverse(distance),
        );
        if !ranked.accepts(&score) || query.taste.is_some_and(|t| t.rejects(item)) {
            continue;
        }
        let name = identity(item);
        if name == own_identity {
            continue;
        }
        let key = TitleKey::Name(name);
        let id = known_imdb(item);
        ranked.insert(score, index, key, |other, _| {
            id.is_some_and(|value| known_imdb(&catalog.items[other]) == Some(value))
                || rating
                    .zip(imdb_score(catalog, other))
                    .is_some_and(|(a, b)| a.id == b.id)
        });
    }
    ranked.indices()
}

pub(crate) struct RecommendationQuery<'a> {
    pub kind: Kind,
    pub language: LanguageFilter,
    pub today: Release,
    pub seen: &'a HashSet<&'a str>,
    pub favorite_genres: Option<&'a BTreeSet<Genre>>,
    pub source: &'a str,
    pub related: &'a [RelatedTitles],
    pub taste: Option<&'a evening::Taste>,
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
    let lang = catalog.effective_language(query.language);
    let mut weights = BTreeMap::<Genre, usize>::new();
    for &genre in query.favorite_genres.into_iter().flatten() {
        weights.insert(genre, 2);
    }
    let mut category_weights = HashMap::<String, usize>::new();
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
            for id in matches.matches.ids_for(lang) {
                *online_weights.entry(id).or_default() += 2;
            }
        }
        if item.genres.is_empty() && !item.category.is_empty() {
            *category_weights.entry(fold(&item.category)).or_default() += 1;
        }
        for genre in &item.genres {
            *weights.entry(*genre).or_default() += 1;
        }
    }
    if weights.is_empty()
        && online_weights.is_empty()
        && category_weights.is_empty()
        && query.taste.is_none()
    {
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
    let mut ranked = Ranked::with_limit(if catalog.imdb_scores.is_some() {
        SHELF_SIZE * 4
    } else {
        SHELF_SIZE
    });
    let mut ids = HashSet::new();
    for (index, item) in catalog.items.iter().enumerate() {
        if item.kind != query.kind
            || query.seen.contains(item.id.as_str())
            || !catalog.matches_language(index, lang)
            || (!viewed_imdb.is_empty()
                && known_imdb(item).is_some_and(|id| viewed_imdb.contains(&(item.kind, id))))
        {
            continue;
        }
        let details = imdb_score(catalog, index);
        let genre_score: usize = if weights.is_empty() {
            0
        } else {
            evening::genres(item, details)
                .filter_map(|genre| weights.get(&genre))
                .sum()
        };
        let category_score =
            if genre_score == 0 && !category_weights.is_empty() && !item.category.is_empty() {
                category_weights
                    .get(catalog.folded_category(index))
                    .copied()
                    .unwrap_or_default()
            } else {
                0
            };
        let score = genre_score
            + category_score
            + online_weights
                .get(item.id.as_str())
                .copied()
                .unwrap_or_default();
        let score = if let Some(taste) = query.taste {
            if taste.rated(details) {
                continue;
            }
            score.saturating_add_signed(taste.boost(item, details))
        } else {
            score
        };
        if score == 0 {
            continue;
        }
        let priority = evening::priority(score as isize, details);
        let rating = quality(catalog, index);
        if !ranked.accepts(&(priority, rating, Some(query.today))) {
            continue;
        }
        let date = release(item);
        let ranking = (priority, rating, date);
        if !ranked.accepts(&ranking)
            || date.is_some_and(|date| date > query.today)
            || !ids.insert(item.id.as_str())
            || query.taste.is_some_and(|taste| taste.rejects(item))
        {
            continue;
        }
        let title = (item.kind, identity(item));
        if viewed_titles.contains(&title) {
            continue;
        }
        // A provider can give an IMDb ID to only one of two language variants.
        let key = ranked_key(item, imdb_score(catalog, index));
        let linked = matches!(key, TitleKey::Imdb(_));
        ranked.insert(ranking, index, key, |other, other_key| match other_key {
            TitleKey::Name(name) => linked && name == &title.1,
            TitleKey::Imdb(_) => !linked && identity(&catalog.items[other]) == title.1,
        });
    }
    evening::varied(catalog, ranked.indices(), SHELF_SIZE)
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
    fn discovery_keeps_the_first_row_per_kind_and_updates_after_loading_more() {
        let first = movie("1", "Dawn", "", vec![]);
        let mut catalog = Catalog::new(vec![first.clone(), first.clone()]);
        assert_eq!(catalog.unique_titles(Kind::Movie).count(), 1);
        catalog.append(vec![
            Item {
                kind: Kind::Series,
                ..first
            },
            movie("2", "Dusk", "", vec![]),
        ]);
        let positions = |kind| {
            catalog
                .unique_titles(kind)
                .map(|(index, _)| index)
                .collect::<Vec<_>>()
        };
        assert_eq!(positions(Kind::Movie), [0, 3]);
        assert_eq!(positions(Kind::Series), [2]);
    }

    #[test]
    fn seasonal_scoring_preserves_word_boundaries_and_multiword_phrases() {
        assert_eq!(
            winter_terms("snowfall at the northern pole"),
            (false, false)
        );
        assert_eq!(winter_terms("snow at the north pole"), (true, true));
        assert_eq!(winter_terms("a december morning"), (false, true));
        assert_eq!(winter_terms("early christmaslights"), (true, false));
        assert_eq!(winter_terms("a frosty morning"), (true, false));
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
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 12, 31).unwrap());
        let ids = similar_titles(
            &catalog,
            &current,
            SimilarTitles {
                today,
                language: LanguageFilter::from_preferred(true),
                exclude: &HashSet::new(),
                online: &[],
                taste: None,
            },
        );
        assert_eq!(
            ids.iter()
                .map(|&i| catalog.items[i].id.as_str())
                .collect::<Vec<_>>(),
            ["4", "3"]
        );
    }

    #[test]
    fn sparse_online_results_are_filled_from_the_viewers_available_catalog() {
        let seed = movie("1", "Beacon", "2025", vec![Genre::Comedy]);
        let mut online = movie("2", "Stage", "2023", vec![Genre::Drama]);
        online.imdb = "tt0000061".into();
        let mut copy = movie("3", "Stage alternate", "2023", vec![Genre::Comedy]);
        copy.imdb = "0000061".into();
        let skipped = movie("4", "Dusk", "2025", vec![Genre::Comedy]);
        let mut taste = evening::Taste::default();
        taste.rate(
            &[evening::Opinion::new(&skipped, evening::Reaction::Pass)],
            None,
        );
        taste.prefer(&[Genre::Adventure], 3);
        let catalog = Catalog::new(vec![
            online,
            copy,
            skipped,
            movie("5", "Dawn", "2025", vec![Genre::Comedy]),
            movie("6", "Future", "2030", vec![Genre::Comedy]),
            movie("7", "Past", "2023", vec![Genre::Comedy]),
            movie(
                "8",
                "Crossing",
                "2020",
                vec![Genre::Comedy, Genre::Adventure],
            ),
        ]);
        let query = SimilarTitles {
            today: Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()),
            language: LanguageFilter::All,
            exclude: &HashSet::from(["7"]),
            online: &["2".into(), "4".into(), "6".into()],
            taste: Some(&taste),
        };
        assert_eq!(similar_titles(&catalog, &seed, query), [0, 6, 3]);
    }

    #[test]
    fn filtered_refresh_preserves_the_saved_matches_for_other_languages() {
        let saved = OnlineMatches {
            all: vec!["1".into(), "2".into()],
            preferred: vec!["2".into()],
            english: vec!["3".into()],
        };
        let latest = OnlineMatches {
            all: vec!["4".into()],
            preferred: vec!["4".into()],
            english: vec!["4".into()],
        };
        let merged = latest.for_storage(Some(&saved), true);
        assert_eq!(merged.ids_for(LanguageFilter::English), ["4"]);
        assert_eq!(merged.ids_for(LanguageFilter::All), ["1", "2"]);
        assert_eq!(merged.ids_for(LanguageFilter::Preferred), ["2"]);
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
            language: LanguageFilter::Preferred,
            today: Release::from_date(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()),
            seen: &seen,
            source: "1234",
            favorite_genres: None,
            related: &[],
            taste: None,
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
                    language: LanguageFilter::Preferred,
                    today: Release::from_date(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()),
                    seen: &seen,
                    source: "1234",
                    favorite_genres,
                    related: &[],
                    taste: None,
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
                    language: LanguageFilter::Preferred,
                    today: Release::from_date(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()),
                    seen,
                    source: "1234",
                    favorite_genres: None,
                    related: &related,
                    taste: None,
                },
            )
        };
        let first_viewer = HashSet::from(["1"]);
        let second_viewer = HashSet::from(["2"]);
        assert_eq!(rank([&catalog.items[0]], &first_viewer), [1, 2]);
        assert!(rank([&catalog.items[1]], &second_viewer).is_empty());
    }

    #[test]
    fn seasonal_theme_matches_calendar_windows() {
        let on = |y, m, d| {
            SeasonalTheme::for_date(Release::from_date(
                NaiveDate::from_ymd_opt(y, m, d).unwrap(),
            ))
        };
        assert_eq!(on(2026, 12, 7), SeasonalTheme::Christmas);
        assert_eq!(on(2026, 11, 20), SeasonalTheme::Christmas);
        assert_eq!(on(2026, 1, 5), SeasonalTheme::Christmas);
        assert_eq!(on(2026, 2, 14), SeasonalTheme::Valentine);
        assert_eq!(on(2026, 4, 10), SeasonalTheme::Spring);
        assert_eq!(on(2026, 7, 20), SeasonalTheme::Summer);
        assert_eq!(on(2026, 10, 31), SeasonalTheme::Halloween);
        assert_eq!(
            SeasonalTheme::Christmas.movie_heading(),
            "Kerstfilms & Winterspecials"
        );
        assert_eq!(
            SeasonalTheme::Christmas.series_heading(),
            "Winter- & Kerstseries"
        );
        assert_eq!(SeasonalTheme::Christmas.hero_badge(), "Kersttip");
        assert!(SeasonalTheme::Christmas.quick_chips().contains(&"Kerst"));
    }

    #[test]
    fn christmas_shelf_matches_holiday_titles_and_avoids_subword_false_positives() {
        let mut home_alone = movie(
            "1",
            "NL - Home Alone (1990)",
            "1990-11-16",
            vec![Genre::Family, Genre::Comedy],
        );
        home_alone.rating = "8.1".into();
        let elf = movie(
            "2",
            "Elf (2003)",
            "2003-11-07",
            vec![Genre::Comedy, Genre::Family],
        );
        let mut category_hit = movie("3", "WinterWonder", "2024-12-01", vec![Genre::Family]);
        category_hit.category = "NL | Kerstfilms".into();
        let selfless = movie("4", "Selfless (2015)", "2015-07-10", vec![Genre::Thriller]);
        let plain = movie("5", "City Lights (2025)", "2025-05-01", vec![Genre::Family]);
        let catalog = Catalog::new(vec![home_alone, elf, category_hit, selfless, plain]);
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap());
        let (theme, hits) = seasonal(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::Preferred,
            &HashSet::new(),
        );
        assert_eq!(theme, SeasonalTheme::Christmas);
        let ids: Vec<_> = hits
            .into_iter()
            .map(|i| catalog.items[i].id.as_str())
            .collect();
        assert_eq!(ids.len(), 3);
        assert!(ids.contains(&"1"));
        assert!(ids.contains(&"2"));
        assert!(ids.contains(&"3"));
        assert!(!ids.contains(&"4"));
        assert!(!ids.contains(&"5"));
    }

    #[test]
    fn christmas_split_separates_new_releases_from_classics_and_filters_english() {
        let mut new_en = movie(
            "1",
            "EN - Red One (2024)",
            "2024-11-15",
            vec![Genre::Action, Genre::Comedy],
        );
        new_en.category = "EN | Christmas".into();
        new_en.rating = "7.6".into();
        let mut new_nl = movie(
            "2",
            "NL - Kerst op het IJs (2025)",
            "2025-12-01",
            vec![Genre::Family],
        );
        new_nl.category = "NL | Kerstfilms".into();
        let mut classic_en = movie(
            "3",
            "EN - Home Alone (1990)",
            "1990-11-16",
            vec![Genre::Family, Genre::Comedy],
        );
        classic_en.rating = "8.1".into();
        let mut classic_untagged = movie(
            "4",
            "Klaus (2019)",
            "2019-11-15",
            vec![Genre::Animation, Genre::Family],
        );
        classic_untagged.rating = "8.6".into();
        let new_untagged = movie(
            "5",
            "That Christmas (2024)",
            "2024-12-04",
            vec![Genre::Animation, Genre::Family],
        );
        let catalog = Catalog::new(vec![
            new_en,
            new_nl,
            classic_en,
            classic_untagged,
            new_untagged,
        ]);
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap());
        let (recent, classics) = seasonal_christmas_split(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::English,
            &HashSet::new(),
        );
        let recent_ids: Vec<_> = recent
            .into_iter()
            .map(|i| catalog.items[i].id.as_str())
            .collect();
        let classic_ids: Vec<_> = classics
            .into_iter()
            .map(|i| catalog.items[i].id.as_str())
            .collect();
        assert_eq!(recent_ids, ["5", "1"]);
        assert_eq!(classic_ids, ["4", "3"]);
    }

    #[test]
    fn because_you_watched_and_top_rated_use_genres_and_ratings() {
        let mut seed = movie(
            "1",
            "Orbit (2024)",
            "2024-03-01",
            vec![Genre::ScienceFiction, Genre::Adventure],
        );
        seed.rating = "8.5".into();
        let mut hit_high = movie(
            "2",
            "Starlight (2024)",
            "2024-05-01",
            vec![Genre::ScienceFiction, Genre::Adventure],
        );
        hit_high.rating = "8.8".into();
        let mut hit_low = movie(
            "3",
            "Dust (2023)",
            "2023-01-01",
            vec![Genre::ScienceFiction],
        );
        hit_low.rating = "6.2".into();
        let mut drama_top = movie("4", "Quiet Harbor (2025)", "2025-02-01", vec![Genre::Drama]);
        drama_top.rating = "9.1".into();
        let catalog = Catalog::new(vec![seed, hit_high, hit_low, drama_top]);
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap());
        let seen = HashSet::from(["1"]);

        let because = similar_titles(
            &catalog,
            &catalog.items[0],
            SimilarTitles {
                today,
                language: LanguageFilter::English,
                exclude: &seen,
                online: &[],
                taste: None,
            },
        );
        assert_eq!(because, [1, 2]);

        let top =
            rated_shelves(&catalog, Kind::Movie, today, LanguageFilter::English, &seen).highest;
        let top_ids: Vec<_> = top
            .into_iter()
            .map(|i| catalog.items[i].id.as_str())
            .collect();
        assert_eq!(top_ids, ["4", "2"]);

        let series_catalog = Catalog::new(vec![
            Item {
                kind: Kind::Series,
                ..movie("s1", "Old Show", "2022-01-01", vec![Genre::Drama])
            },
            Item {
                kind: Kind::Series,
                ..movie("s2", "New Show", "2026-10-01", vec![Genre::Drama])
            },
        ]);
        let latest_series = latest_for_kind(
            &series_catalog,
            Kind::Series,
            today,
            LanguageFilter::English,
        );
        assert_eq!(
            latest_series
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["s2", "s1"]
        );
    }

    #[test]
    fn swiping_a_ranked_row_only_normalizes_the_requested_titles() {
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        let catalog = Catalog::new(vec![
            movie("1", "Orbit", "2025", vec![]),
            movie("2", "Orbit 4K", "2025", vec![]),
            movie("3", "Beacon", "2024", vec![]),
            movie("4", "Beacon HD", "2024", vec![]),
            movie("5", "Orbit", "2023", vec![]),
            movie("6", "Trail", "2022", vec![]),
        ]);
        let mut cursor = collection_cursor(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::All,
            DiscoveryCollection::Latest,
            BrowseFilter::All,
            &catalog.items[1..2],
        );
        assert_eq!(cursor.unique(&catalog).next(), Some(2));
        assert_eq!(cursor.seen.len(), 2);
        assert_eq!(cursor.candidates.len(), 3);
        assert_eq!(cursor.unique(&catalog).next(), Some(4));
        assert_eq!(cursor.unique(&catalog).collect::<Vec<_>>(), vec![5]);
        assert_eq!(
            collection_page(
                &catalog,
                Kind::Movie,
                today,
                LanguageFilter::All,
                DiscoveryCollection::Latest,
                &BrowseFilter::All,
                0..4
            ),
            (vec![0, 2, 4, 5], 4)
        );
    }

    #[test]
    fn ranking_filters_before_deduplication_and_reuses_only_matching_orders() {
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        let mut catalog = Catalog::new(vec![
            movie("1", "Orbit", "2024", vec![Genre::Drama]),
            movie("2", "Orbit HD", "2024", vec![Genre::Thriller]),
            movie("3", "Forest", "2025", vec![Genre::Thriller, Genre::Drama]),
            movie("4", "Later", "2027", vec![Genre::Thriller]),
        ]);
        let page = |catalog: &Catalog, genre, range| {
            collection_page(
                catalog,
                Kind::Movie,
                today,
                LanguageFilter::All,
                DiscoveryCollection::Latest,
                &BrowseFilter::Genre(genre),
                range,
            )
        };
        assert_eq!(page(&catalog, Genre::Drama, 0..2), (vec![2, 0], 2));
        assert_eq!(page(&catalog, Genre::Thriller, 1..2), (vec![1], 2));
        assert_eq!(page(&catalog, Genre::Action, 0..2), (vec![], 0));
        catalog.append(vec![movie("5", "River", "2024", vec![Genre::Action])]);
        assert_eq!(page(&catalog, Genre::Action, 0..2), (vec![4], 1));
    }

    #[test]
    fn ranked_categories_keep_titles_also_listed_in_other_groups() {
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        let entry = |category: &str| Item {
            category: category.into(),
            rating: "8.3".into(),
            ..movie("1", "Orbit", "2024", vec![])
        };
        let catalog = Catalog::new(vec![entry("A"), entry("B"), entry("B")]);
        for collection in [
            DiscoveryCollection::Latest,
            DiscoveryCollection::Rated(RatingOrder::Score),
        ] {
            assert_eq!(
                collection_page(
                    &catalog,
                    Kind::Movie,
                    today,
                    LanguageFilter::All,
                    collection,
                    &BrowseFilter::Category("B".into()),
                    0..4,
                ),
                (vec![1], 1)
            );
        }
    }

    #[test]
    fn collection_pages_keep_the_order_until_the_catalog_or_filters_change() {
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        let latest = |catalog: &Catalog, lang, date, range| {
            collection_page(
                catalog,
                Kind::Movie,
                date,
                lang,
                DiscoveryCollection::Latest,
                &BrowseFilter::All,
                range,
            )
        };
        let mut catalog = Catalog::new(vec![
            movie("1", "Orbit", "2024", vec![]),
            movie("2", "Orbit Two", "2025", vec![]),
            movie("3", "Orbit Three", "2026-01-02", vec![]),
        ]);
        assert_eq!(
            latest(&catalog, LanguageFilter::All, today, 0..1),
            (vec![1], 2)
        );
        assert_eq!(
            latest(&catalog, LanguageFilter::All, today, 1..25),
            (vec![0], 2)
        );
        assert_eq!(
            latest(&catalog, LanguageFilter::All, today, 2..26),
            (vec![], 2)
        );
        let next_day = Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 2).unwrap());
        assert_eq!(
            latest(&catalog, LanguageFilter::All, next_day, 0..1),
            (vec![2], 3)
        );
        catalog.append(vec![movie("4", "Orbit Four", "2025-11-01", vec![])]);
        assert_eq!(
            latest(&catalog, LanguageFilter::All, next_day, 1..3),
            (vec![3, 1], 4)
        );
    }

    #[test]
    fn collection_page_returns_all_matching_christmas_and_top_rated_titles() {
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 12, 8).unwrap());
        let catalog = Catalog::new(vec![
            Item {
                rating: "8.2".into(),
                ..movie(
                    "new1",
                    "EN | That Christmas (2024)",
                    "2024-11-15",
                    vec![Genre::Animation],
                )
            },
            Item {
                rating: "7.8".into(),
                ..movie(
                    "new2",
                    "EN | Dear Santa (2025)",
                    "2025-12-01",
                    vec![Genre::Comedy],
                )
            },
            Item {
                rating: "8.5".into(),
                ..movie(
                    "old1",
                    "EN | Home Alone (1990)",
                    "1990-11-16",
                    vec![Genre::Family],
                )
            },
            Item {
                rating: "7.9".into(),
                ..movie("old2", "EN | Elf (2003)", "2003-11-07", vec![Genre::Comedy])
            },
            Item {
                rating: "8.9".into(),
                ..movie(
                    "top1",
                    "EN | Dune (2021)",
                    "2021-10-22",
                    vec![Genre::ScienceFiction],
                )
            },
        ]);
        let (new_hits, new_total) = collection_page(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::English,
            DiscoveryCollection::SeasonalNew,
            &BrowseFilter::All,
            0..24,
        );
        assert_eq!(new_total, 2);
        assert_eq!(new_hits.len(), 2);

        let (classic_hits, classic_total) = collection_page(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::English,
            DiscoveryCollection::SeasonalClassics,
            &BrowseFilter::All,
            0..24,
        );
        assert_eq!(classic_total, 2);
        assert_eq!(classic_hits.len(), 2);

        let (top_hits, top_total) = collection_page(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::English,
            DiscoveryCollection::Rated(RatingOrder::Score),
            &BrowseFilter::All,
            0..2,
        );
        assert_eq!(top_total, 5);
        assert_eq!(top_hits.len(), 2);
        assert_eq!(catalog.items[top_hits[0]].id, "top1");

        let (all_christmas, all_christmas_total) = collection_page(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::English,
            DiscoveryCollection::Seasonal(SeasonalTheme::Christmas),
            &BrowseFilter::All,
            0..24,
        );
        assert_eq!(all_christmas_total, 4);
        assert_eq!(all_christmas.len(), 4);

        let (latest_hits, latest_total) = collection_page(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::English,
            DiscoveryCollection::Latest,
            &BrowseFilter::All,
            0..2,
        );
        assert_eq!(latest_total, 5);
        assert_eq!(catalog.items[latest_hits[0]].id, "new2");
    }
}
