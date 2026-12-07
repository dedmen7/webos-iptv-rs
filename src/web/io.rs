use super::i18n::{message, tr};
use super::vault;
use futures::{
    FutureExt,
    channel::oneshot,
    future::{LocalBoxFuture, Shared},
};
use js_sys::{Array, Date, Function, Promise, Reflect, Uint8Array};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, Blob, BlobPropertyBag, Event, IdbDatabase, IdbOpenDbRequest, IdbRequest,
    ReadableStreamDefaultReader, Request, RequestCache, RequestInit, Response,
};

const CATALOG_DB_VERSION: u32 = 4;
const STORE: &str = "catalog";
const POSTERS: &str = "posters";
const VAULT: &str = "vault";
const DEVICE_KEY: &str = "device-key";
const POSTER_ORDER: &str = "iptv-rs.poster-order-v2";
const HOUR_MS: f64 = 60. * 60. * 1000.;
pub const CATALOG_FRESH_MS: f64 = 12. * HOUR_MS;
pub const CATALOG_RETENTION_MS: f64 = 7. * 24. * HOUR_MS;
pub const GUIDE_FRESH_MS: f64 = 3. * HOUR_MS;
pub const GUIDE_RETENTION_MS: f64 = 2. * 24. * HOUR_MS;
const MAX_POSTERS: usize = 400;
const MAX_FINGERPRINT_CACHE: usize = 1024;
const POSTER_INDEX_FLUSH_MS: i32 = 1_200;

#[derive(Default)]
struct PosterIndex {
    order: VecDeque<String>,
    known: HashSet<String>,
    pending_evictions: Vec<String>,
    dirty: bool,
    flush_scheduled: bool,
}

impl PosterIndex {
    fn load() -> Self {
        let mut index = Self::default();
        for key in saved::<Vec<String>>(POSTER_ORDER).unwrap_or_default() {
            if index.known.insert(key.clone()) {
                index.order.push_back(key);
            }
        }
        index
    }

    fn contains(&self, key: &str) -> bool {
        self.known.contains(key)
    }

    fn touch(&mut self, key: String) {
        if self.known.contains(&key) {
            if let Some(pos) = self.order.iter().position(|existing| existing == &key) {
                self.order.remove(pos);
            }
        } else {
            self.known.insert(key.clone());
        }
        self.order.push_back(key);
        while self.order.len() > MAX_POSTERS {
            if let Some(oldest) = self.order.pop_front() {
                self.known.remove(&oldest);
                self.pending_evictions.push(oldest);
            }
        }
        self.dirty = true;
    }

    fn remove_key(&mut self, key: &str) {
        if self.known.remove(key) {
            if let Some(pos) = self.order.iter().position(|existing| existing == key) {
                self.order.remove(pos);
            }
            self.dirty = true;
        }
    }
}

