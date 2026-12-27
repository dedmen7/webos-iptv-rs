use super::{App, Document, Element, Item, Kind, Shared, focus};
use crate::movie_discovery::{self, DiscoveryCollection, Release};
use crate::web::{io, on, poster};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::MouseEvent;

#[derive(Default)]
pub(in crate::web) struct Rails {
    offsets: HashMap<String, usize>,
    rows: HashMap<String, Row>,
    resume: Option<String>,
}

impl Rails {
    pub(in crate::web) fn reset_categories(&mut self) {
        self.offsets
            .retain(|id, _| !id.starts_with("category-rail-"));
    }

    pub(in crate::web) fn enter_detail(&mut self) {
        self.offsets.remove("collection-titles");
        self.offsets.remove("related-movies");
        self.offsets.remove("related-series");
    }

    pub(in crate::web) fn resume(&mut self, key: Option<String>) {
        self.resume = key;
    }

    pub(super) fn has_continue_row(&self) -> bool {
        self.rows.contains_key("continue-watching")
    }

    pub(in crate::web) fn clear_rendered(&mut self) {
        self.rows.clear();
    }
}

pub(super) enum Row {
    Category {
        kind: Kind,
        indices: std::sync::Arc<[usize]>,
    },
    Titles {
        command: &'static str,
        preview: Vec<Item>,
        continuation: Option<DiscoveryCollection>,
        indices: Vec<usize>,
        cursor: Option<Box<movie_discovery::CollectionCursor>>,
    },
    Continue(Vec<(String, String, f64, f64)>),
    Episodes(Vec<(String, (u32, u32))>),
}

impl Row {
    pub(super) fn titles(
        command: &'static str,
        items: Vec<&Item>,
        continuation: Option<DiscoveryCollection>,
    ) -> Self {
        Self::Titles {
            command,
            preview: items.into_iter().cloned().collect(),
            continuation,
            indices: Vec::new(),
            cursor: None,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Category { indices, .. } => indices.len(),
            Self::Titles {
                preview, indices, ..
            } => preview.len() + indices.len(),
            Self::Continue(entries) => entries.len(),
            Self::Episodes(entries) => entries.len(),
        }
    }

    // Keep the personalized start. Read only indices past it when the viewer reaches the edge.
    fn ensure(&mut self, state: &App, end: usize) {
        if self.len() >= end {
            return;
        }
        let Self::Titles {
            preview,
            continuation,
            indices,
            cursor,
            ..
        } = self
        else {
            return;
        };
        let Some(collection) = *continuation else {
            return;
        };
        let Some(kind) = preview.first().map(|item| item.kind) else {
            return;
        };
        let Some(catalog) = state.browse_catalog(kind) else {
            return;
        };
        if cursor.is_none() {
            let Some(date) = chrono::DateTime::from_timestamp(io::now(), 0) else {
                return;
            };
            let mut order = movie_discovery::collection_cursor(
                catalog,
                kind,
                Release::from_date(date.date_naive()),
                state.language_filter(kind),
                collection,
                crate::catalog::BrowseFilter::All,
                preview,
            );
            if let DiscoveryCollection::Rated(sort) = collection
                && let Some(cache) = state
                    .recommendations
                    .borrow()
                    .get(&(state.settings.watch_profile, kind))
            {
                cache.rated.continue_row(&mut order, catalog, sort);
            }
            *cursor = Some(Box::new(order));
        }
        let needed = end - preview.len() - indices.len();
        if let Some(order) = cursor {
            indices.extend(order.unique(catalog).take(needed));
            if preview.len() + indices.len() < end {
                *cursor = None;
                *continuation = None;
            }
        }
    }

    fn draw(&self, state: &App, rail: &Element, index: usize) -> Option<()> {
        match self {
            Self::Category { kind, indices } => {
                let item = state
                    .browse_catalog(*kind)?
                    .items
                    .get(*indices.get(index)?)?;
                state.render_editorial_card(rail, item, "item", "continue-card poster-card");
            }
            Self::Titles {
                command,
                preview,
                indices,
                ..
            } => {
                let item = if let Some(item) = preview.get(index) {
                    item
                } else {
                    let i = *indices.get(index - preview.len())?;
                    state.browse_catalog(preview.first()?.kind)?.items.get(i)?
                };
                state.render_editorial_card(rail, item, command, "continue-card poster-card");
            }
            Self::Continue(entries) => {
                let (key, subtitle, position, duration) = entries.get(index)?;
                let item = state
                    .library
                    .recent
                    .get(key)
                    .or_else(|| state.library.series.get(key).map(|p| &p.series))?;
                state.render_continue_card(rail, item, subtitle, *position, *duration);
            }
            Self::Episodes(entries) => {
                let (key, episode) = entries.get(index)?;
                state.render_episode_card(rail, &state.library.series.get(key)?.series, *episode);
            }
        }
        Some(())
    }
}

fn columns(document: &Document) -> usize {
    match document
        .default_view()
        .and_then(|window| window.inner_width().ok()?.as_f64())
        .map(|width| width as u32)
    {
        Some(1..=720) => 2,
        Some(721..=1250) => 3,
        _ => super::SHELF_CARDS,
    }
}

impl App {
    pub(super) fn mount_rail(&self, section: &Element, mut row: Row) {
        let id = section.id();
        let rail = self.node(section, "div", "poster-rail", "");
        let size = columns(&self.document);
        let mut rails = self.rails.borrow_mut();
        if let Row::Continue(entries) = &row
            && let Some(key) = rails.resume.as_ref().map(|key| self.library_key_for(key))
            && let Some(index) = entries.iter().position(|(id, ..)| id == &key)
        {
            rails.offsets.insert(id.clone(), index);
        }
        let start = rails.offsets.entry(id.clone()).or_default();
        row.ensure(self, *start + size);
        *start = (*start).min(row.len().saturating_sub(size));
        for index in *start..(*start + size).min(row.len()) {
            row.draw(self, &rail, index);
        }
        rails.rows.insert(id, row);
    }
}

