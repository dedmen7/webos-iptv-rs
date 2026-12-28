use super::{discovery::RECHECK_AFTER, i18n::tr, io};
use crate::catalog::{self, Item, Source};
use futures::future::{AbortHandle, FutureExt, LocalBoxFuture, Shared, WeakShared, abortable};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
};
use url::Url;
use wasm_bindgen_futures::spawn_local;

const RETAIN_SECONDS: i64 = (io::CATALOG_RETENTION_MS / 1000.) as i64;
const MEMORY_BYTES: usize = 4 * 1024 * 1024;
const SLOT_BYTES: usize = 512 * 1024;
const FETCH_MS: i32 = 8_000;

type Key = [u8; 32];
type Download = LocalBoxFuture<'static, Result<Rc<Value>, String>>;
type Refresh = Shared<Download>;

#[derive(Clone)]
struct Entry {
    key: Key,
    checked: i64,
    body: Rc<String>,
}

thread_local! {
    static RECENT: RefCell<VecDeque<Entry>> = const { RefCell::new(VecDeque::new()) };
    static REQUESTS: RefCell<HashMap<Key, WeakShared<Download>>> = RefCell::default();
}

pub(super) fn trim() {
    RECENT.with_borrow_mut(VecDeque::clear);
}

#[derive(Default)]
pub(super) struct Preview(Option<AbortHandle>);

impl Preview {
    pub(super) fn select(&mut self, app: &super::Shared, button: &web_sys::Element) {
        if let Some(previous) = self.0.take() {
            previous.abort();
        }
        let Some(key) = button
            .get_attribute("data-value")
            .filter(|v| v.starts_with("Series:"))
        else {
            return;
        };
        if !button.matches(".poster-card").unwrap_or(false) {
            return;
        }
        let app = app.clone();
        let (task, abort) = abortable(async move {
            io::delay(600).await;
            let lookup = {
                let state = app.borrow();
                if state.view != super::View::Series
                    || state.detail.is_some()
                    || state.playback.is_some()
                    || state.family.locked
                    || state.viewer_screen.is_some()
                    || state.series_check.is_some()
                    || state
                        .document
                        .active_element()
                        .and_then(|el| el.get_attribute("data-value"))
                        .as_ref()
                        != Some(&key)
                {
                    return;
                }
                let Some(series) = super::find_item(&state, &key) else {
                    return;
                };
                Lookup::new(&state.settings.source, &series)
            };
            if let Ok(lookup) = lookup
                && cached(lookup.key).await.is_none_or(|entry| !entry.fresh())
            {
                let _ = lookup.request.await;
            }
        });
        self.0 = Some(abort);
        spawn_local(async move {
            let _ = task.await;
        });
    }
}

fn slot(key: &Key) -> String {
    format!("episode-list:{}", key[0] % 16)
}

impl Entry {
    fn fresh(&self) -> bool {
        (0..RECHECK_AFTER).contains(&(io::now() - self.checked))
    }
}

fn remember(entry: Entry) {
    RECENT.with_borrow_mut(|entries| {
        entries.retain(|old| old.key != entry.key);
        entries.push_front(entry);
        entries.truncate(12);
        let mut bytes: usize = entries.iter().map(|e| e.body.len()).sum();
        while bytes > MEMORY_BYTES {
            bytes -= entries.pop_back().unwrap().body.len();
        }
    });
}

fn parse(body: &str) -> Result<Value, &'static str> {
    let data: Value =
        serde_json::from_str(body).map_err(|_| tr("De bron gaf geen geldige JSON terug"))?;
    if !matches!(
        data.get("episodes"),
        Some(Value::Array(_) | Value::Object(_))
    ) {
        return Err(tr("Ongeldig antwoord"));
    }
    let usable =
        catalog::xtream_episode_rows(&data).any(|(_, row)| !catalog::field(row, "id").is_empty());
    usable
        .then_some(data)
        .ok_or(tr("Geen afleveringen gevonden."))
}