type DbOpen = Shared<LocalBoxFuture<'static, Option<IdbDatabase>>>;
thread_local! {
    static DB: RefCell<Option<IdbDatabase>> = const { RefCell::new(None) };
    static DB_OPENING: RefCell<Option<DbOpen>> = const { RefCell::new(None) };
    static POSTER_INDEX: RefCell<Option<PosterIndex>> = const { RefCell::new(None) };
    static FINGERPRINTS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

pub fn now() -> i64 {
    (Date::now() / 1000.) as i64
}

pub fn saved<T: DeserializeOwned>(key: &str) -> Option<T> {
    serde_json::from_str(
        &web_sys::window()?
            .local_storage()
            .ok()??
            .get_item(key)
            .ok()??,
    )
    .ok()
}

pub fn save<T: Serialize>(key: &str, value: &T) -> bool {
    let Some(storage) = web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    else {
        return false;
    };
    serde_json::to_string(value)
        .ok()
        .is_some_and(|json| storage.set_item(key, &json).is_ok())
}

pub(super) fn remove(key: &str) {
    if let Some(storage) =
        web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    {
        let _ = storage.remove_item(key);
    }
}

pub(super) fn save_private<T: Serialize>(key: &str, value: &T) -> bool {
    vault::save(key, value)
}

pub async fn text(
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Result<String, String> {
    request_text(
        url,
        RequestOptions {
            headers,
            body,
            ..RequestOptions::default()
        },
    )
    .await
}

pub(super) async fn series_metadata(url: &str) -> Result<String, String> {
    bounded_text(
        url,
        RequestOptions::default(),
        6_000,
        4 * 1024 * 1024,
        tr("Ongeldig antwoord"),
    )
    .await
    .map_err(String::from)
}

pub(super) async fn tmdb_metadata(url: &str, headers: &[(&str, &str)]) -> Result<String, String> {
    bounded_text(
        url,
        RequestOptions {
            headers,
            ..RequestOptions::default()
        },
        5_000,
        256 * 1024,
        tr("Ongeldig antwoord"),
    )
    .await
    .map_err(String::from)
}

pub(super) async fn subtitle_text(
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
    limit: usize,
) -> Result<String, ResponseError> {
    bounded_text(
        url,
        RequestOptions {
            headers,
            body,
            ..RequestOptions::default()
        },
        10_000,
        limit,
        tr("Ondertitelantwoord is te groot."),
    )
    .await
}

async fn bounded_text(
    url: &str,
    options: RequestOptions<'_>,
    timeout_ms: i32,
    limit: usize,
    too_large: &str,
) -> Result<String, ResponseError> {
    let mut deadline = Deadline::new()?;
    deadline.reset(timeout_ms);
    let response = fetch_response(&deadline, url, options).await?;
    if !response.ok() {
        return Err(ResponseError::Http(response.status()));
    }
    let reader = response_reader(&response)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = read_chunk(&reader).await? {
        if chunk.length() as usize > limit - bytes.len() {
            return Err(too_large.to_owned().into());
        }
        bytes.extend(chunk.to_vec());
    }
    Ok(crate::subtitles::decode_bytes(&bytes))
}

pub(super) async fn guide_text(url: &str) -> Result<String, String> {
    const MAX_GUIDE_RAW_BYTES: usize = 48 * 1024 * 1024;
    const MAX_GUIDE_UNCOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
    let mut deadline = Deadline::new()?;
    deadline.reset(30_000);
    let response = fetch(&deadline, url, RequestOptions::default()).await?;
    let reader = response_reader(&response)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = read_chunk(&reader).await? {
        deadline.reset(15_000);
        if chunk.length() as usize > MAX_GUIDE_RAW_BYTES - bytes.len() {
            return Err(tr("Antwoord lezen mislukt").to_owned());
        }
        bytes.extend(chunk.to_vec());
    }
    if let Some(payload) = crate::guide::gzip_deflate_payload(&bytes) {
        let inflated = miniz_oxide::inflate::decompress_to_vec_with_limit(
            payload,
            MAX_GUIDE_UNCOMPRESSED_BYTES,
        )
        .map_err(|_| tr("Dit bestand is geen geldige XMLTV-gids").to_owned())?;
        return Ok(crate::subtitles::decode_bytes(&inflated));
    }
    Ok(crate::subtitles::decode_bytes(&bytes))
}

#[derive(Debug)]
pub(super) enum ResponseError {
    Http(u16),
    Other(String),
}

impl From<String> for ResponseError {
    fn from(error: String) -> Self {
        Self::Other(error)
    }
}

impl From<ResponseError> for String {
    fn from(error: ResponseError) -> Self {
        match error {
            ResponseError::Http(status) => message(
                "Bron antwoordt met HTTP {status}",
                &[("status", &status.to_string())],
            ),
            ResponseError::Other(message) => message,
        }
    }
}

pub(super) async fn post_playback_status(url: &str) {
    let Ok(mut deadline) = Deadline::new() else {
        return;
    };
    deadline.reset(4000);
    let options = RequestInit::new();
    options.set_method("POST");
    options.set_mode(web_sys::RequestMode::NoCors);
    options.set_credentials(web_sys::RequestCredentials::Omit);
    options.set_redirect(web_sys::RequestRedirect::Error);
    options.set_signal(Some(&deadline.controller.signal()));
    if let Ok(request) = Request::new_with_str_and_init(url, &options) {
        let _ = JsFuture::from(deadline.window.fetch_with_request(&request)).await;
    }
}

pub async fn image_blob(url: &str) -> Option<Blob> {
    const MAX_IMAGE_SIZE: usize = 1_200_000;
    let mut deadline = Deadline::new().ok()?;
    deadline.reset(7_000);
    let response = fetch(
        &deadline,
        url,
        RequestOptions {
            cache: RequestCache::Default,
            ..RequestOptions::default()
        },
    )
    .await
    .ok()?;
    let content_type = response
        .headers()
        .get("content-type")
        .ok()
        .flatten()
        .unwrap_or_default();
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !mime.starts_with("image/") {
        return None;
    }
    let size = response
        .headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|value| value.parse::<usize>().ok());
    if size.is_some_and(|size| size > MAX_IMAGE_SIZE) {
        return None;
    }
    let reader = response_reader(&response).ok()?;
    let mut bytes = Vec::with_capacity(size.unwrap_or(0).min(MAX_IMAGE_SIZE));
    while let Some(chunk) = read_chunk(&reader).await.ok()? {
        if chunk.length() as usize > MAX_IMAGE_SIZE - bytes.len() {
            return None;
        }
        bytes.extend(chunk.to_vec());
    }
    if bytes.is_empty() {
        return None;
    }
    let options = BlobPropertyBag::new();
    options.set_type(&mime);
    let parts = Array::of1(&Uint8Array::from(bytes.as_slice()));
    Blob::new_with_u8_array_sequence_and_options(&parts, &options).ok()
}

pub(super) async fn movie_hash(url: &str) -> Option<String> {
    use crate::subtitles::MOVIE_HASH_BLOCK;

    let parsed = url::Url::parse(url).ok()?;
    let filename = parsed.path_segments()?.next_back()?.to_ascii_lowercase();
    let (_, extension) = filename.rsplit_once('.')?;
    if !matches!(extension, "mkv" | "mp4" | "m4v" | "avi" | "mov" | "webm") {
        return None;
    }
    let mut deadline = Deadline::new().ok()?;
    deadline.reset(2000);
    let block = MOVIE_HASH_BLOCK as u64;
    let (size, first) = video_range(&deadline, url, 0, block - 1).await?;
    if size < 2 * block {
        return None;
    }
    let (end_size, last) = video_range(&deadline, url, size - block, size - 1).await?;
    (size == end_size).then_some(())?;
    crate::subtitles::movie_hash(size, &first, &last)
}

async fn video_range(
    deadline: &Deadline,
    url: &str,
    start: u64,
    end: u64,
) -> Option<(u64, Vec<u8>)> {
    let range = format!("bytes={start}-{end}");
    let response = fetch(
        deadline,
        url,
        RequestOptions {
            headers: &[("Range", &range)],
            ..RequestOptions::default()
        },
    )
    .await
    .ok()?;
    if response.status() != 206 {
        return None;
    }
    let content_range = response.headers().get("Content-Range").ok()??;
    let size = content_range
        .strip_prefix(&format!("bytes {start}-{end}/"))?
        .parse::<u64>()
        .ok()?;
    if size <= end {
        return None;
    }
    let reader: ReadableStreamDefaultReader = response.body()?.get_reader().dyn_into().ok()?;
    let length = crate::subtitles::MOVIE_HASH_BLOCK;
    let mut block = Vec::with_capacity(length);
    loop {
        let chunk = JsFuture::from(reader.read()).await.ok()?;
        if Reflect::get(&chunk, &JsValue::from_str("done"))
            .ok()?
            .as_bool()?
        {
            return (block.len() == length).then_some((size, block));
        }
        let bytes: Uint8Array = Reflect::get(&chunk, &JsValue::from_str("value"))
            .ok()?
            .dyn_into()
            .ok()?;
        if bytes.length() as usize > length - block.len() {
            return None;
        }
        block.extend(bytes.to_vec());
    }
}

struct Deadline {
    controller: AbortController,
    window: web_sys::Window,
    timer: Option<i32>,
    callback: Closure<dyn FnMut()>,
}

impl Deadline {
    fn new() -> Result<Self, String> {
        let window = web_sys::window().ok_or(tr("Browservenster ontbreekt"))?;
        let controller = AbortController::new().map_err(|_| tr("Verbinding instellen mislukt"))?;
        let cancel = controller.clone();
        let callback = Closure::<dyn FnMut()>::new(move || cancel.abort());
        Ok(Self {
            controller,
            window,
            timer: None,
            callback,
        })
    }

    fn reset(&mut self, milliseconds: i32) {
        if let Some(timer) = self.timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
        self.timer = self
            .window
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                self.callback.as_ref().unchecked_ref(),
                milliseconds,
            )
            .ok();
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        if let Some(timer) = self.timer {
            self.window.clear_timeout_with_handle(timer);
        }
        self.controller.abort();
    }
}

