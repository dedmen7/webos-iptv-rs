use crate::catalog::{
    Item, Kind, Language, SeriesYear, field, fold, language, subtitle_title, subtitle_title_parts,
    valid_year,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use url::Url;

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Download {
    OpenSubtitles(String),
    SubDl(Url),
    Sidecar(Url),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Subtitle {
    pub name: String,
    pub language: Language,
    pub cc: bool,
    pub download: Download,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<u64>,
    #[serde(default)]
    pub hash_match: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum SubtitleLanguage {
    EnglishCc,
    Dutch,
}

impl SubtitleLanguage {
    pub const ALL: [Self; 2] = [Self::EnglishCc, Self::Dutch];

    pub fn matches(self, language: Language, cc: bool) -> bool {
        match self {
            Self::EnglishCc => language == Language::English && cc,
            Self::Dutch => language == Language::Dutch,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SubtitleProfile {
    pub video: String,
    pub subtitle: String,
    pub duration: f64,
    pub sections: Vec<crate::sync::TimingSection>,
}

impl SubtitleProfile {
    pub fn matches(&self, video: &str, subtitle: &str, duration: f64) -> bool {
        self.video == video
            && self.subtitle == subtitle
            && duration.is_finite()
            && (self.duration - duration).abs() < 0.5
            && self.valid()
    }

    pub fn valid(&self) -> bool {
        let fingerprint = |hash: &str| {
            hash.len() == 43
                && hash
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"+/".contains(&byte))
        };
        if !fingerprint(&self.video)
            || !fingerprint(&self.subtitle)
            || !self.duration.is_finite()
            || self.duration <= 0.
            || !(1..=128).contains(&self.sections.len())
        {
            return false;
        }
        let mut last_source = 0.;
        let mut last_video = -0.5;
        for section in &self.sections {
            let range = section.video_range();
            if !section.from.is_finite()
                || !section.until.is_finite()
                || section.from < last_source
                || section.from >= section.until
                || section.clock != section.clock.bounded()
                || range.start + 0.000_001 < last_video
                || range.end > self.duration + 0.5
            {
                return false;
            }
            last_source = section.until;
            last_video = range.end;
        }
        true
    }
}

impl Subtitle {
    pub fn is_english_cc(&self) -> bool {
        SubtitleLanguage::EnglishCc.matches(self.language, self.cc)
    }

    pub fn label(&self) -> String {
        self.label_with(|text| text)
    }

    pub fn label_with(&self, translate: impl Fn(&'static str) -> &'static str) -> String {
        format!(
            "{}{} · {} · {}",
            match self.language {
                Language::Dutch => translate("Nederlands"),
                _ => translate("English"),
            },
            if self.cc { " CC" } else { "" },
            match self.download {
                Download::OpenSubtitles(_) => "OpenSubtitles",
                Download::SubDl(_) => "SubDL",
                Download::Sidecar(_) => translate("Aanbieder"),
            },
            self.name
        )
    }
}

pub fn search_url(item: &Item, subdl_key: Option<&str>, manual: &str) -> Url {
    subtitle_search_url(item, subdl_key, manual, None)
}

pub fn english_cc_search_url(item: &Item, subdl_key: Option<&str>) -> Url {
    language_search_url(item, subdl_key, SubtitleLanguage::EnglishCc)
}

pub fn language_search_url(
    item: &Item,
    subdl_key: Option<&str>,
    language: SubtitleLanguage,
) -> Url {
    subtitle_search_url(item, subdl_key, "", Some(language))
}

fn subtitle_search_url(
    item: &Item,
    subdl_key: Option<&str>,
    manual: &str,
    language: Option<SubtitleLanguage>,
) -> Url {
    let mut url = Url::parse(if subdl_key.is_some() {
        "https://api.subdl.com/api/v1/subtitles"
    } else {
        "https://api.opensubtitles.com/api/v1/subtitles"
    })
    .expect("constant provider URL");

    let query = if manual.trim().is_empty() {
        if item.kind == Kind::Movie {
            movie_title_parts(&item.title).0.to_owned()
        } else if item.kind == Kind::Episode && !item.series_title.is_empty() {
            series_title_parts(&item.series_title).0.to_owned()
        } else {
            subtitle_title(&item.title)
        }
    } else {
        manual.trim().to_owned()
    };
    let episode = item.kind == Kind::Episode;
    let imdb = item.imdb.trim().trim_start_matches("tt");
    let has_imdb = manual.trim().is_empty() && valid_imdb(imdb);
    let mut params = url.query_pairs_mut();
    if let Some(api_key) = subdl_key {
        params
            .append_pair("api_key", api_key)
            .append_pair(
                "languages",
                match language {
                    Some(SubtitleLanguage::EnglishCc) => "EN",
                    Some(SubtitleLanguage::Dutch) => "NL",
                    None => "NL,EN",
                },
            )
            .append_pair("unpack", "1")
            .append_pair("subs_per_page", "12")
            .append_pair("type", if episode { "tv" } else { "movie" });
        if has_imdb {
            params.append_pair("imdb_id", &format!("tt{imdb:0>7}"));
        } else {
            params.append_pair("film_name", &query);
        }
        if language == Some(SubtitleLanguage::EnglishCc) {
            params.append_pair("hi", "1");
        }
    } else {
        params
            .append_pair(
                "languages",
                match language {
                    Some(SubtitleLanguage::EnglishCc) => "en",
                    Some(SubtitleLanguage::Dutch) => "nl",
                    None => "nl,en",
                },
            )
            .append_pair("type", if episode { "episode" } else { "movie" });
        if has_imdb {
            params.append_pair(if episode { "parent_imdb_id" } else { "imdb_id" }, imdb);
        } else {
            params.append_pair("query", &query);
        }
        if language == Some(SubtitleLanguage::EnglishCc) {
            params.append_pair("hearing_impaired", "only");
        }
    }
    if episode && item.season > 0 && item.episode > 0 {
        params
            .append_pair("season_number", &item.season.to_string())
            .append_pair("episode_number", &item.episode.to_string());
    } else if !episode
        && manual.trim().is_empty()
        && let Some(year) = movie_year(item)
    {
        params.append_pair("year", year);
    }
    drop(params);
    url
}

pub const MOVIE_HASH_BLOCK: usize = 65_536;

pub fn movie_hash(size: u64, first: &[u8], last: &[u8]) -> Option<String> {
    if size < 2 * MOVIE_HASH_BLOCK as u64
        || first.len() != MOVIE_HASH_BLOCK
        || last.len() != MOVIE_HASH_BLOCK
    {
        return None;
    }
    let checksum = first
        .as_chunks::<8>()
        .0
        .iter()
        .chain(last.as_chunks::<8>().0)
        .fold(size, |total, word| {
            total.wrapping_add(u64::from_le_bytes(*word))
        });
    Some(format!("{checksum:016x}"))
}

pub fn search_hash(hash: &str) -> Url {
    let mut url = Url::parse("https://api.opensubtitles.com/api/v1/subtitles")
        .expect("constant provider URL");
    url.query_pairs_mut()
        .append_pair("languages", "nl,en")
        .append_pair("moviehash", hash);
    url
}

pub fn read_opensubtitles(body: &Value, item: &Item) -> Vec<Subtitle> {
    opensubtitles_results(body, item, false)
}

pub(crate) fn valid_imdb(id: &str) -> bool {
    id.bytes().all(|byte| byte.is_ascii_digit()) && id.bytes().any(|byte| byte != b'0')
}

fn trim_quality(mut name: &str) -> &str {
    while let Some((head, tail)) = name.rsplit_once(' ') {
        let tag = tail.trim_matches(['(', ')', '[', ']']);
        if !matches!(
            tag.to_ascii_lowercase().as_str(),
            "4k" | "uhd" | "fhd" | "hd" | "2160p" | "1080p" | "720p" | "hdr" | "hdr10" | "hdr10+"
        ) {
            break;
        }
        name = head.trim_end();
    }
    name
}

fn series_title_parts(raw: &str) -> (&str, Option<&str>) {
    let (name, year) = subtitle_title_parts(trim_quality(raw.trim()));
    let name = trim_quality(name);
    // A standalone country label can distinguish two shows. Only strip a feed tag after a year.
    if year.is_none()
        && let Some((head, tail)) = name.rsplit_once(' ')
        && let Some(region) = tail
            .strip_prefix('(')
            .and_then(|v| v.strip_suffix(')'))
            .or_else(|| tail.strip_prefix('[').and_then(|v| v.strip_suffix(']')))
        && region.len() == 2
        && region.bytes().all(|c| c.is_ascii_uppercase())
        && let (title, Some(year)) = subtitle_title_parts(head)
        && !title.is_empty()
    {
        return (trim_quality(title), Some(year));
    }
    (name, year)
}

fn series_identity(item: &Item) -> (&str, SeriesYear<'_>) {
    let (title, embedded) = series_title_parts(&item.series_title);
    if item.series_year_conflict {
        return (title, SeriesYear::Conflict);
    }
    let year = SeriesYear::from_fields([
        item.year.as_str(),
        &item.release_date,
        embedded.unwrap_or_default(),
    ]);
    (title, year)
}

fn movie_title_parts(raw: &str) -> (&str, Option<&str>) {
    let (name, mut year) = subtitle_title_parts(raw);
    let mut name = trim_quality(without_edition_suffix(trim_quality(name)));
    // A credit may follow the year even when the provider omits its multi-sub tag.
    if year.is_none()
        && let Some((head, rest)) = name.rsplit_once(" (")
        && let Some((digits, tail)) = rest.split_once(')')
        && valid_year(digits)
        && digits <= "2100"
        && !head.trim().is_empty()
    {
        let credit = tail.trim_start_matches([' ', '-', '|']);
        let billing = (2..=6).contains(&credit.split_whitespace().count())
            && credit.split_whitespace().all(|word| {
                word.starts_with(char::is_uppercase)
                    && word
                        .chars()
                        .all(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | '.'))
            });
        if tail.is_empty() || (tail.starts_with(' ') && billing) {
            year = Some(digits);
            name = trim_quality(without_edition_suffix(trim_quality(head.trim_end())));
        }
    }
    (name, year)
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) mod lookup;

fn movie_year(item: &Item) -> Option<&str> {
    item.year
        .get(..4)
        .filter(|year| valid_year(year))
        .or_else(|| movie_title_parts(&item.title).1)
        .or_else(|| item.release_date.get(..4).filter(|year| valid_year(year)))
}

const MEDIA_TAGS: &[&str] = &[
    "720p", "1080p", "2160p", "web rip", "webrip", "web dl", "webdl", "blu ray", "bluray", "bdrip",
    "brrip", "dvdrip",
];

struct MovieMatch<'a> {
    title: String,
    year: Option<&'a str>,
    imdb: Option<u64>,
}

impl<'a> MovieMatch<'a> {
    fn new(item: &'a Item) -> Option<Self> {
        (item.kind == Kind::Movie).then(|| Self {
            title: fold(movie_title_parts(&item.title).0),
            year: movie_year(item),
            imdb: Self::imdb_id(&item.imdb),
        })
    }

    fn imdb_id(value: &str) -> Option<u64> {
        value
            .trim()
            .trim_start_matches("tt")
            .parse()
            .ok()
            .filter(|id| *id != 0)
    }

    fn matches_title(&self, title: &str) -> bool {
        let candidate = fold(movie_title_parts(title).0);
        self.title.is_empty()
            || self.title == candidate
            || self.title.strip_suffix(&candidate).is_some_and(|prefix| {
                // A numbered collection can precede a title. Shared last words alone are ambiguous.
                prefix
                    .strip_suffix(' ')
                    .is_some_and(|name| name.ends_with(|ch: char| ch.is_ascii_digit()))
            })
    }

    fn matches_feature(&self, feature: &OsFeatureDetails) -> Option<bool> {
        let kind = feature.feature_type.text();
        if !kind.is_empty() && !kind.eq_ignore_ascii_case("movie") {
            return Some(false);
        }
        if let Some((expected, found)) = self.imdb.zip(Self::imdb_id(&feature.imdb_id.text())) {
            return Some(expected == found);
        }
        let year = feature.year.text();
        if valid_year(&year) && self.year.is_some_and(|expected| expected != year) {
            return Some(false);
        }
        let titles = [feature.title.text(), feature.original_title.text()];
        titles.iter().any(|title| !title.is_empty()).then(|| {
            titles
                .iter()
                .any(|title| !title.is_empty() && self.matches_title(title))
        })
    }

    fn media_tag(text: &str) -> bool {
        MEDIA_TAGS.iter().any(|tag| {
            text.strip_prefix(tag)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with(' '))
        })
    }

    // SubDL can return just a filename. Preserve generic labels when there is no clear title boundary.
    fn matches_release(&self, name: &str) -> bool {
        if self.title.is_empty() || name.is_empty() {
            return true;
        }
        let normalized = fold(name);
        let title_end = if normalized.starts_with(&self.title) {
            self.title.len()
        } else if Self::media_tag(&normalized) {
            return true;
        } else {
            0
        };
        for (index, _) in normalized.match_indices(' ') {
            if index < title_end {
                continue;
            }
            let rest = &normalized[index + 1..];
            let word = rest.split(' ').next().unwrap_or_default();
            let year = valid_year(word) && word <= "2100";
            if !year && !Self::media_tag(rest) {
                continue;
            }
            let title = without_edition_suffix(&normalized[..index]);
            return self.title == title
                && (!year || self.year.is_none_or(|expected| expected == word));
        }
        true
    }
}

fn matched_release_name(
    movie: Option<&MovieMatch>,
    feature: Option<&OsFeatureDetails>,
    name: String,
    filename: String,
) -> Option<String> {
    if let Some(movie) = movie {
        let matches = feature
            .and_then(|details| movie.matches_feature(details))
            .unwrap_or_else(|| movie.matches_release(&name) && movie.matches_release(&filename));
        if !matches {
            return None;
        }
    }
    Some(release_name(name, filename))
}

pub fn inferred_movie_imdb(body: &Value, item: &Item) -> Option<String> {
    let movie = MovieMatch::new(item)?;
    if movie.imdb.is_some() {
        return None;
    }
    let mut ids = HashMap::new();
    for row in body["data"].as_array()? {
        let feature = &row["attributes"]["feature_details"];
        if !field(feature, "feature_type").eq_ignore_ascii_case("movie") {
            continue;
        }
        let Ok(details) = OsFeatureDetails::deserialize(feature) else {
            continue;
        };
        if movie.title.is_empty() || movie.matches_feature(&details) != Some(true) {
            continue;
        }
        let id = details.imdb_id.text();
        if valid_imdb(&id) {
            *ids.entry(id).or_insert(0_usize) += 1;
        }
    }
    let total: usize = ids.values().sum();
    ids.into_iter()
        .find_map(|(id, votes)| (votes >= 2 && votes * 5 >= total * 4).then_some(id))
}

pub fn read_opensubtitles_hash(body: &Value, item: &Item) -> Vec<Subtitle> {
    opensubtitles_results(body, item, true)
}

fn opensubtitles_results(body: &Value, item: &Item, by_hash: bool) -> Vec<Subtitle> {
    let movie = MovieMatch::new(item).filter(|_| !by_hash);
    body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let attributes = &row["attributes"];
            if by_hash && attributes["moviehash_match"].as_bool() != Some(true) {
                return None;
            }
            let language = language(&field(attributes, "language"));
            if !matches!(language, Language::Dutch | Language::English) {
                return None;
            }
            let feature = &attributes["feature_details"];
            if item.kind == Kind::Episode
                && !matches_episode(
                    item,
                    &field(feature, "parent_imdb_id"),
                    &field(feature, "season_number"),
                    &field(feature, "episode_number"),
                )
            {
                return None;
            }
            let file = attributes["files"].as_array()?.first()?;
            let id = field(file, "file_id");
            if id.is_empty() {
                return None;
            }
            let details = movie
                .as_ref()
                .and_then(|_| OsFeatureDetails::deserialize(feature).ok());
            let name = matched_release_name(
                movie.as_ref(),
                details.as_ref(),
                field(attributes, "release"),
                field(file, "file_name"),
            )?;
            Some(Subtitle {
                name,
                language,
                cc: attributes["hearing_impaired"].as_bool().unwrap_or(false),
                download: Download::OpenSubtitles(id),
                downloads: field(attributes, "download_count").parse().ok(),
                hash_match: by_hash,
            })
        })
        .collect()
}

struct EpisodeMatch<'a> {
    title: String,
    year: SeriesYear<'a>,
    season: u32,
    episode: u32,
}

