use super::{Shared, io, refresh_title_suggestions, ui};
use crate::{
    catalog::{Item, Kind},
    movie_discovery::{self, OnlineTitle},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use url::Url;

const CACHE_MS: f64 = 7. * 24. * 60. * 60. * 1000.;
const BACKDROP_BASE: &str = "https://image.tmdb.org/t/p/w780";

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

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct TmdbDetails {
    videos: Videos,
    overview: String,
    vote_average: f64,
    backdrop_path: Option<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Videos {
    results: Vec<Video>,
}
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Video {
    site: String,
    key: String,
    r#type: String,
    official: bool,
}
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct TmdbBundle {
    recommendations: Vec<OnlineTitle>,
    details: TmdbDetails,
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

pub(super) async fn weekly(kind: Kind, token: &str) -> Option<Vec<OnlineTitle>> {
    let path = match kind {
        Kind::Movie => "trending/movie/week",
        Kind::Series => "trending/tv/week",
        _ => return None,
    };
    let key = format!("tmdb:{path}");
    if let Some(cached) = io::read_recent::<Vec<OnlineTitle>>(&key, 6. * 3600. * 1000.).await {
        return Some(cached.value);
    }
    let mut titles = get::<Results>(path, &[], token).await?.results;
    titles.truncate(20);
    if !titles.is_empty() {
        io::put(&key, &titles).await;
    }
    Some(titles)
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

async fn lookup_bundle(item: &Item, token: &str) -> Option<TmdbBundle> {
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
        format!("tmdb:bundle:v2:{lookup}")
    } else {
        format!("tmdb:tv:bundle:v2:{lookup}")
    };
    if let Some(cached) = io::read_recent::<TmdbBundle>(&key, CACHE_MS).await {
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
    let rec_path = format!("{media}/{id}/recommendations");
    let detail_path = format!("{media}/{id}");
    let (recommendations, mut details) = futures::join!(
        get::<Results>(&rec_path, &[], token),
        get::<TmdbDetails>(
            &detail_path,
            &[("language", "nl-NL"), ("append_to_response", "videos")],
            token
        ),
    );
    if details
        .as_ref()
        .is_none_or(|info| info.overview.trim().is_empty())
        && let Some(english) = get::<TmdbDetails>(
            &format!("{media}/{id}"),
            &[("language", "en-US"), ("append_to_response", "videos")],
            token,
        )
        .await
    {
        match &mut details {
            Some(nl) => {
                if nl.videos.results.is_empty() {
                    nl.videos = english.videos;
                }
                if nl.overview.trim().is_empty() {
                    nl.overview = english.overview;
                }
                if nl.vote_average <= 0. {
                    nl.vote_average = english.vote_average;
                }
                if nl.backdrop_path.is_none() {
                    nl.backdrop_path = english.backdrop_path;
                }
            }
            None => details = Some(english),
        }
    }
    let mut recs = recommendations.map(|r| r.results).unwrap_or_default();
    recs.truncate(20);
    if let Some(detail) = details.as_mut() {
        detail.videos.results.retain(|v| {
            v.site == "YouTube"
                && v.r#type == "Trailer"
                && v.official
                && crate::catalog::trailer_id(&v.key).is_some()
        });
        detail.videos.results.truncate(1);
    }
    let bundle = TmdbBundle {
        recommendations: recs,
        details: details.unwrap_or_default(),
    };
    if !bundle.recommendations.is_empty() || !bundle.details.overview.is_empty() {
        io::put(&key, &bundle).await;
    }
    Some(bundle)
}

pub(super) async fn update_suggestions(app: &Shared, version: u64, item: &Item, token: &str) {
    let Some(bundle) = lookup_bundle(item, token).await else {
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
    let mut enriched = false;
    let mut visited = state.detail.as_mut();
    while let Some(detail) = visited {
        if detail.version == version {
            detail.online_titles = bundle.recommendations;
            if detail.item.trailer.is_none()
                && let Some(id) = bundle
                    .details
                    .videos
                    .results
                    .first()
                    .and_then(|v| crate::catalog::trailer_id(&v.key))
            {
                detail.item.trailer = Some(id);
                enriched = true;
            }
            let overview = bundle.details.overview.trim();
            if detail.item.plot.is_empty() && !overview.is_empty() {
                detail.item.plot = overview.to_owned();
                enriched = true;
            }
            if detail.item.rating.is_empty() && bundle.details.vote_average > 0. {
                let formatted = format!("{:.1}", bundle.details.vote_average);
                if let Some(clean) = crate::catalog::format_rating(&formatted) {
                    detail.item.rating = clean;
                    enriched = true;
                }
            }
            if detail.item.backdrop.is_empty()
                && let Some(path) = bundle
                    .details
                    .backdrop_path
                    .as_deref()
                    .filter(|p| p.starts_with('/'))
            {
                detail.item.backdrop = format!("{BACKDROP_BASE}{path}");
                enriched = true;
            }
            break;
        }
        visited = detail.previous_detail.as_deref_mut();
    }
    let suggestions_changed = is_active && refresh_title_suggestions(&mut state);
    let visible = is_active && (suggestions_changed || enriched);
    drop(state);
    if visible {
        ui::render_content(app);
    }
}