pub struct CatalogBody {
    deadline: Deadline,
    reader: ReadableStreamDefaultReader,
}

impl CatalogBody {
    pub async fn open(url: &str) -> Result<Self, String> {
        let mut deadline = Deadline::new()?;
        deadline.reset(45_000);
        let response = fetch(&deadline, url, RequestOptions::default()).await?;
        let reader = response_reader(&response)?;
        Ok(Self { deadline, reader })
    }

    pub async fn next(&mut self) -> Result<Option<Vec<u8>>, String> {
        self.deadline.reset(15_000);
        Ok(read_chunk(&self.reader).await?.map(|chunk| chunk.to_vec()))
    }
}

fn response_reader(response: &Response) -> Result<ReadableStreamDefaultReader, String> {
    response
        .body()
        .ok_or(tr("Antwoord lezen mislukt"))?
        .get_reader()
        .dyn_into()
        .map_err(|_| tr("Antwoord lezen mislukt").to_owned())
}

async fn read_chunk(reader: &ReadableStreamDefaultReader) -> Result<Option<Uint8Array>, String> {
    let chunk = JsFuture::from(reader.read())
        .await
        .map_err(|_| tr("Antwoord lezen mislukt"))?;
    let done = Reflect::get(&chunk, &JsValue::from_str("done"))
        .map_err(|_| tr("Antwoord lezen mislukt"))?;
    if done.as_bool() == Some(true) {
        return Ok(None);
    }
    let bytes = Reflect::get(&chunk, &JsValue::from_str("value"))
        .ok()
        .and_then(|value| value.dyn_into::<Uint8Array>().ok())
        .ok_or(tr("Antwoord lezen mislukt"))?;
    Ok(Some(bytes))
}

