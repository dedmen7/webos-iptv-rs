use super::{App, LIBRARY_KEY, Library, Shared, View, WatchDetails, io, sources, ui};
use crate::{
    catalog::{Item, Kind},
    movie_discovery::{self, RecommendationQuery, Release},
    series::SeriesProgress,
};
use futures::future::{AbortHandle, Abortable};
use std::{cmp::Reverse, collections::HashSet};
use wasm_bindgen_futures::spawn_local;

const CHECK_BATCH: usize = 3;
const RECHECK_AFTER: i64 = 12 * 60 * 60;
const RETRY_AFTER: i64 = 30 * 60;
const MOVIE_SEED_LIMIT: usize = 24;

pub(super) fn unset(value: &i64) -> bool {
    *value == 0
}

pub(super) struct Recommendations {
    preferred: bool,
    date: Release,
    indices: Vec<usize>,
}

pub(super) fn remember_movie(library: &mut Library, scope: &str, movie: &Item) {
    if movie.kind != Kind::Movie || movie.id.is_empty() || movie.genres.is_empty() {
        return;
    }
    let seeds = library.movie_seeds.entry(scope.to_owned()).or_default();
    seeds.retain(|item| item.id != movie.id);
    seeds.push(Item {
        id: movie.id.clone(),
        title: movie.title.clone(),
        imdb: movie.imdb.clone(),
        year: movie.year.clone(),
        release_date: movie.release_date.clone(),
        genres: movie.genres.clone(),
        ..Item::default()
    });
    if seeds.len() > MOVIE_SEED_LIMIT {
        seeds.remove(0);
    }
}

pub(super) fn recommended(state: &App, kind: Kind) -> Vec<&Item> {
    let Some(catalog) = state.browse_catalog(kind) else {
        return Vec::new();
    };
    let Some(today) = chrono::DateTime::from_timestamp(io::now(), 0) else {
        return Vec::new();
    };
    let today = Release::from_date(today.date_naive());
    let preferred = state.settings.preferred;
    let cache_key = (state.settings.watch_profile, kind);
    let mut cached = state.recommendations.borrow_mut();
    if cached
        .get(&cache_key)
        .is_none_or(|last| last.preferred != preferred || last.date != today)
    {
        let scope = state.watch_source();
        let movie_prefix = format!("{scope}:Movie:");
        let series_prefix = format!("{scope}:Series:");
        let watched_movies: HashSet<_> = state
            .library
            .watched
            .iter()
            .filter_map(|key| key.strip_prefix(&movie_prefix))
            .collect();
        let movie_seeds: Vec<_> = state
            .library
            .movie_seeds
            .get(scope.as_ref())
            .into_iter()
            .flatten()
            .filter(|item| watched_movies.contains(item.id.as_str()))
            .collect();
        let seed_ids: HashSet<_> = movie_seeds.iter().map(|seed| seed.id.as_str()).collect();
        let completed_movies = (watched_movies.len() > seed_ids.len())
            .then(|| state.browse_catalog(Kind::Movie))
            .flatten()
            .into_iter()
            .flat_map(|catalog| &catalog.items)
            .filter(|item| {
                watched_movies.contains(item.id.as_str()) && !seed_ids.contains(item.id.as_str())
            });
        let watched_series = state.library.series.iter().filter_map(|(key, progress)| {
            (key.starts_with(&series_prefix)
                && (progress.finished || state.saved_episode_position(progress) >= 300.))
                .then_some(&progress.series)
        });
        let seen = if kind == Kind::Series {
            state
                .library
                .series
                .keys()
                .filter_map(|key| key.strip_prefix(&series_prefix))
                .collect()
        } else {
            watched_movies
                .iter()
                .copied()
                .chain(
                    state
                        .library
                        .positions
                        .keys()
                        .filter_map(|key| key.strip_prefix(&movie_prefix)),
                )
                .collect()
        };
        let indices = movie_discovery::recommended(
            catalog,
            movie_seeds
                .into_iter()
                .chain(completed_movies)
                .chain(watched_series),
            RecommendationQuery {
                kind,
                preferred,
                today,
                seen: &seen,
                favorite_genres: state
                    .settings
                    .watch_genres
                    .get(&state.settings.watch_profile),
                source: &state.source_key,
                related: if state.settings.tmdb_token.is_empty() {
                    &[]
                } else {
                    &state.library.online_matches
                },
            },
        );
        cached.insert(
            cache_key,
            Recommendations {
                preferred,
                date: today,
                indices,
            },
        );
    }
    cached
        .get(&cache_key)
        .into_iter()
        .flat_map(|last| &last.indices)
        .filter_map(|&index| catalog.items.get(index))
        .collect()
}

