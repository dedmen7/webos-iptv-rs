use super::{
    Catalog, Genre, Item, Kind, LanguageFilter, Ranked, Release, fold, identity, imdb_score,
    known_imdb, quality, release,
};
use crate::imdb::{Index, Score};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Reaction {
    Pass,
    Like,
    Love,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Opinion {
    kind: Kind,
    id: String,
    imdb: Option<String>,
    title: (String, Option<i32>),
    #[serde(default)]
    display: String,
    genres: Vec<Genre>,
    credits: Vec<String>,
    pub reaction: Reaction,
}

fn credits(item: &Item) -> impl Iterator<Item = String> + '_ {
    item.director
        .split([',', ';', '|'])
        .take(2)
        .chain(item.cast.split([',', ';', '|']).take(4))
        .map(str::trim)
        .filter(|s| (3..=72).contains(&s.len()))
        .map(fold)
        .filter(|s| !matches!(s.as_str(), "" | "unknown" | "none" | "n a"))
}

impl Opinion {
    #[cfg(target_arch = "wasm32")]
    pub fn key(&self) -> String {
        format!("{:?}:{}", self.kind, self.id)
    }
    pub fn new(item: &Item, reaction: Reaction) -> Self {
        Self {
            kind: item.kind,
            id: item.id.clone(),
            imdb: known_imdb(item).map(String::from),
            title: identity(item),
            display: super::lookup_title(&item.title).chars().take(100).collect(),
            genres: item.genres.clone(),
            credits: credits(item).collect(),
            reaction,
        }
    }

    pub fn matches(&self, item: &Item) -> bool {
        self.kind == item.kind
            && (self.id == item.id
                || match (self.imdb.as_deref(), known_imdb(item)) {
                    (Some(a), Some(b)) => a == b,
                    _ => self.title == identity(item),
                })
    }
}

#[derive(Default)]
struct Interest {
    strength: isize,
    best: isize,
    title: String,
}

#[derive(Default)]
pub(crate) struct Taste {
    imdb_people: HashMap<(usize, u16), Interest>,
    rated: HashSet<u32>,
    genres: [isize; Genre::ALL.len()],
    // A missed bit rules out the person. A hit still requires the exact ID and role.
    people_present: [u64; 16],
    people: HashMap<String, isize>,
    rejected: HashMap<Kind, HashSet<String>>,
    rejected_ids: HashSet<String>,
    rejected_titles: HashSet<(Kind, (String, Option<i32>))>,
    pub seen: HashSet<String>,
}

impl Taste {
    pub fn prefer(&mut self, genres: &[Genre], weight: isize) {
        for &genre in genres {
            self.genres[genre as usize] += weight;
        }
    }

    pub fn learn(&mut self, item: &Item, weight: isize) {
        #[cfg(target_arch = "wasm32")]
        crate::imdb::with_index(|source| {
            if let Some(score) = source.and_then(|index| index.lookup(item))
                && !self.rated(Some(&score))
            {
                self.add_imdb(&score, &item.title, &item.genres, weight);
            }
        });
        self.prefer(&item.genres, weight);
        for person in credits(item) {
            *self.people.entry(person).or_default() += weight;
        }
    }

    pub fn add_imdb(&mut self, score: &Score, title: &str, genres: &[Genre], weight: isize) {
        for genre in score.genres().filter(|g| !genres.contains(g)) {
            self.prefer(&[genre], weight);
        }
        for (role, id) in score.people() {
            self.people_present[(id as usize >> 6) & 15] |= 1u64 << (id & 63);
            let entry = self.imdb_people.entry((role.min(2), id)).or_default();
            entry.strength += weight;
            if weight > entry.best && !title.is_empty() {
                entry.best = weight;
                entry.title = super::lookup_title(title).chars().take(88).collect();
            }
        }
    }

    pub fn reason(&self, score: &Score) -> Option<(usize, &str)> {
        score
            .people()
            .filter_map(|(role, id)| {
                let role = role.min(2);
                let interest = self.imdb_people.get(&(role, id))?;
                (interest.strength > 0 && !interest.title.is_empty()).then_some((role, interest))
            })
            .max_by_key(|(role, entry)| (entry.strength, std::cmp::Reverse(*role)))
            .map(|(role, interest)| (role, interest.title.as_str()))
    }

