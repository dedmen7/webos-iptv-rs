use super::io;
use crate::artwork::Artwork;
use crate::catalog::{ThumbSize, optimize_tmdb_url};
use futures::{
    channel::oneshot,
    future::{AbortHandle, Abortable, Either, select},
};
use js_sys::{Array, Date};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
};
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Element, Event, HtmlImageElement, IntersectionObserver, IntersectionObserverEntry,
    IntersectionObserverInit,
};

const MAX_CONCURRENT_IMAGES: usize = 4;
const MAX_TV_IMAGES: usize = 2;
const MAX_PRECONNECTED_ORIGINS: usize = 6;
const MAX_FAILED_URLS: usize = 512;
const MAX_LOADED_URLS: usize = 512;
const FAILED_TTL_MS: f64 = 10. * 60. * 1000.;
const IMAGE_TIMEOUT_MS: i32 = 3_500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    High,
    Normal,
}

#[derive(Default)]
struct ImageRequests {
    waiting: VecDeque<HtmlImageElement>,
    running: Vec<(HtmlImageElement, AbortHandle)>,
}

#[derive(Default)]
struct LoadedCache {
    order: VecDeque<String>,
    set: HashSet<String>,
}

impl LoadedCache {
    fn contains(&self, url: &str) -> bool {
        self.set.contains(url)
    }

    fn insert(&mut self, url: &str) {
        if self.set.contains(url) {
            return;
        }
        while self.order.len() >= MAX_LOADED_URLS {
            if let Some(oldest) = self.order.pop_front() {
                self.set.remove(&oldest);
            } else {
                break;
            }
        }
        let owned = url.to_owned();
        self.set.insert(owned.clone());
        self.order.push_back(owned);
    }
}

thread_local! {
    static OBSERVER: RefCell<Option<IntersectionObserver>> = const { RefCell::new(None) };
    static REQUESTS: RefCell<ImageRequests> = RefCell::new(ImageRequests::default());
    static PRECONNECTED_ORIGINS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static FAILED_URLS: RefCell<HashMap<String, f64>> = RefCell::new(HashMap::new());
    static LOADED_URLS: RefCell<LoadedCache> = RefCell::new(LoadedCache::default());
}

fn enqueue(image: HtmlImageElement) {
    REQUESTS.with_borrow_mut(|requests| {
        if requests.waiting.contains(&image)
            || requests
                .running
                .iter()
                .any(|(img, handle)| *img == image && !handle.is_aborted())
        {
            return;
        }
        if image.has_attribute("data-poster-high") {
            requests.waiting.push_front(image);
        } else {
            requests.waiting.push_back(image);
        }
    });
    pump();
}

thread_local! {static PRESSURE_UNTIL:std::cell::Cell<i64>=const{std::cell::Cell::new(0)};}
pub(super) fn pressure() {
    PRESSURE_UNTIL.with(|t| t.set(super::io::now() + 120));
    LOADED_URLS.with_borrow_mut(|list| *list = LoadedCache::default());
    FAILED_URLS.with_borrow_mut(|list| list.clear());
    REQUESTS.with_borrow_mut(|r| {
        r.waiting.retain(|img| img.is_connected());
        for (img, handle) in &r.running {
            if !img.is_connected() {
                handle.abort();
            }
        }
    });
}
fn pump() {
    let limit = if PRESSURE_UNTIL.with(|t| t.get() > super::io::now()) {
        1
    } else if super::timing::native_webos() {
        MAX_TV_IMAGES
    } else {
        MAX_CONCURRENT_IMAGES
    };
    REQUESTS.with_borrow_mut(|requests| {
        while requests.running.len() < limit {
            let Some(image) = requests.waiting.pop_front() else {
                break;
            };
            // Let the canceled task detach its listeners before starting the same image again.
            if requests.running.iter().any(|(img, _)| *img == image) {
                requests.waiting.push_front(image);
                break;
            }
            let (handle, registration) = AbortHandle::new_pair();
            requests.running.push((image.clone(), handle));
            spawn_local(async move {
                let _ = Abortable::new(load(&image), registration).await;
                REQUESTS
                    .with_borrow_mut(|requests| requests.running.retain(|(img, _)| *img != image));
                pump();
            });
        }
    });
}