impl<'a> EpisodeMatch<'a> {
    fn new(item: &'a Item) -> Option<Self> {
        (item.kind == Kind::Episode).then(|| {
            let (title, year) = series_identity(item);
            Self {
                title: fold(title),
                year,
                season: item.season,
                episode: item.episode,
            }
        })
    }

    fn numbers(token: &str, next: Option<&str>) -> Option<(u32, u32)> {
        let (season, episode) = if let Some(rest) = token.strip_prefix('s') {
            rest.split_once('e')
                .or_else(|| Some((rest, next?.strip_prefix('e')?)))?
        } else {
            token.split_once('x')?
        };
        // A resolution like 1920x1080 is not an episode marker.
        if season.len() > 3 || episode.len() > 4 {
            return None;
        }
        Some((season.parse().ok()?, episode.parse().ok()?))
    }

    fn matches_release(&self, name: &str) -> bool {
        let text = fold(name);
        let mut words = text.split_whitespace().peekable();
        let mut end = 0;
        while let Some(word) = words.next() {
            let Some((season, episode)) = Self::numbers(word, words.peek().copied()) else {
                end += word.len() + 1;
                continue;
            };
            if (self.season != 0 && season != self.season)
                || (self.episode != 0 && episode != self.episode)
            {
                return false;
            }
            let mut prefix = text[..end].trim_end();
            while let Some(rest) = MEDIA_TAGS.iter().find_map(|tag| {
                prefix
                    .strip_prefix(tag)
                    .filter(|s| s.is_empty() || s.starts_with(' '))
                    .or_else(|| prefix.strip_suffix(tag).filter(|s| s.ends_with(' ')))
            }) {
                prefix = rest.trim();
            }
            if prefix.is_empty() || self.title.is_empty() || prefix == self.title {
                return true;
            }
            // Only a year directly before the marker identifies a remake. Keep numeric titles intact.
            if let Some((title, year)) = prefix.rsplit_once(' ')
                && valid_year(year)
            {
                return title == self.title
                    && match self.year {
                        SeriesYear::Unknown => true,
                        SeriesYear::Known(value) => year == value,
                        SeriesYear::Conflict => false,
                    };
            }
            return false;
        }
        true
    }
}