    pub fn rated(&self, score: Option<&Score>) -> bool {
        score.is_some_and(|s| self.rated.contains(&s.id))
    }

    pub fn rate(&mut self, votes: &[Opinion], index: Option<&Index>) {
        for vote in votes {
            let weight = match vote.reaction {
                Reaction::Pass => {
                    self.rejected
                        .entry(vote.kind)
                        .or_default()
                        .insert(vote.id.clone());
                    if let Some(id) = &vote.imdb {
                        self.rejected_ids.insert(id.clone());
                    }
                    self.rejected_titles.insert((vote.kind, vote.title.clone()));
                    -2
                }
                Reaction::Like => 3,
                Reaction::Love => 6,
            };
            if let Some(index) = index {
                let title = if vote.display.is_empty() {
                    &vote.title.0
                } else {
                    &vote.display
                };
                let source = Item {
                    kind: vote.kind,
                    title: title.clone(),
                    year: vote.title.1.map(|y| y.to_string()).unwrap_or_default(),
                    imdb: vote.imdb.clone().unwrap_or_default(),
                    ..Default::default()
                };
                if let Some(score) = index.lookup(&source) {
                    self.rated.insert(score.id);
                    self.add_imdb(&score, title, &vote.genres, weight);
                }
            }
            self.prefer(&vote.genres, weight);
            for credit in &vote.credits {
                *self.people.entry(credit.clone()).or_default() += weight;
            }
        }
    }

    // Resolve alternate editions only once the candidate can enter the shortlist.
    pub fn rejects(&self, item: &Item) -> bool {
        self.rejected.get(&item.kind).is_some_and(|ids| {
            ids.contains(&item.id)
                || known_imdb(item).is_some_and(|id| self.rejected_ids.contains(id))
                || self.rejected_titles.contains(&(item.kind, identity(item)))
        })
    }

    pub fn boost(&self, item: &Item, score: Option<&Score>) -> isize {
        let genre = genres(item, score)
            .map(|g| self.genres[g as usize])
            .sum::<isize>();
        let shared = score
            .filter(|_| !self.imdb_people.is_empty())
            .into_iter()
            .flat_map(Score::people)
            .filter(|&(_, id)| {
                self.people_present[(id as usize >> 6) & 15] & (1u64 << (id & 63)) != 0
            })
            .filter_map(|(role, id)| {
                self.imdb_people
                    .get(&(role.min(2), id))
                    .map(|entry| entry.strength * if role == 0 { 2 } else { 1 })
            })
            .sum::<isize>()
            .clamp(-12, 18);
        let cast = if shared != 0 || self.people.is_empty() {
            shared
        } else {
            credits(item)
                .filter_map(|p| self.people.get(&p))
                .sum::<isize>()
                .clamp(-8, 12)
        };
        genre.clamp(-20, 30) + cast
    }

    pub fn favorite(&self, item: &Item, score: Option<&Score>) -> Option<Genre> {
        genres(item, score)
            .filter(|&g| self.genres[g as usize] > 0)
            .max_by_key(|&g| self.genres[g as usize])
    }
}

pub(crate) fn genres<'a>(
    item: &'a Item,
    score: Option<&'a Score>,
) -> impl Iterator<Item = Genre> + 'a {
    item.genres.iter().copied().chain(
        score
            .into_iter()
            .flat_map(Score::genres)
            .filter(|g| !item.genres.contains(g)),
    )
}

// Blend small samples toward 6.7. This changes discovery order, never the displayed IMDb rating.
pub(crate) fn priority(affinity: isize, score: Option<&Score>) -> isize {
    let quality = score.map_or(0, |s| {
        let n = i64::from(s.votes());
        ((i64::from(s.tenths()) - 67) * n / (n + 3000)) as isize
    });
    affinity.saturating_mul(2).saturating_add(quality)
}