fn release(image: &HtmlImageElement) {
    REQUESTS.with_borrow_mut(|requests| {
        requests.waiting.retain(|img| img != image);
        if let Some((_, handle)) = requests.running.iter().find(|(img, _)| img == image) {
            handle.abort();
        }
    });
    let _ = image.remove_attribute("src");
    let _ = image.remove_attribute("data-poster-preview");
    let _ = image.remove_attribute("data-loading");
    let _ = image.remove_attribute("data-loaded");
    if let Some(parent) = image.parent_element() {
        let _ = parent.remove_attribute("data-loaded");
    }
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

fn is_loaded(url: &str) -> bool {
    LOADED_URLS.with(|loaded| loaded.borrow().contains(url))
}

fn remember_loaded(url: &str) {
    LOADED_URLS.with(|loaded| loaded.borrow_mut().insert(url));
}

fn mark_loaded(image: &Element, instant: bool) {
    let mode = if instant { "instant" } else { "1" };
    let _ = image.set_attribute("data-loaded", mode);
    if let Some(parent) = image.parent_element() {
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
    let recycle = super::timing::native_webos();
    // A failed thumbnail must not cause the TV to decode a full-resolution original.
    let fallback_str = fallback
        .filter(|url| !recycle || optimize_tmdb_url(url, ThumbSize::Card).is_none())
        .map(url::Url::as_str);
    preconnect_origin(primary_str);

    // Skip recently failed URLs immediately so broken provider art never stalls rendering.
    let (active_url, active_fallback) = if is_recently_failed(primary_str) {
        if let Some(fb) = fallback_str
            && !is_recently_failed(fb)
        {
            (fb, None)
        } else {
            if let Some(img) = image.dyn_ref::<HtmlImageElement>() {
                img.set_hidden(true);
            }
            return;
        }
    } else {
        (
            primary_str,
            fallback_str.filter(|fb| !is_recently_failed(fb)),
        )
    };

    // A previous load does not guarantee a cache hit for an offscreen card.
    if priority == Priority::High
        && !recycle
        && is_loaded(active_url)
        && let Some(img) = image.dyn_ref::<HtmlImageElement>()
    {
        img.set_src(active_url);
        mark_loaded(image, true);
        return;
    }

    // Progressive preview: if a smaller card size (e.g. w185) is already cached, display it
    // immediately while the higher-resolution detail poster loads natively in the background.
    let mut has_preview = false;
    if !recycle
        && let Some(preview_url) = preview
        && preview_url.as_str() != active_url
        && is_loaded(preview_url.as_str())
        && let Some(img) = image.dyn_ref::<HtmlImageElement>()
    {
        img.set_src(preview_url.as_str());
        mark_loaded(image, true);
        has_preview = true;
    }

    let _ = image.set_attribute("data-poster", active_url);
    if let Some(fb) = active_fallback {
        let _ = image.set_attribute("data-poster-fallback", fb);
    }
    if has_preview {
        let _ = image.set_attribute("data-poster-preview", "1");
    }

    if priority == Priority::High {
        let _ = image.set_attribute("data-poster-high", "");
        if !recycle && let Some(img) = image.dyn_ref::<HtmlImageElement>() {
            enqueue(img.clone());
            return;
        }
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
        enqueue(img.clone());
    }
}

pub fn discard_under(area: &Element) {
    let Ok(images) = area.query_selector_all("img[data-poster]") else {
        return;
    };
    OBSERVER.with_borrow(|observer| {
        for index in 0..images.length() {
            if let Some(image) = images
                .item(index)
                .and_then(|node| node.dyn_into::<HtmlImageElement>().ok())
            {
                if let Some(observer) = observer {
                    observer.unobserve(&image);
                }
                release(&image);
            }
        }
    });
}

pub(super) fn visibility(area: &Element, hidden: bool) {
    if !super::timing::native_webos() {
        return;
    }
    if hidden {
        discard_under(area);
        return;
    }
    let Ok(images) = area.query_selector_all("img[data-poster]") else {
        return;
    };
    OBSERVER.with_borrow(|observer| {
        for index in 0..images.length() {
            if let Some(img) = images
                .item(index)
                .and_then(|node| node.dyn_into::<HtmlImageElement>().ok())
            {
                match observer {
                    Some(observer) => observer.observe(&img),
                    None => enqueue(img),
                }
            }
        }
    });
}

fn make_observer() -> Option<IntersectionObserver> {
    let recycle = super::timing::native_webos();
    let callback = Closure::<dyn FnMut(Array, IntersectionObserver)>::new(
        move |entries: Array, observer: IntersectionObserver| {
            for entry in entries.iter() {
                let Ok(entry) = entry.dyn_into::<IntersectionObserverEntry>() else {
                    continue;
                };
                let Ok(image) = entry.target().dyn_into::<HtmlImageElement>() else {
                    continue;
                };
                if !image.is_connected()
                    || (recycle && image.owner_document().is_some_and(|doc| doc.hidden()))
                {
                    observer.unobserve(&image);
                    continue;
                }
                if !entry.is_intersecting() && entry.intersection_ratio() <= 0. {
                    if recycle {
                        release(&image);
                    }
                    continue;
                }
                if !recycle {
                    observer.unobserve(&image);
                }
                enqueue(image);
            }
        },
    );
    let options = IntersectionObserverInit::new();
    options.set_root_margin(if recycle { "0px" } else { "120px 0px" });
    let observer =
        IntersectionObserver::new_with_options(callback.as_ref().unchecked_ref(), &options).ok()?;
    callback.forget();
    Some(observer)
}

struct Loading<'a>(&'a HtmlImageElement);

impl Drop for Loading<'_> {
    fn drop(&mut self) {
        let _ = self.0.remove_attribute("data-loading");
        if let Some(parent) = self.0.parent_element() {
            let _ = parent.remove_attribute("data-loading");
        }
    }
}

