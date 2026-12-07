use super::io;
use futures::{
    FutureExt,
    channel::oneshot,
    future::{Either, LocalBoxFuture, Shared, select},
};
use js_sys::{Array, Date};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
};
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Element, Event, HtmlImageElement, IntersectionObserver, IntersectionObserverEntry,
    IntersectionObserverInit,
};

const MAX_CONCURRENT_DOWNLOADS: usize = 6;
const MAX_NO_CORS_ORIGINS: usize = 64;
const MAX_PRECONNECTED_ORIGINS: usize = 6;
const MAX_FAILED_URLS: usize = 512;
const MAX_DIRECT_LOADED: usize = 256;
const FAILED_TTL_MS: f64 = 10. * 60. * 1000.;
const MAX_RAM_IMAGES: usize = 160;
const MAX_RAM_BYTES: f64 = 18. * 1024. * 1024.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    High,
    Normal,
    Low,
}

#[derive(Default)]
struct DownloadWaiters {
    high: VecDeque<oneshot::Sender<()>>,
    normal: Vec<oneshot::Sender<()>>,
    low: Vec<oneshot::Sender<()>>,
}

impl DownloadWaiters {
    fn push(&mut self, priority: Priority, sender: oneshot::Sender<()>) {
        match priority {
            Priority::High => self.high.push_back(sender),
            Priority::Normal => self.normal.push(sender),
            Priority::Low => self.low.push(sender),
        }
    }

    fn wake_next(&mut self) -> bool {
        while let Some(waiter) = self.high.pop_front() {
            if waiter.send(()).is_ok() {
                return true;
            }
        }
        while let Some(waiter) = self.normal.pop() {
            if waiter.send(()).is_ok() {
                return true;
            }
        }
        while let Some(waiter) = self.low.pop() {
            if waiter.send(()).is_ok() {
                return true;
            }
        }
        false
    }
}

struct CachedImage {
    url: String,
    object_url: String,
    bytes: f64,
}

#[derive(Default)]
struct RecentPosters {
    images: VecDeque<CachedImage>,
    bytes: f64,
}

impl RecentPosters {
    fn get(&mut self, key: &str) -> Option<String> {
        let index = self.images.iter().position(|entry| entry.url == key)?;
        let entry = self.images.remove(index)?;
        let object_url = entry.object_url.clone();
        self.images.push_back(entry);
        Some(object_url)
    }

    fn insert(&mut self, url: String, image: &web_sys::Blob) -> Option<String> {
        if let Some(existing) = self.get(&url) {
            return Some(existing);
        }
        let size = image.size().max(1024.);
        if size > MAX_RAM_BYTES {
            return None;
        }
        let object_url = web_sys::Url::create_object_url_with_blob(image).ok()?;
        while self.images.len() >= MAX_RAM_IMAGES || self.bytes + size > MAX_RAM_BYTES {
            if let Some(evicted) = self.images.pop_front() {
                self.bytes -= evicted.bytes;
                let _ = web_sys::Url::revoke_object_url(&evicted.object_url);
            } else {
                break;
            }
        }
        self.bytes += size;
        self.images.push_back(CachedImage {
            url,
            object_url: object_url.clone(),
            bytes: size,
        });
        Some(object_url)
    }
}

type PosterLoad = Shared<LocalBoxFuture<'static, Option<String>>>;

thread_local! {
    static OBSERVER: RefCell<Option<IntersectionObserver>> = const { RefCell::new(None) };
    static LOADING: RefCell<HashMap<String, PosterLoad>> = RefCell::new(HashMap::new());
    static RECENT: RefCell<RecentPosters> = RefCell::new(RecentPosters::default());
    static ACTIVE_DOWNLOADS: Cell<usize> = const { Cell::new(0) };
    static DOWNLOAD_WAITERS: RefCell<DownloadWaiters> = RefCell::new(DownloadWaiters::default());
    static NO_CORS_ORIGINS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static PRECONNECTED_ORIGINS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static FAILED_URLS: RefCell<HashMap<String, f64>> = RefCell::new(HashMap::new());
    static DIRECT_LOADED: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
    static PREWARM_TOKEN: Cell<u64> = const { Cell::new(0) };
}

