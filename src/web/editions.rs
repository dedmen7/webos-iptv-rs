use super::{App, Shared, io, sources, vod};
use crate::{
    catalog::{Item, Kind, Source, fold},
    editions::{Selection, name, same, same_episode, select},
    matroska::versions::Media,
    stable_hash::StableHasher,
};
use futures::future::{AbortHandle, Abortable};
use std::hash::Hasher;
use wasm_bindgen_futures::spawn_local;

#[derive(Default)]
pub(super) struct State {
    job: Option<AbortHandle>,
    pub ready: Option<Selection>,
    recent: Vec<Selection>,
}

impl State {
    pub fn trim(&mut self) {
        self.recent.clear();
    }
    pub fn cancel(&mut self) {
        if let Some(task) = self.job.take() {
            task.abort()
        }
    }
}

// The app canvas can be 1080p on a UHD TV. Use the native video dimensions.
fn video_width() -> u32 {
    thread_local! {
        static WIDTH: u32 = web_sys::window().and_then(|window| {
            ["webOSSystem", "PalmSystem"].iter().find_map(|name| {
                let system = js_sys::Reflect::get(&window, &(*name).into()).ok()?;
                let info = js_sys::Reflect::get(&system, &"deviceInfo".into()).ok()?;
                let data = if let Some(json) = info.as_string() {
                    js_sys::JSON::parse(&json).ok()?
                } else {
                    info
                };
                let width = js_sys::Reflect::get(&data, &"screenWidth".into()).ok()?;
                let pixels = width.as_f64().or_else(|| width.as_string()?.parse().ok())?;
                (1280.0..=8192.0).contains(&pixels).then_some(pixels as u32)
            })
        }).unwrap_or(u32::MAX);
    }
    WIDTH.with(|pixels| *pixels)
}

fn identity(state: &App, item: &Item) -> String {
    let mut hash = StableHasher::new();
    for field in [
        state.watch_source().as_ref(),
        &item.key(),
        &item.series_id,
        &item.title,
        &item.series_title,
    ] {
        hash.write_text(field);
    }
    hash.write_u32(item.season);
    hash.write_u32(item.episode);
    hash.write_u8(state.settings.alternate_audio.into());
    hash.write_u32(video_width());
    format!("{:016x}", hash.finish())
}
fn slot(key: &str) -> String {
    format!("presentation-v6:{}", &key[..1])
}

fn marker(key: &str) -> String {
    format!("iptv-rs.presentation-active:{}", &key[..1])
}

// A process restart cannot run the normal fallback. Skip that combination until its cache expires.
pub(super) fn begin_pair(state: &App, item: &Item) -> bool {
    let key = identity(state, item);
    let slot = marker(&key);
    let Ok(last) = super::vault::load::<(String, i64)>(&slot) else {
        return false;
    };
    if last.is_some_and(|(previous, until)| previous == key && until > io::now()) {
        return false;
    }
    io::save_private(&slot, &(key, io::now() + LIFETIME_SECS))
}

pub(super) fn finish_pair(state: &App, item: &Item) {
    io::remove(&marker(&identity(state, item)));
}

pub(super) fn allowed(state: &App, item: &Item) -> bool {
    let source = &state.settings.source;
    !state.family.locked
        && !state.settings.source.server.is_empty()
        && matches!(item.kind, Kind::Movie | Kind::Episode)
        && !item.id.is_empty()
        && item.id.bytes().all(|c| c.is_ascii_digit())
        && !crate::audience::restricted(item)
        && item.playback_url(source).is_some_and(|url| {
            url.path().to_ascii_lowercase().ends_with(".mkv")
                && source.playback(item.kind, &item.id, "mkv").as_ref() == Some(&url)
        })
}

pub(super) fn cached(state: &App, item: &Item) -> Option<Selection> {
    if !allowed(state, item) {
        return None;
    }
    let key = identity(state, item);
    state
        .editions
        .ready
        .iter()
        .chain(&state.editions.recent)
        .find(|c| c.until > io::now() && c.key == key)
        .cloned()
}

