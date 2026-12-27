use super::i18n::tr;
use super::{io, vault};
use crate::{
    catalog::{self, Item, Kind, Source},
    guide,
    json_array::JsonArray,
    playlist,
    subtitles::{self, Download, Subtitle, SubtitleLanguage},
};
use futures::join;
use serde::{Deserialize, de::IgnoredAny};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::hash::Hasher;
use url::Url;

async fn json(url: &Url, headers: &[(&str, &str)], body: Option<&str>) -> Result<Value, String> {
    let response = io::text(url.as_str(), headers, body).await?;
    decode_json(&response)
}

fn decode_json(response: &str) -> Result<Value, String> {
    serde_json::from_str(response).map_err(|_| tr("De bron gaf geen geldige JSON terug").to_owned())
}

#[derive(Clone, Deserialize, serde::Serialize)]
pub(super) struct PlaylistHeader {
    pub(super) guide: Option<Url>,
}

pub struct LiveDownload {
    pub items: Vec<Item>,
    pub categorized: bool,
    pub(super) header: Option<PlaylistHeader>,
}

pub async fn live_catalog(
    source: &Source,
    current: impl Fn() -> bool,
) -> Result<LiveDownload, String> {
    if !source.playlist.trim().is_empty() {
        let url = catalog::http_url(&source.playlist).ok_or(tr("Ongeldige M3U-link"))?;
        let response = io::text(url.as_str(), &[], None).await?;
        let items = playlist::parse(&response, &url);
        return (!items.is_empty())
            .then_some(LiveDownload {
                items,
                categorized: true,
                header: Some(PlaylistHeader {
                    guide: playlist::guide_url(&response, &url),
                }),
            })
            .ok_or_else(|| tr("Geen kanalen gevonden in deze M3U-lijst").to_owned());
    }
    let stream_url = source
        .api("get_live_streams", None)
        .ok_or(tr("Voeg een Xtream-account toe in Instellingen"))?;
    let category_url = source
        .api("get_live_categories", None)
        .ok_or(tr("Ongeldige server-URL"))?;
    let (body, categories) = join!(
        io::CatalogBody::open(stream_url.as_str()),
        json(&category_url, &[], None)
    );
    let mut body = body?;
    let categories = categories.unwrap_or(Value::Null);
    let names = catalog::category_names(&categories);
    let mut parser = JsonArray::default();
    let mut items = Vec::new();
    let mut received = 0;
    let mut work_started = js_sys::Date::now();
    while current()
        && let Some(chunk) = body.next().await?
    {
        for bytes in chunk.chunks(CATALOG_PARSE_SLICE) {
            parser
                .feed(bytes, |row| {
                    let entry = serde_json::from_slice(row).map_err(|_| ())?;
                    received += 1;
                    if let Some(item) = catalog::xtream_live_row(&entry, &names) {
                        items.push(item);
                    }
                    Ok(true)
                })
                .map_err(|_| {
                    tr("De aanbieder gaf geen catalogus terug. Controleer je inloggegevens.")
                })?;
            yield_catalog_work(&mut work_started).await;
            if !current() {
                break;
            }
        }
    }
    if !parser.finished() || (received != 0 && items.is_empty()) {
        return Err(
            tr("De aanbieder gaf geen catalogus terug. Controleer je inloggegevens.").to_owned(),
        );
    }
    let categorized = categories.as_array().is_some_and(|entries| {
        !entries.is_empty() || items.iter().all(|item| item.category_id.is_empty())
    });
    Ok(LiveDownload {
        items,
        categorized,
        header: None,
    })
}

pub async fn vod_categories(source: &Source, kind: Kind) -> Result<Value, String> {
    let category_action = if kind == Kind::Movie {
        "get_vod_categories"
    } else {
        "get_series_categories"
    };
    let url = source
        .api(category_action, None)
        .ok_or(tr("Ongeldige server-URL"))?;
    json(&url, &[], None).await
}

pub struct VodFeed<'a> {
    pub source: &'a Source,
    pub kind: Kind,
    pub categories: &'a HashMap<String, String>,
    pub preview: Option<PreviewCategory<'a>>,
}