struct RequestOptions<'a> {
    headers: &'a [(&'a str, &'a str)],
    body: Option<&'a str>,
    cache: RequestCache,
}

impl Default for RequestOptions<'_> {
    fn default() -> Self {
        Self {
            headers: &[],
            body: None,
            cache: RequestCache::NoStore,
        }
    }
}

async fn request_text(url: &str, options: RequestOptions<'_>) -> Result<String, String> {
    let mut deadline = Deadline::new()?;
    deadline.reset(25_000);
    let response = fetch(&deadline, url, options).await?;
    let body = response.text().map_err(|_| tr("Antwoord lezen mislukt"))?;
    JsFuture::from(body)
        .await
        .ok()
        .and_then(|value| value.as_string())
        .ok_or_else(|| tr("Antwoord lezen mislukt").to_owned())
}

async fn fetch(
    deadline: &Deadline,
    url: &str,
    request_options: RequestOptions<'_>,
) -> Result<Response, String> {
    let response = fetch_response(deadline, url, request_options).await?;
    if !response.ok() {
        return Err(ResponseError::Http(response.status()).into());
    }
    Ok(response)
}

async fn fetch_response(
    deadline: &Deadline,
    url: &str,
    request_options: RequestOptions<'_>,
) -> Result<Response, String> {
    let options = RequestInit::new();
    options.set_signal(Some(&deadline.controller.signal()));
    options.set_cache(request_options.cache);
    if let Some(body) = request_options.body {
        options.set_method("POST");
        options.set_body(&JsValue::from_str(body));
    }
    let request =
        Request::new_with_str_and_init(url, &options).map_err(|_| tr("Ongeldige aanvraag"))?;
    for (name, value) in request_options.headers {
        request
            .headers()
            .set(name, value)
            .map_err(|_| tr("Ongeldige aanvraagheader"))?;
    }
    let response: Response = JsFuture::from(deadline.window.fetch_with_request(&request))
        .await
        .map_err(|_| tr("Bron niet bereikbaar of de browser blokkeert de aanvraag"))?
        .dyn_into()
        .map_err(|_| tr("Ongeldig antwoord"))?;
    Ok(response)
}