const LIFETIME_SECS: i64 = 12 * 3600;
const RECOVERY: &str = "iptv-rs.presentation-recovery";
const RECOVERY_SECS: i64 = 120;
const HEALTH: &str = "iptv-rs.quality.v1";
const EXPIRE: i64 = 12 * 3600;
#[derive(serde::Serialize, serde::Deserialize)]
struct Report {
    key: String,
    id: String,
    format: String,
    failed: bool,
    at: i64,
}

fn history() -> Vec<Report> {
    let mut list = super::vault::load::<Vec<Report>>(HEALTH)
        .ok()
        .flatten()
        .unwrap_or_default();
    let now = io::now();
    list.retain(|r| (0..EXPIRE).contains(&now.saturating_sub(r.at)));
    list
}
fn record(state: &App, failed: bool) {
    let Some(play) = &state.playback else { return };
    if play.audio.format.is_empty() || state.family.locked || state.settings.alternate_audio {
        return;
    }
    let mut list = history();
    let key = identity(state, &play.item);
    let id = play.audio.edition.as_ref().unwrap_or(&play.item.id);
    list.retain(|r| r.key != key || r.id != *id);
    list.push(Report {
        key,
        id: id.clone(),
        format: play.audio.format.clone(),
        failed,
        at: io::now(),
    });
    list.drain(..list.len().saturating_sub(48));
    io::save_private(HEALTH, &list);
}
pub(super) fn failure(state: &App) {
    record(state, true)
}
pub(super) fn stable(state: &App) {
    record(state, false)
}

pub(super) fn remember_recovery(state: &App, item: &Item, id: &str) {
    io::save_private(
        RECOVERY,
        &(identity(state, item), id, io::now() + RECOVERY_SECS),
    );
}

pub(super) fn prefer_recovery(choice: &mut Selection) {
    if choice.backups.is_empty() {
        return;
    }
    let list = history();
    let priority = |id: &str, format: &str| {
        let exact = list
            .iter()
            .find(|r| r.key == choice.key && r.id == id && r.format == format);
        let failures = list
            .iter()
            .filter(|r| r.format == format && r.failed && r.key != choice.key)
            .map(|r| &r.key)
            .collect::<std::collections::HashSet<_>>();
        let proven = list.iter().any(|r| r.format == format && !r.failed);
        if exact.is_some_and(|r| r.failed) {
            3
        } else if exact.is_some() {
            0
        } else if failures.len() >= 2 && !proven && !format.is_empty() {
            2
        } else {
            1
        }
    };
    let best = std::iter::once((&choice.picture, &choice.format))
        .chain(choice.backups.iter().map(|b| (&b.id, &b.format)))
        .min_by_key(|(id, format)| priority(id, format))
        .map(|(id, _)| id.clone());
    if let Some(id) = best {
        choice.prefer(&id);
    }

    if let Ok(Some((key, id, until))) = super::vault::load::<(String, String, i64)>(RECOVERY)
        && choice.key == key
        && !list.iter().any(|r| r.key == key && r.id == id && r.failed)
        && (1..=RECOVERY_SECS).contains(&(until.saturating_sub(io::now())))
    {
        choice.prefer(&id);
    }
}

const LATEST: &str = "iptv-rs.presentation-recent";

fn remember(state: &mut State, choice: Selection) {
    let mut keys = vec![choice.key.clone()];
    if let Some(old) = state.ready.replace(choice) {
        state.recent.insert(0, old)
    }
    state.recent.retain(|entry| {
        if entry.until <= io::now() || keys.contains(&entry.key) {
            return false;
        }
        keys.push(entry.key.clone());
        true
    });
    state.recent.truncate(3);
    keys.truncate(4);
    io::save_private(LATEST, &keys);
}