struct DownloadPermit;

impl Drop for DownloadPermit {
    fn drop(&mut self) {
        let woke = DOWNLOAD_WAITERS.with(|waiters| waiters.borrow_mut().wake_next());
        if !woke {
            ACTIVE_DOWNLOADS.with(|active| active.set(active.get().saturating_sub(1)));
        }
    }
}

async fn acquire_download(priority: Priority) -> DownloadPermit {
    let waiter = ACTIVE_DOWNLOADS.with(|active| {
        let current = active.get();
        if current < MAX_CONCURRENT_DOWNLOADS {
            active.set(current + 1);
            None
        } else {
            let (sender, receiver) = oneshot::channel();
            DOWNLOAD_WAITERS.with(|waiters| waiters.borrow_mut().push(priority, sender));
            Some(receiver)
        }
    });
    if let Some(receiver) = waiter {
        let _ = receiver.await;
    }
    DownloadPermit
}

fn origin_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let origin = parsed.origin().ascii_serialization();
    (origin != "null").then_some(origin)
}

fn preconnect_origin(url: &str) {
    let Some(origin) = origin_of(url) else {
        return;
    };
    if origin.eq_ignore_ascii_case("https://image.tmdb.org") {
        return;
    }
    let Some(window) = web_sys::window() else {
        return;
    };
    if window
        .location()
        .origin()
        .ok()
        .is_some_and(|current| current == origin)
    {
        return;
    }
    let inserted = PRECONNECTED_ORIGINS.with(|origins| {
        let mut origins = origins.borrow_mut();
        if origins.len() >= MAX_PRECONNECTED_ORIGINS || origins.contains(&origin) {
            false
        } else {
            origins.insert(origin.clone());
            true
        }
    });
    if !inserted {
        return;
    }
    if let Some(document) = window.document()
        && let Ok(Some(head)) = document.query_selector("head")
        && let Ok(link) = document.create_element("link")
    {
        let _ = link.set_attribute("rel", "preconnect");
        let _ = link.set_attribute("href", &origin);
        let _ = head.append_child(&link);
    }
}

fn is_no_cors_origin(url: &str) -> bool {
    let Some(origin) = origin_of(url) else {
        return false;
    };
    NO_CORS_ORIGINS.with(|origins| origins.borrow().contains(&origin))
}

fn remember_no_cors_origin(url: &str) {
    let Some(origin) = origin_of(url) else {
        return;
    };
    NO_CORS_ORIGINS.with(|origins| {
        let mut origins = origins.borrow_mut();
        if origins.len() < MAX_NO_CORS_ORIGINS {
            origins.insert(origin);
        }
    });
}

fn is_recently_failed(url: &str) -> bool {
    let now = Date::now();
    FAILED_URLS.with(|failed| {
        let mut failed = failed.borrow_mut();
        let Some(&ts) = failed.get(url) else {
            return false;
        };
        if now - ts > FAILED_TTL_MS {
            failed.remove(url);
            false
        } else {
            true
        }
    })
}

fn remember_failed(url: &str) {
    let now = Date::now();
    FAILED_URLS.with(|failed| {
        let mut failed = failed.borrow_mut();
        if failed.len() >= MAX_FAILED_URLS {
            failed.retain(|_, ts| now - *ts <= FAILED_TTL_MS);
            if failed.len() >= MAX_FAILED_URLS {
                failed.clear();
            }
        }
        failed.insert(url.to_owned(), now);
    });
}

fn is_direct_loaded(url: &str) -> bool {
    DIRECT_LOADED.with(|loaded| loaded.borrow().iter().any(|entry| entry == url))
}

fn remember_direct_loaded(url: &str) {
    DIRECT_LOADED.with(|loaded| {
        let mut loaded = loaded.borrow_mut();
        if loaded.iter().any(|entry| entry == url) {
            return;
        }
        if loaded.len() >= MAX_DIRECT_LOADED {
            loaded.pop_front();
        }
        loaded.push_back(url.to_owned());
    });
}

