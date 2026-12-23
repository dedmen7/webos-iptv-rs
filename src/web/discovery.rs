use super::{App, LIBRARY_KEY, Library, Shared, View, WatchDetails, io, sources};
use crate::{
    catalog::{Item, Kind, LanguageFilter},
    movie_discovery::{self, RecommendationQuery, Release, SeasonalTheme},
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
    language: LanguageFilter,
    date: Release,
    indices: Vec<usize>,
    seasonal_theme: SeasonalTheme,
    seasonal_indices: Vec<usize>,
    seasonal_new_indices: Vec<usize>,
    seasonal_classic_indices: Vec<usize>,
    because_seed: Option<String>,
    because_indices: Vec<usize>,
    pub rated: movie_discovery::RatedShelves,
    latest_indices: Vec<usize>,
}

pub(super) struct DiscoveryShelves<'a> {
    pub recommended: Vec<&'a Item>,
    pub seasonal_theme: SeasonalTheme,
    pub seasonal: Vec<&'a Item>,
    pub seasonal_new: Vec<&'a Item>,
    pub seasonal_classics: Vec<&'a Item>,
    pub because: Option<(String, Vec<&'a Item>)>,
    pub popular: Vec<&'a Item>,
    pub top_rated: Vec<&'a Item>,
    pub latest: Vec<&'a Item>,
}

pub(super) fn current_season() -> SeasonalTheme {
    chrono::DateTime::from_timestamp(io::now(), 0)
        .map(|today| SeasonalTheme::for_date(Release::from_date(today.date_naive())))
        .unwrap_or(SeasonalTheme::Spring)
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
        director: movie.director.chars().take(100).collect(),
        cast: movie.cast.chars().take(200).collect(),
        category: movie.category.clone(),
        ..Item::default()
    });
    if seeds.len() > MOVIE_SEED_LIMIT {
        seeds.remove(0);
    }
}

pub(super) fn shelves(state: &App, kind: Kind) -> Option<DiscoveryShelves<'_>> {
    let catalog = state.browse_catalog(kind)?;
    let today = chrono::DateTime::from_timestamp(io::now(), 0)?;
    let today = Release::from_date(today.date_naive());
    let language = state.language_filter(kind);
    let cache_key = (state.settings.watch_profile, kind);
    let mut cached = state.recommendations.borrow_mut();
    if cached
        .get(&cache_key)
        .is_none_or(|last| last.language != language || last.date != today)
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
        let completed_movies: Vec<_> = (watched_movies.len() > seed_ids.len())
            .then(|| state.browse_catalog(Kind::Movie))
            .flatten()
            .into_iter()
            .flat_map(|catalog| &catalog.items)
            .filter(|item| {
                watched_movies.contains(item.id.as_str()) && !seed_ids.contains(item.id.as_str())
            })
            .collect();
        let watched_series: Vec<_> = state
            .library
            .series
            .iter()
            .filter_map(|(key, progress)| {
                (key.starts_with(&series_prefix)
                    && (progress.finished || state.saved_episode_position(progress) >= 300.))
                    .then_some(&progress.series)
            })
            .collect();
        let favorite_prefix = format!("{scope}:");
        let favorite_seeds: Vec<_> = state
            .library
            .favorites
            .iter()
            .filter_map(|(key, item)| {
                (key.starts_with(&favorite_prefix)
                    && matches!(item.kind, Kind::Movie | Kind::Series))
                .then_some(item)
            })
            .collect();
        let seen: HashSet<&str> = if kind == Kind::Series {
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
        let related_online: &[_] = if state.settings.tmdb_token.is_empty() {
            &[]
        } else {
            &state.library.online_matches
        };
        let mut taste = super::evening::learned(state, &scope);
        let history = movie_seeds
            .iter()
            .copied()
            .chain(completed_movies.iter().copied())
            .chain(watched_series.iter().copied())
            .chain(favorite_seeds.iter().copied());
        crate::imdb::with_index(|source| {
            let Some(index) = source else { return };
            let mut used = HashSet::new();
            for item in history.clone().take(48) {
                if let Some(score) = index.lookup(item)
                    && used.insert(score.id)
                    && !taste.as_ref().is_some_and(|t| t.rated(Some(&score)))
                {
                    taste
                        .get_or_insert_default()
                        .add_imdb(&score, &item.title, &item.genres, 2);
                }
            }
        });
        let indices = movie_discovery::recommended(
            catalog,
            history,
            RecommendationQuery {
                kind,
                language,
                today,
                seen: &seen,
                favorite_genres: state
                    .settings
                    .watch_genres
                    .get(&state.settings.watch_profile),
                source: &state.source_key,
                related: related_online,
                taste: taste.as_ref(),
            },
        );
        let seasonal_theme = SeasonalTheme::for_date(today);
        let (seasonal_indices, seasonal_new_indices, seasonal_classic_indices) = if seasonal_theme
            == SeasonalTheme::Christmas
        {
            let (recent, classics) =
                movie_discovery::seasonal_christmas_split(catalog, kind, today, language, &seen);
            (Vec::new(), recent, classics)
        } else {
            let (_, hits) = movie_discovery::seasonal(catalog, kind, today, language, &seen);
            (hits, Vec::new(), Vec::new())
        };
        let rated = movie_discovery::rated_shelves(catalog, kind, today, language, &seen);
        let latest_indices =
            movie_discovery::latest_indices_for_kind(catalog, kind, today, language);

        let mut because_candidates: Vec<&Item> = Vec::new();
        if kind == Kind::Movie {
            because_candidates.extend(movie_seeds.iter().rev().copied());
            because_candidates.extend(completed_movies.iter().copied());
        } else {
            let mut series_by_recent: Vec<_> = state
                .library
                .series
                .iter()
                .filter_map(|(key, progress)| {
                    if !key.starts_with(&series_prefix) {
                        return None;
                    }
                    let updated = state
                        .library
                        .watching
                        .get(key)
                        .map_or(0, |watch| watch.updated);
                    Some((Reverse(updated), &progress.series))
                })
                .collect();
            series_by_recent.sort_by_key(|(updated, _)| *updated);
            because_candidates.extend(series_by_recent.into_iter().map(|(_, item)| item));
        }
        because_candidates.extend(
            favorite_seeds
                .iter()
                .copied()
                .filter(|item| item.kind == kind),
        );
        let mut because_seed = None;
        let mut because_indices = Vec::new();
        for seed in because_candidates.into_iter().take(4) {
            if taste.as_ref().is_some_and(|t| t.rejects(seed)) {
                continue;
            }
            let mut hits = movie_discovery::because_you_watched(
                catalog,
                seed,
                today,
                language,
                &seen,
                related_online,
                &state.source_key,
            );
            if let Some(taste) = &taste {
                hits.retain(|&i| !taste.rejects(&catalog.items[i]));
            }
            if hits.len() >= 2 && hits != indices {
                because_seed = Some(movie_discovery::lookup_title(&seed.title));
                because_indices = hits;
                break;
            }
        }

        cached.insert(
            cache_key,
            Recommendations {
                language,
                date: today,
                indices,
                seasonal_theme,
                seasonal_indices,
                seasonal_new_indices,
                seasonal_classic_indices,
                because_seed,
                because_indices,
                rated,
                latest_indices,
            },
        );
    }
    let entry = cached.get(&cache_key)?;
    let resolve = |list: &[usize]| -> Vec<&Item> {
        list.iter()
            .filter_map(|&index| catalog.items.get(index))
            .collect()
    };
    let recommended = resolve(&entry.indices);
    let seasonal = resolve(&entry.seasonal_indices);
    let seasonal_new = resolve(&entry.seasonal_new_indices);
    let seasonal_classics = resolve(&entry.seasonal_classic_indices);
    let top_rated = resolve(&entry.rated.highest);
    let popular = resolve(&entry.rated.popular);
    let latest = resolve(&entry.latest_indices);
    let because = entry
        .because_seed
        .as_ref()
        .map(|title| (title.clone(), resolve(&entry.because_indices)))
        .filter(|(_, items)| !items.is_empty());
    Some(DiscoveryShelves {
        recommended,
        seasonal_theme: entry.seasonal_theme,
        seasonal,
        seasonal_new,
        seasonal_classics,
        because,
        top_rated,
        popular,
        latest,
    })
}