// Compare only the shortlist. Similar opening words are a hint, never a reason to drop a title.
pub(crate) fn varied(catalog: &Catalog, mut picks: Vec<usize>, limit: usize) -> Vec<usize> {
    if catalog.imdb_scores.is_none() || picks.len() < 3 {
        picks.truncate(limit);
        return picks;
    }
    let mut families = HashSet::new();
    let mut directors = HashMap::<u16, usize>::new();
    let mut result = Vec::with_capacity(limit);
    let mut deferred = Vec::new();
    for index in picks {
        let title = fold(&super::lookup_title(&catalog.items[index].title));
        let mut words = title
            .split_whitespace()
            .skip_while(|word| matches!(*word, "the" | "a" | "an" | "de" | "het" | "een"));
        let family = words
            .next()
            .zip(words.next())
            .map(|(first, second)| format!("{first} {second}"));
        let director = imdb_score(catalog, index)
            .and_then(|s| s.people().find(|&(role, _)| role == 0).map(|p| p.1));
        if director.is_some_and(|id| directors.get(&id).copied().unwrap_or_default() >= 2)
            || family.is_some_and(|name| !families.insert(name))
        {
            deferred.push(index);
            continue;
        }
        if let Some(id) = director {
            *directors.entry(id).or_default() += 1;
        }
        result.push(index);
        if result.len() == limit {
            return result;
        }
    }
    result.extend(deferred.into_iter().take(limit - result.len()));
    result
}

pub(crate) fn runtime(item: &Item, score: Option<&Score>) -> Option<u32> {
    minutes(item).or_else(|| {
        if item.kind == Kind::Movie {
            score?.minutes()
        } else {
            None
        }
    })
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mood {
    #[default]
    Personal,
    Relax,
    Suspense,
    Cinema,
    Hidden,
    Surprise,
}

pub(crate) fn watch_weight(position: f64, duration: f64, days: i64) -> isize {
    if !(0..30).contains(&days) || position < 60. {
        return 0;
    }
    let fraction = if duration > 0. {
        position / duration
    } else {
        0.
    };
    if fraction >= 0.5 || position >= 1800. {
        2 + isize::from(days > 0 && days % 7 == 0)
    } else if position >= 300. && fraction >= 0.2 {
        1
    } else if days >= 2 && duration > 0. && fraction < 0.15 && position <= 600. {
        -1
    } else {
        0
    }
}

pub(crate) fn minutes(item: &Item) -> Option<u32> {
    let value = item.duration.trim();
    let time = if value.contains(':') {
        let mut parts = value.split(':');
        let hours = parts.next()?.parse::<u32>().ok()?;
        let mins = parts.next()?.parse::<u32>().ok()?;
        let seconds = parts.next().unwrap_or("0").parse::<u32>().ok()?;
        if parts.next().is_some() || hours > 10 || mins > 59 || seconds > 59 {
            return None;
        }
        hours * 60 + mins + u32::from(seconds > 0)
    } else {
        value.strip_suffix(" min").unwrap_or(value).parse().ok()?
    };
    (1..=600).contains(&time).then_some(time)
}

pub(crate) struct Request<'a> {
    pub kind: Kind,
    pub language: LanguageFilter,
    pub today: Release,
    pub mood: Mood,
    pub limit: Option<u32>,
    pub first: &'a Taste,
    pub second: Option<&'a Taste>,
    pub seed: u32,
}

fn mood_matches(mood: Mood, item: &Item, quality: (u16, u32), score: Option<&Score>) -> bool {
    use Genre::*;
    match mood {
        Mood::Personal | Mood::Surprise => true,
        Mood::Relax => {
            genres(item, score).any(|g| matches!(g, Comedy | Family | Romance | Animation))
                && !genres(item, score).any(|g| matches!(g, Horror | Thriller | War))
        }
        Mood::Suspense => {
            genres(item, score).any(|g| matches!(g, Thriller | Mystery | Crime | Horror))
        }
        Mood::Hidden => quality.0 >= 70 && (1000..50_000).contains(&quality.1),
        Mood::Cinema => {
            let name = item.title.to_ascii_lowercase();
            ["4k", "uhd", "2160p"].iter().any(|tag| name.contains(tag))
                && name.contains("5.1")
                && ["dolby", "ac3", "ac-3", "dd+", "ddp", "dd5.1", "dd 5.1"]
                    .iter()
                    .any(|tag| name.contains(tag))
        }
    }
}