pub(in crate::web) struct Position {
    pub(in crate::web) id: String,
    start: usize,
    column: usize,
}

impl Position {
    pub(in crate::web) fn capture(state: &App) -> Option<Self> {
        let card = state.document.active_element()?;
        let rail = card.closest(".poster-rail").ok()??;
        let id = rail.parent_element()?.id();
        let start = *state.rails.borrow().offsets.get(&id)?;
        let children = rail.children();
        let column =
            (0..children.length()).position(|i| children.item(i).as_ref() == Some(&card))?;
        Some(Self { id, start, column })
    }

    pub(in crate::web) fn prepare(&self, state: &App) {
        let overflow = (self.column + 1).saturating_sub(columns(&state.document));
        state
            .rails
            .borrow_mut()
            .offsets
            .insert(self.id.clone(), self.start + overflow);
    }
}

pub(super) fn restore_resume(state: &App) {
    let Some(key) = state.rails.borrow_mut().resume.take() else {
        return;
    };
    if !state.element("sidebar").has_attribute("data-open") {
        restore(&state.document, "continue-watching", &key);
    }
}

pub(in crate::web) fn restore(document: &Document, id: &str, key: &str) -> bool {
    let Some(section) = document.get_element_by_id(id) else {
        return false;
    };
    let cards = section.get_elements_by_class_name("poster-card");
    for i in 0..cards.length() {
        if let Some(card) = cards.item(i)
            && card.get_attribute("data-value").as_deref() == Some(key)
        {
            focus(document, &card);
            return true;
        }
    }
    false
}

fn slide(state: &App, card: &Element, next: bool) -> Option<Element> {
    let rail = card.parent_element()?;
    if !rail.matches(".poster-rail").ok()? {
        return None;
    }
    let id = rail.parent_element()?.id();
    let mut rails = state.rails.borrow_mut();
    let Rails { rows, offsets, .. } = &mut *rails;
    let row = rows.get_mut(&id)?;
    let start = offsets.get_mut(&id)?;
    let (index, outgoing) = if next {
        let index = *start + rail.child_element_count() as usize;
        row.ensure(state, index + 1);
        (index, rail.first_element_child()?)
    } else {
        (start.checked_sub(1)?, rail.last_element_child()?)
    };
    row.draw(state, &rail, index)?;
    let incoming = rail.last_element_child()?;
    if !next {
        rail.insert_before(&incoming, rail.first_child().as_ref())
            .ok()?;
    }
    poster::discard_under(&outgoing);
    outgoing.remove();
    *start = if next { *start + 1 } else { index };
    let _ = incoming.set_attribute("data-arrival", if next { "next" } else { "previous" });
    Some(incoming)
}

pub(super) fn shift(state: &App, card: &Element, next: bool) -> bool {
    let Some(incoming) = slide(state, card, next) else {
        return false;
    };
    focus(&state.document, &incoming);
    true
}

pub(in crate::web) fn wire(app: &Shared, document: &Document) -> Result<Rc<Cell<bool>>, JsValue> {
    let slid = Rc::new(Cell::new(false));
    let drag = Rc::new(RefCell::new(None));
    let start = drag.clone();
    let reset = slid.clone();
    on(document, "pointerdown", move |event| {
        reset.set(false);
        start.take();
        if let Some(pointer) = event.dyn_ref::<MouseEvent>()
            && pointer.button() == 0
            && let Some(target) = event.target().and_then(|el| el.dyn_into::<Element>().ok())
            && let Ok(Some(card)) = target.closest(".poster-rail > .poster-card, #search-results .tile, .episode-list > .episode, .quick-channel, .programme-timeline .guide-row")
        {
            start.replace(Some((card, pointer.client_x(), pointer.client_y())));
        }
    })?;
    let cancel = drag.clone();
    on(document, "pointercancel", move |_| {
        cancel.take();
    })?;
    let moved = slid.clone();
    let viewer = app.clone();
    on(document, "pointerup", move |event| {
        let Some((card, x, y)) = drag.take() else {
            return;
        };
        let Some(pointer) = event.dyn_ref::<MouseEvent>() else {
            return;
        };
        let dx = pointer.client_x() - x;
        let dy = pointer.client_y() - y;
        if dx.abs() >= 40 && dx.abs() > dy.abs() && card.is_connected() {
            moved.set(true);
            if card.matches(".poster-rail > .poster-card").unwrap_or(false) {
                shift(&viewer.borrow(), &card, dx < 0);
            } else if card.matches(".quick-channel, .guide-row").unwrap_or(false) {
                crate::web::live::page_guide(
                    &viewer,
                    if dx < 0 { "ChannelDown" } else { "ChannelUp" },
                );
            } else if card.matches(super::PAGE_ITEMS).unwrap_or(false) {
                super::turn_page(&viewer, dx < 0, super::PageFocus::Start);
            }
        }
    })?;
    if let Some(window) = document.default_view() {
        let viewer = app.clone();
        let mut previous = columns(document);
        on(&window, "resize", move |_| {
            let state = viewer.borrow();
            let size = columns(&state.document);
            if size != previous {
                previous = size;
                if !state.rails.borrow().rows.is_empty() && state.playback.is_none() {
                    drop(state);
                    super::render_content(&viewer);
                }
            }
        })?;
    }
    Ok(slid)
}