fn recent(key: &Key) -> Option<Entry> {
    RECENT.with_borrow(|entries| entries.iter().find(|e| &e.key == key).cloned())
}

async fn cached(key: Key) -> Option<Entry> {
    if let Some(entry) = recent(&key) {
        return (0..=RETAIN_SECONDS)
            .contains(&(io::now() - entry.checked))
            .then_some(entry);
    }
    let stored = io::read_recent::<(Key, String)>(&slot(&key), io::CATALOG_RETENTION_MS).await;
    // Another reader may have finished the shared download during decryption.
    if let Some(entry) = recent(&key) {
        return Some(entry);
    }
    let stored = stored?;
    let (owner, body) = stored.value;
    let checked = (stored.timestamp_ms / 1000.) as i64;
    if owner != key || body.len() > SLOT_BYTES || checked > io::now() {
        return None;
    }
    let entry = Entry {
        key,
        checked,
        body: body.into(),
    };
    remember(entry.clone());
    Some(entry)
}

async fn fetch(url: &Url) -> Result<(String, Value), io::ResponseError> {
    let body = io::title_metadata(url.as_str(), FETCH_MS).await?;
    let data = parse(&body).map_err(|reason| io::ResponseError::Interrupted(reason.to_owned()))?;
    Ok((body, data))
}

async fn download(url: Url, key: Key) -> Result<Rc<Value>, String> {
    use io::ResponseError::{Http, Interrupted, RetryAfter};
    let (body, data) = match fetch(&url).await {
        Ok(list) => list,
        Err(error) => {
            let wait_ms = match error {
                Interrupted(_) | Http(408 | 500 | 502..=504) => 350,
                Http(429) => 1_500,
                RetryAfter(_, Some(seconds @ 0..=4)) => (seconds as i32 * 1000).max(350),
                _ => return Err(error.into()),
            };
            io::delay(wait_ms).await;
            fetch(&url).await?
        }
    };
    let checked = io::now();
    let body = Rc::new(body);
    remember(Entry {
        key,
        checked,
        body: body.clone(),
    });
    if body.len() <= SLOT_BYTES {
        spawn_local(async move {
            io::put_at(&slot(&key), &(key, body.as_ref()), checked as f64 * 1000.).await;
        });
    }
    Ok(Rc::new(data))
}

// Take a strong reference before the dashboard cancels its own subscription.
fn request(url: Url, key: Key) -> Refresh {
    REQUESTS.with_borrow_mut(|requests| {
        if let Some(active) = requests.get(&key).and_then(WeakShared::upgrade) {
            return active;
        }
        requests.retain(|_, task| task.upgrade().is_some());
        let task = download(url, key).boxed_local().shared();
        requests.insert(key, task.downgrade().unwrap());
        task
    })
}

pub(super) struct Lookup {
    key: Key,
    request: Refresh,
}

impl Lookup {
    pub(super) fn new(source: &Source, item: &Item) -> Result<Self, String> {
        let url = source
            .api("get_series_info", Some(("series_id", &item.id)))
            .ok_or(tr("Selecteer een Xtream-account"))?;
        let key = Sha256::digest(url.as_str()).into();
        Ok(Self {
            key,
            request: request(url, key),
        })
    }

    pub(super) async fn load(self) -> Result<(Rc<Value>, Option<Refresh>), String> {
        if let Some(entry) = cached(self.key).await
            && let Ok(data) = parse(&entry.body)
        {
            let refresh = (!entry.fresh()).then_some(self.request);
            return Ok((Rc::new(data), refresh));
        }
        Ok((self.request.await?, None))
    }

    pub(super) async fn latest(self) -> Result<Rc<Value>, String> {
        if let Some(entry) = cached(self.key).await
            && entry.fresh()
            && let Ok(data) = parse(&entry.body)
        {
            return Ok(Rc::new(data));
        }
        self.request.await
    }
}
