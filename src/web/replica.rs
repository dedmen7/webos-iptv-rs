use super::{
    App, LIBRARY_KEY, Library, Shared, WatchDetails,
    backup::{Backup, progress::local_item},
    io, phone, tr, ui, vault,
};
use crate::{
    catalog::{Item, Kind},
    movie_discovery::evening::Opinion,
    series::SeriesProgress,
};
use aes_gcm::{
    Aes128Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, HtmlInputElement};

const KEY: &str = "iptv-rs.replica-v1";
const LIMIT: usize = 512 * 1024;
#[derive(Clone, Deserialize, Serialize, PartialEq)]
struct Link {
    url: String,
    key: [u8; 16],
}
#[derive(Default)]
pub(super) struct Sync {
    link: Option<Link>,
    busy: bool,
    refresh: bool,
    next: i64,
    last: Option<&'static str>,
    serial: u64,
}

impl Sync {
    pub fn load() -> Self {
        Self {
            link: vault::load(KEY).ok().flatten(),
            ..Default::default()
        }
    }
    pub fn soon(&mut self) {
        self.next = self.next.min(io::now() + 2);
    }
}

impl Library {
    pub fn stamp(&mut self, key: &str) -> Option<i64> {
        self.sync_edits
            .insert(key.to_owned(), js_sys::Date::now() as i64)
    }
    pub fn undo_stamp(&mut self, key: &str, before: Option<i64>) {
        if let Some(t) = before {
            self.sync_edits.insert(key.to_owned(), t);
        } else {
            self.sync_edits.remove(key);
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Point {
    title: Option<Item>,
    details: Option<WatchDetails>,
    position: Option<f64>,
    finished: bool,
    episode: Option<(String, u32, u32, bool)>,
}

#[derive(Serialize, Deserialize)]
enum Change {
    Watch(Box<Point>),
    List(Option<Box<Item>>),
    Vote(Option<Opinion>),
    Preferences(super::player::continuity::Preferences),
}
#[derive(Serialize, Deserialize)]
struct Revision {
    at: i64,
    value: Change,
}
type Snapshot = BTreeMap<String, Revision>;

fn clean(item: &Item) -> Item {
    Item {
        id: item.id.clone(),
        kind: item.kind,
        title: item.title.clone(),
        year: item.year.clone(),
        adult: item.adult,
        extension: item.extension.clone(),
        ..Item::default()
    }
}

fn snapshot(state: &App) -> Snapshot {
    let scope = state.watch_source();
    let prefix = format!("{scope}:");
    let lib = &state.library;
    let mut out = Snapshot::new();
    for (key, t) in lib
        .watching
        .iter()
        .map(|(k, w)| (k, w.updated))
        .chain(lib.progress_changes.iter().map(|(k, t)| (k, *t)))
    {
        let Some(id) = key.strip_prefix(&prefix) else {
            continue;
        };
        if !valid(id) {
            continue;
        }
        let t = t.max(lib.watching.get(key).map_or(0, |w| w.updated));
        let series = lib.series.get(key);
        let episode = series.map(|s| (s.episode_id.clone(), s.season, s.episode, s.finished));
        let position_key = series.map(|s| format!("{prefix}Episode:{}", s.episode_id));
        let pos = position_key.as_ref().unwrap_or(key);
        let title = series
            .map(|s| &s.series)
            .or_else(|| lib.recent.get(key))
            .map(clean);
        let point = Point {
            title,
            details: lib.watching.get(key).cloned().map(|mut d| {
                d.updated = t;
                d
            }),
            position: lib.positions.get(pos).copied(),
            finished: lib.watched.contains(pos),
            episode,
        };
        out.insert(
            format!("watch:{id}"),
            Revision {
                at: t.saturating_mul(1000),
                value: Change::Watch(Box::new(point)),
            },
        );
    }
    let time = |suffix: &str| {
        lib.sync_edits
            .get(&format!("{prefix}{suffix}"))
            .copied()
            .unwrap_or(1)
    };
    for (key, item) in &lib.favorites {
        if let Some(id) = key.strip_prefix(&prefix).filter(|k| valid(k)) {
            let tag = format!("{id}:list");
            out.insert(
                tag.clone(),
                Revision {
                    at: time(&tag),
                    value: Change::List(Some(Box::new(clean(item)))),
                },
            );
        }
    }
    if let Some(prefs) = lib.playback_preferences.get(scope.as_ref()) {
        out.insert(
            "prefs".into(),
            Revision {
                at: time("prefs"),
                value: Change::Preferences(*prefs),
            },
        );
    }
    for vote in lib.opinions.get(scope.as_ref()).into_iter().flatten() {
        let tag = format!("vote:{}", vote.key());
        out.insert(
            tag.clone(),
            Revision {
                at: time(&tag),
                value: Change::Vote(Some(vote.clone())),
            },
        );
    }
    for (key, &at) in &lib.sync_edits {
        let Some(tag) = key.strip_prefix(&prefix) else {
            continue;
        };
        if out.contains_key(tag) {
            continue;
        }
        let value = if tag.strip_suffix(":list").is_some_and(valid) {
            Change::List(None)
        } else if tag.strip_prefix("vote:").is_some_and(valid) {
            Change::Vote(None)
        } else {
            continue;
        };
        out.insert(tag.to_string(), Revision { at, value });
    }
    out
}
fn valid(id: &str) -> bool {
    id.split_once(':').is_some_and(|(kind, id)| {
        matches!(kind, "Movie" | "Series") && !id.is_empty() && id.len() <= 256 && !id.contains(':')
    })
}
fn merge(state: &mut App, remote: &Snapshot, local: &Snapshot) -> Option<bool> {
    let scope = state.watch_source().into_owned();
    let mut incoming = Library::default();
    let mut edits = vec![];
    let mut dirty = local
        .iter()
        .any(|(k, v)| remote.get(k).is_none_or(|old| old.at < v.at));
    for (k, v) in remote {
        if v.at <= 0 || v.at > js_sys::Date::now() as i64 + 300000 {
            return None;
        }
        if local.get(k).is_some_and(|old| {
            if old.at != v.at {
                return old.at > v.at;
            }
            match (&old.value, &v.value) {
                (Change::Preferences(a), Change::Preferences(b)) => a == b,
                (Change::Vote(a), Change::Vote(b)) => a == b,
                _ => true,
            }
        }) {
            continue;
        }
        let Change::Watch(point) = &v.value else {
            edits.push((k, v));
            continue;
        };
        let id = k.strip_prefix("watch:").filter(|s| valid(s))?;
        let key = format!("{scope}:{id}");
        let mut pos = key.clone();
        if let Some(d) = &point.details {
            if d.updated.saturating_mul(1000) != v.at {
                return None;
            }
            incoming.watching.insert(key.clone(), d.clone());
        } else {
            incoming.progress_changes.insert(key.clone(), v.at / 1000);
        }
        if let Some(item) = &point.title {
            if item.key() != id {
                return None;
            }
            if let Some((ep, season, episode, finished)) = &point.episode {
                if ep.is_empty() || ep.contains(':') || ep.len() > 256 || item.kind != Kind::Series
                {
                    return None;
                }
                pos = format!("{scope}:Episode:{ep}");
                incoming.series.insert(
                    key,
                    SeriesProgress {
                        series: clean(item),
                        episode_id: ep.clone(),
                        season: *season,
                        episode: *episode,
                        finished: *finished,
                    },
                );
            } else {
                incoming.recent.insert(key, clean(item));
            }
        }
        if point.finished {
            incoming.watched.insert(pos.clone());
        }
        if let Some(time) = point
            .position
            .filter(|v| v.is_finite() && *v > 0. && *v < 86400.)
        {
            incoming.positions.insert(pos, time);
        }
    }
    let staged = Backup(state.settings.clone(), incoming).staged_progress(state);
    if staged.is_none() && edits.is_empty() {
        return Some(dirty);
    }
    let mut updated = if let Some((data, _)) = staged {
        data
    } else {
        serde_json::from_slice(&serde_json::to_vec(&state.library).ok()?).ok()?
    };
    edits.sort_by_key(|(_, entry)| entry.at);
    for (key, v) in edits {
        match &v.value {
            Change::Preferences(p) if key == "prefs" => {
                updated.playback_preferences.insert(scope.clone(), *p);
            }
            Change::List(item) => {
                let id = key.strip_suffix(":list").filter(|s| valid(s))?;
                let dest = format!("{scope}:{id}");
                if let Some(i) = item {
                    if i.key() != id {
                        return None;
                    }
                    updated
                        .favorites
                        .insert(dest.clone(), local_item(state, &dest, i));
                } else {
                    updated.favorites.remove(&dest);
                }
            }
            Change::Vote(vote) => {
                let id = key.strip_prefix("vote:").filter(|s| valid(s))?;
                let votes = updated.opinions.entry(scope.clone()).or_default();
                votes.retain(|v| v.key() != id);
                if let Some(vote) = vote {
                    if vote.key() != id {
                        return None;
                    }
                    votes.push(vote.clone());
                    if votes.len() > 100 {
                        let removed = votes.remove(0);
                        updated.stamp(&format!("{scope}:vote:{}", removed.key()));
                        dirty = true;
                    }
                }
            }
            _ => return None,
        }
        updated.sync_edits.insert(format!("{scope}:{key}"), v.at);
    }
    if !vault::save(LIBRARY_KEY, &updated) {
        return None;
    }
    state.library = updated;
    state.sync.refresh = true;
    state.invalidate_watch_recommendations();
    Some(dirty)
}

impl Link {
    fn scope(&self, state: &App) -> String {
        let provider = &state.settings.source;
        let id = state.settings.watch_profile;
        let mut h = Sha256::new()
            .chain_update(b"sierus-scope-v1")
            .chain_update(self.key);
        for field in [
            &provider.server,
            &provider.username,
            &provider.playlist,
            &String::from(id),
        ] {
            h.update(field.as_bytes());
            h.update([0]);
        }
        h.update(state.settings.viewers.name(id).unwrap_or_default());
        B64.encode(h.finalize())
    }
    fn seal(&self, scope: &str, snapshot: &Snapshot) -> Option<String> {
        let clear = serde_json::to_vec(snapshot).ok()?;
        if clear.len() > LIMIT {
            return None;
        }
        let iv = phone::random::<12>()?;
        let bytes = Aes128Gcm::new_from_slice(&self.key)
            .ok()?
            .encrypt(
                Nonce::from_slice(&iv),
                Payload {
                    msg: &clear,
                    aad: scope.as_bytes(),
                },
            )
            .ok()?;
        Some(B64.encode([&iv[..], &bytes].concat()))
    }
    fn open(&self, scope: &str, encoded: &str) -> Option<Snapshot> {
        let bytes = B64.decode(encoded).ok()?;
        let (iv, body) = bytes.split_at_checked(12)?;
        let clear = Aes128Gcm::new_from_slice(&self.key)
            .ok()?
            .decrypt(
                Nonce::from_slice(iv),
                Payload {
                    msg: body,
                    aad: scope.as_bytes(),
                },
            )
            .ok()?;
        if clear.len() > LIMIT {
            return None;
        }
        serde_json::from_slice(&clear).ok()
    }
}
#[derive(Deserialize, Serialize)]
struct Record {
    version: u64,
    data: String,
}
fn allowed(s: &App) -> bool {
    !s.family.locked
        && !s.family.entering()
        && (s.playback.is_none() || super::player::paused_for_sync(s))
        && !s.settings_from_startup
        && s.viewer_screen.is_none()
        && !s.document.hidden()
        && !s.storage.recovery
        && !s.storage.pending()
        && s.settings.source.configured()
}
async fn exchange(app: &Shared, link: &Link, scope: &str, serial: u64) -> Option<()> {
    let token = format!(
        "Bearer {}",
        B64.encode(
            Sha256::new()
                .chain_update(b"sierus-auth-v1")
                .chain_update(link.key)
                .finalize()
        )
    );
    let headers = [
        ("Authorization", token.as_str()),
        ("X-Sierus-Scope", scope),
        ("Content-Type", "application/json"),
    ];
    let response = io::replicate(&link.url, &headers, None).await?;
    let mut record: Record = serde_json::from_str(&response).ok()?;
    let remote = if record.version == 0 && record.data.is_empty() {
        Snapshot::new()
    } else {
        link.open(scope, &record.data)?
    };
    {
        let mut state = app.borrow_mut();
        if state.sync.serial != serial || !allowed(&state) || link.scope(&state) != scope {
            return None;
        }
        let local = snapshot(&state);
        // Publish the confirmed pause point without changing the open player's library.
        let mut data = if state.playback.is_some() {
            if !local
                .iter()
                .any(|(k, v)| remote.get(k).is_none_or(|old| old.at < v.at))
            {
                return Some(());
            }
            local
        } else {
            if !merge(&mut state, &remote, &local)? {
                return Some(());
            }
            snapshot(&state)
        };
        for (k, v) in remote {
            if data.get(&k).is_none_or(|local| local.at <= v.at) {
                data.insert(k, v);
            }
        }
        record.data = link.seal(scope, &data)?;
    }
    let request = serde_json::to_string(&record).ok()?;
    io::replicate(&link.url, &headers, Some(&request))
        .await
        .filter(|s| s == "ok")?;
    Some(())
}
pub fn checkpoint(app: &Shared) {
    if app.borrow().sync.link.is_none() {
        return;
    }
    app.borrow_mut().sync.next = 0;
    tick(app);
}

pub fn tick(app: &Shared) {
    let mut state = app.borrow_mut();
    if state.sync.link.is_none()
        || state.sync.busy
        || state.sync.next > io::now()
        || !allowed(&state)
    {
        return;
    }
    let link = state.sync.link.clone().unwrap();
    let serial = state.sync.serial;
    state.sync.busy = true;
    state.sync.next = io::now() + 60;
    let scope = link.scope(&state);
    let shared = app.clone();
    spawn_local(async move {
        let ok = exchange(&shared, &link, &scope, serial).await.is_some();
        let mut s = shared.borrow_mut();
        if s.sync.serial != serial {
            return;
        }
        s.sync.busy = false;
        if !ok {
            s.sync.next = io::now() + 15;
        }
        s.sync.last = Some(if ok {
            "Bijgewerkt"
        } else {
            "Synchronisatie gepauzeerd · nieuwe poging volgt"
        });
        if let Some(note) = s.document.get_element_by_id("replica-state") {
            note.set_text_content(s.sync.last.map(tr));
        }
        let changed = std::mem::take(&mut s.sync.refresh) && allowed(&s) && link.scope(&s) == scope;
        if changed
            && let (Some(next), Some(captions)) = (
                s.document.get_element_by_id("preference-next"),
                s.document.get_element_by_id("preference-captions"),
            )
        {
            super::player::continuity::paint(&s, &next, &captions);
        }
        let repaint = changed
            && s.playback.is_none()
            && s.detail.is_none()
            && s.evening.is_none()
            && matches!(
                s.view,
                super::View::Library | super::View::Series | super::View::Movies
            );
        drop(s);
        if repaint {
            ui::render_content(&shared);
        }
    });
}
pub fn card(state: &App, parent: &Element) {
    let card = state.node(parent, "section", "settings-card", "");
    state.node(&card, "h2", "", tr("Synchroniseren tussen tv’s"));
    let active = state.sync.link.is_some();
    let note = state.node(
        &card,
        "p",
        "notice",
        tr(state.sync.last.unwrap_or(if active {
            "Automatisch synchroniseren aan"
        } else {
            "Gebruik je eigen server voor voortgang, voorkeuren, beoordelingen en Mijn lijst."
        })),
    );
    note.set_id("replica-state");
    if !active {
        state.entry_field(&card, "replica-url", tr("Eigen server"), "", "url");
        state.entry_field(&card, "replica-code", tr("Koppelcode"), "", "password");
    }
    let row = state.node(&card, "div", "actions settings-source-actions", "");
    if active {
        state.button(&row, tr("Nu synchroniseren"), "sync-now", "", "");
        state.button(&row, tr("Ontkoppelen"), "sync-disable", "", "");
    } else {
        state.button(&row, tr("Koppelen"), "sync-enable", "", "");
    }
}
pub fn command(app: &Shared, cmd: &str) {
    let mut state = app.borrow_mut();
    if !allowed(&state) || state.view != super::View::Settings {
        return;
    }
    if cmd == "sync-enable" && state.sync.link.is_none() {
        let field = |id| {
            state
                .element(id)
                .unchecked_into::<HtmlInputElement>()
                .value()
                .trim()
                .to_owned()
        };
        let result = (|| {
            let url = url::Url::parse(&field("replica-url")).ok()?;
            if !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
                || url.query().is_some()
                || !(url.scheme() == "https"
                    || (url.scheme() == "http"
                        && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))))
            {
                return None;
            }
            let key = B64.decode(field("replica-code")).ok()?.try_into().ok()?;
            Some(Link {
                url: url.to_string(),
                key,
            })
        })();
        let Some(link) = result else {
            state.note(tr("Controleer het serveradres en de koppelcode."));
            return;
        };
        if !vault::save(KEY, &link) {
            state.note(tr("Opslaan mislukt."));
            return;
        }
        state.sync.link = Some(link);
    } else if cmd == "sync-disable" {
        io::remove(KEY);
        state.sync.link = None;
    } else if cmd != "sync-now" {
        return;
    }
    if cmd != "sync-now" {
        state.sync.serial += 1;
        state.sync.refresh = false;
        state.sync.busy = false;
        state.sync.last = None;
    }
    state.sync.next = 0;
    drop(state);
    if cmd != "sync-now" {
        ui::render_content(app);
        let s = app.borrow();
        if let Some(el) = s
            .document
            .query_selector("[data-cmd=sync-now],[data-cmd=sync-enable]")
            .ok()
            .flatten()
        {
            super::focus(&s.document, &el);
        }
    }
    tick(app);
}
