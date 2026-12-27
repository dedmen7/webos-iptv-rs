use super::{App, Backup, LIBRARY_KEY, Library, vault};
use crate::catalog::{Item, Kind};
use crate::web::io;
use std::collections::HashMap;

impl Library {
    pub(in crate::web) fn restore_change(&mut self, key: &str, previous: Option<i64>) {
        self.progress_changes.remove(key);
        if let Some(time) = previous {
            self.progress_changes.insert(key.to_owned(), time);
        }
    }

    fn timestamp(&self, key: &str) -> i64 {
        self.watching
            .get(key)
            .map(|d| d.updated)
            .into_iter()
            .chain(self.progress_changes.get(key).copied())
            .max()
            .unwrap_or_default()
    }

    fn copy_position(&mut self, incoming: &Self, origin: &str, local: &str) {
        self.positions.remove(local);
        if let Some(&time) = incoming.positions.get(origin)
            && time.is_finite()
            && time > 0.
        {
            self.positions.insert(local.to_owned(), time);
        }
        if incoming.watched.contains(origin) {
            self.watched.insert(local.to_owned());
        } else {
            self.watched.remove(local);
        }
    }
}

// Pull only catalog identities. A saved direct stream or artwork URL can include the other device's account.
pub(in crate::web) fn local_item(state: &App, local: &str, item: &Item) -> Item {
    let same_title = |candidate: &&Item| {
        candidate.kind == item.kind
            && candidate.id == item.id
            && candidate.title == item.title
            && (item.year.is_empty() || candidate.year.is_empty() || item.year == candidate.year)
    };
    let saved = match item.kind {
        Kind::Movie => state.library.recent.get(local),
        Kind::Series => state.library.series.get(local).map(|p| &p.series),
        _ => None,
    };
    if let Some(existing) = saved
        .filter(same_title)
        .or_else(|| state.library.favorites.get(local).filter(same_title))
        .or_else(|| crate::web::discovery_item(state, item.kind, &item.id).filter(same_title))
    {
        let mut result = existing.clone();
        result.adult |= item.adult;
        return result;
    }
    Item {
        kind: item.kind,
        id: item.id.clone(),
        title: item.title.clone(),
        year: item.year.clone(),
        category: item.category.clone(),
        extension: item.extension.clone(),
        adult: item.adult,
        ..Item::default()
    }
}

impl Backup {
    pub(in crate::web) fn newer_progress(&self, state: &App) -> HashMap<String, String> {
        let mut changes = HashMap::new();
        if state.storage.recovery
            || state.family.locked
            || state.family.entering()
            || !state.settings.source.configured()
            || !state
                .settings
                .active_profile()
                .is_some_and(|p| p.same_account(&self.0.source))
        {
            return changes;
        }
        let source = self.0.library_id();
        let scopes: HashMap<_, _> = state
            .settings
            .viewers
            .iter()
            .filter(|&id| {
                self.0.viewers.iter().any(|other| other == id)
                    && self.0.viewers.name(id) == state.settings.viewers.name(id)
            })
            .map(|id| (id.source(&source), id.source(&state.source_key)))
            .collect();
        let latest = io::now() + 300;
        let incoming = &self.1;
        for key in incoming
            .watching
            .keys()
            .chain(incoming.progress_changes.keys())
        {
            let Some((scope, title)) = key.split_once(':') else {
                continue;
            };
            let Some(target) = scopes.get(scope) else {
                continue;
            };
            let local = format!("{target}:{title}");
            let time = incoming.timestamp(key);
            if time <= state.library.timestamp(&local) || time > latest {
                continue;
            }
            let valid = match title.split_once(':') {
                Some(("Movie", id)) if !id.is_empty() => {
                    if incoming.watching.contains_key(key) {
                        incoming
                            .recent
                            .get(key)
                            .is_some_and(|item| item.kind == Kind::Movie && item.id == id)
                            && incoming.positions.get(key).is_some_and(|pos| *pos > 0.)
                    } else {
                        incoming.progress_changes.contains_key(key)
                    }
                }
                Some(("Series", id)) if !id.is_empty() => {
                    incoming.series.get(key).is_some_and(|p| {
                        p.series.kind == Kind::Series
                            && p.series.id == id
                            && !p.episode_id.is_empty()
                    })
                }
                _ => false,
            };
            if valid {
                changes.insert(key.clone(), local);
            }
        }
        changes
    }

    pub(in crate::web) fn merge_progress(&self, state: &App) -> Option<(Library, usize)> {
        let (merged, count) = self.staged_progress(state)?;
        vault::save(LIBRARY_KEY, &merged).then_some((merged, count))
    }
    pub(in crate::web) fn staged_progress(&self, state: &App) -> Option<(Library, usize)> {
        let changes = self.newer_progress(state);
        if changes.is_empty() {
            return None;
        }
        // Keep the live library untouched until the single encrypted write succeeds.
        let mut merged: Library =
            serde_json::from_slice(&serde_json::to_vec(&state.library).ok()?).ok()?;
        let incoming = &self.1;
        for (origin, local) in &changes {
            merged.watching.remove(local);
            merged.restore_change(local, incoming.progress_changes.get(origin).copied());
            if let Some(details) = incoming.watching.get(origin).cloned() {
                merged.watching.insert(local.clone(), details);
            }
            if let Some(series) = incoming.series.get(origin) {
                let (scope, _) = origin.split_once(':')?;
                let (dest, _) = local.split_once(':')?;
                if let Some(previous) = merged.series.get(local) {
                    merged
                        .positions
                        .remove(&format!("{dest}:Episode:{}", previous.episode_id));
                }
                let episode = format!("Episode:{}", series.episode_id);
                merged.copy_position(
                    incoming,
                    &format!("{scope}:{episode}"),
                    &format!("{dest}:{episode}"),
                );
                merged.series.insert(
                    local.clone(),
                    crate::series::SeriesProgress {
                        series: local_item(state, local, &series.series),
                        episode_id: series.episode_id.clone(),
                        season: series.season,
                        episode: series.episode,
                        finished: series.finished,
                    },
                );
            } else {
                merged.recent.remove(local);
                if let Some(item) = incoming.recent.get(origin) {
                    merged
                        .recent
                        .insert(local.clone(), local_item(state, local, item));
                }
                merged.copy_position(incoming, origin, local);
            }
        }
        Some((merged, changes.len()))
    }
}