fn set_artwork_loading(image: &Element, loading: bool) {
    if let Some(parent) = image.parent_element() {
        if loading {
            let _ = parent.set_attribute("data-loading", "");
        } else {
            let _ = parent.remove_attribute("data-loading");
        }
    }
}

fn mark_loaded(image: &Element, instant: bool) {
    let mode = if instant { "instant" } else { "fade" };
    let _ = image.set_attribute("data-loaded", mode);
    if let Some(parent) = image.parent_element() {
        let _ = parent.remove_attribute("data-loading");
        let _ = parent.set_attribute("data-loaded", mode);
    }
}

pub fn mount(
    image: &Element,
    url: &url::Url,
    fallback: Option<&url::Url>,
    preview: Option<&url::Url>,
    priority: Priority,
) {
    let primary_str = url.as_str();
    let fallback_str = fallback.map(url::Url::as_str);
    preconnect_origin(primary_str);

    // 1. Synchronous RAM hot-cache hit: paint on frame 0 with zero observer/async delay.
    if let Some(object_url) = RECENT.with(|recent| recent.borrow_mut().get(primary_str))
        && let Some(img) = image.dyn_ref::<HtmlImageElement>()
    {
        img.set_src(&object_url);
        mark_loaded(image, true);
        return;
    }

    // 2. Skip known-dead primary URLs straight to fallback (or crisp monogram fallback).
    let (active_url, active_fallback) = if is_recently_failed(primary_str) {
        if let Some(fb) = fallback_str
            && !is_recently_failed(fb)
        {
            (fb, None)
        } else {
            if let Some(img) = image.dyn_ref::<HtmlImageElement>() {
                img.set_hidden(true);
            }
            set_artwork_loading(image, false);
            return;
        }
    } else {
        (
            primary_str,
            fallback_str.filter(|fb| !is_recently_failed(fb)),
        )
    };

    // Check RAM cache for promoted fallback as well.
    if active_url != primary_str
        && let Some(object_url) = RECENT.with(|recent| recent.borrow_mut().get(active_url))
        && let Some(img) = image.dyn_ref::<HtmlImageElement>()
    {
        img.set_src(&object_url);
        mark_loaded(image, true);
        return;
    }

    // 3. Synchronous Blink HTTP-cache hit for previously loaded no-CORS direct URLs.
    if is_direct_loaded(active_url)
        && let Some(img) = image.dyn_ref::<HtmlImageElement>()
    {
        img.set_src(active_url);
        mark_loaded(image, true);
        return;
    }

    // 4. Progressive preview: if a smaller cached variant (e.g. w342 card) is already in RAM,
    //    show it immediately while upgrading to the higher-res detail image in the background.
    let mut has_preview = false;
    if let Some(preview_url) = preview
        && preview_url.as_str() != active_url
        && let Some(preview_object) =
            RECENT.with(|recent| recent.borrow_mut().get(preview_url.as_str()))
        && let Some(img) = image.dyn_ref::<HtmlImageElement>()
    {
        img.set_src(&preview_object);
        mark_loaded(image, true);
        has_preview = true;
    } else {
        set_artwork_loading(image, true);
    }

    let _ = image.set_attribute("data-poster", active_url);
    if let Some(fb) = active_fallback {
        let _ = image.set_attribute("data-poster-fallback", fb);
    }
    if has_preview {
        let _ = image.set_attribute("data-poster-preview", "1");
    }

    // High-priority images (Hero, Detail, Search instant results) start immediately.
    if priority == Priority::High
        && let Some(img) = image.dyn_ref::<HtmlImageElement>()
    {
        spawn_local(load(
            img.clone(),
            active_url.to_owned(),
            active_fallback.map(str::to_owned),
            true,
            Priority::High,
            has_preview,
        ));
        return;
    }

    let observed = OBSERVER.with(|observer| {
        let mut observer = observer.borrow_mut();
        if observer.is_none() {
            *observer = make_observer();
        }
        observer
            .as_ref()
            .map(|observer| observer.observe(image))
            .is_some()
    });
    if !observed && let Some(img) = image.dyn_ref::<HtmlImageElement>() {
        spawn_local(load(
            img.clone(),
            active_url.to_owned(),
            active_fallback.map(str::to_owned),
            false,
            priority,
            has_preview,
        ));
    }
}

