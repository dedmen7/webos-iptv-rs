use super::release;
use crate::catalog::{Catalog, Genre, Kind, LanguageFilter};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

pub(crate) const SHELF_CARDS: usize = 4;

#[derive(Debug, PartialEq)]
pub(crate) enum Group {
    Genre(Genre),
    Category(String),
    Year(i32),
}

pub(crate) struct Selection {
    pub group: Group,
    pub indices: Arc<[usize]>,
}

pub(crate) struct GroupIndex {
    kind: Kind,
    language: LanguageFilter,
    selections: Arc<[Selection]>,
}

impl GroupIndex {
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn bytes(&self) -> usize {
        self.selections
            .iter()
            .map(|row| {
                std::mem::size_of::<Selection>() + std::mem::size_of_val(row.indices.as_ref())
            })
            .sum()
    }
}

impl Catalog {
    pub(crate) fn selections(&self, kind: Kind, language: LanguageFilter) -> Arc<[Selection]> {
        let language = self.effective_language(language);
        let mut slot = self.group_index.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(index) = slot.as_ref()
            && index.kind == kind
            && index.language == language
        {
            return index.selections.clone();
        }
        let selections = self.index_selections(kind, language);
        *slot = Some(GroupIndex {
            kind,
            language,
            selections: selections.clone(),
        });
        selections
    }

    fn index_selections(&self, kind: Kind, language: LanguageFilter) -> Arc<[Selection]> {
        let mut genres = BTreeMap::<Genre, Vec<usize>>::new();
        let mut groups = HashMap::<&str, Vec<usize>>::new();
        let mut years = BTreeMap::<i32, Vec<usize>>::new();
        let sparse = self.genres_for(language).len() < 4;
        for (index, item) in self.items.iter().enumerate() {
            if item.kind != kind || !self.matches_language(index, language) {
                continue;
            }
            for &genre in &item.genres {
                genres.entry(genre).or_default().push(index);
            }
            if !item.category.trim().is_empty() {
                groups.entry(&item.category).or_default().push(index);
            }
            if sparse && let Some(date) = release(item) {
                years.entry(date.year).or_default().push(index);
            }
        }
        let mut selections = Vec::new();
        if genres.len() > 1 || groups.is_empty() {
            selections.extend(genres.into_iter().map(|(genre, indices)| Selection {
                group: Group::Genre(genre),
                indices: indices.into(),
            }));
        }
        // Keep only the largest previews. The category picker still lists every group.
        let mut categories: Vec<_> = groups.into_iter().collect();
        categories.sort_unstable_by_key(|(name, indices)| (Reverse(indices.len()), *name));
        selections.extend(
            categories
                .into_iter()
                .take(6)
                .map(|(name, indices)| Selection {
                    group: Group::Category(name.to_owned()),
                    indices: indices.into(),
                }),
        );
        if years.len() > 1 {
            selections.extend(
                years
                    .into_iter()
                    .rev()
                    .filter(|(_, hits)| hits.len() >= SHELF_CARDS)
                    .take(4)
                    .map(|(year, indices)| Selection {
                        group: Group::Year(year),
                        indices: indices.into(),
                    }),
            );
        }
        selections.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Item;

    #[test]
    fn sparse_recent_years_do_not_hide_full_older_rows() {
        let catalog = Catalog::new(
            (0..12)
                .map(|id| Item {
                    id: id.to_string(),
                    title: format!("Orbit {id}"),
                    kind: Kind::Movie,
                    year: (2025 - (id / 2).min(4)).to_string(),
                    ..Default::default()
                })
                .collect(),
        );
        let selections = catalog.selections(Kind::Movie, LanguageFilter::All);
        assert!(selections.iter().any(|row| row.group == Group::Year(2021)
            && row.indices.as_ref() == [8, 9, 10, 11]));
    }

    #[test]
    fn selections_keep_kind_language_and_fresh_catalog_indices() {
        let movie = |id: &str, title: &str, year: &str, genre| Item {
            id: id.into(),
            title: title.into(),
            year: year.into(),
            category: "Group A".into(),
            kind: Kind::Movie,
            genres: vec![genre],
            ..Default::default()
        };
        let mut catalog = Catalog::new(vec![
            movie("1", "EN | Alpha", "2021", Genre::Drama),
            movie("2", "EN | Beta", "2021", Genre::Thriller),
            movie("3", "FR | Gamma", "2022", Genre::Action),
            Item {
                kind: Kind::Series,
                ..movie("4", "EN | Delta", "2021", Genre::Thriller)
            },
            movie("6", "FR | Zeta", "2021", Genre::Drama),
            movie("7", "FR | Eta", "2021", Genre::Drama),
        ]);
        let first = catalog.selections(Kind::Movie, LanguageFilter::English);
        assert!(Arc::ptr_eq(
            &first,
            &catalog.selections(Kind::Movie, LanguageFilter::English)
        ));
        assert_eq!(first.len(), 3);
        assert_eq!(first[2].indices.as_ref(), &[0, 1]);
        let all = catalog.selections(Kind::Movie, LanguageFilter::All);
        assert_eq!(all.last().unwrap().group, Group::Year(2021));
        assert_eq!(all.last().unwrap().indices.as_ref(), &[0, 1, 4, 5]);
        let shows = catalog.selections(Kind::Series, LanguageFilter::All);
        assert_eq!(shows[0].indices.as_ref(), &[3]);
        catalog.append(vec![movie("5", "EN | Epsilon", "2021", Genre::Drama)]);
        let fresh = catalog.selections(Kind::Movie, LanguageFilter::All);
        assert_eq!(fresh.last().unwrap().indices.as_ref(), &[0, 1, 4, 5, 6]);
    }
}
