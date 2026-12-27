use super::{App, io};
use crate::catalog::{Kind, http_url};
use std::cell::RefCell;
use url::Url;
use wasm_bindgen_futures::spawn_local;

const RENEW_AFTER_SECONDS: i64 = 15;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Status {
    sport: bool,
    kind: &'static str,
    state: &'static str,
}

struct Report {
    endpoint: String,
    status: Status,
    sent: i64,
}

thread_local! {
    static LAST: RefCell<Option<Report>> = const { RefCell::new(None) };
}

pub(super) fn endpoint(value: &str) -> Option<Url> {
    let url = http_url(value)?;
    let id = url.path().strip_prefix("/api/webhook/")?;
    (!id.is_empty()
        && id
            .bytes()
            .all(|byte| matches!(byte, b'-' | b'_') || byte.is_ascii_alphanumeric())
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

pub(super) fn tick(app: &App) {
    let configured = &app.settings.playback_webhook;
    if configured.is_empty() {
        LAST.with(|last| last.borrow_mut().take());
        return;
    }
    let video = app.video();
    let status = app
        .playback
        .as_ref()
        .filter(|play| {
            play.started && !app.document.hidden() && !video.ended() && video.error().is_none()
        })
        .map_or(
            Status {
                sport: false,
                kind: "none",
                state: "idle",
            },
            |play| Status {
                sport: play.item.kind == Kind::Live
                    && play.archive.is_none()
                    && super::live::programmes_for(
                        app,
                        &play.item.id,
                        &play.item.epg_id,
                        io::now(),
                    )
                    .0
                    .is_some_and(|p| p.sports()),
                kind: match play.item.kind {
                    _ if play.archive.is_some() => "live",
                    Kind::Movie => "movie",
                    Kind::Episode | Kind::Series => "series",
                    Kind::Radio => "radio",
                    Kind::Live => "live",
                },
                state: if video.paused() { "paused" } else { "playing" },
            },
        );
    let now = io::now();
    let send = LAST.with(|last| {
        let mut last = last.borrow_mut();
        if last.as_ref().is_some_and(|last| {
            last.endpoint == *configured
                && last.status == status
                && (status.state == "idle" || now - last.sent < RENEW_AFTER_SECONDS)
        }) {
            return false;
        }
        *last = Some(Report {
            endpoint: configured.clone(),
            status,
            sent: now,
        });
        true
    });
    if send && let Some(mut url) = endpoint(configured) {
        url.query_pairs_mut()
            .append_pair("kind", status.kind)
            .append_pair(
                "scene",
                if status.sport {
                    "sport"
                } else if status.kind == "none" {
                    "idle"
                } else {
                    status.kind
                },
            )
            .append_pair("state", status.state)
            .append_pair("sent", &format!("{:.0}", js_sys::Date::now()));
        spawn_local(async move { io::post_playback_status(url.as_str()).await });
    }
}
