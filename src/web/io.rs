use super::i18n::{message, tr};
use super::vault;
use futures::{
    FutureExt,
    channel::oneshot,
    future::{LocalBoxFuture, Shared},
};
use js_sys::{Date, Function, Promise, Reflect, Uint8Array};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    cell::{Cell, RefCell},
    future::Future,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortController, Event, IdbDatabase, IdbOpenDbRequest, IdbRequest, ReadableStreamDefaultReader,
    Request, RequestCache, RequestInit, Response,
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

type DbOpen = Shared<LocalBoxFuture<'static, Option<IdbDatabase>>>;
thread_local! {
    static DB: RefCell<Option<IdbDatabase>> = const { RefCell::new(None) };
    static DB_OPENING: RefCell<Option<DbOpen>> = const { RefCell::new(None) };
    static FAILED_HEADER: Cell<Option<([u8; 32], i64)>> = const { Cell::new(None) };
}

pub fn now() -> i64 {
    (Date::now() / 1000.) as i64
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

pub(super) async fn title_metadata(url: &str, timeout_ms: i32) -> Result<String, ResponseError> {
    bounded_text(
        url,
        RequestOptions::default(),
        timeout_ms,
        4 * 1024 * 1024,
        tr("Ongeldig antwoord"),
    )
    .await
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

pub(super) async fn subtitle_bytes(
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
    limit: usize,
) -> Result<Vec<u8>, ResponseError> {
    bounded_bytes(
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

pub(super) async fn replicate(
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Option<String> {
    bounded_text(
        url,
        RequestOptions {
            headers,
            body,
            ..RequestOptions::default()
        },
        4500,
        768 * 1024,
        "Sync",
    )
    .await
    .ok()
}

async fn bounded_bytes(
    url: &str,
    options: RequestOptions<'_>,
    timeout_ms: i32,
    limit: usize,
    too_large: &str,
) -> Result<Vec<u8>, ResponseError> {
    let mut deadline = Deadline::new()?;
    deadline.reset(timeout_ms);
    let response = fetch_response(&deadline, url, options)
        .await
        .map_err(ResponseError::Interrupted)?;
    if !response.ok() {
        if matches!(response.status(), 429 | 503)
            && let Ok(Some(value)) = response.headers().get("retry-after")
        {
            return Err(ResponseError::RetryAfter(
                response.status(),
                value.parse().ok(),
            ));
        }
        return Err(ResponseError::Http(response.status()));
    }
    let content_length = response
        .headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|value| value.parse::<usize>().ok());
    if content_length.is_some_and(|size| size > limit) {
        return Err(too_large.to_owned().into());
    }
    let reader = response_reader(&response).map_err(ResponseError::Interrupted)?;
    let mut bytes = Vec::with_capacity(content_length.unwrap_or(0).min(limit));
    while let Some(chunk) = read_chunk(&reader)
        .await
        .map_err(ResponseError::Interrupted)?
    {
        let len = chunk.length() as usize;
        if len > limit - bytes.len() {
            return Err(too_large.to_owned().into());
        }
        let start = bytes.len();
        bytes.resize(start + len, 0);
        chunk.copy_to(&mut bytes[start..]);
    }
    Ok(bytes)
}

async fn bounded_text(
    url: &str,
    options: RequestOptions<'_>,
    timeout_ms: i32,
    limit: usize,
    too_large: &str,
) -> Result<String, ResponseError> {
    let bytes = bounded_bytes(url, options, timeout_ms, limit, too_large).await?;
    // Reuse the buffer in-place for common UTF-8 responses instead of cloning it.
    if !bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        match String::from_utf8(bytes) {
            Ok(text) => return Ok(text),
            Err(error) => return Ok(crate::subtitles::decode_bytes(error.as_bytes())),
        }
    }
    Ok(crate::subtitles::decode_bytes(&bytes))
}

pub(super) async fn guide_text(url: &str) -> Result<String, String> {
    const MAX_GUIDE_RAW_BYTES: usize = 24 * 1024 * 1024;
    const MAX_GUIDE_UNCOMPRESSED_BYTES: usize = 32 * 1024 * 1024;
    let mut deadline = Deadline::new()?;
    deadline.reset(30_000);
    let response = fetch(&deadline, url, RequestOptions::default()).await?;
    let content_length = response
        .headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|value| value.parse::<usize>().ok());
    if content_length.is_some_and(|size| size > MAX_GUIDE_RAW_BYTES) {
        return Err(tr("Antwoord lezen mislukt").to_owned());
    }
    let reader = response_reader(&response)?;
    let mut bytes = Vec::with_capacity(content_length.unwrap_or(0).min(MAX_GUIDE_RAW_BYTES));
    while let Some(chunk) = read_chunk(&reader).await? {
        deadline.reset(15_000);
        let len = chunk.length() as usize;
        if len > MAX_GUIDE_RAW_BYTES - bytes.len() {
            return Err(tr("Antwoord lezen mislukt").to_owned());
        }
        let start = bytes.len();
        bytes.resize(start + len, 0);
        chunk.copy_to(&mut bytes[start..]);
    }
    let decoded = if let Some(payload) = crate::guide::gzip_deflate_payload(&bytes) {
        let inflated = miniz_oxide::inflate::decompress_to_vec_with_limit(
            payload,
            MAX_GUIDE_UNCOMPRESSED_BYTES,
        )
        .map_err(|_| tr("Dit bestand is geen geldige XMLTV-gids").to_owned())?;
        // Release the compressed buffer before turning the inflated payload into a String.
        drop(bytes);
        inflated
    } else {
        bytes
    };
    if !decoded.starts_with(&[0xef, 0xbb, 0xbf]) {
        match String::from_utf8(decoded) {
            Ok(text) => return Ok(text),
            Err(error) => return Ok(crate::subtitles::decode_bytes(error.as_bytes())),
        }
    }
    Ok(crate::subtitles::decode_bytes(&decoded))
}

#[derive(Debug)]
pub(super) enum ResponseError {
    Http(u16),
    RetryAfter(u16, Option<u32>),
    Interrupted(String),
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
            ResponseError::Http(status) | ResponseError::RetryAfter(status, _) => message(
                "Bron antwoordt met HTTP {status}",
                &[("status", &status.to_string())],
            ),
            ResponseError::Interrupted(message) | ResponseError::Other(message) => message,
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
    let size = size?;
    if size < 2 * block {
        return None;
    }
    let (end_size, last) = video_range(&deadline, url, size - block, size - 1).await?;
    (size == end_size?).then_some(())?;
    crate::subtitles::movie_hash(size, &first, &last)
}

pub(super) async fn version_range(
    url: &str,
    start: u64,
    end: u64,
) -> Option<(Option<u64>, Vec<u8>)> {
    let mut deadline = Deadline::new().ok()?;
    deadline.reset(4000);
    video_range(&deadline, url, start, end).await
}

async fn video_range(
    deadline: &Deadline,
    url: &str,
    start: u64,
    end: u64,
) -> Option<(Option<u64>, Vec<u8>)> {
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
    let size = match response.headers().get("Content-Range").ok()? {
        Some(content_range) => {
            let size = content_range
                .strip_prefix(&format!("bytes {start}-{end}/"))?
                .parse::<u64>()
                .ok()?;
            (size > end).then_some(())?;
            Some(size)
        }
        None => None,
    };
    let length = usize::try_from(end.checked_sub(start)?.checked_add(1)?).ok()?;
    if length as u64 > crate::matroska::MAX_INDEX {
        return None;
    }
    let reader = response_reader(&response).ok()?;
    let mut block = Vec::with_capacity(length);
    while let Some(bytes) = read_chunk(&reader).await.ok()? {
        let len = bytes.length() as usize;
        let pos = block.len();
        if len > length - pos {
            return None;
        }
        block.resize(pos + len, 0);
        bytes.copy_to(&mut block[pos..]);
    }
    (block.len() == length).then_some((size, block))
}

#[derive(serde::Deserialize, Serialize)]
pub(super) struct SubtitleIndex {
    pub video: String,
    pub tracks: Vec<Vec<u32>>,
}

#[derive(serde::Deserialize, Serialize)]
struct AudioHeader {
    source: [u8; 32],
    expires: i64,
    tracks: Vec<crate::audio::Track>,
}

fn audio_slot(url: &str) -> (String, [u8; 32]) {
    use sha2::{Digest, Sha256};

    let source: [u8; 32] = Sha256::digest(url.as_bytes()).into();
    (format!("iptv-rs.audio-header:{}", source[0] % 16), source)
}

pub(super) fn remember_audio_header(url: &str, media: &crate::matroska::versions::Media) -> bool {
    let (slot, source) = audio_slot(url);
    // A provider can replace the file at the same URL with one that now needs a timing fingerprint.
    if media.has_text || media.audio.is_empty() {
        if let Ok(Some(header)) = vault::load::<AudioHeader>(&slot)
            && header.source == source
        {
            remove(&slot);
        }
        return false;
    }
    let saved = AudioHeader {
        source,
        expires: now() + 12 * 3600,
        tracks: media.audio.clone(),
    };
    save_private(&slot, &saved);
    true
}

#[derive(PartialEq)]
pub(super) enum HeaderCheck {
    Standard,
    VerifyVersion,
    ResumeUnscoped,
}

pub(super) async fn media_index(
    url: &str,
    check: HeaderCheck,
) -> Option<(Vec<crate::audio::Track>, Option<SubtitleIndex>)> {
    let (slot, source) = audio_slot(url);
    if check != HeaderCheck::VerifyVersion
        && let Ok(Some(header)) = vault::load::<AudioHeader>(&slot)
        && header.source == source
        && header.expires > now()
    {
        return Some((header.tracks, None));
    }
    // One session-only miss. A saved timing profile or an explicit choice always rechecks the file.
    if check == HeaderCheck::ResumeUnscoped
        && FAILED_HEADER
            .get()
            .is_some_and(|(key, at)| key == source && (0..120).contains(&(now() - at)))
    {
        return None;
    }
    let mut deadline = Deadline::new().ok()?;
    deadline.reset(1450);
    let Some((size, header)) = video_range(&deadline, url, 0, 65_535).await else {
        FAILED_HEADER.set(Some((source, now())));
        return None;
    };
    if FAILED_HEADER.get().is_some_and(|(key, _)| key == source) {
        FAILED_HEADER.set(None);
    }
    if let Some(media) = crate::matroska::versions::Media::parse(&header, size)
        && remember_audio_header(url, &media)
    {
        return Some((media.audio, None));
    }
    let audio = crate::matroska::audio(&header).unwrap_or_default();
    let captions = subtitle_index(url, deadline, size, header).await;
    Some((audio, captions))
}

async fn subtitle_index(
    url: &str,
    deadline: Deadline,
    size: Option<u64>,
    header: Vec<u8>,
) -> Option<SubtitleIndex> {
    use base64::{Engine as _, engine::general_purpose::STANDARD_NO_PAD};
    use sha2::{Digest, Sha256};
    let index = crate::matroska::header(&header, size)?;
    let digest = Sha256::new()
        .chain_update(&header)
        .chain_update(index.size.to_be_bytes())
        .finalize();
    drop(header);
    let video = STANDARD_NO_PAD.encode(digest);
    // Keep at most 16 encrypted, replaceable timing indexes. No media or subtitle text is cached here.
    let key = format!("cue-index:{}", digest[0] % 16);
    if let Some(entry) = read_recent::<SubtitleIndex>(&key, 30. * 24. * HOUR_MS).await
        && entry.value.video == video
    {
        return Some(entry.value);
    }
    // A verified header still identifies a saved correction if the second range is unavailable.
    let tracks = video_range(&deadline, url, index.start, index.end())
        .await
        .filter(|(size, _)| size.is_none_or(|size| size == index.size))
        .and_then(|(_, bytes)| index.read(&bytes))
        .unwrap_or_default();
    let result = SubtitleIndex { video, tracks };
    if !result.tracks.is_empty() {
        put(&key, &result).await;
    }
    Some(result)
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

pub(super) async fn thumbnail(
    url: &str,
    artwork: crate::artwork::Artwork,
) -> Option<web_sys::Blob> {
    let mut deadline = Deadline::new().ok()?;
    deadline.reset(3500);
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
    let limit = artwork.max_bytes();
    if response
        .headers()
        .get("Content-Length")
        .ok()
        .flatten()
        .and_then(|length| length.parse::<usize>().ok())
        .is_some_and(|length| length > limit)
    {
        return None;
    }
    let reader = response_reader(&response).ok()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = read_chunk(&reader).await.ok()? {
        let start = bytes.len();
        let size = chunk.length() as usize;
        if size > limit - start {
            return None;
        }
        bytes.resize(start + size, 0);
        chunk.copy_to(&mut bytes[start..]);
    }
    let mime = artwork.verified_type(&bytes)?;
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let parts = js_sys::Array::of1(&Uint8Array::from(bytes.as_slice()));
    web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options).ok()
}

pub struct CatalogBody {
    deadline: Deadline,
    reader: ReadableStreamDefaultReader,
    buffer: Vec<u8>,
}

impl CatalogBody {
    pub async fn open(url: &str) -> Result<Self, ResponseError> {
        let mut deadline = Deadline::new()?;
        deadline.reset(45_000);
        let response = fetch_response(&deadline, url, RequestOptions::default())
            .await
            .map_err(ResponseError::Interrupted)?;
        if !response.ok() {
            return Err(ResponseError::Http(response.status()));
        }
        let reader = response_reader(&response)?;
        Ok(Self {
            deadline,
            reader,
            buffer: Vec::new(),
        })
    }

    pub async fn next(&mut self) -> Result<Option<&[u8]>, String> {
        self.deadline.reset(15_000);
        let Some(chunk) = read_chunk(&self.reader).await? else {
            return Ok(None);
        };
        let len = chunk.length() as usize;
        self.buffer.resize(len, 0);
        chunk.copy_to(&mut self.buffer);
        Ok(Some(&self.buffer))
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
    if request_options
        .headers
        .iter()
        .any(|(key, _)| *key == "X-Sierus-Scope")
    {
        options.set_credentials(web_sys::RequestCredentials::Omit);
        options.set_redirect(web_sys::RequestRedirect::Error);
    }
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
    put_encoded(key, value).await
}

pub async fn put_encoded(key: &str, value: String) -> bool {
    let sealing = {
        let Some(future) = vault::begin_seal_cache(key, &value) else {
            return false;
        };
        drop(value);
        future
    };
    let Some(sealed) = sealing.await else {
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
    drop(sealed);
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
