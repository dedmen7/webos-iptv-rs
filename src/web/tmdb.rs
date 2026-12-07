use super::{Shared, io, refresh_title_suggestions, ui};
use crate::{
    catalog::{Item, Kind},
    movie_discovery::{self, OnlineTitle},
};
use serde::{Deserialize, de::DeserializeOwned};
use url::Url;

const CACHE_MS: f64 = 7. * 24. * 60. * 60. * 1000.;

#[derive(Deserialize)]
struct Results {
    results: Vec<OnlineTitle>,
}

#[derive(Deserialize)]
struct ExternalMatch {
    #[serde(default)]
    movie_results: Vec<OnlineTitle>,
    #[serde(default)]
    tv_results: Vec<OnlineTitle>,
}

async fn get<T: DeserializeOwned>(path: &str, query: &[(&str, &str)], token: &str) -> Option<T> {
    let mut url = Url::parse(&format!("https://api.themoviedb.org/3/{path}")).ok()?;
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query.iter().copied());
    }
    let authorization = format!("Bearer {}", token.strip_prefix("Bearer ").unwrap_or(token));
    let body = io::tmdb_metadata(url.as_str(), &[("Authorization", &authorization)])
        .await
        .ok()?;
    serde_json::from_str(&body).ok()
}

fn imdb(item: &Item) -> Option<String> {
    let raw = item.imdb.trim();
    let digits = raw.strip_prefix("tt").unwrap_or(raw);
    (digits.len() >= 7
        && digits.len() <= 10
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && digits.bytes().any(|byte| byte != b'0'))
    .then(|| format!("tt{digits}"))
}

async fn recommendations(item: &Item, token: &str) -> Option<Vec<OnlineTitle>> {
    let media = match item.kind {
        Kind::Movie => "movie",
        Kind::Series => "tv",
        _ => return None,
    };
    let imdb = imdb(item);
    let title = movie_discovery::lookup_title(&item.title);
    let year = movie_discovery::release(item).map(|release| release.year.to_string());
    let lookup = if let Some(imdb) = &imdb {
        imdb.clone()
    } else {
        format!("{}:{}", year.as_ref()?, crate::catalog::fold(&title))
    };
    let key = if item.kind == Kind::Movie {
        format!("tmdb:recommendations:{lookup}")
    } else {
        format!("tmdb:tv:recommendations:{lookup}")
    };
    if let Some(cached) = io::read_recent(&key, CACHE_MS).await {
        return Some(cached.value);
    }
    let id = if let Some(imdb) = imdb {
        let response: ExternalMatch = get(
            &format!("find/{imdb}"),
            &[("external_source", "imdb_id")],
            token,
        )
        .await?;
        let matches = if item.kind == Kind::Movie {
            response.movie_results
        } else {
            response.tv_results
        };
        let [title] = matches.as_slice() else {
            return None;
        };
        title.id
    } else {
        let year_parameter = if item.kind == Kind::Movie {
            "year"
        } else {
            "first_air_date_year"
        };
        let response: Results = get(
            &format!("search/{media}"),
            &[
                ("query", &title),
                (year_parameter, year.as_deref()?),
                ("include_adult", "false"),
            ],
            token,
        )
        .await?;
        movie_discovery::exact_online_id(item, &response.results)?
    };
    let mut response: Results = get(&format!("{media}/{id}/recommendations"), &[], token).await?;
    response.results.truncate(20);
    io::put(&key, &response.results).await;
    Some(response.results)
}

pub(super) async fn update_suggestions(app: &Shared, version: u64, item: &Item, token: &str) {
    let Some(online) = recommendations(item, token).await else {
        return;
    };
    let mut state = app.borrow_mut();
    if state.settings.tmdb_token != token {
        return;
    }
    let is_active = state
        .detail
        .as_ref()
        .is_some_and(|detail| detail.version == version);
    let mut visited = state.detail.as_mut();
    while let Some(detail) = visited {
        if detail.version == version {
            detail.online_titles = online;
            break;
        }
        visited = detail.previous_detail.as_deref_mut();
    }
    let visible = is_active && refresh_title_suggestions(&mut state);
    drop(state);
    if visible {
        ui::render_content(app);
    }
}