pub(super) fn restore(app: &Shared) {
    let app = app.clone();
    spawn_local(async move {
        let keys = super::vault::load::<Vec<String>>(LATEST)
            .ok()
            .flatten()
            .unwrap_or_default();
        for key in keys.into_iter().take(4) {
            if key.len() != 16 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
                continue;
            }
            if let Some(entry) =
                io::read_recent::<Selection>(&slot(&key), io::CATALOG_FRESH_MS).await
                && entry.value.until > io::now()
                && entry.value.key == key
            {
                let mut state = app.borrow_mut();
                if state.editions.recent.len() < 4 {
                    state.editions.recent.push(entry.value)
                }
            }
        }
    })
}

pub(super) fn forget_pair(state: &mut App) {
    let Some(play) = &state.playback else { return };
    let key = identity(state, &play.item);
    let list = &mut state.editions;
    for choice in list.ready.iter_mut().chain(&mut list.recent) {
        if choice.key == key {
            choice.pair = None
        }
    }
}

fn active(app: &Shared, version: u64) -> bool {
    let state = app.borrow();
    state.playback.is_none()
        && !state.document.hidden()
        && !state.family.locked
        && state.viewer_screen.is_none()
        && state.detail.as_ref().is_some_and(|d| d.version == version)
}

fn add(list: &mut Vec<Item>, base: &Item, other: &Item) {
    if list.len() < 6
        && !list.iter().any(|i| i.id == other.id)
        && !crate::audience::broadcast(other)
        && same(base, other)
        && (base.kind == Kind::Series || other.extension.eq_ignore_ascii_case("mkv"))
    {
        list.push(other.clone());
    }
}

async fn candidates(app: &Shared, version: u64, base: &Item) -> Vec<Item> {
    let mut list = Vec::new();
    let label = name(base);
    let Some(token) = label.split_whitespace().max_by_key(|s| s.len()) else {
        return list;
    };
    let (key, partial) = {
        let state = app.borrow();
        let catalog = state.model.get(&base.kind);
        if let Some(c) = catalog {
            for (i, item) in c.items.iter().enumerate() {
                if c.folded_title(i).contains(token) {
                    add(&mut list, base, item)
                }
                if list.len() == 6 {
                    break;
                }
            }
        }
        (
            state.catalog_key(base.kind),
            catalog.is_none_or(|c| c.english_subset),
        )
    };
    if partial
        && list.len() < 6
        && let Some(cache) = io::read_recent::<vod::CacheIndex>(
            &format!("{key}:batch-index"),
            io::CATALOG_RETENTION_MS,
        )
        .await
    {
        // Keep the encrypted batch window small on low-memory TVs.
        for n in (0..cache.value.batches).step_by(2) {
            if !active(app, version) || list.len() == 6 {
                break;
            }
            let keys =
                (n..(n + 2).min(cache.value.batches)).map(|i| cache.value.batch_key(&key, i));
            let Some(group) = io::cached_raw_group(keys).await else {
                break;
            };
            for raw in futures::future::join_all(group).await.into_iter().flatten() {
                if !active(app, version) {
                    return Vec::new();
                }
                let possible = !token.is_ascii() || raw.to_ascii_lowercase().contains(token);
                if possible
                    && let Some(entry) =
                        io::decode_recent::<Vec<Item>>(&raw, io::CATALOG_RETENTION_MS)
                {
                    for other in entry.value {
                        if fold(&other.title).contains(token) {
                            add(&mut list, base, &other)
                        }
                    }
                }
            }
        }
    }
    list
}

async fn probe(source: &Source, item: &Item, compare_timing: bool) -> Option<Media> {
    let url = source.playback(item.kind, &item.id, "mkv")?;
    let (size, header) = io::version_range(url.as_str(), 0, 65535).await?;
    let mut media = Media::parse(&header, size)?;
    if compare_timing
        && let Some((start, end)) = media.range()
        && let Some((size, index)) = io::version_range(url.as_str(), start, end).await
        && size.is_none_or(|n| n == media.map.size)
    {
        media.index(&index);
    }
    Some(media)
}

