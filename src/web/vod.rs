use super::i18n::tr;
use super::{App, Catalog, Kind, Shared, io, maybe_render, sources};
use crate::catalog::{self, Item, Source};
use futures::{FutureExt, StreamExt, channel::oneshot, future, stream::FuturesOrdered};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, rc::Rc};

const CATALOG_RETRY_MS: i32 = 650;
const PREVIEW_CATEGORY_ATTEMPTS: usize = 3;
const UPDATE_INTERVAL_MS: f64 = 160.;
const CACHE_READ_GROUP: usize = 6;
const TV_CACHE_READ_GROUP: usize = 2;
const CACHE_WORK_SLICE_MS: f64 = 12.;
const WARM_CATALOG_BUDGET: usize = 112 * 1024 * 1024;
const TV_WARM_CATALOG_BUDGET: usize = 36 * 1024 * 1024;
const MAX_RESERVED_TITLES: usize = 128 * 1024;

pub(super) fn forget(state: &mut App, kind: Kind) {
    state.model.remove(&kind);
    state.catalog_previews.remove(&kind);
    state.vod_partial.remove(&kind);
    state
        .recommendations
        .get_mut()
        .retain(|(_, cached_kind), _| *cached_kind != kind);
}

pub(super) fn trim(state: &mut App, active: Option<Kind>) {
    let now = js_sys::Date::now();
    let bytes = |kind| {
        state
            .model
            .get(&kind)
            .or_else(|| state.vod_partial.get(&kind))
            .map_or(0, Catalog::vod_bytes)
    };
    let budget = if super::timing::native_webos() {
        TV_WARM_CATALOG_BUDGET
    } else {
        WARM_CATALOG_BUDGET
    };
    let fits = bytes(Kind::Movie).saturating_add(bytes(Kind::Series)) <= budget;
    let searching = state
        .global_search
        .as_ref()
        .is_some_and(|search| search.has_query());
    let keep_warm = active.is_some() || searching || state.family.locked;
    for kind in [Kind::Movie, Kind::Series] {
        if state.pending.contains(&kind) {
            continue;
        }
        let requested = Some(kind) == active;
        if requested && (state.view.kind() == active || !state.model.contains_key(&kind)) {
            continue;
        }
        let reusable = state.model.get(&kind).is_some_and(|catalog| {
            catalog.vod_fresh_until > now && (!catalog.english_subset || state.settings.english_vod)
        });
        if searching && fits && state.failures.contains_key(&kind) {
            continue;
        }
        if !keep_warm || !reusable || (!requested && !fits) {
            forget(state, kind);
        }
    }
}

fn trim_while_browsing(state: &mut App) {
    if state.global_search.is_none()
        && let Some(kind @ (Kind::Movie | Kind::Series)) = state.view.kind()
        && state.playback.is_none()
    {
        trim(state, Some(kind));
    }
}

pub struct Load {
    pub source: Source,
    pub key: String,
    pub kind: Kind,
    pub revision: u64,
    pub preference: bool,
    pub show_sports: bool,
    pub refresh: bool,
    pub needs_preview: bool,
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct CacheIndex {
    generation: String,
    pub(super) batches: usize,
    // Older counts include ambiguous title prefixes and have no sports visibility information.
    #[serde(default, rename = "counts_v2")]
    counts: Vec<BatchCounts>,
}

#[derive(Deserialize, Serialize)]
struct BatchCounts {
    total: usize,
    english: usize,
    english_without_sports: bool,
}

impl BatchCounts {
    fn from_items(items: &[Item]) -> Self {
        let mut english = 0;
        let mut english_without_sports = false;
        for item in items.iter().filter(|item| catalog::english_content(item)) {
            english += 1;
            english_without_sports = english_without_sports || !crate::audience::broadcast(item);
        }
        Self {
            total: items.len(),
            english,
            english_without_sports,
        }
    }
}

impl CacheIndex {
    pub(super) fn batch_key(&self, key: &str, index: usize) -> String {
        format!("{key}:batch:{}:{index}", self.generation)
    }

    async fn commit(
        self,
        key: &str,
        index_key: &str,
        previous: Option<String>,
        save: bool,
    ) -> bool {
        if save && io::put(index_key, &self).await {
            if let Some((_, old)) =
                previous.and_then(|raw| serde_json::from_str::<(f64, CacheIndex)>(&raw).ok())
            {
                old.remove(key).await;
            }
            true
        } else {
            self.remove(key).await;
            false
        }
    }

