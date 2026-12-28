use super::{DETAILS, Kind, MAGIC, MIN_VOTES, RUNTIME_SHIFT, Score, id_key, title_key};
use crate::catalog::Genre;
use flate2::read::MultiGzDecoder;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid or empty IMDb dataset")
}

fn read_rows(
    mut input: impl BufRead,
    header: &str,
    mut consume: impl FnMut(&str),
) -> io::Result<()> {
    let mut line = String::new();
    input.read_line(&mut line)?;
    if line.trim_end() != header {
        return Err(invalid());
    }
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(());
        }
        consume(line.trim_end_matches(['\r', '\n']));
    }
}

fn parse_id(raw: &str) -> Option<u32> {
    raw.strip_prefix("tt")?.parse().ok().filter(|&id| id > 0)
}

#[derive(Default)]
struct Metadata {
    genres_and_runtime: u32,
    people: [u32; 5],
}

fn person(raw: &str) -> Option<u32> {
    raw.strip_prefix("nm")?.parse().ok().filter(|&n| n > 0)
}

fn add_people(
    titles: &mut HashMap<u32, Metadata>,
    crew: Option<impl BufRead>,
    principals: Option<impl BufRead>,
) -> io::Result<HashMap<u32, u16>> {
    if let Some(input) = crew {
        read_rows(input, "tconst\tdirectors\twriters", |line| {
            let Some((id, names)) = line.split_once('\t') else {
                return;
            };
            let Some(meta) = parse_id(id).and_then(|id| titles.get_mut(&id)) else {
                return;
            };
            for (slot, names) in meta.people[..2].iter_mut().zip(names.split('\t')) {
                *slot = names.split(',').find_map(person).unwrap_or_default();
            }
        })?;
    }
    if let Some(input) = principals {
        read_rows(
            input,
            "tconst\tordering\tnconst\tcategory\tjob\tcharacters",
            |line| {
                let Some((id, fields)) = line.split_once('\t') else {
                    return;
                };
                let Some(meta) = parse_id(id).and_then(|id| titles.get_mut(&id)) else {
                    return;
                };
                let mut fields = fields.split('\t');
                let Some(id) = fields.nth(1).and_then(person) else {
                    return;
                };
                if matches!(fields.next(), Some("actor" | "actress"))
                    && !meta.people[2..].contains(&id)
                    && let Some(slot) = meta.people[2..].iter_mut().find(|p| **p == 0)
                {
                    *slot = id;
                }
            },
        )?;
    }
    // A person who appears only once cannot connect two titles. Assign dense, collision-free IDs.
    let mut frequency = HashMap::<u32, u32>::new();
    for row in titles.values() {
        for (i, &id) in row.people.iter().enumerate() {
            if id != 0 && !row.people[..i].contains(&id) {
                *frequency.entry(id).or_default() += 1;
            }
        }
    }
    let mut people: Vec<_> = frequency
        .into_iter()
        .filter(|&(_, count)| count > 1)
        .collect();
    people.sort_unstable_by_key(|&(id, count)| (std::cmp::Reverse(count), id));
    Ok(people
        .into_iter()
        .take(u16::MAX as usize)
        .enumerate()
        .map(|(i, (id, _))| (id, (i + 1) as u16))
        .collect())
}

#[cfg(test)]
fn encode(ratings: impl BufRead, basics: impl BufRead) -> io::Result<Vec<u8>> {
    encode_all(ratings, basics, None::<&[u8]>, None::<&[u8]>)
}