fn request_completion(request: &IdbRequest) -> JsFuture {
    JsFuture::from(Promise::new(&mut |resolve: Function, reject: Function| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
    }))
}

async fn request_result(request: &IdbRequest, completion: JsFuture) -> Option<JsValue> {
    let result = completion.await;
    request.set_onsuccess(None);
    request.set_onerror(None);
    result.ok()?;
    request.result().ok()
}

async fn done(request: &IdbRequest) -> Option<JsValue> {
    request_result(request, request_completion(request)).await
}

async fn database() -> Option<IdbDatabase> {
    if let Some(db) = DB.with(|value| value.borrow().clone()) {
        return Some(db);
    }
    let opening = DB_OPENING.with(|pending| {
        let mut pending = pending.borrow_mut();
        if let Some(existing) = pending.as_ref() {
            return existing.clone();
        }
        let future = async {
            let db = open_database().await;
            if let Some(db) = &db {
                DB.with(|value| *value.borrow_mut() = Some(db.clone()));
            }
            DB_OPENING.with(|slot| slot.borrow_mut().take());
            db
        }
        .boxed_local()
        .shared();
        *pending = Some(future.clone());
        future
    });
    opening.await
}

async fn open_database() -> Option<IdbDatabase> {
    let request: IdbOpenDbRequest = web_sys::window()?
        .indexed_db()
        .ok()??
        .open_with_u32("iptv-rs", CATALOG_DB_VERSION)
        .ok()?;
    let opening = request.clone();
    let upgrade = Closure::<dyn FnMut(Event)>::new(move |_| {
        if let Ok(value) = opening.result()
            && let Ok(db) = value.dyn_into::<IdbDatabase>()
        {
            let stores = db.object_store_names();
            for name in [STORE, POSTERS, VAULT] {
                if !stores.contains(name) {
                    let _ = db.create_object_store(name);
                } else if name != VAULT
                    && let Some(tx) = opening.transaction()
                    && let Ok(store) = tx.object_store(name)
                {
                    let _ = store.clear();
                    if name == POSTERS {
                        remove(POSTER_ORDER);
                        POSTER_INDEX.with(|index| {
                            *index.borrow_mut() = Some(PosterIndex::default());
                        });
                    }
                }
            }
        }
    });
    request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
    let completion = JsFuture::from(Promise::new(&mut |resolve, reject| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
        request.set_onblocked(Some(&reject));
    }));
    let result = request_result(&request, completion).await;
    request.set_onblocked(None);
    request.set_onupgradeneeded(None);
    let db: IdbDatabase = result?.dyn_into().ok()?;
    let stores = db.object_store_names();
    if ![STORE, POSTERS, VAULT]
        .into_iter()
        .all(|name| stores.contains(name))
    {
        db.close();
        return None;
    }
    Some(db)
}

pub(super) async fn read_vault() -> Option<JsValue> {
    let db = database().await?;
    let tx = db.transaction_with_str(VAULT).ok()?;
    let store = tx.object_store(VAULT).ok()?;
    done(&store.get(&DEVICE_KEY.into()).ok()?).await
}

pub(super) async fn create_vault(record: &JsValue) -> bool {
    let Some(db) = database().await else {
        return false;
    };
    let Ok(tx) = db.transaction_with_str_and_mode(VAULT, web_sys::IdbTransactionMode::Readwrite)
    else {
        return false;
    };
    let Ok(store) = tx.object_store(VAULT) else {
        return false;
    };
    if store.add_with_key(record, &DEVICE_KEY.into()).is_err() {
        return false;
    }
    transaction_committed(&tx).await
}

async fn transaction_committed(tx: &web_sys::IdbTransaction) -> bool {
    let completion = Promise::new(&mut |resolve, reject| {
        tx.set_oncomplete(Some(&resolve));
        tx.set_onabort(Some(&reject));
    });
    let committed = JsFuture::from(completion).await.is_ok();
    tx.set_oncomplete(None);
    tx.set_onabort(None);
    committed
}

pub async fn cached_raw(key: &str) -> Option<String> {
    let db = database().await?;
    let store = db
        .transaction_with_str(STORE)
        .ok()?
        .object_store(STORE)
        .ok()?;
    let value = done(&store.get(&JsValue::from_str(key)).ok()?).await?;
    vault::open_cache(key, value).await
}