    async fn remove(&self, key: &str) {
        io::clear_catalog_entries((0..self.batches).map(|index| self.batch_key(key, index))).await;
    }
}

pub(super) fn cancel(state: &mut App) {
    state.vod_preview_waiters.clear();
    for (kind, job) in state.vod_jobs.drain() {
        state.pending.remove(&kind);
        job.abort();
    }
}

pub async fn load(app: &Shared, request: Load, registration: future::AbortRegistration) {
    let index_key = format!("{}:batch-index", request.key);
    let cache_index = io::cached_raw(&index_key).shared();
    let categories = sources::vod_categories(&request.source, request.kind)
        .map(|result| result.map(Rc::new))
        .shared();
    let first = async {
        // Only a search can show a network preview before the complete dashboard is ready.
        if request.refresh || !request.needs_preview || !active(app, &request) {
            return;
        }
        if app.borrow().global_search.is_none() && app.borrow().query.trim().is_empty() {
            let (wake, ready) = oneshot::channel();
            app.borrow_mut()
                .vod_preview_waiters
                .insert(request.kind, wake);
            if ready.await.is_err() || !active(app, &request) {
                return;
            }
        }
        let key = format!("{}:first:{}", request.key, request.preference);
        let mut from_source = false;
        let mut titles = io::read_recent::<Vec<Item>>(&key, io::CATALOG_RETENTION_MS)
            .await
            .map(|entry| entry.value)
            .filter(|items| !items.is_empty());
        if titles.is_none()
            && cache_index
                .clone()
                .await
                .as_deref()
                .and_then(|raw| io::decode_recent::<CacheIndex>(raw, io::CATALOG_RETENTION_MS))
                .is_none()
            && active(app, &request)
            && let Ok(categories) = categories.clone().await
        {
            for (id, label) in catalog::preview_categories(&categories, request.preference)
                .take(PREVIEW_CATEGORY_ATTEMPTS)
            {
                if !active(app, &request) {
                    break;
                }
                let mut preview = Vec::new();
                let result = sources::stream_vod(
                    sources::VodFeed {
                        source: &request.source,
                        kind: request.kind,
                        categories: &HashMap::new(),
                        preview: Some(sources::PreviewCategory {
                            id: &id,
                            label: &label,
                            preferred: request.preference,
                            limit: super::vod_page_size(),
                        }),
                    },
                    async |items| {
                        preview = items;
                        false
                    },
                )
                .await;
                if result.is_ok() && !preview.is_empty() {
                    titles = Some(preview);
                    from_source = true;
                    break;
                }
            }
        }
        let visible = titles.as_ref().is_some_and(|titles| {
            let mut state = app.borrow_mut();
            if state.revision != request.revision
                || !state.pending.contains(&request.kind)
                || state.model.contains_key(&request.kind)
                || state.settings.english_vod != request.preference
            {
                return false;
            }
            let mut visible = titles.clone();
            filter_titles(&state, &mut visible);
            if visible.is_empty() {
                return false;
            }
            state
                .catalog_previews
                .insert(request.kind, Catalog::new(visible));
            true
        });
        if visible {
            maybe_render(app, request.kind);
        }
        if visible
            && from_source
            && let Some(titles) = titles
        {
            io::put(&key, &titles).await;
        }
    };

    let mut index = CacheIndex {
        generation: format!("{}-{}", js_sys::Date::now() as u64, request.revision),
        batches: 0,
        counts: Vec::new(),
    };
    let mut committing = None;
    let complete = async {
        let raw_index = cache_index.clone().await;
        let mut updates = Updates::default();
        if !request.refresh
            && request.needs_preview
            && let Some(mut index) = raw_index
                .as_deref()
                .and_then(|raw| io::decode_recent::<CacheIndex>(raw, io::CATALOG_RETENTION_MS))
        {
            let fresh = index.age_ms <= io::CATALOG_FRESH_MS;
            let indexed = index.value.counts.len() == index.value.batches;
            let english_only = request.preference
                && fresh
                && indexed
                && index.value.counts.iter().any(|batch| {
                    if request.show_sports {
                        batch.english != 0
                    } else {
                        batch.english_without_sports
                    }
                });
            if restore_cache(app, &request, &mut index.value, english_only, &mut updates).await {
                if fresh {
                    if !indexed {
                        // Upgrading an older cache must not restart its freshness period.
                        io::put_at(&index_key, &index.value, index.timestamp_ms).await;
                        if !active(app, &request) {
                            return;
                        }
                    }
                    if english_only && !app.borrow().settings.english_vod {
                        let mut state = app.borrow_mut();
                        state.pending.remove(&request.kind);
                        forget(&mut state, request.kind);
                        let visible = state.view.kind() == Some(request.kind);
                        drop(state);
                        if visible {
                            super::load_catalog(app, request.kind, false);
                        }
                        return;
                    }
                    if let Some(catalog) = app.borrow_mut().vod_partial.get_mut(&request.kind) {
                        catalog.vod_fresh_until = index.timestamp_ms + io::CATALOG_FRESH_MS;
                    }
                    finish(app, &request, Ok(()));
                    return;
                }
                let detail_changed = {
                    let mut state = app.borrow_mut();
                    if state.revision != request.revision || !state.pending.contains(&request.kind)
                    {
                        return;
                    }
                    install_catalog(&mut state, request.kind)
                };
                if detail_changed {
                    super::ui::render_content(app);
                }
                maybe_render(app, request.kind);
                io::after_frame().await;
            } else if active(app, &request) {
                app.borrow_mut().vod_partial.remove(&request.kind);
                updates = Updates::default();
                maybe_render(app, request.kind);
            }
        }
        if !active(app, &request) {
            return;
        }
        let had_catalog = app.borrow().model.contains_key(&request.kind);
        let metadata = categories.clone().await.and_then(|data| {
            let category_error = || tr("Categorieën konden niet worden geladen.").to_owned();
            let entries = data.as_array().ok_or_else(category_error)?;
            let mut names = catalog::category_names(&data);
            names.retain(|id, name| !id.is_empty() && !name.is_empty());
            if !entries.is_empty() && names.is_empty() {
                return Err(category_error());
            }
            Ok(names)
        });
        if let Err(error) = &metadata
            && (request.refresh || had_catalog)
        {
            finish(app, &request, Err(error.clone()));
            return;
        }
        if !active(app, &request) {
            return;
        }

        let mut cacheable = metadata.is_ok() && !app.borrow().family.locked;
        let names = metadata.unwrap_or_default();
        let mut previews: [Vec<Item>; 2] = [Vec::new(), Vec::new()];
        let mut retry = !request.refresh && !had_catalog;
        let result = loop {
            let result = sources::stream_vod(
                sources::VodFeed {
                    source: &request.source,
                    kind: request.kind,
                    categories: &names,
                    preview: None,
                },
                async |items| {
                    if !active(app, &request) {
                        return false;
                    }
                    if cacheable {
                        let key = index.batch_key(&request.key, index.batches);
                        // Cancellation may arrive after IndexedDB accepts the write.
                        index.batches += 1;
                        if io::put(&key, &items).await {
                            index.counts.push(BatchCounts::from_items(&items));
                        } else {
                            cacheable = false;
                        }
                    }
                    let cache_only = request.refresh || had_catalog;
                    if cache_only {
                        if cacheable {
                            for (english_only, preview) in
                                [false, true].into_iter().zip(&mut previews)
                            {
                                let remaining =
                                    super::vod_page_size().saturating_sub(preview.len());
                                preview.extend(
                                    items
                                        .iter()
                                        .filter(|item| {
                                            !english_only || catalog::english_content(item)
                                        })
                                        .take(remaining)
                                        .cloned(),
                                );
                            }
                        }
                        return cacheable;
                    }
                    publish(app, &request, items, &mut updates)
                },
            )
            .await;

            let temporary = matches!(
                result,
                Err(io::ResponseError::Interrupted(_)
                    | io::ResponseError::Http(408 | 500 | 502..=504))
            );
            if !retry || !temporary || !active(app, &request) {
                break result.map_err(String::from);
            }
            retry = false;
            io::delay(CATALOG_RETRY_MS).await;
            if !active(app, &request) {
                return;
            }
            index.remove(&request.key).await;
            index.batches = 0;
            index.counts.clear();
            if app.borrow_mut().vod_partial.remove(&request.kind).is_some() {
                maybe_render(app, request.kind);
            }
            updates = Updates::default();
        };
        let save = cacheable && result.is_ok() && active(app, &request);
        let commit = std::mem::take(&mut index)
            .commit(&request.key, &index_key, raw_index, save)
            .shared();
        committing = Some(commit.clone());
        let saved = commit.await;
        if request.refresh || had_catalog {
            if saved {
                for (preferred, preview) in [false, true].into_iter().zip(previews) {
                    if active(app, &request) {
                        let key = format!("{}:first:{preferred}", request.key);
                        io::put(&key, &preview).await;
                    }
                }
            }
            if request.refresh {
                let result = result.and_then(|()| {
                    saved
                        .then_some(())
                        .ok_or_else(|| tr("Catalogus kon niet worden opgeslagen.").into())
                });
                finish(app, &request, result);
            } else {
                finish(app, &request, result);
            }
            return;
        }
        if result.is_ok()
            && active(app, &request)
            && let Some(catalog) = app.borrow_mut().vod_partial.get_mut(&request.kind)
        {
            catalog.vod_fresh_until = js_sys::Date::now() + io::CATALOG_FRESH_MS;
        }
        finish(app, &request, result);
        if saved {
            save_previews(app, &request).await;
        }
    };
    let job = async {
        futures::join!(first, complete);
    };
    if future::Abortable::new(job, registration).await.is_err() {
        // Finish a started cache transaction without publishing stale titles to the UI.
        if let Some(commit) = committing {
            commit.await;
        } else {
            index.remove(&request.key).await;
        }
    }
}

async fn save_previews(app: &Shared, request: &Load) {
    io::after_frame().await;
    let previews = {
        let state = app.borrow();
        let Some(catalog) = state
            .model
            .get(&request.kind)
            .filter(|_| state.revision == request.revision)
        else {
            return;
        };
        [false, true].map(|english_only| {
            let lang = if english_only {
                catalog::LanguageFilter::English
            } else {
                catalog::LanguageFilter::All
            };
            let indices = catalog
                .search_filtered_language(
                    "",
                    catalog::BrowseFilter::All,
                    lang,
                    super::vod_page_size(),
                )
                .0;
            let first: Vec<_> = indices
                .into_iter()
                .map(|index| catalog.items[index].clone())
                .collect();
            (format!("{}:first:{english_only}", request.key), first)
        })
    };
    for (key, items) in previews {
        if app.borrow().revision != request.revision {
            return;
        }
        io::put(&key, &items).await;
    }
}

async fn restore_cache(
    app: &Shared,
    request: &Load,
    index: &mut CacheIndex,
    english_only: bool,
    updates: &mut Updates,
) -> bool {
    if index.batches == 0 || !active(app, request) {
        return false;
    }
    let indexed = index.counts.len() == index.batches;
    let capacity = if indexed {
        index
            .counts
            .iter()
            .map(|batch| {
                if english_only {
                    batch.english
                } else {
                    batch.total
                }
            })
            .sum()
    } else {
        index.counts.clear();
        // Older feeds flush after a network chunk, so a batch may exceed the target size.
        index
            .batches
            .saturating_mul(sources::VOD_BATCH_SIZE + sources::VOD_BATCH_SIZE / 4)
    };
    {
        let mut state = app.borrow_mut();
        let catalog = state.vod_partial.entry(request.kind).or_default();
        catalog.english_subset =
            english_only && index.counts.iter().any(|batch| batch.english < batch.total);
        catalog.reserve_vod(capacity.min(MAX_RESERVED_TITLES));
    }
    let batches = (0..index.batches)
        .filter(|&batch| !english_only || index.counts[batch].english != 0)
        .collect::<Vec<_>>();
    let group_size = if super::timing::native_webos() {
        TV_CACHE_READ_GROUP
    } else {
        CACHE_READ_GROUP
    };
    for group in batches.chunks(group_size) {
        if !active(app, request) {
            return false;
        }
        let keys = group
            .iter()
            .map(|&batch| index.batch_key(&request.key, batch))
            .collect::<Vec<_>>();
        let Some(entries) = io::cached_raw_group(keys.into_iter()).await else {
            return false;
        };
        let mut pending = entries.into_iter().collect::<FuturesOrdered<_>>();
        let mut work_started = js_sys::Date::now();
        while let Some(raw) = pending.next().await {
            if !active(app, request) {
                return false;
            }
            let Some(entry) = raw
                .as_deref()
                .and_then(|raw| io::decode_recent::<Vec<Item>>(raw, io::CATALOG_RETENTION_MS))
            else {
                return false;
            };
            let mut items = entry.value;
            if !indexed {
                index.counts.push(BatchCounts::from_items(&items));
            }
            if english_only {
                items.retain(catalog::english_content);
            }
            if !publish(app, request, items, updates) {
                return false;
            }
            if !pending.is_empty() && js_sys::Date::now() - work_started >= CACHE_WORK_SLICE_MS {
                io::delay(0).await;
                work_started = js_sys::Date::now();
            }
        }
    }
    true
}

fn active(app: &Shared, request: &Load) -> bool {
    let state = app.borrow();
    state.revision == request.revision && state.pending.contains(&request.kind)
}

#[derive(Default)]
struct Updates {
    last: f64,
    dirty: bool,
}

fn filter_titles(state: &App, items: &mut Vec<Item>) {
    if state.family.locked {
        items.retain(|item| state.family.allows(&state.source_key, item));
    } else if !state.settings.show_sports {
        items.retain(|item| !crate::audience::broadcast(item));
    }
}

fn publish(app: &Shared, request: &Load, mut items: Vec<Item>, updates: &mut Updates) -> bool {
    let mut state = app.borrow_mut();
    if state.revision != request.revision || !state.pending.contains(&request.kind) {
        return false;
    }
    let kind = request.kind;
    state.vod_preview_waiters.remove(&kind);
    if kind == Kind::Movie && request.show_sports != state.settings.show_sports {
        return true;
    }
    filter_titles(&state, &mut items);
    if state.family.locked && items.is_empty() {
        return true;
    }
    let browsing = state.view.kind() == Some(kind)
        && state.detail.is_none()
        && state.playback.is_none()
        && !state.model.contains_key(&kind);
    let can_render = browsing && (state.query.is_empty() || focused_title(&state).is_none());
    let lang = state.language_filter(kind);
    let query = state.query.clone();
    let filter = state.catalog_filter.clone();
    let preview_visible = state.catalog_previews.contains_key(&kind);
    let catalog = state.vod_partial.entry(kind).or_default();
    let before = catalog.items.len();
    let first_page_needed = !preview_visible
        && query.is_empty()
        && filter.is_all()
        && catalog
            .visible_items_for(lang)
            .take(super::vod_page_size())
            .count()
            < super::vod_page_size();
    catalog.append(items);
    if browsing && !updates.dirty {
        updates.dirty = first_page_needed
            || ((!query.is_empty() || !filter.is_all())
                && catalog.has_match_from_language(&query, filter.borrowed(), lang, before));
    }
    trim_while_browsing(&mut state);
    let now = js_sys::Date::now();
    let render = can_render && updates.dirty && now - updates.last >= UPDATE_INTERVAL_MS;
    drop(state);
    if render {
        updates.dirty = false;
        updates.last = now;
        maybe_render(app, kind);
    }
    true
}

fn finish(app: &Shared, request: &Load, result: Result<(), String>) {
    let mut state = app.borrow_mut();
    if state.revision != request.revision || !state.pending.remove(&request.kind) {
        return;
    }
    let kind = request.kind;
    state.vod_preview_waiters.remove(&kind);
    state.finish_source_refresh(kind, &result);
    if request.refresh {
        if result.is_ok() {
            forget(&mut state, kind);
        }
        return;
    }
    if kind == Kind::Movie && request.show_sports != state.settings.show_sports {
        forget(&mut state, kind);
        let visible = state.view.kind() == Some(kind) || state.global_search.is_some();
        drop(state);
        if visible {
            super::load_catalog(app, kind, false);
        }
        return;
    }
    let detail_changed = match result {
        Ok(()) if state.vod_partial.contains_key(&kind) || !state.model.contains_key(&kind) => {
            install_catalog(&mut state, kind)
        }
        Ok(()) => false,
        Err(error) => {
            if state.model.contains_key(&kind) {
                state.vod_partial.remove(&kind);
            } else {
                state.failures.insert(kind, error);
            }
            false
        }
    };
    trim_while_browsing(&mut state);
    drop(state);
    if detail_changed {
        super::ui::render_content(app);
    }
    maybe_render(app, kind);
    if kind == Kind::Series {
        super::discovery::check_series(app);
    }
}

fn install_catalog(state: &mut super::App, kind: Kind) -> bool {
    state.weekly.remove(&kind);
    let mut catalog = state.vod_partial.remove(&kind).unwrap_or_default();
    if let Some(preview) = state.catalog_previews.remove(&kind) {
        catalog.keep_preview_order(&preview.items);
    }
    state.model.insert(kind, catalog);
    state
        .recommendations
        .get_mut()
        .retain(|(_, cached_kind), _| *cached_kind != kind);
    state.sync_browse_filter(kind);
    state.restore_catalog_page_for_focus(kind);
    let Some(detail) = state
        .detail
        .as_ref()
        .filter(|detail| detail.item.kind == kind)
    else {
        return false;
    };
    let approval = super::catalog_approval(state, &detail.item);
    let changed = detail.approval != approval;
    if changed && let Some(detail) = state.detail.as_mut() {
        detail.approval = approval;
    }
    super::refresh_title_suggestions(state) || changed
}

fn focused_title(state: &super::App) -> Option<String> {
    let active = state.document.active_element()?;
    if active.get_attribute("data-cmd").as_deref() != Some("item") {
        return None;
    }
    active.get_attribute("data-value")
}
