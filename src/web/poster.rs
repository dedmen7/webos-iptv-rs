use super::io;
use futures::{
    channel::oneshot,
    future::{Either, select},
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

const MAX_CONCURRENT_IMAGES: usize = 4;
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
struct LoadWaiters {
    high: VecDeque<oneshot::Sender<()>>,
    normal: Vec<oneshot::Sender<()>>,
}

impl LoadWaiters {
    fn push(&mut self, priority: Priority, sender: oneshot::Sender<()>) {
        match priority {
            Priority::High => self.high.push_back(sender),
            Priority::Normal => self.normal.push(sender),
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
        false
    }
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
    static ACTIVE_LOADS: Cell<usize> = const { Cell::new(0) };
    static LOAD_WAITERS: RefCell<LoadWaiters> = RefCell::new(LoadWaiters::default());
    static PRECONNECTED_ORIGINS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static FAILED_URLS: RefCell<HashMap<String, f64>> = RefCell::new(HashMap::new());
    static LOADED_URLS: RefCell<LoadedCache> = RefCell::new(LoadedCache::default());
}

struct LoadPermit;

impl Drop for LoadPermit {
    fn drop(&mut self) {
        let woke = LOAD_WAITERS.with(|waiters| waiters.borrow_mut().wake_next());
        if !woke {
            ACTIVE_LOADS.with(|active| active.set(active.get().saturating_sub(1)));
        }
    }
}

async fn acquire_load(priority: Priority) -> LoadPermit {
    let waiter = ACTIVE_LOADS.with(|active| {
        let current = active.get();
        if current < MAX_CONCURRENT_IMAGES {
            active.set(current + 1);
            None
        } else {
            let (sender, receiver) = oneshot::channel();
            LOAD_WAITERS.with(|waiters| waiters.borrow_mut().push(priority, sender));
            Some(receiver)
        }
    });
    if let Some(receiver) = waiter {
        let _ = receiver.await;
    }
    LoadPermit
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
    let fallback_str = fallback.map(url::Url::as_str);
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
    if let Some(preview_url) = preview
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

    if priority == Priority::High
        && let Some(img) = image.dyn_ref::<HtmlImageElement>()
    {
        spawn_local(load(
            img.clone(),
            active_url.to_owned(),
            active_fallback.map(str::to_owned),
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

fn make_observer() -> Option<IntersectionObserver> {
    let callback = Closure::<dyn FnMut(Array, IntersectionObserver)>::new(
        |entries: Array, observer: IntersectionObserver| {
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
                let Ok(image) = target.dyn_into::<HtmlImageElement>() else {
                    continue;
                };
                spawn_local(load(image, url, fallback, Priority::Normal, has_preview));
            }
        },
    );
    let options = IntersectionObserverInit::new();
    // Keep lookahead tight on TV hardware so off-screen rows never flood decoding.
    options.set_root_margin("120px 0px");
    let observer =
        IntersectionObserver::new_with_options(callback.as_ref().unchecked_ref(), &options).ok()?;
    callback.forget();
    Some(observer)
}

async fn load(
    image: HtmlImageElement,
    url: String,
    fallback: Option<String>,
    priority: Priority,
    has_preview: bool,
) {
    if !image.is_connected() {
        return;
    }
    let _permit = acquire_load(priority).await;
    if !image.is_connected() {
        return;
    }
    if load_candidate(&image, &url, has_preview).await {
        return;
    }
    if let Some(fallback) = fallback
        && load_candidate(&image, &fallback, has_preview).await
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
    if display(image, url, has_preview).await {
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
    let result = select(receiver, Box::pin(io::delay(IMAGE_TIMEOUT_MS))).await;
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
