use super::{Catalog, Item, LiveGroups, fold, live_feed_identity};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Metadata {
    pub title: String,
    pub logo: String,
    pub guide: String,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Layout {
    pub merge: bool,
    pub order: HashMap<String, usize>,
    pub hidden: HashSet<String>,
    pub overrides: HashMap<String, Metadata>,
    pub preferred: HashSet<String>,
}

fn guide_id(item: &Item) -> Option<&str> {
    let id = item.epg_id.trim();
    (!["", "-", "0", "none", "null", "unknown", "n/a"]
        .iter()
        .any(|missing| id.eq_ignore_ascii_case(missing)))
    .then_some(id)
}

impl Catalog {
    pub(crate) fn original_channels(&self) -> impl Iterator<Item = &Item> {
        self.items
            .iter()
            .enumerate()
            .map(|(index, item)| self.originals.get(&index).unwrap_or(item))
    }

    fn original_title(&self, index: usize) -> &str {
        self.originals
            .get(&index)
            .map_or(&self.items[index].title, |m| &m.title)
    }

    pub(crate) fn variants<'a>(
        &'a self,
        id: &str,
        hidden: &HashSet<String>,
        groups: Option<&LiveGroups>,
    ) -> Vec<&'a Item> {
        let Some(index) = self.items.iter().position(|row| row.id == id) else {
            return vec![];
        };
        let row = &self.items[index];
        let (Some(epg), Some(identity)) = (
            guide_id(row),
            live_feed_identity(self.original_title(index)),
        ) else {
            return vec![];
        };
        let mut variants: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter(|(idx, other)| {
                row.adult == other.adult
                    && other.epg_id.trim().eq_ignore_ascii_case(epg)
                    && !hidden.contains(&other.id)
                    && groups.is_none_or(|groups| !groups.hidden.contains(&other.category))
                    && live_feed_identity(self.original_title(*idx)).as_ref() == Some(&identity)
            })
            .map(|(_, item)| item)
            .collect();
        // Automatic selection uses the first feed in the configured group order.
        if let Some(groups) = groups.filter(|groups| !groups.order.is_empty()) {
            variants.sort_by_key(|row| {
                groups
                    .order
                    .iter()
                    .position(|name| name == &row.category)
                    .unwrap_or(usize::MAX)
            });
        }
        variants
    }

    pub(crate) fn shifted_channels(
        &self,
        order: &HashMap<String, usize>,
        pos: usize,
        other: usize,
    ) -> HashMap<String, usize> {
        let mut updated = order.clone();
        let mut visible = Vec::new();
        for (index, row) in self.guide_channels().enumerate() {
            if updated.remove(&row.id).is_some() || index == pos || index == other {
                let target = if index == pos {
                    other
                } else if index == other {
                    pos
                } else {
                    index
                };
                visible.push((target, &row.id));
            }
        }
        // Keep the relative positions of hidden channels when they reappear.
        let reserved: HashSet<_> = updated.values().copied().collect();
        visible.sort_by_key(|(index, _)| *index);
        let ranks = (0..).filter(|rank| !reserved.contains(rank));
        for ((_, id), rank) in visible.into_iter().zip(ranks) {
            updated.insert(id.clone(), rank);
        }
        updated
    }

    pub(crate) fn apply_channels(&mut self, groups: Option<&LiveGroups>, layout: &Layout) {
        self.apply_live_groups(groups.unwrap_or(&LiveGroups::default()));
        for (index, original) in self.originals.drain() {
            let item = &mut self.items[index];
            *item = original;
            self.normalized[index] = fold(&item.title);
        }
        if !layout.overrides.is_empty() {
            for (index, row) in self.items.iter_mut().enumerate() {
                let Some(meta) = layout.overrides.get(&row.id) else {
                    continue;
                };
                self.originals.insert(index, row.clone());
                if !meta.title.is_empty() {
                    row.title.clone_from(&meta.title);
                    self.normalized[index] = fold(&row.title);
                }
                if !meta.logo.is_empty() && super::http_url(&meta.logo).is_some() {
                    row.poster.clone_from(&meta.logo);
                }
                if !meta.guide.is_empty() {
                    row.epg_id.clone_from(&meta.guide);
                }
            }
        }
        if !layout.merge
            && layout.hidden.is_empty()
            && layout.order.is_empty()
            && layout.preferred.is_empty()
        {
            return;
        }
        let mut order = self
            .live_order
            .take()
            .unwrap_or_else(|| (0..self.items.len()).collect());
        if !layout.hidden.is_empty() {
            order.retain(|&idx| !layout.hidden.contains(&self.items[idx].id));
        }
        if layout.merge || !layout.preferred.is_empty() {
            let identity = |idx: usize| {
                let row = &self.items[idx];
                Some((
                    guide_id(row)?.to_ascii_lowercase(),
                    live_feed_identity(self.original_title(idx))?,
                    row.adult,
                ))
            };
            let preferred: HashMap<_, _> = order
                .iter()
                .copied()
                .filter(|&idx| layout.preferred.contains(&self.items[idx].id))
                .filter_map(|idx| Some((identity(idx)?, idx)))
                .collect();
            let mut seen = HashSet::new();
            let mut ids = HashSet::new();
            let mut output = Vec::with_capacity(order.len());
            for idx in order {
                let row = &self.items[idx];
                if layout.merge && !row.id.is_empty() && !ids.insert((row.id.as_str(), row.adult)) {
                    continue;
                }
                // A title alone could collapse unrelated regional channels or time shifts.
                if let Some(key) = identity(idx) {
                    let chosen = preferred.get(&key);
                    if (layout.merge || chosen.is_some()) && !seen.insert(key) {
                        continue;
                    }
                    output.push(chosen.copied().unwrap_or(idx));
                } else {
                    output.push(idx);
                }
            }
            order = output;
        }
        if !layout.order.is_empty() {
            // Only reorder the slots belonging to customized channels. Hidden rows
            // and merged feeds can change their absolute offsets at any time.
            let mut slots = Vec::new();
            let mut adjusted = Vec::new();
            for (pos, &idx) in order.iter().enumerate() {
                if let Some(&rank) = layout.order.get(&self.items[idx].id) {
                    slots.push(pos);
                    adjusted.push((rank, idx));
                }
            }
            adjusted.sort_by_key(|&(rank, _)| rank);
            for (slot, (_, idx)) in slots.into_iter().zip(adjusted) {
                order[slot] = idx;
            }
        }
        self.live_order = Some(order);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Kind;

    fn row(id: &str, title: &str, epg: &str) -> Item {
        Item {
            id: id.into(),
            title: title.into(),
            epg_id: epg.into(),
            kind: Kind::Live,
            stream: format!("https://host/{id}"),
            ..Default::default()
        }
    }

    fn visible(c: &Catalog) -> Vec<&str> {
        c.guide_channels().map(|r| r.id.as_str()).collect()
    }

    #[test]
    fn prefer_one_feed_without_merging_unrelated_or_hidden_channels() {
        let mut c = Catalog::new(vec![
            row("1", "Alpha HD", "a"),
            row("2", "Alpha FHD", "a"),
            row("3", "Alpha 4K", "A"),
            row("4", "Alpha", "b"),
            row("5", "Alpha +1", "a"),
            row("6", "Bravo", ""),
            row("7", "Bravo", ""),
            row("8", "Charlie", "c"),
            row("9", "Charlie HD", "c"),
        ]);
        let mut layout = Layout::default();
        assert_eq!(c.variants("2", &layout.hidden, None).len(), 3);
        layout.preferred.insert("3".into());
        c.apply_channels(None, &layout);
        assert_eq!(visible(&c), ["3", "4", "5", "6", "7", "8", "9"]);
        layout.merge = true;
        layout.hidden.insert("3".into());
        c.apply_channels(None, &layout);
        assert_eq!(visible(&c), ["1", "4", "5", "6", "7", "8"]);
        let pair = c.live_neighbors(&c.items[0], false).unwrap();
        assert_eq!((&*pair.0.id, &*pair.1.id), ("8", "4"));
    }

    #[test]
    fn shift_after_hiding_a_channel_moves_only_one_visible_slot() {
        let mut c = Catalog::new(
            (1..=5)
                .map(|id| row(&id.to_string(), "Alpha", ""))
                .collect(),
        );
        let mut layout = Layout::default();
        for pos in [1, 2] {
            layout.order = c.shifted_channels(&layout.order, pos, pos + 1);
            c.apply_channels(None, &layout);
        }
        assert_eq!(visible(&c), ["1", "3", "4", "2", "5"]);
        layout.hidden.insert("1".into());
        c.apply_channels(None, &layout);
        layout.order = c.shifted_channels(&layout.order, 2, 1);
        c.apply_channels(None, &layout);
        assert_eq!(visible(&c), ["3", "2", "4", "5"]);
        layout.hidden.clear();
        c.apply_channels(None, &layout);
        assert_eq!(visible(&c), ["1", "3", "2", "4", "5"]);
    }

    #[test]
    fn automatic_feed_uses_the_first_visible_group() {
        let mut channels = vec![row("1", "Alpha HD", "a"), row("2", "Alpha FHD", "a")];
        channels[1].category = "First".into();
        let mut c = Catalog::new(channels);
        let groups = LiveGroups {
            order: vec!["First".into()],
            ..Default::default()
        };
        let layout = Layout {
            merge: true,
            ..Default::default()
        };
        c.apply_channels(Some(&groups), &layout);
        assert_eq!(visible(&c), ["2"]);
        assert_eq!(c.variants("1", &layout.hidden, Some(&groups))[0].id, "2");
    }

    #[test]
    fn custom_order_and_labels_restore_the_original_feed() {
        let mut c = Catalog::new(vec![row("1", "Alpha", "a"), row("2", "Bravo", "b")]);
        let mut layout = Layout::default();
        layout.order.insert("1".into(), 1);
        layout.order.insert("2".into(), 0);
        layout.overrides.insert(
            "2".into(),
            Metadata {
                title: "Evening".into(),
                logo: "https://host/icon".into(),
                guide: "c".into(),
            },
        );
        c.apply_channels(None, &layout);
        assert_eq!(visible(&c), ["2", "1"]);
        assert_eq!(c.items[1].epg_id, "c");
        assert_eq!(c.original_channels().nth(1).unwrap().title, "Bravo");
        assert_eq!(c.normalized[1], "evening");
        c.apply_channels(None, &Layout::default());
        assert_eq!(visible(&c), ["1", "2"]);
        assert_eq!(c.items[1].epg_id, "b");
        assert_eq!(c.normalized[1], "bravo");
        assert!(c.items[1].poster.is_empty());
    }
}
