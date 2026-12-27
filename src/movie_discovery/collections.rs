use super::{Catalog, Item, Kind, LanguageFilter, Release, fold, identity, lookup_title, release};
use std::collections::HashSet;

fn stem(title: &str) -> Option<String> {
    let name = lookup_title(title);
    let prefix = name.split_once(':').map_or(name.as_str(), |(head, _)| head);
    let normalized = fold(prefix);
    let head = if let Some((head, tail)) = normalized.rsplit_once(' ')
        && (tail.parse::<u8>().is_ok_and(|n| (1..=30).contains(&n))
            || matches!(tail, "ii" | "iii" | "iv" | "vi" | "vii" | "viii" | "ix"))
    {
        head.strip_suffix(" part")
            .or_else(|| head.strip_suffix(" deel"))
            .unwrap_or(head)
    } else {
        &normalized
    };
    (head.len() >= 5 && head.split_ascii_whitespace().count() >= 2).then(|| head.to_owned())
}

pub(crate) fn missing(films: &[&Item]) -> Option<u8> {
    let mut numbers = std::collections::BTreeSet::new();
    let mut expected = None;
    for movie in films {
        let title = lookup_title(&movie.title);
        let head = title.split(':').next()?;
        let Some(n) = fold(head)
            .split_whitespace()
            .next_back()
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|n| (1..=30).contains(n))
        else {
            continue;
        };
        let prefix = stem(head)?;
        if expected.as_ref().is_some_and(|s| s != &prefix) {
            return None;
        }
        expected = Some(prefix);
        numbers.insert(n);
    }
    (*numbers.first()?..*numbers.last()?).find(|n| !numbers.contains(n))
}

// Prefer explicit provider collection IDs. Keep a conservative fallback for numbered sequels.
pub(crate) fn ordered<'a>(
    catalog: &'a Catalog,
    selected: &Item,
    language: LanguageFilter,
    today: Release,
) -> Vec<&'a Item> {
    let fallback = if selected.collection_id == 0 {
        let Some(stem) = stem(&selected.title) else {
            return Vec::new();
        };
        Some(stem)
    } else {
        None
    };
    let lang = catalog.effective_language(language);
    let mut keys = HashSet::new();
    let mut series = Vec::new();
    for (index, item) in catalog.unique_titles(Kind::Movie) {
        if item.collection_id != selected.collection_id || !catalog.matches_language(index, lang) {
            continue;
        }
        if let Some(name) = &fallback
            && (!catalog.folded_title(index).contains(name)
                || stem(&item.title).as_ref() != Some(name))
        {
            continue;
        }
        let Some(date) = release(item).filter(|date| *date <= today) else {
            continue;
        };
        if keys.insert(identity(item)) {
            series.push((date, item));
        }
    }
    if series.len() < 2 {
        return Vec::new();
    }
    series.sort_by_key(|(date, _)| *date);
    series.into_iter().map(|(_, item)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movie_discovery::{rated_shelves, release_field};

    fn movie(id: &str, title: &str, year: &str) -> Item {
        Item {
            id: id.into(),
            kind: Kind::Movie,
            title: title.into(),
            year: year.into(),
            ..Item::default()
        }
    }

    #[test]
    fn only_numbers_in_the_same_franchise_establish_gaps() {
        let a = movie("a", "North Road 1", "2000");
        let b = movie("b", "North Road 3", "2004");
        let c = movie("c", "East Road 3", "2004");
        assert_eq!(missing(&[&a, &b]), Some(2));
        assert_eq!(missing(&[&a, &c]), None);
    }
    #[test]
    fn installments_use_explicit_ids_then_numbered_titles_and_release_dates() {
        let day = release_field("2026-03-05").unwrap();
        let items = vec![
            movie("3", "Orbit Dawn Part 3", "2023"),
            movie("1", "Orbit Dawn", "2018"),
            movie("2", "Orbit Dawn II", "2021"),
            movie("4", "Orbit Dawn Part 3", "2023"),
            movie("5", "Orbit Dawn Returns", "2022"),
            movie("6", "Orbit Dawn Part 4", "2099"),
        ];
        let mut titles = items.clone();
        let catalog = Catalog::new(items);
        let ids = |catalog: &Catalog| {
            ordered(catalog, &catalog.items[0], LanguageFilter::All, day)
                .into_iter()
                .map(|i| i.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&catalog), ["1", "2", "3"]);
        titles[0].collection_id = 81;
        titles[4].collection_id = 81;
        assert_eq!(ids(&Catalog::new(titles)), ["5", "3"]);
    }

    #[test]
    fn recency_and_view_counts_do_not_fall_back_to_release_year_or_rating() {
        let day = release_field("2026-03-05").unwrap();
        let mut first = movie("1", "Orbit", "2020");
        first.added_at = crate::catalog::added_timestamp("1735696000000");
        first.weekly_views = 900;
        first.duration = "01:28:00".into();
        let mut second = movie("2", "Dawn", "2021");
        second.added_at = crate::catalog::added_timestamp("1735697000");
        second.weekly_views = 40;
        second.duration = "01:30:00".into();
        let mut third = movie("3", "Evergreen", "2025");
        third.rating = "9.2".into();
        third.added_at = crate::catalog::added_timestamp("3399200000");
        let catalog = Catalog::new(vec![first, second, third]);
        let shelves = rated_shelves(
            &catalog,
            Kind::Movie,
            day,
            LanguageFilter::All,
            &HashSet::new(),
        );
        assert_eq!(shelves.added, [1, 0]);
        assert_eq!(shelves.weekly, [0, 1]);
        assert_eq!(shelves.short, [0]);
        assert!(shelves.gems.is_empty());
    }
}