async fn discover(
    app: &Shared,
    version: u64,
    base: Item,
    item: Item,
    key: String,
) -> Option<Selection> {
    let source = app.borrow().settings.source.clone();
    let compare_timing = app.borrow().settings.alternate_audio;
    let others = candidates(app, version, &base).await;
    if others.is_empty() || !active(app, version) {
        return None;
    }
    let original = if let Some(media) = probe(&source, &item, compare_timing).await {
        media
    } else {
        io::delay(250).await;
        if !active(app, version) {
            return None;
        }
        probe(&source, &item, compare_timing).await?
    };
    // Play can cancel discovery while the alternative editions are still being checked.
    if active(app, version)
        && let Some(url) = source.playback(item.kind, &item.id, "mkv")
    {
        io::remember_audio_header(url.as_str(), &original);
    }
    let mut options = vec![(item.id.clone(), original)];
    let mut lifetime = LIFETIME_SECS;
    for mut alternative in others {
        if !active(app, version) {
            return None;
        }
        if item.kind == Kind::Episode {
            let Ok((episodes, _)) = sources::episodes(&source, &mut alternative).await else {
                continue;
            };
            if crate::audience::restricted(&alternative) {
                continue;
            }
            let Some(found) = episodes
                .into_iter()
                .find(|other| same_episode(&item, other))
            else {
                continue;
            };
            alternative = found;
        }
        let eligible = active(app, version) && allowed(&app.borrow(), &alternative);
        if eligible {
            if let Some(media) = probe(&source, &alternative, compare_timing).await {
                options.push((alternative.id, media));
            } else {
                lifetime = 600;
            }
        }
    }
    if options.len() == 1 {
        return None;
    }
    let choice = select(key, &options, io::now() + lifetime, video_width())?;
    if choice.picture != item.id
        && active(app, version)
        && let Some((id, media)) = options.iter().find(|(id, _)| id == &choice.picture)
        && let Some(url) = source.playback(item.kind, id, "mkv")
    {
        io::remember_audio_header(url.as_str(), media);
    }
    Some(choice)
}

pub(super) fn queue(app: &Shared, episode: Option<String>) {
    let (base, item, key, version, reg) = {
        let mut state = app.borrow_mut();
        if state.playback.is_some() || state.family.locked {
            return;
        }
        let Some(detail) = state.detail.as_ref() else {
            return;
        };
        let item = match detail.item.kind {
            Kind::Movie => &detail.item,
            Kind::Series => {
                let Some(target) = episode
                    .and_then(|id| detail.episodes.iter().find(|e| e.id == id))
                    .or_else(|| {
                        state
                            .series_target(&detail.item, &detail.episodes)
                            .map(|p| p.0)
                    })
                    .or_else(|| detail.episodes.first())
                else {
                    return;
                };
                target
            }
            _ => return,
        };
        if !allowed(&state, item) || cached(&state, item).is_some() {
            return;
        }
        let (base, item, key, version) = (
            detail.item.clone(),
            item.clone(),
            identity(&state, item),
            detail.version,
        );
        state.editions.cancel();
        let (abort, reg) = AbortHandle::new_pair();
        state.editions.job = Some(abort);
        (base, item, key, version, reg)
    };
    let app = app.clone();
    spawn_local(async move {
        let task = async {
            let slot = slot(&key);
            if let Some(entry) = io::read_recent::<Selection>(&slot, io::CATALOG_FRESH_MS).await
                && entry.value.key == key
                && entry.value.until > io::now()
                && active(&app, version)
            {
                remember(&mut app.borrow_mut().editions, entry.value);
                return;
            }
            io::delay(260).await;
            if active(&app, version)
                && let Some(choice) = discover(&app, version, base, item, key).await
                && active(&app, version)
            {
                remember(&mut app.borrow_mut().editions, choice.clone());
                io::put(&slot, &choice).await;
            }
        };
        let _ = Abortable::new(task, reg).await;
    });
}