pub(super) async fn cached_raw_group(
    keys: impl Iterator<Item = String>,
) -> Option<Vec<impl Future<Output = Option<String>>>> {
    let db = database().await?;
    let store = db
        .transaction_with_str(STORE)
        .ok()?
        .object_store(STORE)
        .ok()?;
    let requests = keys
        .map(|key| {
            store
                .get(&JsValue::from_str(&key))
                .map(|request| (key, request))
        })
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    Some(
        requests
            .into_iter()
            .map(|(key, request)| {
                let completion = request_completion(&request);
                async move {
                    let value = request_result(&request, completion).await?;
                    vault::open_cache(&key, value).await
                }
            })
            .collect(),
    )
}

pub struct CacheEntry<T> {
    pub timestamp_ms: f64,
    pub age_ms: f64,
    pub value: T,
}

pub fn decode_recent<T: DeserializeOwned>(value: &str, max_age: f64) -> Option<CacheEntry<T>> {
    let (clock, payload) = value
        .strip_prefix('[')?
        .strip_suffix(']')?
        .split_once(',')?;
    let timestamp = clock.parse::<f64>().ok()?;
    let age_ms = (Date::now() - timestamp).max(0.);
    if !timestamp.is_finite() || age_ms > max_age {
        return None;
    }
    Some(CacheEntry {
        timestamp_ms: timestamp,
        age_ms,
        value: serde_json::from_str(payload).ok()?,
    })
}

pub async fn read_recent<T: DeserializeOwned>(key: &str, max_age: f64) -> Option<CacheEntry<T>> {
    decode_recent(&cached_raw(key).await?, max_age)
}

pub async fn put<T: Serialize + ?Sized>(key: &str, data: &T) -> bool {
    put_at(key, data, Date::now()).await
}

pub async fn put_at<T: Serialize + ?Sized>(key: &str, data: &T, timestamp_ms: f64) -> bool {
    let Ok(value) = serde_json::to_string(&(timestamp_ms, data)) else {
        return false;
    };
    let Some(sealed) = vault::seal_cache(key, &value).await else {
        return false;
    };
    let Some(db) = database().await else {
        return false;
    };
    let Ok(tx) = db.transaction_with_str_and_mode(STORE, web_sys::IdbTransactionMode::Readwrite)
    else {
        return false;
    };
    let Ok(store) = tx.object_store(STORE) else {
        return false;
    };
    if store
        .put_with_key(&sealed, &JsValue::from_str(key))
        .is_err()
    {
        return false;
    }
    transaction_committed(&tx).await
}

pub async fn clear_catalog_entries(keys: impl Iterator<Item = String>) {
    let Some(db) = database().await else {
        return;
    };
    let Ok(tx) = db.transaction_with_str_and_mode(STORE, web_sys::IdbTransactionMode::Readwrite)
    else {
        return;
    };
    let Ok(store) = tx.object_store(STORE) else {
        return;
    };
    for key in keys {
        let _ = store.delete(&JsValue::from_str(&key));
    }
}

async fn poster_key(url: &str) -> Option<String> {
    if let Some(cached) = FINGERPRINTS.with(|cache| cache.borrow().get(url).cloned()) {
        return Some(cached);
    }
    let key = vault::fingerprint(url).await?;
    FINGERPRINTS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= MAX_FINGERPRINT_CACHE {
            cache.clear();
        }
        cache.insert(url.to_owned(), key.clone());
    });
    Some(key)
}

fn with_poster_index<R>(f: impl FnOnce(&mut PosterIndex) -> R) -> R {
    POSTER_INDEX.with(|cell| {
        let mut slot = cell.borrow_mut();
        let index = slot.get_or_insert_with(PosterIndex::load);
        f(index)
    })
}