pub(crate) fn choose(catalog: &Catalog, req: Request<'_>) -> Vec<usize> {
    let language = catalog.effective_language(req.language);
    // Resolve alternate editions for the watched subset, without indexing every title.
    let mut names = HashMap::new();
    let mut imdb = HashMap::new();
    if !req.first.seen.is_empty() || req.second.is_some_and(|t| !t.seen.is_empty()) {
        for item in catalog.items.iter().filter(|item| item.kind == req.kind) {
            let first = req.first.seen.contains(&item.id);
            let second = req
                .second
                .is_some_and(|other| other.seen.contains(&item.id));
            if first || second {
                let viewers = names.entry(identity(item)).or_insert((false, false));
                viewers.0 |= first;
                viewers.1 |= second;
                if let Some(id) = known_imdb(item) {
                    let viewers = imdb.entry(id).or_insert((false, false));
                    viewers.0 |= first;
                    viewers.1 |= second;
                }
            }
        }
    }
    let individual = req.second.is_none() && catalog.imdb_scores.is_some();
    let mut ranked = Ranked::with_limit(if individual { 32 } else { 12 });
    for (index, item) in catalog.items.iter().enumerate() {
        let details = imdb_score(catalog, index);
        if item.kind != req.kind
            || req.first.rated(details)
            || req.second.is_some_and(|other| other.rated(details))
            || item.id.is_empty()
            || item.adult
            || !catalog.matches_language(index, language)
            || req
                .limit
                .is_some_and(|max| runtime(item, details).is_none_or(|n| n > max))
        {
            continue;
        }
        let rating = quality(catalog, index);
        if !mood_matches(req.mood, item, rating, details) {
            continue;
        }
        let seen = req.first.seen.contains(&item.id);
        if seen && req.second.is_none_or(|other| other.seen.contains(&item.id)) {
            continue;
        }
        let a = req.first.boost(item, details);
        let (score, fresh) = if let Some(other) = req.second {
            let b = other.boost(item, details);
            // Favor a shared interest over one viewer's overwhelming preference.
            (
                a.min(b) * 3 + a.max(b).clamp(-6, 6),
                !seen && !other.seen.contains(&item.id),
            )
        } else {
            (a, true)
        };
        let score = priority(score, details);
        if !ranked.accepts(&(fresh, score, rating))
            || release(item).is_some_and(|d| d > req.today)
            || req.first.rejects(item)
            || req.second.is_some_and(|other| other.rejects(item))
            || crate::audience::restricted(item)
        {
            continue;
        }
        let mut rank = (fresh, score, rating);
        if !names.is_empty() {
            let by_name = names.get(&identity(item)).copied().unwrap_or_default();
            let by_id = known_imdb(item)
                .and_then(|id| imdb.get(id))
                .copied()
                .unwrap_or_default();
            let first = by_name.0 || by_id.0;
            let second = by_name.1 || by_id.1;
            if first && (req.second.is_none() || second) {
                continue;
            }
            rank.0 = !first && !second;
        }
        ranked.push_rating(rank, index, item, imdb_score(catalog, index));
    }
    let mut picks = ranked.indices();
    if individual {
        picks = varied(catalog, picks, 12);
    }
    if req.mood == Mood::Surprise && !picks.is_empty() {
        let offset = req.seed as usize % picks.len();
        picks.swap(0, offset);
        picks.truncate(1);
    }
    picks
}