pub fn discard_under(area: &Element) {
    OBSERVER.with(|observer| {
        let observer = observer.borrow();
        let Some(observer) = observer.as_ref() else {
            return;
        };
        let Ok(images) = area.query_selector_all("img[data-poster]") else {
            return;
        };
        for index in 0..images.length() {
            if let Some(image) = images
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                observer.unobserve(&image);
            }
        }
    });
}

pub fn prewarm(urls: Vec<String>) {
    let mut queued = 0usize;
    for url in urls {
        if queued >= 4 {
            break;
        }
        if url.is_empty()
            || is_recently_failed(&url)
            || is_no_cors_origin(&url)
            || RECENT.with(|recent| recent.borrow_mut().get(&url).is_some())
            || LOADING.with(|loading| loading.borrow().contains_key(&url))
        {
            continue;
        }
        preconnect_origin(&url);
        queued += 1;
        spawn_local(async move {
            if ACTIVE_DOWNLOADS.with(Cell::get) >= 3 {
                return;
            }
            let _ = resolve(&url, Priority::Low, None).await;
        });
    }
}

pub fn prewarm_debounced(urls: Vec<String>, delay_ms: i32) {
    if urls.is_empty() {
        return;
    }
    let token = PREWARM_TOKEN.with(|counter| {
        let next = counter.get().wrapping_add(1);
        counter.set(next);
        next
    });
    spawn_local(async move {
        io::delay(delay_ms).await;
        if PREWARM_TOKEN.with(Cell::get) == token {
            prewarm(urls);
        }
    });
}

fn make_observer() -> Option<IntersectionObserver> {
    let callback = Closure::<dyn FnMut(Array, IntersectionObserver)>::new(
        |entries: Array, observer: IntersectionObserver| {
            let viewport_h = web_sys::window()
                .and_then(|w| w.inner_height().ok())
                .and_then(|v| v.as_f64())
                .unwrap_or(1080.);
            for entry in entries.iter() {
                let Ok(entry) = entry.dyn_into::<IntersectionObserverEntry>() else {
                    continue;
                };
                if !entry.is_intersecting() && entry.intersection_ratio() <= 0. {
                    continue;
                }
                let target = entry.target();
                observer.unobserve(&target);
                let Some(url) = target.get_attribute("data-poster") else {
                    continue;
                };
                let fallback = target.get_attribute("data-poster-fallback");
                let has_preview = target.has_attribute("data-poster-preview");
                let rect = entry.bounding_client_rect();
                let priority = if rect.bottom() >= -80. && rect.top() <= viewport_h + 120. {
                    Priority::Normal
                } else {
                    Priority::Low
                };
                let Ok(image) = target.dyn_into::<HtmlImageElement>() else {
                    continue;
                };
                spawn_local(load(image, url, fallback, true, priority, has_preview));
            }
        },
    );
    let options = IntersectionObserverInit::new();
    options.set_root_margin("650px 0px");
    let observer =
        IntersectionObserver::new_with_options(callback.as_ref().unchecked_ref(), &options).ok()?;
    callback.forget();
    Some(observer)
}

async fn load(
    image: HtmlImageElement,
    url: String,
    fallback: Option<String>,
    cache: bool,
    priority: Priority,
    has_preview: bool,
) {
    if load_candidate(
        &image,
        &url,
        cache,
        fallback.is_none(),
        priority,
        has_preview,
    )
    .await
    {
        return;
    }
    if let Some(fallback) = fallback
        && load_candidate(&image, &fallback, cache, true, priority, has_preview).await
    {
        return;
    }
    if !image.is_connected() {
        return;
    }
    set_artwork_loading(&image, false);
    if !has_preview {
        image.set_hidden(true);
    }
}