fn schedule_poster_index_flush() {
    let should_spawn = with_poster_index(|index| {
        if index.flush_scheduled || !index.dirty {
            false
        } else {
            index.flush_scheduled = true;
            true
        }
    });
    if !should_spawn {
        return;
    }
    spawn_local(async {
        delay(POSTER_INDEX_FLUSH_MS).await;
        let (snapshot, evicted) = with_poster_index(|index| {
            index.flush_scheduled = false;
            if !index.dirty && index.pending_evictions.is_empty() {
                return (None, Vec::new());
            }
            index.dirty = false;
            let snapshot: Vec<String> = index.order.iter().cloned().collect();
            let evicted = std::mem::take(&mut index.pending_evictions);
            (Some(snapshot), evicted)
        });
        if let Some(snapshot) = snapshot {
            save(POSTER_ORDER, &snapshot);
        }
        if !evicted.is_empty()
            && let Some(db) = database().await
            && let Ok(prune_tx) =
                db.transaction_with_str_and_mode(POSTERS, web_sys::IdbTransactionMode::Readwrite)
            && let Ok(prune_store) = prune_tx.object_store(POSTERS)
        {
            for oldest in evicted {
                let _ = prune_store.delete(&JsValue::from_str(&oldest));
            }
            let _ = transaction_committed(&prune_tx).await;
        }
    });
}

pub async fn poster(url: &str) -> Option<web_sys::Blob> {
    let key = poster_key(url).await?;
    if !with_poster_index(|index| index.contains(&key)) {
        return None;
    }
    let db = database().await?;
    let store = db
        .transaction_with_str(POSTERS)
        .ok()?
        .object_store(POSTERS)
        .ok()?;
    let blob: Option<web_sys::Blob> = done(&store.get(&JsValue::from_str(&key)).ok()?)
        .await
        .and_then(|value| value.dyn_into().ok());
    if blob.is_none() {
        with_poster_index(|index| index.remove_key(&key));
        schedule_poster_index_flush();
    }
    blob
}

pub async fn store_poster(url: &str, image: &web_sys::Blob) {
    let Some(key) = poster_key(url).await else {
        return;
    };
    let Some(db) = database().await else {
        return;
    };
    let Ok(tx) = db.transaction_with_str_and_mode(POSTERS, web_sys::IdbTransactionMode::Readwrite)
    else {
        return;
    };
    let Ok(store) = tx.object_store(POSTERS) else {
        return;
    };
    let Ok(request) = store.put_with_key(image, &JsValue::from_str(&key)) else {
        return;
    };
    if done(&request).await.is_none() {
        return;
    }
    with_poster_index(|index| index.touch(key));
    schedule_poster_index_flush();
}

struct TimeoutGuard {
    window: web_sys::Window,
    handle: Option<i32>,
    _callback: Closure<dyn FnMut()>,
}

impl Drop for TimeoutGuard {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            self.window.clear_timeout_with_handle(handle);
        }
    }
}

pub async fn delay(ms: i32) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let (sender, receiver) = oneshot::channel::<()>();
    let mut sender = Some(sender);
    let callback = Closure::<dyn FnMut()>::new(move || {
        if let Some(sender) = sender.take() {
            let _ = sender.send(());
        }
    });
    let Ok(handle) = window.set_timeout_with_callback_and_timeout_and_arguments_0(
        callback.as_ref().unchecked_ref(),
        ms,
    ) else {
        return;
    };
    let mut guard = TimeoutGuard {
        window,
        handle: Some(handle),
        _callback: callback,
    };
    let _ = receiver.await;
    guard.handle = None;
}

struct FrameGuard {
    window: web_sys::Window,
    handle: Option<i32>,
    _callback: Closure<dyn FnMut()>,
}

impl Drop for FrameGuard {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = self.window.cancel_animation_frame(handle);
        }
    }
}

async fn next_animation_frame() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let (sender, receiver) = oneshot::channel::<()>();
    let mut sender = Some(sender);
    let callback = Closure::<dyn FnMut()>::new(move || {
        if let Some(sender) = sender.take() {
            let _ = sender.send(());
        }
    });
    let Ok(handle) = window.request_animation_frame(callback.as_ref().unchecked_ref()) else {
        return;
    };
    let mut guard = FrameGuard {
        window,
        handle: Some(handle),
        _callback: callback,
    };
    let _ = receiver.await;
    guard.handle = None;
}

pub async fn after_frame() {
    let frame = async {
        next_animation_frame().await;
        delay(0).await;
    };
    let _ = futures::future::select(Box::pin(frame), Box::pin(delay(40))).await;
}