async fn load(image: &HtmlImageElement) {
    if !image.is_connected() {
        return;
    }
    let Some(url) = image.get_attribute("data-poster") else {
        return;
    };
    let _loading = Loading(image);
    let _ = image.set_attribute("data-loading", "");
    if let Some(parent) = image.parent_element() {
        let _ = parent.set_attribute("data-loading", "");
    }
    let has_preview = image.has_attribute("data-poster-preview");
    if load_candidate(image, &url, has_preview).await {
        return;
    }
    if let Some(fallback) = image.get_attribute("data-poster-fallback")
        && load_candidate(image, &fallback, has_preview).await
    {
        return;
    }
    if image.is_connected() && !has_preview {
        image.set_hidden(true);
    }
}

async fn load_candidate(image: &HtmlImageElement, url: &str, has_preview: bool) -> bool {
    if !image.is_connected() || is_recently_failed(url) {
        return false;
    }
    let loaded = if super::timing::native_webos() {
        let size = if image.has_attribute("data-poster-high") {
            Artwork::Feature
        } else {
            Artwork::Tile
        };
        match io::thumbnail(url, size)
            .await
            .and_then(|blob| web_sys::Url::create_object_url_with_blob(&blob).ok())
        {
            Some(url) => {
                let object = ObjectUrl(url);
                display(image, &object.0, false).await
            }
            None => false,
        }
    } else {
        display(image, url, has_preview).await
    };
    if loaded {
        remember_loaded(url);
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

struct ObjectUrl(String);

impl Drop for ObjectUrl {
    fn drop(&mut self) {
        let _ = web_sys::Url::revoke_object_url(&self.0);
    }
}

struct ImageListeners<'a>(&'a HtmlImageElement);

impl Drop for ImageListeners<'_> {
    fn drop(&mut self) {
        self.0.set_onload(None);
        self.0.set_onerror(None);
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
    let listeners = ImageListeners(target);
    target.set_src(src);
    let result = select(receiver, Box::pin(io::delay(IMAGE_TIMEOUT_MS))).await;
    drop(listeners);
    let loaded = matches!(result, Either::Left((Ok(true), _)));
    if loaded {
        if probe.is_some() && image.is_connected() {
            image.set_src(src);
        }
    } else {
        let _ = target.remove_attribute("src");
    }
    loaded
}
