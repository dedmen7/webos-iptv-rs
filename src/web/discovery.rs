use super::{App, LIBRARY_KEY, Library, Shared, View, WatchDetails, io, sources};
use super::{
    i18n::{message, tr},
    ui,
};
use crate::{
    catalog::{Item, Kind, LanguageFilter},
    movie_discovery::{self, RecommendationQuery, Release, SeasonalTheme},
    series::SeriesProgress,
};
use futures::future::{AbortHandle, Abortable};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};
use wasm_bindgen_futures::spawn_local;

const CHECK_BATCH: usize = 3;
pub(super) const RECHECK_AFTER: i64 = 15 * 60;
const EPISODE_RETRY: i64 = 2 * 60;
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
    because_heading: Option<String>,
    because_indices: Vec<usize>,
    pub rated: movie_discovery::RatedShelves,
    latest_indices: Vec<usize>,
    reasons: HashMap<String, String>,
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
    pub added: Vec<&'a Item>,
    pub quick: Vec<&'a Item>,
    pub gems: Vec<&'a Item>,
    pub weekly: Vec<&'a Item>,
    pub weekly_tmdb: bool,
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

pub(super) fn suggestions(
    state: &App,
    catalog: &crate::catalog::Catalog,
    item: &Item,
    online: &[String],
) -> Vec<String> {
    let Some(now) = chrono::DateTime::from_timestamp(io::now(), 0) else {
        return Vec::new();
    };
    let scope = state.watch_source();
    let mut taste = super::evening::learned(state, &scope);
    if let Some(preferences) = state
        .settings
        .watch_genres
        .get(&state.settings.watch_profile)
    {
        for &genre in preferences {
            taste.get_or_insert_default().prefer(&[genre], 3);
        }
    }
    let prefix = format!("{scope}:{:?}:", item.kind);
    let finished = state
        .library
        .watched
        .iter()
        .filter_map(|key| key.strip_prefix(&prefix))
        .collect();
    let indices = movie_discovery::similar_titles(
        catalog,
        item,
        movie_discovery::SimilarTitles {
            today: Release::from_date(now.date_naive()),
            language: state.language_filter(item.kind),
            online,
            exclude: &finished,
            taste: taste.as_ref(),
        },
    );
    indices
        .into_iter()
        .map(|i| catalog.items[i].id.clone())
        .collect()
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
        let favorites = state
            .settings
            .watch_genres
            .get(&state.settings.watch_profile);
        let mut reasons = HashMap::new();
        for &index in &indices {
            let item = &catalog.items[index];
            let details = movie_discovery::imdb_score(catalog, index);
            let performer = details.and_then(|score| taste.as_ref()?.reason(score));
            let genre = movie_discovery::evening::genres(item, details)
                .find(|g| favorites.is_some_and(|set| set.contains(g)))
                .or_else(|| taste.as_ref()?.favorite(item, details));
            let explanation = if let Some((role, seed)) = performer {
                let key = match role {
                    0 => "Dezelfde regisseur als {title}",
                    1 => "Dezelfde schrijver als {title}",
                    _ => "Ook iemand uit de cast van {title}",
                };
                message(key, &[("title", seed)])
            } else if let Some(genre) = genre {
                message(
                    "Past bij je voorkeur voor {genre}",
                    &[("genre", tr(super::picker::genre_label(genre)))],
                )
            } else {
                tr("Gebaseerd op je kijkgeschiedenis en je lijst").to_owned()
            };
            let strength = taste.as_ref().map_or(0, |t| t.boost(item, details));
            let exact = movie_discovery::evening::genres(item, details)
                .filter(|g| favorites.is_some_and(|s| s.contains(g)))
                .count();
            let reason = if strength > 0 || exact > 0 {
                let score =
                    (50 + strength.clamp(-20, 48) + exact.min(2) as isize * 12).clamp(1, 99);
                format!(
                    "{} · {explanation}",
                    message("{n}% match", &[("n", &score.to_string())])
                )
            } else {
                explanation
            };
            reasons.insert(item.id.clone(), reason);
        }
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
                    if !key.starts_with(&series_prefix)
                        || (!progress.finished && state.saved_episode_position(progress) < 300.)
                    {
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
        let watched_count = because_candidates.len();
        because_candidates.extend(
            favorite_seeds
                .iter()
                .copied()
                .filter(|item| item.kind == kind),
        );
        let mut because_heading = None;
        let mut because_indices = Vec::new();
        let mut tried = HashSet::new();
        for (index, seed) in because_candidates
            .into_iter()
            .enumerate()
            .filter(|(_, seed)| tried.insert(seed.id.as_str()))
            .take(4)
        {
            if taste.as_ref().is_some_and(|t| t.rejects(seed)) {
                continue;
            }
            let online = related_online
                .iter()
                .find(|row| {
                    row.source == state.source_key && row.kind == kind && row.seed == seed.id
                })
                .map_or(&[][..], |row| row.matches.ids_for(language));
            let hits = movie_discovery::similar_titles(
                catalog,
                seed,
                movie_discovery::SimilarTitles {
                    today,
                    language,
                    exclude: &seen,
                    online,
                    taste: taste.as_ref(),
                },
            );
            if hits.len() >= 2 && hits != indices {
                let template = if index < watched_count {
                    "Omdat je keek naar {title}"
                } else {
                    "Omdat {title} op je lijst staat"
                };
                because_heading = Some(message(
                    template,
                    &[("title", &movie_discovery::lookup_title(&seed.title))],
                ));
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
                because_heading,
                because_indices,
                rated,
                latest_indices,
                reasons,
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
        .because_heading
        .as_ref()
        .map(|title| (title.clone(), resolve(&entry.because_indices)))
        .filter(|(_, items)| !items.is_empty());
    let from_provider = !entry.rated.weekly.is_empty();
    let weekly = if from_provider {
        resolve(&entry.rated.weekly)
    } else {
        state
            .weekly
            .get(&kind)
            .filter(|week| {
                !state.settings.tmdb_token.is_empty()
                    && week.revision == state.revision
                    && week.language == language
            })
            .map(|week| resolve(&week.indices))
            .unwrap_or_default()
    };
    Some(DiscoveryShelves {
        added: resolve(&entry.rated.added),
        quick: resolve(&entry.rated.short),
        gems: resolve(&entry.rated.gems),
        weekly,
        weekly_tmdb: !from_provider,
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
    if episodes.is_empty() {
        return;
    }
    let target = progress.following_episode(episodes);
    if progress.episode != 0 && (watch.has_next == Some(false) || watch.new_episode.is_some()) {
        watch.new_episode = target.map(|item| (item.season, item.episode));
    }
    watch.has_next = Some(target.is_some());
    watch.next_episode_check = now + RECHECK_AFTER;
}

pub(super) fn check_progress(state: &App, progress: &SeriesProgress) -> bool {
    progress.finished
        || state
            .library
            .watching
            .get(&state.library_key(&progress.series))
            .is_some_and(|watch| {
                crate::series::near_episode_end(
                    state.saved_episode_position(progress),
                    watch.duration,
                )
            })
}

fn due(next: i64, now: i64) -> bool {
    // Older versions could defer the next visit by twelve hours.
    next <= now || next > now + RECHECK_AFTER
}

fn can_check(state: &App) -> bool {
    state.view == View::Series
        && !state.family.locked
        && state.viewer_screen.is_none()
        && state.collection.is_none()
        && state.evening.is_none()
        && state.global_search.is_none()
        && !state.settings.source.server.is_empty()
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
        let mut candidates = HashMap::new();
        for (key, entry) in &state.library.follows {
            if key.starts_with(&prefix) && due(entry.next, now) {
                candidates.insert(key, (entry.next, None));
            }
        }
        for (key, progress) in &state.library.series {
            if !key.starts_with(&prefix)
                || progress.episode == 0
                || progress.episode_id.is_empty()
                || progress.series.id.is_empty()
                || state.library.hidden_resume.contains(key)
                || !check_progress(&state, progress)
            {
                continue;
            }
            let watch = state.library.watching.get(key);
            let next = watch.map_or(0, |w| w.next_episode_check);
            if watch.and_then(|w| w.has_next) != Some(true) && due(next, now) {
                candidates.insert(key, (next, Some(progress)));
            }
        }
        let mut candidates: Vec<_> = candidates.into_iter().collect();
        candidates.sort_unstable_by_key(|(key, (next, _))| (*next, *key));
        // Reserve the first slot for a recently watched or explicitly followed show.
        if let Some((index, _)) = candidates.iter().enumerate().max_by_key(|(_, (key, _))| {
            (
                state.library.follows.contains_key(*key),
                state.library.watching.get(*key).map_or(0, |w| w.updated),
            )
        }) {
            candidates[..=index].rotate_right(1);
        }
        let checks: Vec<_> = candidates
            .into_iter()
            .filter_map(|(key, (_, progress))| {
                let series = progress.map(|p| &p.series).or_else(|| {
                    super::discovery_item(&state, Kind::Series, &key[prefix.len()..])
                })?;
                Some(Check {
                    key: key.clone(),
                    series: series.clone(),
                    episode_id: progress.map_or_else(String::new, |p| p.episode_id.clone()),
                    position: progress.map_or((0, 0), |p| (p.season, p.episode)),
                })
            })
            .take(CHECK_BATCH)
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
    });
}

async fn run_checks(app: &Shared, id: u64, source: &crate::catalog::Source, checks: Vec<Check>) {
    io::after_frame().await;
    for check in checks {
        if !can_check(&app.borrow()) {
            break;
        }
        let response = sources::check_episodes(source, &check.series).await;
        let mut state = app.borrow_mut();
        if !can_check(&state) {
            break;
        }
        let Some(active) = state.series_check.as_mut().filter(|active| active.id == id) else {
            break;
        };
        // A canceled visit must not suppress the next check.
        active.dirty = true;
        let now = io::now();
        let episodes = response.as_deref().unwrap_or_default();
        let mut arrival = None;
        let library = &mut state.library;
        if let Some(follow) = library.follows.get_mut(&check.key) {
            if let Some(number) = latest_episode(episodes) {
                if number > follow.latest {
                    follow.updated = true;
                    follow.latest = number;
                    arrival = Some(number);
                }
                follow.next = now + RECHECK_AFTER;
            } else {
                follow.next = now + EPISODE_RETRY;
            }
        }
        if let Some(progress) = library.series.get(&check.key).filter(|progress| {
            !check.episode_id.is_empty()
                && progress.episode_id == check.episode_id
                && (progress.season, progress.episode) == check.position
        }) {
            let watch = library.watching.entry(check.key).or_default();
            if episodes.is_empty() {
                watch.next_episode_check = now + EPISODE_RETRY;
            } else {
                let before = watch.new_episode;
                observe_episodes(watch, progress, episodes, now);
                if before != watch.new_episode {
                    arrival = watch.new_episode;
                }
            }
        }
        if let Some(number) = arrival {
            ui::episode_arrived(&state, &check.series, number);
        }
    }
}

#[derive(Default, Deserialize, Serialize, Clone)]
#[serde(default)]
pub(super) struct Follow {
    pub(super) latest: (u32, u32),
    next: i64,
    updated: bool,
}

pub(super) fn updates(state: &App, profile: super::WatchProfile) -> usize {
    let prefix = format!("{}:Series:", profile.source(&state.source_key));
    let lib = &state.library;
    lib.follows
        .iter()
        .filter(|(k, f)| k.starts_with(&prefix) && f.updated)
        .map(|(k, _)| k)
        .chain(
            lib.watching
                .iter()
                .filter(|(k, w)| {
                    k.starts_with(&prefix)
                        && w.new_episode.is_some()
                        && !lib.hidden_resume.contains(*k)
                })
                .map(|(k, _)| k),
        )
        .collect::<HashSet<_>>()
        .len()
}
pub(super) fn latest_episode(episodes: &[Item]) -> Option<(u32, u32)> {
    episodes
        .iter()
        .filter(|item| item.season > 0 && item.episode > 0)
        .map(|item| (item.season, item.episode))
        .max()
}

pub(super) fn opened_series(state: &mut App, item: &Item, episodes: &[Item]) {
    let key = state.library_key(item);
    if let Some(entry) = state.library.follows.get_mut(&key)
        && let Some(latest) = latest_episode(episodes)
    {
        entry.latest = entry.latest.max(latest);
        entry.next = io::now() + RECHECK_AFTER;
        entry.updated = false;
        state.persist_progress();
    }
}

pub(super) fn followed(state: &App) -> (Vec<&Item>, Vec<&Item>) {
    if state.library.follows.is_empty() || state.family.locked {
        return (Vec::new(), Vec::new());
    }
    let Some(catalog) = state.browse_catalog(Kind::Series) else {
        return (Vec::new(), Vec::new());
    };
    let prefix = format!("{}:Series:", state.watch_source());
    let by_id: HashMap<_, _> = state
        .library
        .follows
        .iter()
        .filter_map(|(key, status)| {
            let id = key.strip_prefix(&prefix)?;
            let in_updates = !state.library.hidden_resume.contains(key)
                && state
                    .library
                    .watching
                    .get(key)
                    .is_some_and(|w| w.new_episode.is_some());
            (!in_updates).then_some((id, status.updated))
        })
        .collect();
    if by_id.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let language = catalog.effective_language(state.language_filter(Kind::Series));
    catalog
        .unique_titles(Kind::Series)
        .filter(|(index, item)| {
            by_id.contains_key(item.id.as_str()) && catalog.matches_language(*index, language)
        })
        .map(|(_, item)| item)
        .partition(|item| by_id.get(item.id.as_str()) == Some(&true))
}

pub(super) fn action(app: &Shared, command: &str) {
    let mut state = app.borrow_mut();
    let Some(detail) = state
        .detail
        .as_ref()
        .filter(|detail| !detail.item.id.is_empty() && !state.family.locked)
    else {
        return;
    };
    let key = state.library_key(&detail.item);
    if command == "follow-series" {
        if detail.item.kind != Kind::Series {
            return;
        }
        let latest = latest_episode(&detail.episodes);
        if state.library.follows.remove(&key).is_none() {
            let Some(latest) = latest else { return };
            state.library.follows.insert(
                key,
                Follow {
                    latest,
                    updated: false,
                    next: io::now() + RECHECK_AFTER,
                },
            );
        }
    } else if state.library.recent.contains_key(&key) || state.library.series.contains_key(&key) {
        if !state.library.hidden_resume.remove(&key) {
            state.library.hidden_resume.insert(key);
        }
    } else {
        return;
    }
    state.persist_progress();
    drop(state);
    ui::render_content(app);
}

pub(super) fn reason(state: &App, item: &Item) -> Option<String> {
    if state.family.locked {
        return None;
    }
    state
        .recommendations
        .borrow()
        .get(&(state.settings.watch_profile, item.kind))?
        .reasons
        .get(&item.id)
        .cloned()
}

pub(super) struct Weekly {
    revision: u64,
    language: LanguageFilter,
    retry: i64,
    indices: Vec<usize>,
}

pub(super) fn refresh_weekly(app: &Shared) {
    let (kind, token, revision, language) = {
        let Ok(mut state) = app.try_borrow_mut() else {
            return;
        };
        let Some(kind @ (Kind::Movie | Kind::Series)) = state.view.kind() else {
            return;
        };
        if state.settings.tmdb_token.is_empty()
            || state.family.locked
            || state.detail.is_some()
            || state.playback.is_some()
            || !state.query.trim().is_empty()
            || state.collection.is_some()
            || !state.catalog_filter.is_all()
            || state.page != 0
            || !state.model.contains_key(&kind)
            || state.pending.contains(&kind)
            || state.document.hidden()
        {
            return;
        }
        let revision = state.revision;
        let language = state.language_filter(kind);
        if state.weekly.get(&kind).is_some_and(|week| {
            week.revision == revision && week.language == language && week.retry > io::now()
        }) {
            return;
        }
        state.weekly.insert(
            kind,
            Weekly {
                revision,
                language,
                retry: io::now() + RETRY_AFTER,
                indices: Vec::new(),
            },
        );
        (kind, state.settings.tmdb_token.clone(), revision, language)
    };
    let app = app.clone();
    spawn_local(async move {
        io::after_frame().await;
        {
            let state = app.borrow();
            if state.revision != revision
                || state.settings.tmdb_token != token
                || state.family.locked
                || state.view.kind() != Some(kind)
                || state.document.get_element_by_id("weekly-titles").is_some()
            {
                return;
            }
        }
        let Some(titles) = super::tmdb::weekly(kind, &token).await else {
            return;
        };
        let redraw = {
            let mut state = app.borrow_mut();
            if state.revision != revision
                || state.settings.tmdb_token != token
                || state.family.locked
                || state.language_filter(kind) != language
            {
                return;
            }
            let Some(catalog) = state.browse_catalog(kind) else {
                return;
            };
            let matches = movie_discovery::available_online(
                catalog,
                &Item {
                    kind,
                    ..Item::default()
                },
                &titles,
            );
            let ids = matches.ids_for(language);
            let mut indices: Vec<_> = if ids.is_empty() {
                vec![]
            } else {
                let allowed = catalog.effective_language(language);
                let mut ranks = HashMap::new();
                for (i, id) in ids.iter().enumerate() {
                    ranks.entry(id.as_str()).or_insert(i);
                }
                catalog
                    .unique_titles(kind)
                    .filter(|(i, item)| {
                        ranks.contains_key(item.id.as_str())
                            && catalog.matches_language(*i, allowed)
                    })
                    .map(|(i, item)| (ranks[item.id.as_str()], i))
                    .collect()
            };
            indices.sort_unstable();
            let ready = !indices.is_empty();
            state.weekly.insert(
                kind,
                Weekly {
                    revision,
                    language,
                    retry: io::now() + 6 * 3600,
                    indices: indices.into_iter().map(|(_, i)| i).collect(),
                },
            );
            ready
                && state.view.kind() == Some(kind)
                && !state.document.hidden()
                && state.detail.is_none()
                && state.playback.is_none()
                && state.query.trim().is_empty()
                && state.page == 0
                && state.catalog_filter.is_all()
                && state.collection.is_none()
                && state.element("content").scroll_top() == 0
                && state
                    .document
                    .active_element()
                    .is_none_or(|el| !state.element("content").contains(Some(&el)))
        };
        if redraw {
            ui::render_content(&app);
        }
    });
}