pub(super) fn hero_pick<'a>(
    shelves: &DiscoveryShelves<'a>,
    latest: &[&'a Item],
    catalog: &'a crate::catalog::Catalog,
    language: LanguageFilter,
) -> Option<(&'static str, &'a Item)> {
    let pick_rich = |items: &[&'a Item]| -> Option<&'a Item> {
        items
            .iter()
            .copied()
            .find(|item| {
                (!item.poster.is_empty() || !item.poster_fallback.is_empty())
                    && !item.plot.is_empty()
            })
            .or_else(|| {
                items
                    .iter()
                    .copied()
                    .find(|item| !item.poster.is_empty() || !item.poster_fallback.is_empty())
            })
            .or_else(|| items.first().copied())
    };
    if shelves.seasonal_theme == SeasonalTheme::Christmas {
        if let Some(item) = pick_rich(&shelves.seasonal_new) {
            return Some((shelves.seasonal_theme.hero_badge(), item));
        }
        if let Some(item) = pick_rich(&shelves.seasonal_classics) {
            return Some((shelves.seasonal_theme.hero_badge(), item));
        }
    } else if shelves.seasonal_theme == SeasonalTheme::Halloween
        && let Some(item) = pick_rich(&shelves.seasonal)
    {
        return Some((shelves.seasonal_theme.hero_badge(), item));
    }
    if let Some(item) = pick_rich(&shelves.recommended) {
        return Some(("Uitgelicht voor jou", item));
    }
    if let Some(item) = pick_rich(&shelves.top_rated) {
        return Some(("Hoog gewaardeerd", item));
    }
    if let Some(item) = pick_rich(latest) {
        return Some(("Nieuwste release", item));
    }
    let fallback: Vec<_> = catalog.visible_items_for(language).take(12).collect();
    pick_rich(&fallback).map(|item| ("Uitgelicht", item))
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
    if app.borrow().family.locked {
        return;
    }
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
        if Abortable::new(run_checks(&app, id, &source, checks), registration)
            .await
            .is_err()
        {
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
        // Apply episode changes on the next render so a late reply never moves a focused card.
    });
}

async fn run_checks(app: &Shared, id: u64, source: &crate::catalog::Source, checks: Vec<Check>) {
    io::after_frame().await;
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
        observe_episodes(watch, progress, &episodes, io::now());
    }
}
