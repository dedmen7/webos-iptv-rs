use super::{Item, Kind, movie_title_parts, movie_year, series_identity, valid_imdb};
use crate::catalog::SeriesYear;
use crate::imdb::Index;

// Some providers insert a collection number before the colon. Never drop a trailing sequel number.
fn alternate_name(name: &str) -> Option<String> {
    let (prefix, rest) = name.split_once(':')?;
    let (series, number) = prefix.trim_end().rsplit_once(' ')?;
    if !matches!(number.as_bytes(), [b'1'..=b'9'])
        || series.split_whitespace().count() < 2
        || rest.split_whitespace().count() < 2
    {
        return None;
    }
    Some(format!("{}: {}", series.trim_end(), rest.trim()))
}

pub(crate) fn queries(item: &Item, index: Option<&Index>) -> Vec<Item> {
    if item.kind != Kind::Movie {
        let mut query = item.clone();
        if item.kind == Kind::Episode
            && !valid_imdb(item.imdb.trim().trim_start_matches("tt"))
            && let Some(index) = index
            && !item.series_title.is_empty()
            && let (title, SeriesYear::Known(year)) = series_identity(item)
        {
            let series = Item {
                kind: Kind::Series,
                title: title.into(),
                year: year.to_string(),
                ..Item::default()
            };
            if let Some(score) = index.lookup(&series) {
                query.imdb = score.id.to_string();
            }
        }
        if valid_imdb(query.imdb.trim().trim_start_matches("tt")) {
            let mut by_title = query.clone();
            by_title.imdb.clear();
            return vec![query, by_title];
        }
        return vec![query];
    }
    let (name, embedded_year) = movie_title_parts(&item.title);
    let year = movie_year(item);
    let explicit = item.imdb.trim().trim_start_matches("tt");
    let id = valid_imdb(explicit).then_some(explicit);
    let mut movie = Item {
        title: name.to_owned(),
        year: year.unwrap_or_default().into(),
        release_date: item.release_date.clone(),
        ..Item::default()
    };
    let reliable_year = year.is_some_and(|y| {
        embedded_year.is_none_or(|v| v == y)
            && item
                .release_date
                .get(..4)
                .filter(|v| super::valid_year(v))
                .is_none_or(|v| v == y)
    });
    let mut alternate = None;
    if reliable_year {
        let exact = index.and_then(|db| db.lookup(&movie));
        if let Some(score) = exact {
            movie.imdb = score.id.to_string();
        } else if let Some(alias) = alternate_name(name) {
            let alternative = Item {
                title: alias,
                ..movie.clone()
            };
            if let Some(score) = index.and_then(|db| db.lookup(&alternative)) {
                if id.is_none_or(|raw| raw.parse::<u32>().ok() == Some(score.id)) {
                    movie = alternative;
                    movie.imdb = score.id.to_string();
                }
            } else if id.is_none() && name != item.title.trim() {
                alternate = Some(alternative);
            }
        }
    }
    if let Some(id) = id {
        movie.imdb = id.to_owned();
    }
    let mut queries = Vec::with_capacity(2);
    if !movie.imdb.is_empty() {
        queries.push(movie.clone());
        movie.imdb.clear();
    }
    queries.push(movie);
    queries.extend(alternate);
    queries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_retry_a_numbered_collection_with_a_consistent_year() {
        let mut item = Item {
            title: "Garden Lights 2: Night Falls 4K (2025) STAGE NAME".into(),
            ..Item::default()
        };
        let plan = queries(&item, None);
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].title, "Garden Lights 2: Night Falls");
        assert_eq!(plan[1].title, "Garden Lights: Night Falls");
        assert_eq!(plan[1].year, "2025");
        item.year = "2018".into();
        assert_eq!(queries(&item, None).len(), 1);
        item.year.clear();
        item.title = "Garden Lights 2: Night Falls 4K".into();
        assert_eq!(queries(&item, None).len(), 1);
        item.title = "Garden Lights 2 (2025)".into();
        assert_eq!(queries(&item, None).len(), 1);
        item.title = "Garden Lights 2: Night Falls (2025)".into();
        item.imdb = "tt0000077".into();
        let plan = queries(&item, None);
        assert_eq!(plan[0].imdb, "0000077");
        assert!(plan[1].imdb.is_empty());
        assert_eq!(plan[1].title, plan[0].title);
    }
}
