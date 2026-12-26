use crate::catalog::{Item, Kind, fold};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

fn phrase(text: &str, term: &str) -> bool {
    text.match_indices(term).any(|(start, hit)| {
        let end = start + hit.len();
        (start == 0 || text.as_bytes()[start - 1] == b' ')
            && (end == text.len() || text.as_bytes()[end] == b' ')
    })
}

fn any(text: &str, terms: &[&str]) -> bool {
    terms.iter().any(|term| phrase(text, term))
}

pub(crate) fn broadcast(item: &Item) -> bool {
    if item.kind != Kind::Movie {
        return false;
    }
    let category = fold(&item.category);
    let title = fold(&item.title);
    if !category
        .split_whitespace()
        .chain(title.split_whitespace())
        .any(|word| {
            matches!(
                word,
                "spt"
                    | "boxing"
                    | "kickboxing"
                    | "kickbox"
                    | "kickboksen"
                    | "kickboks"
                    | "kick"
                    | "ufc"
                    | "mma"
                    | "boksen"
                    | "glory"
                    | "f1"
                    | "formule"
                    | "formula"
                    | "formel"
                    | "formula1"
                    | "formule1"
                    | "motogp"
                    | "sports"
                    | "sport"
                    | "sporten"
                    | "motorsport"
                    | "vechtsport"
                    | "vechtsporten"
            )
        })
    {
        return false;
    }
    if any(
        &title,
        &[
            "the movie",
            "de film",
            "the film",
            "le film",
            "der film",
            "documentary",
            "documentaire",
        ],
    ) || any(
        &category,
        &["documentaries", "documentaires", "documentary"],
    ) {
        return false;
    }
    if title
        .strip_prefix("f1 ")
        .is_some_and(|year| year.len() == 4 && year.bytes().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    if phrase(&category, "spt") || phrase(&title, "glory collision") {
        return true;
    }
    let race = [
        "f1",
        "formula 1",
        "formule 1",
        "formula one",
        "formel 1",
        "formule1",
        "formula1",
        "motogp",
    ];
    let combat = [
        "kickboxing",
        "kickbox",
        "kickboksen",
        "kickboks",
        "kick boxing",
        "ufc",
        "mma",
        "boxing",
        "boksen",
    ];
    let events = [
        "grand prix",
        "gp",
        "qualifying",
        "qualification",
        "kwalificatie",
        "sprint",
        "race",
        "training",
        "practice",
        "vrije training",
        "voorbeschouwing",
        "nabeschouwing",
        "highlights",
        "replay",
        "round",
        "prelims",
        "main card",
        "fight night",
        "gala",
        "vs",
        "weigh in",
        "live",
    ];
    let race_title = any(&title, &race);
    let combat_title = any(&title, &combat);
    let event = any(&title, &events);
    let sports = any(
        &category,
        &[
            "sports",
            "sport",
            "sporten",
            "motorsport",
            "vechtsport",
            "vechtsporten",
            "combat sports",
        ],
    );
    if any(&category, &race)
        || any(&category, &combat)
        || any(
            &category,
            &[
                "sports replays",
                "sport herhalingen",
                "sport evenementen",
                "sports events",
            ],
        )
    {
        return true;
    }
    if sports && (race_title || combat_title || event || phrase(&title, "glory")) {
        return true;
    }
    if !race_title && !combat_title && !phrase(&title, "glory") {
        return false;
    }
    if event {
        return true;
    }
    if any(
        &title,
        &["ufc", "glory", "kickbox", "kickboksen", "kickboxing", "mma"],
    ) && title
        .split_whitespace()
        .skip_while(|word| {
            !matches!(
                *word,
                "ufc" | "glory" | "kickbox" | "kickboksen" | "kickboxing" | "mma"
            )
        })
        .nth(1)
        .is_some_and(|s| s.len() <= 3 && s.bytes().all(|c| c.is_ascii_digit()))
    {
        return true;
    }
    race_title
        && any(
            &title,
            &["fp1", "fp2", "fp3", "q1", "q2", "q3", "paddock", "warm up"],
        )
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Approval {
    title: String,
    category: String,
    year: String,
}

pub(crate) fn restricted(item: &Item) -> bool {
    item.adult
        || [&item.category, &item.title].iter().any(|s| {
            s.contains("18+")
                || any(
                    &fold(s),
                    &["xxx", "adult", "adults", "porn", "erotica", "volwassenen"],
                )
        })
}

impl Approval {
    pub(crate) fn for_title(item: &Item) -> Option<Self> {
        if !matches!(item.kind, Kind::Movie | Kind::Series)
            || item.id.is_empty()
            || item.title.trim().is_empty()
            || broadcast(item)
            || restricted(item)
        {
            return None;
        }
        Some(Self {
            title: item.title.clone(),
            category: item.category.clone(),
            year: item.year.clone(),
        })
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub(crate) struct Allowed {
    movies: HashMap<String, Approval>,
    series: HashMap<String, Approval>,
}

impl Allowed {
    fn entries(&self, kind: Kind) -> Option<&HashMap<String, Approval>> {
        match kind {
            Kind::Movie => Some(&self.movies),
            Kind::Series => Some(&self.series),
            _ => None,
        }
    }

    pub(crate) fn titles(&self) -> Vec<(Kind, &str, &str)> {
        self.movies
            .iter()
            .map(|(id, item)| (Kind::Movie, id.as_str(), item.title.as_str()))
            .chain(
                self.series
                    .iter()
                    .map(|(id, item)| (Kind::Series, id.as_str(), item.title.as_str())),
            )
            .collect()
    }

    pub(crate) fn revoke(&mut self, kind: Kind, id: &str) -> bool {
        match kind {
            Kind::Movie => self.movies.remove(id).is_some(),
            Kind::Series => self.series.remove(id).is_some(),
            _ => false,
        }
    }

    pub(crate) fn any(&self, kind: Kind) -> bool {
        self.entries(kind)
            .is_some_and(|entries| !entries.is_empty())
    }

    pub(crate) fn contains(&self, item: &Item) -> bool {
        !item.adult
            && self
                .entries(item.kind)
                .and_then(|entries| entries.get(&item.id))
                .is_some_and(|entry| {
                    entry.title == item.title
                        && entry.category == item.category
                        && entry.year == item.year
                })
    }

    pub(crate) fn toggle(&mut self, kind: Kind, id: String, approval: Approval) {
        let entries = match kind {
            Kind::Movie => &mut self.movies,
            Kind::Series => &mut self.series,
            _ => return,
        };
        if entries.get(&id) == Some(&approval) {
            entries.remove(&id);
        } else {
            entries.insert(id, approval);
        }
    }

    pub(crate) fn approved(&self, kind: Kind, id: &str, approval: &Approval) -> bool {
        self.entries(kind).and_then(|entries| entries.get(id)) == Some(approval)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approval_review_revokes_only_the_selected_kind_without_regranting() {
        let item = title("Star", "Group 1");
        let grant = Approval::for_title(&item).unwrap();
        let mut allowed = Allowed::default();
        for kind in [Kind::Movie, Kind::Series] {
            allowed.toggle(kind, item.id.clone(), grant.clone());
        }
        assert_eq!(allowed.titles().len(), 2);
        assert!(allowed.revoke(Kind::Series, &item.id));
        assert!(!allowed.revoke(Kind::Series, &item.id));
        assert_eq!(
            allowed.titles(),
            vec![(Kind::Movie, item.id.as_str(), "Star")]
        );
    }

    fn title(name: &str, category: &str) -> Item {
        Item {
            kind: Kind::Movie,
            id: "1".into(),
            title: name.into(),
            category: category.into(),
            ..Item::default()
        }
    }
    #[test]
    fn distinguishes_event_feeds_from_stories_about_sport() {
        for name in [
            "Formula 1 - Free Practice 1",
            "F1 Grand Prix",
            "Kickboxing: main card",
            "Kickbox 42",
            "Glory 98",
            "Formule 1 - Kwalificatie",
            "UFC 200",
        ] {
            assert!(broadcast(&title(name, "Group 1")), "{name}");
        }
        for name in [
            "The Kickboxer",
            "F1 The Movie",
            "A Story of Glory",
            "Glory (2023)",
            "Kickboxing Documentary",
            "Formula One Dreams",
            "The Grand Prix",
            "F1 (2025)",
        ] {
            assert!(!broadcast(&title(name, "Group 1")), "{name}");
        }
        assert!(broadcast(&title("Round 5", "Sport")));
        assert!(broadcast(&title("Collision 5", "|SPT| GLORY")));
        assert!(broadcast(&title("Main card", "|SPT| Group A")));
        assert!(broadcast(&title("GP 3 - Qualifying", "|L1| FORMULE 1")));
        assert!(broadcast(&title("GLORY Collision 5", "Group A")));
        assert!(broadcast(&title("F1 FP2", "Group A")));
        assert!(!broadcast(&title("SPT Dreams", "Drama")));
        assert!(!broadcast(&title("The Boxer", "Sport Movies")));
        assert!(!broadcast(&title("F1 (2025)", "Sport")));
        assert!(broadcast(&title("F1 Q3", "Group A")));
        assert!(!broadcast(&title("A racing documentary", "Formula 1")));
        assert!(!broadcast(&Item {
            kind: Kind::Series,
            ..title("Round 1", "Boxing")
        }));
    }

    #[test]
    fn require_an_explicit_match_and_reject_reassigned_ids() {
        let mut allowed = Allowed::default();
        let item = title("Star", "Group 1");
        assert!(!allowed.any(Kind::Movie));
        assert!(!allowed.contains(&item));
        let grant = Approval::for_title(&item).unwrap();
        allowed.toggle(item.kind, item.id.clone(), grant.clone());
        assert!(allowed.contains(&item));
        assert!(!allowed.contains(&Item {
            adult: true,
            ..item.clone()
        }));
        assert!(allowed.approved(item.kind, &item.id, &grant));
        for other in [
            title("Star 2", "Group 1"),
            title("Star", "Group 2"),
            Item {
                year: "2020".into(),
                ..item.clone()
            },
            Item {
                kind: Kind::Series,
                ..item.clone()
            },
            Item {
                kind: Kind::Live,
                ..item.clone()
            },
        ] {
            assert!(!allowed.contains(&other));
        }
        assert!(Approval::for_title(&title("Unknown", "18+")).is_none());
        assert!(Approval::for_title(&title("Unknown", "Adult")).is_none());
        allowed.toggle(item.kind, item.id.clone(), grant);
        assert!(!allowed.contains(&item));
    }
}