fn encode_all(
    ratings: impl BufRead,
    basics: impl BufRead,
    crew: Option<impl BufRead>,
    principals: Option<impl BufRead>,
) -> io::Result<Vec<u8>> {
    let mut scores = HashMap::new();
    read_rows(ratings, "tconst\taverageRating\tnumVotes", |line| {
        let mut fields = line.split('\t');
        let Some(id) = fields.next().and_then(parse_id) else {
            return;
        };
        let Some(rating) = fields.next().and_then(crate::catalog::rating_tenths) else {
            return;
        };
        let Some(votes) = fields.next().and_then(|v| v.parse::<u32>().ok()) else {
            return;
        };
        if (MIN_VOTES..=u32::MAX >> 7).contains(&votes) {
            let value = Score {
                id,
                packed: votes << 7 | u32::from(rating),
                #[cfg(test)]
                details: [0; DETAILS],
            };
            if value.valid() {
                scores.insert(id, value.packed);
            }
        }
    })?;
    if scores.is_empty() {
        return Err(invalid());
    }
    let mut keys = HashMap::<u64, u32>::new();
    let mut records = Vec::new();
    let mut titles = HashMap::new();
    read_rows(
        basics,
        "tconst\ttitleType\tprimaryTitle\toriginalTitle\tisAdult\tstartYear\tendYear\truntimeMinutes\tgenres",
        |line| {
            let mut fields = line.split('\t');
            let raw_id = fields.next().unwrap_or_default();
            let kind = match fields.next() {
                Some("movie" | "tvMovie") => Kind::Movie,
                Some("tvSeries" | "tvMiniSeries") => Kind::Series,
                _ => return,
            };
            let Some(id) = parse_id(raw_id) else { return };
            let primary = fields.next().unwrap_or_default();
            let original = fields.next().unwrap_or_default();
            let adult = fields.next() != Some("0");
            let Some(year) = fields
                .next()
                .filter(|s| crate::catalog::valid_year(s))
                .and_then(|s| s.parse::<u16>().ok())
            else {
                return;
            };
            if !adult && let Some(&score) = scores.get(&id) {
                records.push((id_key(kind, id) | u64::from(year), score));
                let runtime = fields
                    .nth(1)
                    .and_then(|s| s.parse::<u32>().ok())
                    .filter(|&n| n <= 600)
                    .unwrap_or_default();
                let genres = fields
                    .next()
                    .unwrap_or_default()
                    .split(',')
                    .filter_map(Genre::parse)
                    .fold(0u32, |mask, g| mask | (1 << g as u32));
                titles.insert(
                    id,
                    Metadata {
                        genres_and_runtime: genres | runtime << RUNTIME_SHIFT,
                        ..Default::default()
                    },
                );
            }
            // Even unrated names can make a title/year ambiguous. Never pick the more popular twin.
            for title in [primary, original]
                .into_iter()
                .take(if primary == original { 1 } else { 2 })
            {
                if let Some(key) = title_key(kind, year, title) {
                    let owner = keys.entry(key).or_insert(id);
                    if adult || *owner != id {
                        *owner = 0;
                    }
                }
            }
        },
    )?;
    if records.is_empty() {
        return Err(invalid());
    }
    records.extend(keys.into_iter().filter(|(_, id)| scores.contains_key(id)));
    records.sort_unstable_by_key(|&(key, _)| key);
    let people = add_people(&mut titles, crew, principals)?;
    let mut bytes = Vec::with_capacity(8 + records.len() * 12 + titles.len() * DETAILS);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&(titles.len() as u32).to_le_bytes());
    // Title records point to IDs so translated copies can be deduplicated.
    for &(key, payload) in &records {
        bytes.extend_from_slice(&key.to_le_bytes());
        bytes.extend_from_slice(&payload.to_le_bytes());
    }
    for &(key, _) in &records[..titles.len()] {
        let meta = &titles[&((key >> 16) as u32)];
        bytes.extend_from_slice(&meta.genres_and_runtime.to_le_bytes());
        for id in meta.people {
            bytes.extend_from_slice(&people.get(&id).copied().unwrap_or_default().to_le_bytes());
        }
    }
    Ok(bytes)
}