pub(super) fn observe_episodes(
    watch: &mut WatchDetails,
    progress: &SeriesProgress,
    episodes: &[Item],
    now: i64,
) {
    let target = progress.target(episodes);
    if progress.episode != 0 && (watch.has_next == Some(false) || watch.new_episode.is_some()) {
        watch.new_episode = target.map(|item| (item.season, item.episode));
    }
    watch.has_next = Some(target.is_some());
    watch.next_episode_check = now + RECHECK_AFTER;
}

fn can_check(state: &App) -> bool {
    state.view == View::Series
        && state.detail.is_none()
        && state.playback.is_none()
        && state.query.trim().is_empty()
        && state.page == 0
        && state.catalog_filter.is_all()
        && !state.document.hidden()
        && state.model.contains_key(&Kind::Series)
        && !state.pending.contains(&Kind::Series)
}

struct Check {
    key: String,
    series: Item,
    episode_id: String,
    position: (u32, u32),
}

pub(super) struct SeriesCheck {
    id: u64,
    abort: AbortHandle,
    dirty: bool,
}

pub(super) fn cancel_series(state: &mut App) {
    if let Some(check) = state.series_check.take() {
        check.abort.abort();
        if check.dirty {
            io::save_private(LIBRARY_KEY, &state.library);
        }
    }
}

pub(super) fn check_series(app: &Shared) {
    let (id, source, checks, registration) = {
        let mut state = app.borrow_mut();
        if !can_check(&state) || state.series_check.is_some() {
            return;
        }
        let prefix = format!("{}:Series:", state.watch_source());
        let now = io::now();
        let mut candidates: Vec<_> = state
            .library
            .series
            .iter()
            .filter_map(|(key, progress)| {
                if !key.starts_with(&prefix)
                    || !progress.finished
                    || progress.episode == 0
                    || progress.series.id.is_empty()
                {
                    return None;
                }
                let watch = state.library.watching.get(key);
                if watch.is_some_and(|watch| {
                    watch.has_next == Some(true) || watch.next_episode_check > now
                }) {
                    return None;
                }
                Some((
                    watch.map_or(0, |watch| watch.next_episode_check),
                    Reverse(watch.map_or(0, |watch| watch.updated)),
                    key,
                    progress,
                ))
            })
            .collect();
        candidates.sort_unstable_by_key(|(due, updated, key, _)| (*due, *updated, *key));
        let checks: Vec<_> = candidates
            .into_iter()
            .take(CHECK_BATCH)
            .map(|(_, _, key, progress)| Check {
                key: key.clone(),
                series: progress.series.clone(),
                episode_id: progress.episode_id.clone(),
                position: (progress.season, progress.episode),
            })
            .collect();
        if checks.is_empty() {
            return;
        }
        let id = state.next_sequence();
        let (abort, registration) = AbortHandle::new_pair();
        state.series_check = Some(SeriesCheck {
            id,
            abort,
            dirty: false,
        });
        (id, state.settings.source.clone(), checks, registration)
    };
    let app = app.clone();
    spawn_local(async move {
        let Ok(updated_shelf) =
            Abortable::new(run_checks(&app, id, &source, checks), registration).await
        else {
            return;
        };
        let mut state = app.borrow_mut();
        if state
            .series_check
            .as_ref()
            .is_none_or(|check| check.id != id)
        {
            return;
        }
        if state.series_check.take().is_some_and(|check| check.dirty) {
            io::save_private(LIBRARY_KEY, &state.library);
        }
        let visible = can_check(&state);
        drop(state);
        if updated_shelf && visible {
            ui::render_content(&app);
        }
    });
}

async fn run_checks(
    app: &Shared,
    id: u64,
    source: &crate::catalog::Source,
    checks: Vec<Check>,
) -> bool {
    io::after_frame().await;
    let mut updated_shelf = false;
    for check in checks {
        {
            let mut state = app.borrow_mut();
            if !can_check(&state) {
                break;
            }
            let Some(active) = state.series_check.as_mut().filter(|active| active.id == id) else {
                break;
            };
            active.dirty = true;
            state
                .library
                .watching
                .entry(check.key.clone())
                .or_default()
                .next_episode_check = io::now() + RETRY_AFTER;
        }
        let Ok(episodes) = sources::check_episodes(source, &check.series).await else {
            continue;
        };
        let mut state = app.borrow_mut();
        if !can_check(&state) {
            break;
        }
        let library = &mut state.library;
        let Some(progress) = library.series.get(&check.key).filter(|progress| {
            progress.finished
                && progress.episode_id == check.episode_id
                && (progress.season, progress.episode) == check.position
        }) else {
            continue;
        };
        let watch = library.watching.entry(check.key).or_default();
        let previous = (watch.has_next, watch.new_episode);
        observe_episodes(watch, progress, &episodes, io::now());
        updated_shelf |= previous != (watch.has_next, watch.new_episode);
    }
    updated_shelf
}