#[cfg(test)]
mod tests {
    use super::*;
    use Genre::*;
    fn title(id: &str, genre: Genre) -> Item {
        Item {
            id: id.into(),
            title: format!("Title {id}"),
            genres: vec![genre],
            year: "2020".into(),
            ..Default::default()
        }
    }
    fn request(taste: &Taste) -> Request<'_> {
        Request {
            kind: Kind::Movie,
            language: LanguageFilter::All,
            today: Release::from_date(chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()),
            mood: Mood::Personal,
            limit: None,
            first: taste,
            second: None,
            seed: 0,
        }
    }
    #[test]
    fn balances_viewers_and_rejects_repeated_or_unavailable_titles() {
        let mut a = Taste::default();
        let mut b = Taste::default();
        a.prefer(&[Comedy], 20);
        a.prefer(&[Crime], 3);
        b.learn(&title("7", Crime), 3);
        a.seen.insert("3".into());
        b.seen.insert("3".into());
        let mut bad = title("4", Crime);
        bad.adult = true;
        let mut future = title("5", Crime);
        future.release_date = "2098-04-04".into();
        future.year = "2098".into();
        let catalog = Catalog::new(vec![
            title("1", Comedy),
            title("2", Crime),
            title("3", Crime),
            bad,
            future,
        ]);
        assert_eq!(
            choose(
                &catalog,
                Request {
                    second: Some(&b),
                    ..request(&a)
                }
            ),
            [1, 0]
        );
        assert_eq!(
            choose(
                &catalog,
                Request {
                    second: Some(&a),
                    ..request(&b)
                }
            ),
            [1, 0]
        );
        b.rate(&[Opinion::new(&catalog.items[1], Reaction::Pass)], None);
        assert_eq!(
            choose(
                &catalog,
                Request {
                    second: Some(&b),
                    ..request(&a)
                }
            ),
            [0]
        );
    }

    #[test]
    fn recognizes_a_shared_watch_even_when_the_provider_uses_different_ids() {
        let movie = title("1", Drama);
        let mut other = movie.clone();
        other.id = "2".into();
        let catalog = Catalog::new(vec![movie, other, title("3", Drama)]);
        let mut a = Taste::default();
        let mut b = Taste::default();
        a.seen.insert("1".into());
        b.seen.insert("2".into());
        assert_eq!(choose(&catalog, request(&a)), [2]);
        assert_eq!(
            choose(
                &catalog,
                Request {
                    second: Some(&b),
                    ..request(&a)
                }
            ),
            [2]
        );
    }

    #[test]
    fn reactions_apply_to_new_editions_and_learn_cast_and_genres() {
        let mut viewer = Taste::default();
        let mut movie = title("1", Drama);
        movie.cast = "Player A, Player B".into();
        let mut next = title("2", Comedy);
        next.director = "Player B".into();
        let mut other = movie.clone();
        other.id = "3".into();
        let vote = Opinion::new(&movie, Reaction::Love);
        assert!(vote.matches(&other));
        viewer.rate(&[vote], None);
        assert_eq!(viewer.favorite(&movie, None), Some(Drama));
        assert_eq!(viewer.boost(&next, None), 6);
        let mut excluded = Taste::default();
        excluded.rate(&[Opinion::new(&movie, Reaction::Pass)], None);
        assert!(excluded.rejects(&other));
        assert_eq!(excluded.boost(&next, None), -2);
    }

    #[test]
    fn keeps_sequels_available_after_distinct_recommendations() {
        let mut catalog = Catalog::new(
            [
                "Sky Moon One",
                "Sky Moon Two",
                "Sky Moon Three",
                "The Other Coast",
                "Nightfall",
            ]
            .into_iter()
            .map(|name| Item {
                title: name.into(),
                ..Default::default()
            })
            .collect(),
        );
        catalog.imdb_scores = Some(vec![Score::default(); 5]);
        assert_eq!(varied(&catalog, vec![0, 1, 2, 3, 4], 3), [0, 3, 4]);
        assert_eq!(varied(&catalog, vec![0, 1, 2, 3, 4], 5), [0, 3, 4, 1, 2]);
    }

    #[test]
    fn short_pauses_are_neutral_and_recent_viewing_fades() {
        assert_eq!(watch_weight(600., 7200., 0), 0);
        assert_eq!(watch_weight(600., 7200., 3), -1);
        assert_eq!(watch_weight(25., 7200., 3), 0);
        assert_eq!(watch_weight(1200., 2400., 6), 2);
        assert_eq!(watch_weight(1200., 2400., 7), 3);
        assert_eq!(watch_weight(1200., 2400., 30), 0);
    }

    #[test]
    fn honest_runtime_and_format_filters_and_bounded_choices() {
        let mut items: Vec<_> = (0..35).map(|id| title(&id.to_string(), Comedy)).collect();
        items[0].duration = "00:45:00".into();
        items[1].duration = "00:45:01".into();
        items[2].duration = "00:61:01".into();
        items[3].title.push_str(" UHD Dolby 5.1");
        items[4].genres = vec![Thriller];
        let catalog = Catalog::new(items);
        let t = Taste::default();
        let picks = |mood, limit| {
            choose(
                &catalog,
                Request {
                    mood,
                    limit,
                    ..request(&t)
                },
            )
        };
        assert_eq!(picks(Mood::Personal, None).len(), 12);
        assert_eq!(picks(Mood::Relax, Some(45)), [0]);
        assert_eq!(picks(Mood::Suspense, None), [4]);
        assert_eq!(picks(Mood::Cinema, None), [3]);
        assert!(picks(Mood::Hidden, None).is_empty());
        assert_eq!(picks(Mood::Surprise, None).len(), 1);
    }
}