pub struct PreviewCategory<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub preferred: bool,
    pub limit: usize,
}

pub(super) const VOD_BATCH_SIZE: usize = 512;
const MAX_BACKDROP_URL_BYTES: usize = 2048;
const CATALOG_PARSE_SLICE: usize = 64 * 1024;
const CATALOG_WORK_SLICE_MS: f64 = 9.;

async fn yield_catalog_work(work_started: &mut f64) {
    let elapsed = js_sys::Date::now() - *work_started;
    if !(0.0..CATALOG_WORK_SLICE_MS).contains(&elapsed) {
        io::delay(0).await;
        *work_started = js_sys::Date::now();
    }
}

pub async fn stream_vod(
    feed: VodFeed<'_>,
    mut publish: impl AsyncFnMut(Vec<Item>) -> bool,
) -> Result<(), io::ResponseError> {
    let action = if feed.kind == Kind::Movie {
        "get_vod_streams"
    } else {
        "get_series"
    };
    let parameter = feed
        .preview
        .as_ref()
        .map(|preview| ("category_id", preview.id));
    let url = feed
        .source
        .api(action, parameter)
        .ok_or_else(|| tr("Ongeldige server-URL").to_owned())?;
    let mut body = io::CatalogBody::open(url.as_str()).await?;
    let mut parser = JsonArray::default();
    let mut batch = Vec::with_capacity(VOD_BATCH_SIZE);
    let mut received = 0;
    let mut usable = 0;
    let mut work_started = js_sys::Date::now();
    while let Some(bytes) = body.next().await.map_err(io::ResponseError::Interrupted)? {
        for bytes in bytes.chunks(CATALOG_PARSE_SLICE) {
            let more = parser
                .feed(bytes, |value| {
                    received += 1;
                    if let Some(item) = vod_item(&feed, value)? {
                        batch.push(item);
                        usable += 1;
                    }
                    Ok(feed
                        .preview
                        .as_ref()
                        .is_none_or(|preview| usable < preview.limit))
                })
                .map_err(|()| tr("De bron gaf geen geldige JSON terug").to_owned())?;
            if !more || (feed.preview.is_none() && batch.len() >= VOD_BATCH_SIZE) {
                let items = std::mem::replace(&mut batch, Vec::with_capacity(VOD_BATCH_SIZE));
                if !publish(items).await || !more {
                    return Ok(());
                }
            }
            yield_catalog_work(&mut work_started).await;
        }
    }
    if !parser.finished() {
        return Err(io::ResponseError::Interrupted(
            tr("De catalogus is onvolledig ontvangen").to_owned(),
        ));
    }
    if feed.preview.is_none() && received != 0 && usable == 0 {
        return Err(tr("De aanbieder gaf geen bruikbare titels terug.")
            .to_owned()
            .into());
    }
    if !batch.is_empty() {
        publish(batch).await;
    }
    Ok(())
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct VodRow {
    is_adult: Value,
    adult: Value,
    stream_id: Field,
    series_id: Field,
    name: Field,
    category_id: Field,
    category_ids: FirstListValue,
    stream_icon: Field,
    cover: Field,
    backdrop_path: FirstListValue,
    genre: GenreField,
    duration: Field,
    duration_secs: Field,
    episode_run_time: Field,
    added: Field,
    views_7d: Field,
    weekly_views: Field,
    collection_id: Field,
    tmdb_collection_id: Field,
    cast: Field,
    director: Field,
    container_extension: Field,
    rating: Field,
    rating_5based: Field,
    imdb_id: Field,
    #[serde(rename = "imdbId")]
    imdb_camel: Field,
    imdb: Field,
    year: Field,
    release_date: Field,
    releasedate: Field,
    #[serde(rename = "releaseDate")]
    release_date_camel: Field,
}

#[derive(Default)]
struct Field(String);

impl<'de> Deserialize<'de> for Field {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Field;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a scalar field")
            }
            fn visit_str<E>(self, v: &str) -> Result<Field, E> {
                Ok(Field(v.trim().to_owned()))
            }
            fn visit_string<E>(self, v: String) -> Result<Field, E> {
                let trimmed = v.trim();
                Ok(Field(if trimmed.len() == v.len() {
                    v
                } else {
                    trimmed.to_owned()
                }))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Field, E> {
                Ok(Field(v.to_string()))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Field, E> {
                Ok(Field(v.to_string()))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Field, E> {
                Ok(Field(v.to_string()))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Field, E> {
                Ok(Field::default())
            }
            fn visit_unit<E>(self) -> Result<Field, E> {
                Ok(Field::default())
            }
            fn visit_none<E>(self) -> Result<Field, E> {
                Ok(Field::default())
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Field, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Field::default())
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Field, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Field::default())
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

impl Field {
    fn bounded(self, bytes: usize) -> String {
        let text = self.text();
        if text.len() <= bytes {
            return text;
        }
        text[..text.floor_char_boundary(bytes)]
            .rsplit_once([',', ';', '|'])
            .map_or_else(String::new, |(complete, _)| complete.to_owned())
    }

    fn text(self) -> String {
        self.0
    }
}

#[derive(Default)]
struct FirstListValue(String);

impl<'de> Deserialize<'de> for FirstListValue {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = FirstListValue;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a list of values")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<FirstListValue, A::Error> {
                while let Some(entry) = seq.next_element::<Field>()? {
                    if !entry.0.is_empty() {
                        while seq.next_element::<IgnoredAny>()?.is_some() {}
                        return Ok(FirstListValue(entry.0));
                    }
                }
                Ok(FirstListValue::default())
            }
            fn visit_str<E>(self, value: &str) -> Result<FirstListValue, E> {
                Ok(FirstListValue(value.trim().to_owned()))
            }
            fn visit_i64<E>(self, _: i64) -> Result<FirstListValue, E> {
                Ok(FirstListValue::default())
            }
            fn visit_u64<E>(self, _: u64) -> Result<FirstListValue, E> {
                Ok(FirstListValue::default())
            }
            fn visit_f64<E>(self, _: f64) -> Result<FirstListValue, E> {
                Ok(FirstListValue::default())
            }
            fn visit_bool<E>(self, _: bool) -> Result<FirstListValue, E> {
                Ok(FirstListValue::default())
            }
            fn visit_unit<E>(self) -> Result<FirstListValue, E> {
                Ok(FirstListValue::default())
            }
            fn visit_none<E>(self) -> Result<FirstListValue, E> {
                Ok(FirstListValue::default())
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<FirstListValue, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(FirstListValue::default())
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

#[derive(Default)]
struct GenreField(Vec<catalog::Genre>);

impl<'de> Deserialize<'de> for GenreField {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = GenreField;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a genre string or array")
            }
            fn visit_str<E>(self, v: &str) -> Result<GenreField, E> {
                let mut genres = Vec::new();
                catalog::Genre::push_from_label(&mut genres, v);
                genres.sort_unstable();
                genres.dedup();
                Ok(GenreField(genres))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<GenreField, A::Error> {
                let mut genres = Vec::new();
                while let Some(entry) = seq.next_element::<Field>()? {
                    if !entry.0.is_empty() {
                        catalog::Genre::push_from_label(&mut genres, &entry.0);
                    }
                }
                genres.sort_unstable();
                genres.dedup();
                Ok(GenreField(genres))
            }
            fn visit_i64<E>(self, _: i64) -> Result<GenreField, E> {
                Ok(GenreField::default())
            }
            fn visit_u64<E>(self, _: u64) -> Result<GenreField, E> {
                Ok(GenreField::default())
            }
            fn visit_f64<E>(self, _: f64) -> Result<GenreField, E> {
                Ok(GenreField::default())
            }
            fn visit_bool<E>(self, _: bool) -> Result<GenreField, E> {
                Ok(GenreField::default())
            }
            fn visit_unit<E>(self) -> Result<GenreField, E> {
                Ok(GenreField::default())
            }
            fn visit_none<E>(self) -> Result<GenreField, E> {
                Ok(GenreField::default())
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<GenreField, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(GenreField::default())
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

fn vod_item(feed: &VodFeed<'_>, bytes: &[u8]) -> Result<Option<Item>, ()> {
    if !bytes.starts_with(b"{") {
        serde_json::from_slice::<IgnoredAny>(bytes).map_err(|_| ())?;
        return Ok(None);
    }
    let row: VodRow = serde_json::from_slice(bytes).map_err(|_| ())?;
    let id = if feed.kind == Kind::Movie {
        row.stream_id
    } else {
        row.series_id
    }
    .text();
    let title = row.name.text();
    if id.is_empty() || title.is_empty() {
        return Ok(None);
    }
    let mut category_id = row.category_id.text();
    if category_id.is_empty() {
        category_id = row.category_ids.0;
    }
    let category = if let Some(preview) = &feed.preview {
        if !category_id.is_empty() && category_id != preview.id {
            return Ok(None);
        }
        preview.label.to_owned()
    } else {
        feed.categories
            .get(&category_id)
            .cloned()
            .unwrap_or_default()
    };
    let release_date = crate::movie_discovery::release_metadata([
        row.release_date.text(),
        row.releasedate.text(),
        row.release_date_camel.text(),
    ]);
    let mut year = row.year.text();
    if year.is_empty() {
        year = release_date.clone();
    }
    let item = Item {
        kind: feed.kind,
        adult: catalog::adult_flag(&row.is_adult) || catalog::adult_flag(&row.adult),
        id,
        title,
        category,
        genres: row.genre.0,
        added_at: catalog::added_timestamp(&row.added.0),
        weekly_views: row
            .views_7d
            .0
            .parse()
            .or_else(|_| row.weekly_views.0.parse())
            .unwrap_or_default(),
        collection_id: row
            .collection_id
            .0
            .parse()
            .or_else(|_| row.tmdb_collection_id.0.parse())
            .unwrap_or_default(),
        duration: if feed.kind == Kind::Series && !row.episode_run_time.0.is_empty() {
            row.episode_run_time.bounded(20)
        } else if !row.duration.0.is_empty() {
            row.duration.bounded(20)
        } else if let Ok(seconds) = row.duration_secs.0.parse::<u32>() {
            seconds.div_ceil(60).to_string()
        } else {
            String::new()
        },
        cast: row.cast.bounded(96),
        director: row.director.bounded(64),
        poster: row.stream_icon.text(),
        poster_fallback: row.cover.text(),
        backdrop: if row.backdrop_path.0.len() <= MAX_BACKDROP_URL_BYTES {
            row.backdrop_path.0
        } else {
            String::new()
        },
        extension: row.container_extension.text(),
        rating: catalog::rating_from_fields(&row.rating.text(), &row.rating_5based.text()),
        imdb: catalog::imdb_id([row.imdb_id.text(), row.imdb.text(), row.imdb_camel.text()]),
        year,
        release_date,
        ..Item::default()
    };
    Ok((!feed
        .preview
        .as_ref()
        .is_some_and(|preview| preview.preferred)
        || catalog::english_content(&item))
    .then_some(item))
}

pub async fn episodes(
    source: &Source,
    item: &mut Item,
) -> Result<(Vec<Item>, HashMap<u32, String>), String> {
    let url = episodes_url(source, item)?;
    let response = io::series_metadata(url.as_str()).await?;
    let details = decode_json(&response)?;
    drop(response);
    let season_overviews = catalog::merge_series_details(item, &details);
    Ok((
        catalog::xtream_episodes(source, item, &details),
        season_overviews,
    ))
}

pub(super) async fn check_episodes(source: &Source, item: &Item) -> Result<Vec<Item>, String> {
    let url = episodes_url(source, item)?;
    let body = io::series_metadata(url.as_str()).await?;
    let metadata: Value = serde_json::from_str(&body).map_err(|_| tr("Ongeldig antwoord"))?;
    if !metadata.get("episodes").is_some_and(Value::is_object) {
        return Err(tr("Ongeldig antwoord").to_owned());
    }
    Ok(catalog::xtream_episode_rows(&metadata)
        .filter_map(|(season, row)| {
            let id = catalog::field(row, "id");
            let episode = catalog::field(row, "episode_num").parse().ok()?;
            (!id.is_empty() && episode != 0).then_some(Item {
                id,
                kind: Kind::Episode,
                season,
                episode,
                ..Item::default()
            })
        })
        .collect())
}

fn episodes_url(source: &Source, item: &Item) -> Result<Url, String> {
    source
        .api("get_series_info", Some(("series_id", &item.id)))
        .ok_or_else(|| tr("Selecteer een Xtream-account").to_owned())
}

pub async fn movie(source: &Source, item: &mut Item) -> Result<(), String> {
    let url = source
        .api("get_vod_info", Some(("vod_id", &item.id)))
        .ok_or(tr("Selecteer een Xtream-account"))?;
    let response = io::series_metadata(url.as_str()).await?;
    let payload = decode_json(&response)?;
    drop(response);
    catalog::merge_movie_details(item, &payload);
    Ok(())
}

pub async fn short_epg(source: &Source, stream_id: &str) -> Option<Vec<guide::Programme>> {
    let mut url = source.api("get_short_epg", Some(("stream_id", stream_id)))?;
    url.query_pairs_mut().append_pair("limit", "2");
    let mut body = io::CatalogBody::open(url.as_str()).await.ok()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = body.next().await.ok()? {
        if bytes.len() + chunk.len() > 128 * 1024 {
            return None;
        }
        bytes.extend(chunk);
    }
    let response: Value = serde_json::from_slice(&bytes).ok()?;
    let now = io::now();
    let window = web_sys::window()?;
    let mut programmes: Vec<_> = response["epg_listings"]
        .as_array()?
        .iter()
        .filter_map(|listing| {
            let start_unix = catalog::field(listing, "start_timestamp").parse().ok()?;
            let stop_unix = catalog::field(listing, "stop_timestamp").parse().ok()?;
            if start_unix >= stop_unix || stop_unix <= now {
                return None;
            }
            let raw = catalog::field(listing, "title");
            let title = window
                .atob(&raw)
                .ok()
                .and_then(|decoded| {
                    String::from_utf8(decoded.chars().map(|ch| ch as u8).collect()).ok()
                })
                .filter(|decoded| {
                    !decoded.trim().is_empty() && !decoded.chars().any(char::is_control)
                })
                .unwrap_or(raw);
            if title.is_empty() {
                return None;
            }
            Some(guide::Programme {
                channel: catalog::field(listing, "channel_id"),
                catchup_id: String::new(),
                start: String::new(),
                stop: String::new(),
                category: listing["category"]
                    .as_str()
                    .map(String::from)
                    .into_iter()
                    .collect(),
                title: vec![title],
                description: Vec::new(),
                start_unix,
                stop_unix,
            })
        })
        .collect();
    programmes.sort_by_key(|programme| programme.start_unix);
    Some(programmes)
}

pub const GUIDE_DAYS: i64 = 7;

pub(super) async fn guide(
    source: &Source,
    header: Option<PlaylistHeader>,
) -> Result<Vec<guide::Programme>, String> {
    let url = if source.playlist.trim().is_empty() || !source.guide.trim().is_empty() {
        source
            .guide_url()
            .ok_or(tr("Stel een XMLTV-link in om de gids te laden"))?
    } else {
        header
            .and_then(|header| header.guide)
            .ok_or(tr("De M3U-lijst bevat geen XMLTV-link"))?
    };
    let response = io::guide_text(url.as_str()).await?;
    let now = io::now();
    guide::parse(
        &response,
        now - GUIDE_DAYS * 86_400,
        now + GUIDE_DAYS * 86_400,
    )
    .map_err(|_| tr("Dit bestand is geen geldige XMLTV-gids").to_owned())
}

pub async fn archive_urls(
    source: &Source,
    item: &Item,
    programme: &guide::Programme,
) -> Result<(Url, Option<Url>), String> {
    let unavailable = tr("Dit programma is niet beschikbaar om terug te kijken.");
    let now = io::now();
    let archive = item
        .archive
        .as_ref()
        .filter(|archive| archive.available(programme.start_unix, programme.stop_unix, now))
        .ok_or(unavailable)?;
    if matches!(archive, catalog::Archive::Template { .. }) {
        return archive
            .template_url(item, programme, now)
            .map(|url| (url, None))
            .ok_or_else(|| unavailable.to_owned());
    }
    let lookup = source
        .api("get_simple_data_table", Some(("stream_id", &item.id)))
        .ok_or(unavailable)?;
    let listings = json(&lookup, &[], None).await.unwrap_or_default();
    let start = programme.start_unix;
    let matched = listings["epg_listings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let timestamp = catalog::field(entry, "start_timestamp")
                .parse::<i64>()
                .ok()?;
            let difference = timestamp.abs_diff(start);
            (difference <= 60).then_some((difference, entry))
        })
        .min_by_key(|(difference, _)| *difference)
        .map(|(_, entry)| entry);
    if matched.is_some_and(|entry| {
        entry["has_archive"].as_bool() == Some(false)
            || matches!(catalog::field(entry, "has_archive").as_str(), "0" | "false")
    }) {
        return Err(unavailable.to_owned());
    }
    let wall_time = matched.and_then(|entry| provider_time(&catalog::field(entry, "start")));
    let wall_time = if let Some(time) = wall_time {
        time
    } else {
        let account = source.api("", None).ok_or(unavailable)?;
        let details = json(&account, &[], None).await.unwrap_or_default();
        let clock = &details["server_info"];
        let offset = provider_time(&catalog::field(clock, "time_now"))
            .and_then(|wall_now| {
                let timestamp = catalog::field(clock, "timestamp_now").parse::<i64>().ok()?;
                Some((wall_now.and_utc().timestamp() - timestamp).clamp(-86_400, 86_400))
            })
            .unwrap_or(0);
        chrono::DateTime::from_timestamp(start.saturating_add(offset), 0)
            .ok_or(unavailable)?
            .naive_utc()
    };
    let wall_time = wall_time.format("%Y-%m-%d:%H-%M").to_string();
    let minutes = (programme.stop_unix - start + 59) / 60;
    let first = source
        .archive_url(&item.id, &wall_time, minutes, "m3u8")
        .ok_or(unavailable)?;
    let alternate = source.archive_url(&item.id, &wall_time, minutes, "ts");
    Ok((first, alternate))
}

fn provider_time(value: &str) -> Option<chrono::NaiveDateTime> {
    chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S").ok()
}

fn os_headers(key: &str) -> [(&str, &str); 4] {
    [
        ("Api-Key", key),
        ("Content-Type", "application/json"),
        ("Accept", "application/json"),
        (
            "User-Agent",
            concat!("webos-iptv-rs v", env!("CARGO_PKG_VERSION")),
        ),
    ]
}

pub(super) struct SubtitleMatches {
    pub results: Vec<Subtitle>,
    pub checked_opensubtitles: bool,
    pub error: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) enum SubtitleLookup<'a> {
    Browse,
    BestMatch { video: Option<&'a str> },
    Language(SubtitleLanguage),
}

impl SubtitleLookup<'_> {
    fn target(self) -> Option<SubtitleLanguage> {
        match self {
            Self::Browse => None,
            Self::BestMatch { .. } => Some(SubtitleLanguage::EnglishCc),
            Self::Language(language) => Some(language),
        }
    }
}

thread_local! {
    static OPENSUBTITLES_RETRY_AT: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

fn opensubtitles_paused() -> bool {
    OPENSUBTITLES_RETRY_AT.get() > io::now()
}

pub(super) fn opensubtitles_unavailable() -> &'static str {
    tr("OpenSubtitles staat tijdelijk geen downloads toe.")
}

pub async fn find_subtitles(
    item: &Item,
    os_key: &str,
    subdl_key: &str,
    lookup: SubtitleLookup<'_>,
) -> Result<SubtitleMatches, String> {
    let target = lookup.target();
    let mut results = Vec::new();
    let mut error = None;
    if !subdl_key.is_empty() {
        match find_subdl_with_title_fallback(item, subdl_key, target).await {
            Ok(matches) => results = matches,
            Err(reason) => error = Some(format!("SubDL: {reason}")),
        }
    }
    let [english, dutch] = subtitles::shortlist(item, &results);
    let fallback_lookup = match (target, english.is_none(), dutch.is_none()) {
        (None, true, true) => Some(SubtitleLookup::Browse),
        (None, true, false) => Some(SubtitleLookup::Language(SubtitleLanguage::EnglishCc)),
        (None, false, true) => Some(SubtitleLookup::Language(SubtitleLanguage::Dutch)),
        (Some(SubtitleLanguage::EnglishCc), true, _) | (Some(SubtitleLanguage::Dutch), _, true) => {
            Some(lookup)
        }
        _ => None,
    };
    let checked_opensubtitles = !os_key.is_empty() && fallback_lookup.is_some();
    if let Some(fallback_lookup) = fallback_lookup.filter(|_| checked_opensubtitles) {
        match find_opensubtitles(item, os_key, fallback_lookup).await {
            Ok(matches) => results.extend(matches),
            Err(reason) if results.is_empty() => error = Some(reason),
            Err(_) => {}
        }
    }
    results.retain(|entry| {
        SubtitleLanguage::ALL
            .into_iter()
            .any(|language| language.matches(entry.language, entry.cc))
    });
    if subdl_key.is_empty() && os_key.is_empty() {
        return Err(tr("Voeg een API-sleutel toe bij Instellingen").to_owned());
    }
    subtitles::rank(item, &mut results);
    Ok(SubtitleMatches {
        results,
        checked_opensubtitles,
        error,
    })
}

pub(super) async fn find_opensubtitles(
    item: &Item,
    api_key: &str,
    lookup: SubtitleLookup<'_>,
) -> Result<Vec<Subtitle>, String> {
    if opensubtitles_paused() {
        return Err(opensubtitles_unavailable().to_owned());
    }
    if let SubtitleLookup::BestMatch { video: Some(url) } = lookup
        && let Some(hash) = io::movie_hash(url).await
        && let Ok(bytes) =
            subtitle_json_bytes(&subtitles::search_hash(&hash), &os_headers(api_key), None).await
        && let Some(mut results) = subtitles::read_opensubtitles_bytes(&bytes, item, true)
    {
        results.retain(|entry| entry.is_english_cc() && subtitles::automatic_match(item, entry));
        if !results.is_empty() {
            subtitles::rank(item, &mut results);
            return Ok(results);
        }
    }
    find_title_matches(
        item,
        api_key,
        lookup.target(),
        SubtitleProvider::OpenSubtitles,
    )
    .await
}

pub(super) async fn find_subdl_with_title_fallback(
    item: &Item,
    api_key: &str,
    target: Option<SubtitleLanguage>,
) -> Result<Vec<Subtitle>, String> {
    find_title_matches(item, api_key, target, SubtitleProvider::SubDl).await
}

#[derive(Clone, Copy)]
pub(super) enum SubtitleProvider {
    SubDl,
    OpenSubtitles,
}

async fn find_title_matches(
    item: &Item,
    api_key: &str,
    target: Option<SubtitleLanguage>,
    provider: SubtitleProvider,
) -> Result<Vec<Subtitle>, String> {
    let queries = crate::imdb::with_index(|index| subtitles::lookup::queries(item, index));
    let subdl = matches!(provider, SubtitleProvider::SubDl);
    // Keep only a successful query preference in a bounded set of encrypted slots.
    let mut hash = crate::stable_hash::StableHasher::new();
    hash.write_u8(subdl.into());
    for name in [
        &item.id,
        &item.title,
        &item.year,
        &item.release_date,
        &item.imdb,
        &queries[0].imdb,
    ] {
        hash.write_text(name);
    }
    let key = hash.finish();
    let slot = format!("iptv-rs.subtitle-route-v1:{:02x}", key & 63);
    let remember = item.kind == Kind::Movie && queries.len() == 2;
    let prefer_second = remember
        && vault::load::<(u64, i64)>(&slot)
            .ok()
            .flatten()
            .is_some_and(|(saved, until)| saved == key && until > io::now());
    let order = if prefer_second { [1, 0] } else { [0, 1] };
    for position in order.into_iter().take(queries.len()) {
        let query = &queries[position];
        let key_param = subdl.then_some(api_key);
        let url = target.map_or_else(
            || subtitles::search_url(query, key_param, ""),
            |language| subtitles::language_search_url(query, key_param, language),
        );
        let mut matches = if subdl {
            let bytes = subtitle_json_bytes(&url, &[], None).await?;
            match subtitles::read_subdl_bytes(&bytes, query)
                .ok_or_else(|| tr("Ongeldig antwoord").to_owned())?
            {
                subtitles::SubDlParsed::Ok(matches) => matches,
                subtitles::SubDlParsed::NotFound => continue,
                subtitles::SubDlParsed::Rejected => {
                    return Err(tr("SubDL accepteerde de aanvraag niet").to_owned());
                }
            }
        } else {
            let bytes = subtitle_json_bytes(&url, &os_headers(api_key), None)
                .await
                .map_err(|error| format!("OpenSubtitles: {}", String::from(error)))?;
            // A title fallback must still reject a different movie ID in the response.
            let expected = if queries[0].imdb.is_empty() {
                query
            } else {
                &queries[0]
            };
            subtitles::read_opensubtitles_bytes(&bytes, expected, false)
                .ok_or_else(|| format!("OpenSubtitles: {}", tr("Ongeldig antwoord")))?
        };
        if let Some(language) = target {
            matches.retain(|entry| language.matches(entry.language, entry.cc));
            subtitles::rank(item, &mut matches);
        } else {
            subtitles::rank_versions(item, &mut matches);
        }
        if !matches.is_empty() {
            if remember && position == 1 && !prefer_second {
                io::save_private(&slot, &(key, io::now() + 7 * 86400));
            } else if position == 0 && prefer_second {
                io::remove(&slot);
            }
            return Ok(matches);
        }
    }
    Ok(Vec::new())
}

async fn subtitle_json_bytes(
    url: &Url,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Result<Vec<u8>, io::ResponseError> {
    io::subtitle_bytes(url.as_str(), headers, body, 1_536 * 1024).await
}

pub(super) enum SubtitleFileError {
    OpenSubtitlesUnavailable,
    Other(String),
}

impl From<&str> for SubtitleFileError {
    fn from(error: &str) -> Self {
        Self::Other(error.to_owned())
    }
}

impl From<io::ResponseError> for SubtitleFileError {
    fn from(error: io::ResponseError) -> Self {
        Self::Other(error.into())
    }
}

pub async fn subtitle_file(subtitle: &Subtitle, os_key: &str) -> Result<String, SubtitleFileError> {
    let url = match &subtitle.download {
        Download::SubDl(url) | Download::Sidecar(url) => url.clone(),
        Download::OpenSubtitles(id) => {
            if opensubtitles_paused() {
                return Err(SubtitleFileError::OpenSubtitlesUnavailable);
            }
            let endpoint = Url::parse("https://api.opensubtitles.com/api/v1/download")
                .expect("constant provider URL");
            let id: u32 = id.parse().map_err(|_| tr("Ongeldig ondertitel-ID"))?;
            let payload = json!({"file_id": id}).to_string();
            let bytes =
                match subtitle_json_bytes(&endpoint, &os_headers(os_key), Some(&payload)).await {
                    Err(io::ResponseError::Http(406)) => {
                        OPENSUBTITLES_RETRY_AT.set(io::now() + 30 * 60);
                        return Err(SubtitleFileError::OpenSubtitlesUnavailable);
                    }
                    response => response?,
                };
            let raw_link = subtitles::opensubtitles_download_link_bytes(&bytes)
                .ok_or(tr("Ongeldig antwoord"))?;
            let url = catalog::http_url(&raw_link).ok_or(tr("Geen downloadlink ontvangen"))?;
            if url.scheme() != "https" {
                return Err(tr("De ondertitelbron geeft geen beveiligde downloadlink").into());
            }
            url
        }
    };
    Ok(io::subtitle_text(url.as_str(), &[], None, 512 * 1024).await?)
}