async fn load_candidate(
    image: &HtmlImageElement,
    url: &str,
    cache: bool,
    retry_direct: bool,
    priority: Priority,
    has_preview: bool,
) -> bool {
    if !image.is_connected() || is_recently_failed(url) {
        return false;
    }
    let attempted_cache = cache && !is_no_cors_origin(url);
    if attempted_cache
        && let Some(object_url) = resolve(url, priority, Some(image)).await
        && image.is_connected()
    {
        let loaded = display(image, &object_url, has_preview).await;
        if loaded && image.is_connected() {
            mark_loaded(image, has_preview);
            return true;
        }
        if !retry_direct {
            return false;
        }
    }
    if !image.is_connected() {
        return false;
    }
    let direct = display(image, url, has_preview).await;
    if direct {
        if attempted_cache {
            remember_no_cors_origin(url);
        }
        remember_direct_loaded(url);
        if image.is_connected() {
            mark_loaded(image, has_preview);
        }
        true
    } else {
        if image.is_connected() {
            remember_failed(url);
        }
        false
    }
}

async fn display(image: &HtmlImageElement, src: &str, preserve_existing: bool) -> bool {
    if !image.is_connected() {
        return false;
    }
    let probe = if preserve_existing {
        HtmlImageElement::new().ok()
    } else {
        None
    };
    let target = probe.as_ref().unwrap_or(image);
    let (sender, receiver) = oneshot::channel();
    let mut sender = Some(sender);
    let settled = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
        if let Some(sender) = sender.take() {
            let _ = sender.send(event.type_() == "load");
        }
    });
    target.set_onload(Some(settled.as_ref().unchecked_ref()));
    target.set_onerror(Some(settled.as_ref().unchecked_ref()));
    target.set_src(src);
    let result = select(receiver, Box::pin(io::delay(4_500))).await;
    target.set_onload(None);
    target.set_onerror(None);
    let loaded = matches!(result, Either::Left((Ok(true), _)));
    if loaded {
        if probe.is_some() && image.is_connected() {
            image.set_src(src);
        }
    } else if probe.is_none() {
        let _ = image.remove_attribute("src");
    }
    loaded
}

async fn resolve(
    url: &str,
    priority: Priority,
    connected_guard: Option<&HtmlImageElement>,
) -> Option<String> {
    if let Some(object_url) = RECENT.with(|recent| recent.borrow_mut().get(url)) {
        return Some(object_url);
    }
    if let Some(existing) = LOADING.with(|loading| loading.borrow().get(url).cloned()) {
        return existing.await;
    }
    if let Some(saved) = io::poster(url).await {
        return RECENT.with(|recent| recent.borrow_mut().insert(url.to_owned(), &saved));
    }
    if let Some(image) = connected_guard
        && !image.is_connected()
    {
        return None;
    }
    let permit = acquire_download(priority).await;
    if let Some(image) = connected_guard
        && !image.is_connected()
    {
        return None;
    }
    if let Some(object_url) = RECENT.with(|recent| recent.borrow_mut().get(url)) {
        return Some(object_url);
    }
    if let Some(existing) = LOADING.with(|loading| loading.borrow().get(url).cloned()) {
        drop(permit);
        return existing.await;
    }
    let lookup = url.to_owned();
    let future = async move {
        let _permit = permit;
        let fetched = io::image_blob(&lookup).await;
        let object_url = fetched.as_ref().and_then(|image| {
            let key = lookup.clone();
            let to_store = image.clone();
            spawn_local(async move {
                io::store_poster(&key, &to_store).await;
            });
            RECENT.with(|recent| recent.borrow_mut().insert(lookup.clone(), image))
        });
        LOADING.with(|loading| loading.borrow_mut().remove(&lookup));
        object_url
    }
    .boxed_local()
    .shared();
    LOADING.with(|loading| {
        loading.borrow_mut().insert(url.to_owned(), future.clone());
    });
    future.await
}