/// Build the private title index from official IMDb datasets.
pub fn build_index(directory: &Path) -> io::Result<Vec<u8>> {
    let open = |file: &str| -> io::Result<_> {
        Ok(BufReader::new(MultiGzDecoder::new(File::open(
            directory.join(file),
        )?)))
    };
    let optional = |file: &str| match open(file) {
        Ok(reader) => Ok(Some(reader)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    };
    encode_all(
        open("title.ratings.tsv.gz")?,
        open("title.basics.tsv.gz")?,
        optional("title.crew.tsv.gz")?,
        optional("title.principals.tsv.gz")?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{BrowseFilter, Catalog, Item, LanguageFilter};
    use crate::imdb::Index;
    use crate::movie_discovery::{
        DiscoveryCollection, RatingOrder, Release, collection_page, rated_shelves,
    };
    use chrono::NaiveDate;
    use std::collections::HashSet;

    fn sample() -> Index {
        let ratings = b"tconst\taverageRating\tnumVotes\n\
            tt0000001\t8.3\t12000\n\
            tt0000002\t9.9\t999\n\
            tt0000003\t6.9\t3000\n\
            tt0000004\t8.3\t16000\n\
            tt0000005\t9.0\t2500\n";
        let basics = b"tconst\ttitleType\tprimaryTitle\toriginalTitle\tisAdult\tstartYear\tendYear\truntimeMinutes\tgenres\n\
            tt0000001\tmovie\tOrbit\tDelta\t0\t2020\n\
            tt0000002\tmovie\tRare\tRare\t0\t2020\n\
            tt0000003\tmovie\tForest\tForest\t0\t2020\n\
            tt0000004\tmovie\tCloud\tSky\t0\t2019\n\
            tt0000005\ttvMiniSeries\tOrbit\tSeries\t0\t2020\n\
            tt0000006\tmovie\tDelta\tOther\t0\t2020\n";
        Index::parse(encode(&ratings[..], &basics[..]).unwrap()).unwrap()
    }

    fn item(title: &str, rating: &str) -> Item {
        Item {
            id: title.to_owned(),
            title: title.into(),
            rating: rating.into(),
            ..Default::default()
        }
    }

    #[test]
    fn credits_and_genres_personalize_only_matching_titles() {
        use crate::movie_discovery::evening::{
            Mood, Opinion, Reaction, Request, Taste, choose, runtime,
        };
        let ratings = b"tconst\taverageRating\tnumVotes\n\
            tt0000001\t7.7\t25000\n\
            tt0000002\t7.3\t7000\n\
            tt0000003\t8.5\t80000\n\
            tt0000004\t7.8\t35000\n";
        let basics = b"tconst\ttitleType\tprimaryTitle\toriginalTitle\tisAdult\tstartYear\tendYear\truntimeMinutes\tgenres\n\
            tt0000003\tmovie\tPeak\tPeak\t0\t2024\t\\N\t110\tDrama\n\
            tt0000001\tmovie\tNorth\tNorth\t0\t2024\t\\N\t113\tAdventure,Fantasy\n\
            tt0000002\tmovie\tSouth\tSouth\t0\t2024\t\\N\t85\tDrama,Fantasy\n\
            tt0000004\tmovie\tDelta\tDelta\t0\t2024\t\\N\t98\tComedy\n";
        let crew = b"tconst\tdirectors\twriters\n\
            tt0000001\tnm1000001\tnm1000002\n\
            tt0000002\tnm1000001\tnm1000002\n\
            tt0000003\tnm1000003\t\\N\n";
        let cast = b"tconst\tordering\tnconst\tcategory\tjob\tcharacters\n\
            tt0000001\t1\tnm1000009\tactor\t\\N\t\\N\n\
            tt0000003\t1\tnm1000009\tproducer\t\\N\t\\N\n\
            tt0000004\t1\tnm1000008\tactor\t\\N\t\\N\n\
            tt0000004\t2\tnm1000009\tactor\t\\N\t\\N\n";
        let bytes =
            encode_all(&ratings[..], &basics[..], Some(&crew[..]), Some(&cast[..])).unwrap();
        let mut partial = bytes.clone();
        partial.pop();
        assert!(Index::parse(partial).is_none());
        let index = Index::parse(bytes).unwrap();
        let mut catalog = Catalog::new(
            ["North", "South", "Peak", "Delta"]
                .map(|name| item(&format!("{name} (2024)"), ""))
                .to_vec(),
        );
        let scores: Vec<_> = catalog
            .items
            .iter()
            .map(|row| index.lookup(row).unwrap())
            .collect();
        assert_eq!(runtime(&catalog.items[1], Some(&scores[1])), Some(85));
        assert_eq!(
            scores[1].genres().collect::<Vec<_>>(),
            [Genre::Drama, Genre::Fantasy]
        );
        assert_eq!(scores[1].people().count(), 2);
        let mut fan = Taste::default();
        fan.rate(
            &[Opinion::new(&catalog.items[0], Reaction::Love)],
            Some(&index),
        );
        assert_eq!(fan.reason(&scores[1]), Some((0, "North")));
        assert_eq!(fan.reason(&scores[2]), None);
        assert_eq!(fan.reason(&scores[3]), Some((2, "North")));
        catalog.imdb_scores = Some(scores);
        let pick = |viewer: &Taste, limit| {
            choose(
                &catalog,
                Request {
                    first: viewer,
                    second: None,
                    language: LanguageFilter::All,
                    kind: Kind::Movie,
                    today: Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()),
                    limit,
                    mood: Mood::Personal,
                    seed: 0,
                },
            )
        };
        assert_eq!(pick(&Taste::default(), None)[0], 2);
        assert_eq!(pick(&fan, None), [1, 3, 2]);
        assert_eq!(pick(&fan, Some(90)), [1]);
        let mut skip = Taste::default();
        skip.rate(
            &[Opinion::new(&catalog.items[0], Reaction::Pass)],
            Some(&index),
        );
        assert_eq!(pick(&skip, None)[0], 2);
    }

    #[test]
    fn sample_size_matters_without_changing_the_actual_rating() {
        let score = |rating, votes| Score {
            id: 1,
            packed: (votes << 7) | rating,
            ..Default::default()
        };
        let tiny = score(90u32, 1000u32);
        let established = score(81u32, 50000u32);
        let rank = |score: &Score| crate::movie_discovery::evening::priority(2, Some(score));
        assert!(rank(&established) > rank(&tiny));
        assert_eq!((tiny.tenths(), established.tenths()), (90, 81));
    }

    #[test]
    fn subtitle_lookup_checks_the_numbered_title_before_the_collection_alias() {
        let ratings = b"tconst\taverageRating\tnumVotes\n\
            tt0000011\t8.3\t12000\n\
            tt0000012\t6.9\t3000\n";
        let basics = b"tconst\ttitleType\tprimaryTitle\toriginalTitle\tisAdult\tstartYear\tendYear\truntimeMinutes\tgenres\n\
            tt0000011\tmovie\tGarden Lights: Night Falls\tGarden Lights: Night Falls\t0\t2025\n\
            tt0000012\tmovie\tGarden Lights 3: Night Falls\tGarden Lights 3: Night Falls\t0\t2025\n";
        let index = Index::parse(encode(&ratings[..], &basics[..]).unwrap()).unwrap();
        for (number, name, id) in [
            (2, "Garden Lights: Night Falls", "11"),
            (3, "Garden Lights 3: Night Falls", "12"),
        ] {
            let movie = item(
                &format!("Garden Lights {number}: Night Falls 4K (2025) STAGE NAME"),
                "",
            );
            let queries = crate::subtitles::lookup::queries(&movie, Some(&index));
            assert_eq!(queries[0].imdb, id);
            assert_eq!(queries[0].title, name);
            assert_eq!(queries[1].title, name);
            assert_eq!(queries[1].year, "2025");
            assert!(queries[1].imdb.is_empty());
        }
    }

    #[test]
    fn episode_subtitles_use_the_series_index_and_require_consistent_years() {
        let index = sample();
        let mut episode = Item {
            kind: Kind::Episode,
            series_title: "EN - Orbit (2020) (US)".into(),
            season: 2,
            episode: 3,
            ..Item::default()
        };
        let plan = crate::subtitles::lookup::queries(&episode, Some(&index));
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].imdb, "5");
        assert!(plan[1].imdb.is_empty());
        assert!(plan.iter().all(|q| (q.season, q.episode) == (2, 3)));

        episode.year = "2018".into();
        let plan = crate::subtitles::lookup::queries(&episode, Some(&index));
        assert_eq!(plan.len(), 1);
        assert!(plan[0].imdb.is_empty());
    }

    #[test]
    fn episode_lookup_checks_the_series_date_before_inferring_a_parent() {
        use crate::catalog::{Source, merge_series_details, xtream_episodes};
        use serde_json::json;
        let index = sample();
        let source = Source {
            server: "https://host".into(),
            ..Source::default()
        };
        for (title, year, date, expected) in [
            ("Orbit", "2020", "2019-04-04", None),
            ("Orbit (2020) (US)", "", "2019-04-04", None),
            ("Orbit (2019) (US)", "2020", "2020-04-04", None),
            ("Orbit", "", "2020-04-04", Some("5")),
            ("Orbit (2020) (US)", "2020", "2020-04-04", Some("5")),
        ] {
            let mut series = Item {
                kind: Kind::Series,
                title: title.into(),
                year: year.into(),
                release_date: date.into(),
                ..Item::default()
            };
            let mut payload = json!({"episodes":{"1":[{"id":7,"episode_num":2}]}});
            for details in [json!({}), json!({"releaseDate": date})] {
                payload["info"] = details;
                merge_series_details(&mut series, &payload);
                let episode = xtream_episodes(&source, &series, &payload).remove(0);
                let plan = crate::subtitles::lookup::queries(&episode, Some(&index));
                let inferred = (!plan[0].imdb.is_empty()).then_some(plan[0].imdb.as_str());
                assert_eq!(inferred, expected, "{title} {year} {date}");
                assert_eq!(episode.release_date, date);
            }
        }
    }

    #[test]
    fn episode_lookup_remembers_a_conflict_when_details_replace_catalog_dates() {
        use crate::catalog::{Source, merge_series_details, xtream_episodes};
        let index = sample();
        let source = Source {
            server: "https://host".into(),
            ..Source::default()
        };
        let mut series = Item {
            kind: Kind::Series,
            title: "Orbit".into(),
            year: "2019".into(),
            ..Item::default()
        };
        let payload = serde_json::json!({
            "info":{"year":"2020","releaseDate":"2020-03-01"},
            "episodes":{"1":[{"id":7,"episode_num":2}]}
        });
        merge_series_details(&mut series, &payload);
        let episode = xtream_episodes(&source, &series, &payload).remove(0);
        let plan = crate::subtitles::lookup::queries(&episode, Some(&index));
        assert!(plan[0].imdb.is_empty());
    }

    #[test]
    fn conflicting_years_are_not_a_title_match() {
        let index = sample();
        let mut row = item("Orbit (2019)", "");
        row.year = "2020".into();
        assert!(index.lookup(&row).is_none());
        row.title = "Orbit (2020)".into();
        row.year = "2018".into();
        row.release_date = "2020-04-04".into();
        assert!(index.lookup(&row).is_none());
    }

    #[test]
    fn translated_copies_share_the_same_rank_across_preview_and_pages() {
        let index = sample();
        let mut catalog = Catalog::new(vec![
            item("Sky (2019)", "8.3"),
            item("Cloud (2019)", "8.3"),
            Item {
                imdb: "tt0000004".into(),
                ..item("Other (2019)", "8.3")
            },
            item("Orbit (2020)", "8.3"),
        ]);
        catalog.imdb_scores = Some(
            catalog
                .items
                .iter()
                .map(|row| index.lookup(row).unwrap_or_default())
                .collect(),
        );
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        assert_eq!(
            rated_shelves(
                &catalog,
                Kind::Movie,
                today,
                LanguageFilter::All,
                &HashSet::new()
            )
            .highest,
            vec![0, 3]
        );
        let mut cursor = crate::movie_discovery::collection_cursor(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::All,
            DiscoveryCollection::Rated(RatingOrder::Score),
            BrowseFilter::All,
            &catalog.items[..1],
        );
        assert_eq!(cursor.unique(&catalog).collect::<Vec<_>>(), vec![3]);
    }

    #[test]
    fn exact_id_or_unique_title_kind_and_year_only() {
        let index = sample();
        let rating = |item: &Item| index.lookup(item).map(|s| s.tenths());
        assert_eq!(rating(&item("EN | Orbit (2020) HD", "")), Some(83));
        assert_eq!(rating(&item("Sky (2019)", "")), Some(83));
        for title in ["Orbit", "Orbit (2019)", "Rare (2020)", "Delta (2020)"] {
            assert_eq!(rating(&item(title, "")), None);
        }
        let mut row = item("Orbit (2020)", "");
        row.kind = Kind::Series;
        assert_eq!(rating(&row), Some(90));
        row.imdb = "tt0000001".into();
        assert_eq!(rating(&row), None);
        row.kind = Kind::Movie;
        row.title = "Delta (2020)".into();
        assert_eq!(rating(&row), Some(83));
        row.year = "2021".into();
        assert_eq!(rating(&row), None);
        row.year.clear();
        row.title = "Orbit (2020)".into();
        row.imdb = "tt0000099".into();
        assert_eq!(rating(&row), None);
    }

    #[test]
    fn votes_date_and_rating_sort_independently_and_only_rank_eligible_titles() {
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        let mut catalog = Catalog::new(
            (0..14)
                .map(|i| {
                    let year = if i == 13 { 2099 } else { 2010 + i };
                    item(&format!("Moon {i} ({year})"), "10")
                })
                .collect(),
        );
        catalog.imdb_scores = Some(
            (0..14_u32)
                .map(|i| Score {
                    id: i + 1,
                    details: [0; DETAILS],
                    packed: ((10_000 - i) << 7) | if i == 0 { 69 } else { 70 + i },
                })
                .collect(),
        );
        let shelves = rated_shelves(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::All,
            &HashSet::from(["Moon 1 (2011)"]),
        );
        assert_eq!(shelves.popular, [2, 3, 4, 5, 6]);
        assert!(shelves.popular.iter().all(|i| !shelves.highest.contains(i)));
        assert_eq!(shelves.highest, [12, 11, 10, 9, 8, 7]);
        let page = |order| {
            collection_page(
                &catalog,
                Kind::Movie,
                today,
                LanguageFilter::All,
                DiscoveryCollection::Rated(order),
                &BrowseFilter::All,
                0..3,
            )
        };
        assert_eq!(page(RatingOrder::Votes), (vec![1, 2, 3], 12));
        assert_eq!(page(RatingOrder::Score), (vec![12, 11, 10], 12));
        assert_eq!(page(RatingOrder::Newest), (vec![12, 11, 10], 12));
        assert_eq!(page(RatingOrder::Votes), (vec![1, 2, 3], 12));
    }

    #[test]
    fn a_watched_translation_is_excluded_and_a_redundant_row_is_hidden() {
        let index = sample();
        let mut catalog = Catalog::new(vec![
            item("Cloud (2019)", ""),
            item("Sky (2019)", ""),
            item("Orbit (2020)", ""),
        ]);
        catalog.imdb_scores = Some(
            catalog
                .items
                .iter()
                .map(|row| index.lookup(row).unwrap())
                .collect(),
        );
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        let shelves = rated_shelves(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::All,
            &HashSet::from(["Sky (2019)"]),
        );
        assert_eq!(shelves.highest, [2]);
        assert!(shelves.popular.is_empty());
    }

    #[test]
    fn one_linked_and_one_unlinked_copy_get_one_recommendation_in_both_orders() {
        use crate::catalog::Genre;
        use crate::movie_discovery::{RecommendationQuery, recommended};
        let index = sample();
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        for linked in 0..2 {
            let mut rows = vec![item("Local (2020)", "10"); 2];
            rows[1].id = "B".into();
            rows[linked].imdb = "tt0000001".into();
            for row in &mut rows {
                row.genres = vec![Genre::Drama];
            }
            let mut catalog = Catalog::new(rows);
            catalog.imdb_scores = Some(
                catalog
                    .items
                    .iter()
                    .map(|row| index.lookup(row).unwrap_or_default())
                    .collect(),
            );
            let picks = recommended(
                &catalog,
                [],
                RecommendationQuery {
                    taste: None,
                    kind: Kind::Movie,
                    language: LanguageFilter::All,
                    today,
                    seen: &HashSet::new(),
                    source: "",
                    favorite_genres: Some(&[Genre::Drama].into()),
                    related: &[],
                },
            );
            assert_eq!(picks, [linked]);
        }
    }

    #[test]
    fn overlapping_charts_make_room_for_different_titles() {
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        let mut catalog = Catalog::new(
            (0..14)
                .map(|i| item(&format!("Star {i} (2010)"), ""))
                .collect(),
        );
        catalog.imdb_scores = Some(
            (0..14_u32)
                .map(|i| Score {
                    id: i + 1,
                    details: [0; DETAILS],
                    packed: ((10_000 - i) << 7) | (90 - i),
                })
                .collect(),
        );
        let shelves = rated_shelves(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::All,
            &HashSet::new(),
        );
        assert_eq!(shelves.highest, [0, 1, 2, 3, 4, 5]);
        assert_eq!(shelves.popular, [6, 7, 8, 9, 10, 11]);
        let mut cursor = crate::movie_discovery::collection_cursor(
            &catalog,
            Kind::Movie,
            today,
            LanguageFilter::All,
            DiscoveryCollection::Rated(RatingOrder::Votes),
            BrowseFilter::All,
            &catalog.items[6..12],
        );
        shelves.continue_row(&mut cursor, &catalog, RatingOrder::Votes);
        assert_eq!(cursor.unique(&catalog).collect::<Vec<_>>(), vec![12, 13]);
    }

    #[test]
    fn equally_relevant_recommendations_use_imdb_quality_and_distinct_films() {
        use crate::catalog::Genre;
        use crate::movie_discovery::{RecommendationQuery, recommended};
        let index = sample();
        let mut catalog = Catalog::new(vec![
            item("Orbit (2020)", "9.9"),
            item("Sky (2019)", "1"),
            item("Cloud (2019)", "2"),
            item("Unknown (2020)", "10"),
        ]);
        for row in &mut catalog.items {
            row.genres = vec![Genre::Drama];
        }
        catalog.imdb_scores = Some(
            catalog
                .items
                .iter()
                .map(|row| index.lookup(row).unwrap_or_default())
                .collect(),
        );
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        let picks = recommended(
            &catalog,
            [],
            RecommendationQuery {
                taste: None,
                kind: Kind::Movie,
                language: LanguageFilter::All,
                today,
                seen: &HashSet::new(),
                source: "",
                favorite_genres: Some(&[Genre::Drama].into()),
                related: &[],
            },
        );
        assert_eq!(picks, [1, 0, 3]);
    }

    #[test]
    fn top_rows_and_pages_use_only_qualified_imdb_ratings_and_break_ties_by_votes() {
        let index = sample();
        let mut catalog = Catalog::new(vec![
            item("Orbit (2020)", "1.0"),
            item("Rare (2020)", "9.9"),
            item("Forest (2020)", "9.7"),
            item("Cloud (2019)", ""),
            item("Unknown (2020)", "10"),
        ]);
        catalog.imdb_scores = Some(
            catalog
                .items
                .iter()
                .map(|row| index.lookup(row).unwrap_or_default())
                .collect(),
        );
        let today = Release::from_date(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        assert_eq!(
            rated_shelves(
                &catalog,
                Kind::Movie,
                today,
                LanguageFilter::All,
                &HashSet::new()
            )
            .highest,
            vec![3, 0]
        );
        assert_eq!(
            collection_page(
                &catalog,
                Kind::Movie,
                today,
                LanguageFilter::All,
                DiscoveryCollection::Rated(RatingOrder::Score),
                &BrowseFilter::All,
                0..10
            ),
            (vec![3, 0], 2)
        );
    }
}