fn subdl_release(
    movie: Option<&MovieMatch>,
    episode: Option<&EpisodeMatch>,
    name: String,
    filename: String,
) -> Option<String> {
    if let Some(episode) = episode
        && (!episode.matches_release(&name) || !episode.matches_release(&filename))
    {
        return None;
    }
    matched_release_name(movie, None, name, filename)
}

pub fn read_subdl(body: &Value, item: &Item) -> Vec<Subtitle> {
    let movie = MovieMatch::new(item);
    let episode = EpisodeMatch::new(item);
    body["subtitles"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|row| {
            row["unpack_files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|file| {
                    let language = language(&field(file, "language"));
                    if !matches!(language, Language::Dutch | Language::English) {
                        return None;
                    }
                    if item.kind == Kind::Episode
                        && item.season > 0
                        && item.episode > 0
                        && (field(file, "season").parse::<u32>().ok() != Some(item.season)
                            || field(file, "episode").parse::<u32>().ok() != Some(item.episode))
                    {
                        return None;
                    }
                    let format = field(file, "format").to_ascii_lowercase();
                    if !matches!(format.as_str(), "srt" | "vtt") {
                        return None;
                    }
                    let suffix = field(file, "url");
                    let url = Url::parse(&format!("https://dl.subdl.com{suffix}")).ok()?;
                    if !suffix.starts_with("/subtitle/") || url.host_str() != Some("dl.subdl.com") {
                        return None;
                    }
                    let name = subdl_release(
                        movie.as_ref(),
                        episode.as_ref(),
                        field(file, "release_name"),
                        field(file, "name"),
                    )?;
                    Some(Subtitle {
                        name,
                        language,
                        cc: file["hi"]
                            .as_bool()
                            .or_else(|| row["hi"].as_bool())
                            .unwrap_or(false),
                        download: Download::SubDl(url),
                        downloads: None,
                        hash_match: false,
                    })
                })
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JsonScalar {
    Str(String),
    Int(i64),
    Uint(u64),
    Other(serde::de::IgnoredAny),
}

impl Default for JsonScalar {
    fn default() -> Self {
        Self::Other(serde::de::IgnoredAny)
    }
}

impl JsonScalar {
    fn text(&self) -> String {
        match self {
            Self::Str(value) => value.trim().to_owned(),
            Self::Int(value) => value.to_string(),
            Self::Uint(value) => value.to_string(),
            Self::Other(_) => String::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JsonBool {
    Bool(bool),
    Int(i64),
    Str(String),
    Other(serde::de::IgnoredAny),
}

impl Default for JsonBool {
    fn default() -> Self {
        Self::Other(serde::de::IgnoredAny)
    }
}

impl JsonBool {
    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            Self::Int(1) => Some(true),
            Self::Int(0) => Some(false),
            Self::Str(value) if value == "1" || value.eq_ignore_ascii_case("true") => Some(true),
            Self::Str(value) if value == "0" || value.eq_ignore_ascii_case("false") => Some(false),
            _ => None,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OsDownloadPayload {
    link: JsonScalar,
}

pub fn opensubtitles_download_link_bytes(bytes: &[u8]) -> Option<String> {
    let payload: OsDownloadPayload = serde_json::from_slice(bytes).ok()?;
    Some(payload.link.text())
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OsSearchPayload {
    data: Vec<OsRow>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OsRow {
    attributes: OsAttributes,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OsAttributes {
    moviehash_match: JsonBool,
    language: JsonScalar,
    release: JsonScalar,
    hearing_impaired: JsonBool,
    download_count: JsonScalar,
    feature_details: OsFeatureDetails,
    files: Vec<OsFile>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OsFeatureDetails {
    feature_type: JsonScalar,
    imdb_id: JsonScalar,
    parent_imdb_id: JsonScalar,
    year: JsonScalar,
    title: JsonScalar,
    original_title: JsonScalar,
    season_number: JsonScalar,
    episode_number: JsonScalar,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OsFile {
    file_id: JsonScalar,
    file_name: JsonScalar,
}

fn matches_episode(item: &Item, parent: &str, season: &str, episode: &str) -> bool {
    let same_series = MovieMatch::imdb_id(&item.imdb)
        .zip(MovieMatch::imdb_id(parent))
        .is_none_or(|(wanted, found)| wanted == found);
    same_series
        && [(season, item.season), (episode, item.episode)]
            .into_iter()
            .all(|(raw, expected)| {
                expected == 0
                    || raw
                        .parse::<u32>()
                        .ok()
                        .is_none_or(|number| number == expected)
            })
}

pub fn read_opensubtitles_bytes(bytes: &[u8], item: &Item, by_hash: bool) -> Option<Vec<Subtitle>> {
    let payload: OsSearchPayload = serde_json::from_slice(bytes).ok()?;
    let movie = MovieMatch::new(item).filter(|_| !by_hash);
    Some(
        payload
            .data
            .into_iter()
            .filter_map(|row| {
                let attributes = row.attributes;
                if by_hash && attributes.moviehash_match.as_bool() != Some(true) {
                    return None;
                }
                let language = language(&attributes.language.text());
                if !matches!(language, Language::Dutch | Language::English) {
                    return None;
                }
                if item.kind == Kind::Episode
                    && !matches_episode(
                        item,
                        &attributes.feature_details.parent_imdb_id.text(),
                        &attributes.feature_details.season_number.text(),
                        &attributes.feature_details.episode_number.text(),
                    )
                {
                    return None;
                }
                let file = attributes.files.into_iter().next()?;
                let id = file.file_id.text();
                if id.is_empty() {
                    return None;
                }
                let name = matched_release_name(
                    movie.as_ref(),
                    Some(&attributes.feature_details),
                    attributes.release.text(),
                    file.file_name.text(),
                )?;
                Some(Subtitle {
                    name,
                    language,
                    cc: attributes.hearing_impaired.as_bool().unwrap_or(false),
                    download: Download::OpenSubtitles(id),
                    downloads: attributes.download_count.text().parse().ok(),
                    hash_match: by_hash,
                })
            })
            .collect(),
    )
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SubDlPayload {
    status: JsonBool,
    error: JsonScalar,
    subtitles: Vec<SubDlRow>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SubDlRow {
    hi: JsonBool,
    unpack_files: Vec<SubDlFile>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SubDlFile {
    language: JsonScalar,
    season: JsonScalar,
    episode: JsonScalar,
    format: JsonScalar,
    url: JsonScalar,
    release_name: JsonScalar,
    name: JsonScalar,
    hi: JsonBool,
}

pub enum SubDlParsed {
    Ok(Vec<Subtitle>),
    NotFound,
    Rejected,
}

pub fn read_subdl_bytes(bytes: &[u8], item: &Item) -> Option<SubDlParsed> {
    let payload: SubDlPayload = serde_json::from_slice(bytes).ok()?;
    if payload.status.as_bool() == Some(false) {
        return Some(if payload.error.text() == "can't find movie or tv" {
            SubDlParsed::NotFound
        } else {
            SubDlParsed::Rejected
        });
    }
    let movie = MovieMatch::new(item);
    let episode = EpisodeMatch::new(item);
    let matches = payload
        .subtitles
        .into_iter()
        .flat_map(|row| {
            let movie = movie.as_ref();
            let episode = episode.as_ref();
            let row_hi = row.hi.as_bool();
            row.unpack_files.into_iter().filter_map(move |file| {
                let language = language(&file.language.text());
                if !matches!(language, Language::Dutch | Language::English) {
                    return None;
                }
                if item.kind == Kind::Episode
                    && item.season > 0
                    && item.episode > 0
                    && (file.season.text().parse::<u32>().ok() != Some(item.season)
                        || file.episode.text().parse::<u32>().ok() != Some(item.episode))
                {
                    return None;
                }
                let format = file.format.text().to_ascii_lowercase();
                if !matches!(format.as_str(), "srt" | "vtt") {
                    return None;
                }
                let suffix = file.url.text();
                let url = Url::parse(&format!("https://dl.subdl.com{suffix}")).ok()?;
                if !suffix.starts_with("/subtitle/") || url.host_str() != Some("dl.subdl.com") {
                    return None;
                }
                let name =
                    subdl_release(movie, episode, file.release_name.text(), file.name.text())?;
                Some(Subtitle {
                    name,
                    language,
                    cc: file.hi.as_bool().or(row_hi).unwrap_or(false),
                    download: Download::SubDl(url),
                    downloads: None,
                    hash_match: false,
                })
            })
        })
        .collect();
    Some(SubDlParsed::Ok(matches))
}

pub fn needs_fallback(item: &Item, results: &[Subtitle]) -> bool {
    let stream_release = item_release(item);
    !results.iter().any(|subtitle| {
        let candidate = release(&subtitle.name);
        language_priority(subtitle) < 2
            && automatic_match_for_release(stream_release, subtitle, candidate)
            && release_fit(stream_release, candidate) != ReleaseFit::Conflict
    })
}

pub fn automatic_candidates(item: &Item, results: &[Subtitle]) -> Vec<Subtitle> {
    let expected = item_release(item);
    SubtitleLanguage::ALL
        .into_iter()
        .flat_map(|language| {
            results
                .iter()
                .filter(move |subtitle| {
                    language.matches(subtitle.language, subtitle.cc)
                        && automatic_match_for_release(expected, subtitle, release(&subtitle.name))
                })
                .take(if language == SubtitleLanguage::EnglishCc {
                    2
                } else {
                    1
                })
        })
        .cloned()
        .collect()
}

pub fn shortlist(item: &Item, results: &[Subtitle]) -> [Option<usize>; 2] {
    let expected = item_release(item);
    SubtitleLanguage::ALL.map(|language| {
        results.iter().position(|subtitle| {
            language.matches(subtitle.language, subtitle.cc)
                && automatic_match_for_release(expected, subtitle, release(&subtitle.name))
        })
    })
}

pub fn automatic_match(item: &Item, subtitle: &Subtitle) -> bool {
    automatic_match_for_release(item_release(item), subtitle, release(&subtitle.name))
}

pub fn caption_label(label: &str) -> bool {
    label
        .split(|character: char| !character.is_ascii_alphanumeric())
        .any(|token| token.eq_ignore_ascii_case("cc") || token.eq_ignore_ascii_case("sdh"))
}

fn automatic_match_for_release(expected: Release, subtitle: &Subtitle, candidate: Release) -> bool {
    editions_agree(expected, candidate)
        && (subtitle.hash_match
            || matches!(subtitle.download, Download::Sidecar(_))
            || (release_fit(expected, candidate) != ReleaseFit::Conflict
                && (expected.edition.is_none() || candidate.edition.is_some())))
}

pub fn embedded_matches_edition(item: &Item, label: &str) -> bool {
    editions_agree(item_release(item), release(label))
}

fn sort_results(item: &Item, results: &mut [Subtitle]) {
    let stream_release = item_release(item);
    results.sort_by_cached_key(|subtitle| {
        (
            !subtitle.hash_match,
            if subtitle.hash_match {
                ReleaseFit::Unknown
            } else {
                release_fit(stream_release, release(&subtitle.name))
            },
            language_priority(subtitle),
            Reverse(subtitle.downloads),
            subtitle.language == Language::Dutch && subtitle.cc,
        )
    });
}

// Different files can share a release label. Only collapse those labels for automatic picks.
pub fn rank_versions(item: &Item, results: &mut Vec<Subtitle>) {
    sort_results(item, results);
    let mut files = HashSet::new();
    let mut counts = [0; 2];
    results.retain(|entry| {
        let Some(count) = counts.get_mut(language_priority(entry)) else {
            return false;
        };
        if *count >= 12 || !files.insert(entry.download.clone()) {
            return false;
        }
        *count += 1;
        true
    });
}

pub fn rank(item: &Item, results: &mut Vec<Subtitle>) {
    sort_results(item, results);
    let mut seen = HashSet::new();
    let mut counts = [0; 3];
    results.retain(|entry| {
        let count = &mut counts[language_priority(entry)];
        if *count >= 30 {
            return false;
        }
        let release = if entry.name.trim().is_empty() {
            format!("{:?}", entry.download)
        } else {
            fold(&entry.name)
        };
        let unique = seen.insert((entry.language, entry.cc, release));
        *count += usize::from(unique);
        unique
    });
}

fn language_priority(subtitle: &Subtitle) -> usize {
    match (subtitle.language, subtitle.cc) {
        (Language::English, true) => 0,
        (Language::Dutch, _) => 1,
        _ => 2,
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Release {
    source: Option<&'static str>,
    edition: Option<&'static str>,
}

fn release_name(name: String, filename: String) -> String {
    let named = release(&name);
    let file = release(&filename);
    if name.is_empty()
        || (named == Release::default() && file != Release::default())
        || !editions_agree(named, file)
    {
        return filename;
    }
    if named.edition.is_none() && file.edition.is_some() {
        return format!("{name} · {filename}");
    }
    name
}

fn release(name: &str) -> Release {
    let normalized = format!(" {} ", fold(name));
    let matches = |tokens: &[&str]| tokens.iter().any(|token| normalized.contains(token));
    let source = [
        ("web-dl", &[" web dl ", " webdl "][..]),
        ("web-rip", &[" web rip ", " webrip "][..]),
        (
            "blu-ray",
            &[" blu ray ", " bluray ", " bdrip ", " brrip "][..],
        ),
        ("dvd", &[" dvd rip ", " dvdrip ", " dvd "][..]),
        ("broadcast", &[" hdtv ", " pdtv "][..]),
    ]
    .into_iter()
    .find_map(|(value, tokens)| matches(tokens).then_some(value));
    let edition = [
        ("director", &[" director s cut ", " directors cut "][..]),
        ("extended", &[" extended "][..]),
        ("theatrical", &[" theatrical "][..]),
        ("unrated", &[" unrated "][..]),
    ]
    .into_iter()
    .find_map(|(value, tokens)| matches(tokens).then_some(value));
    Release { source, edition }
}

fn without_edition_suffix(title: &str) -> &str {
    let trimmed = title.trim_end_matches([')', ']']);
    let folded = trimmed.to_ascii_lowercase();
    for suffix in [
        "extended edition",
        "extended cut",
        "extended",
        "theatrical cut",
        "theatrical",
        "director's cut",
        "directors cut",
        "unrated",
    ] {
        if let Some(prefix) = folded.strip_suffix(suffix)
            && prefix.ends_with(|ch: char| !ch.is_alphanumeric())
        {
            let name = trimmed[..prefix.len()]
                .trim_end_matches(|ch: char| ch.is_whitespace() || "(-[.".contains(ch));
            if !name.is_empty() {
                return name;
            }
        }
    }
    title
}

fn item_release(item: &Item) -> Release {
    let title = release(&item.title);
    let filename = Url::parse(&item.stream)
        .ok()
        .and_then(|url| url.path_segments()?.next_back().map(release))
        .unwrap_or_default();
    Release {
        source: filename.source.or(title.source),
        edition: title.edition.or(filename.edition),
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum ReleaseFit {
    Match(Reverse<usize>),
    Unknown,
    Conflict,
}

fn editions_agree(left: Release, right: Release) -> bool {
    left.edition
        .zip(right.edition)
        .is_none_or(|(left, right)| left == right)
}

fn release_fit(expected: Release, candidate: Release) -> ReleaseFit {
    // Keep special cuts available in the version list without auto-selecting them for an unmarked film.
    if expected.edition.is_none()
        && matches!(candidate.edition, Some("extended" | "director" | "unrated"))
    {
        return ReleaseFit::Conflict;
    }
    let hints = [
        expected.source.zip(candidate.source),
        expected.edition.zip(candidate.edition),
    ];
    let known = hints.iter().flatten().count();
    if hints
        .iter()
        .flatten()
        .any(|(expected, found)| expected != found)
    {
        ReleaseFit::Conflict
    } else if known > 0 {
        ReleaseFit::Match(Reverse(known))
    } else {
        ReleaseFit::Unknown
    }
}

const WIN1252_EXTRA: [char; 32] = [
    '\u{20ac}', '\u{0081}', '\u{201a}', '\u{0192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02c6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008d}', '\u{017d}', '\u{008f}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02dc}', '\u{2122}', '\u{0161}', '\u{203a}', '\u{0153}', '\u{009d}', '\u{017e}', '\u{0178}',
];

/// Decodes subtitle bytes as UTF-8, UTF-16 (with BOM), or Windows-1252 when not valid UTF-8.
pub fn decode_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf])
        && let Ok(text) = std::str::from_utf8(rest)
    {
        return text.to_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    bytes
        .iter()
        .map(|&byte| match byte {
            0x80..=0x9f => WIN1252_EXTRA[(byte - 0x80) as usize],
            other => char::from(other),
        })
        .collect()
}

fn parse_timeline(line: &str) -> Option<(f64, f64)> {
    let (start, end) = line.split_once("-->")?;
    let start = seconds(start.trim())?;
    let end = end.split_whitespace().next().and_then(seconds)?;
    (start < end).then_some((start, end))
}

fn strip_ass_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("{\\") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        if let Some(close) = after.find('}') {
            rest = &after[close + 1..];
        } else {
            out.push_str(&rest[open..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn cues_and_text(input: &str) -> Vec<(crate::sync::Cue, String)> {
    let source = input.trim_start_matches('\u{feff}');
    let mut cues = Vec::new();
    let mut active: Option<(crate::sync::Cue, Vec<&str>)> = None;
    let mut skip_block = false;
    let flush = |active: &mut Option<(crate::sync::Cue, Vec<&str>)>,
                 cues: &mut Vec<(crate::sync::Cue, String)>| {
        if let Some((cue, lines)) = active.take() {
            let text = strip_ass_tags(&lines.join("\n"));
            if !text.trim().is_empty() {
                cues.push((cue, text));
            }
        }
    };
    for raw_line in source.split('\n') {
        let mut parts = raw_line.trim_end_matches('\r').split('\r');
        for line in &mut parts {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                flush(&mut active, &mut cues);
                skip_block = false;
                continue;
            }
            if skip_block {
                continue;
            }
            if active.is_none()
                && (trimmed == "NOTE"
                    || trimmed.starts_with("NOTE ")
                    || trimmed.starts_with("NOTE\t")
                    || trimmed == "STYLE"
                    || trimmed == "REGION")
            {
                skip_block = true;
                continue;
            }
            if let Some((start, end)) = parse_timeline(trimmed) {
                if let Some((_, lines)) = &mut active
                    && lines.last().is_some_and(|last| {
                        !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit())
                    })
                {
                    lines.pop();
                }
                flush(&mut active, &mut cues);
                active = Some((crate::sync::Cue { start, end }, Vec::new()));
                continue;
            }
            if let Some((_, lines)) = &mut active {
                lines.push(line);
            }
        }
    }
    flush(&mut active, &mut cues);
    if !cues.is_sorted_by(|left, right| left.0.start <= right.0.start) {
        cues.sort_by(|(left, _), (right, _)| left.start.total_cmp(&right.start));
    }
    cues
}

pub fn sync_cues(input: &str) -> Vec<crate::sync::Cue> {
    ParsedSubtitles::parse(input).cues()
}

pub fn fits_duration(input: &str, duration: f64) -> bool {
    ParsedSubtitles::parse(input).fits_duration(duration)
}

pub struct ParsedSubtitles(Vec<(crate::sync::Cue, String)>);

impl ParsedSubtitles {
    pub fn parse(input: &str) -> Self {
        Self(cues_and_text(input))
    }

    pub(crate) fn cues(&self) -> Vec<crate::sync::Cue> {
        self.0.iter().map(|(cue, _)| *cue).collect()
    }

    pub fn retime(
        self,
        baseline: crate::sync::Timing,
        sections: &[crate::sync::TimingSection],
    ) -> Option<String> {
        render_timings(self, Some(baseline), sections, 0.)
    }

    pub fn retime_profile(self, profile: &SubtitleProfile, offset: f64) -> Option<String> {
        render_timings(self, None, &profile.sections, offset)
    }

    pub fn fits_duration(&self, duration: f64) -> bool {
        let cues = &self.0;
        if cues.is_empty() {
            return false;
        }
        if !duration.is_finite() || duration <= 0. {
            return true;
        }
        let tolerance = (duration * 0.02).clamp(6., 15.);
        let outside = cues
            .iter()
            .filter(|(cue, _)| cue.end > duration + tolerance)
            .count();
        cues[0].0.start < duration && outside <= (cues.len() / 20).max(1)
    }
}

pub fn webvtt(input: &str, offset: f64) -> Option<String> {
    retime(
        input,
        crate::sync::Timing {
            offset,
            ..Default::default()
        },
    )
}

pub fn retime(input: &str, timing: crate::sync::Timing) -> Option<String> {
    retime_sections(input, timing, &[])
}

pub fn retime_sections(
    input: &str,
    baseline: crate::sync::Timing,
    sections: &[crate::sync::TimingSection],
) -> Option<String> {
    ParsedSubtitles::parse(input).retime(baseline, sections)
}

pub fn retime_profile(input: &str, profile: &SubtitleProfile, offset: f64) -> Option<String> {
    ParsedSubtitles::parse(input).retime_profile(profile, offset)
}

fn render_timings(
    parsed: ParsedSubtitles,
    baseline: Option<crate::sync::Timing>,
    sections: &[crate::sync::TimingSection],
    offset: f64,
) -> Option<String> {
    let mut timed = Vec::with_capacity(parsed.0.len());
    let ranges: Vec<_> = sections
        .iter()
        .map(|section| section.video_range())
        .collect();
    for (cue, text) in parsed.0 {
        let section = sections.iter().find(|section| section.covers(cue.start));
        let Some(clock) = section.map(|section| section.clock).or(baseline) else {
            continue;
        };
        let end_time = section
            .filter(|_| baseline.is_none())
            .map_or(cue.end, |section| cue.end.min(section.until));
        let start = clock.video_time(cue.start) + offset;
        let end = clock.video_time(end_time) + offset;
        if end <= 0.
            || (section.is_none()
                && ranges
                    .iter()
                    .any(|range| start < range.end && range.start < end))
        {
            continue;
        }
        timed.push((start, end, text));
    }
    if !sections.is_empty() {
        timed.sort_by(|left, right| left.0.total_cmp(&right.0));
    }
    use std::fmt::Write;
    let capacity = timed
        .iter()
        .map(|(_, _, text)| text.len() + 32)
        .sum::<usize>();
    let mut output = String::with_capacity(capacity + 8);
    output.push_str("WEBVTT\n\n");
    let count = timed.len();
    for (start, end, text) in timed {
        write!(
            output,
            "{} --> {}\n{}\n\n",
            timestamp(start.max(0.)),
            timestamp(end),
            text
        )
        .ok()?;
    }
    (count > 0).then_some(output)
}

fn seconds(time: &str) -> Option<f64> {
    let mut result = 0.;
    for part in time.replace(',', ".").split(':') {
        result = result * 60. + part.parse::<f64>().ok()?;
    }
    result.is_finite().then_some(result)
}

fn timestamp(time: f64) -> impl std::fmt::Display {
    let ms = (time * 1000.).round() as u64;
    std::fmt::from_fn(move |f| {
        write!(
            f,
            "{:02}:{:02}:{:02}.{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    })
}
