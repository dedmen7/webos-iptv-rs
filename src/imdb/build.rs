use super::{Kind, MAGIC, MIN_VOTES, Score, id_key, title_key};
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

fn encode(ratings: impl BufRead, basics: impl BufRead) -> io::Result<Vec<u8>> {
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
    let mut bytes = Vec::with_capacity(MAGIC.len() + records.len() * 12);
    bytes.extend_from_slice(MAGIC);
    // Title records point to IDs so translated copies can be deduplicated.
    for (key, payload) in records {
        bytes.extend_from_slice(&key.to_le_bytes());
        bytes.extend_from_slice(&payload.to_le_bytes());
    }
    Ok(bytes)
}

/// Build a local index from the two official, gzipped IMDb files for personal use.
pub fn build_index(directory: &Path) -> io::Result<Vec<u8>> {
    let open = |file: &str| -> io::Result<_> {
        Ok(BufReader::new(MultiGzDecoder::new(File::open(
            directory.join(file),
        )?)))
    };
    encode(open("title.ratings.tsv.gz")?, open("title.basics.tsv.gz")?)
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
