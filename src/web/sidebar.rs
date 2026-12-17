use super::{App, Shared, View, focus, on, ui};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::Element;

pub(super) fn wire(app: &Shared) -> Result<(), JsValue> {
    let rail = app.borrow().element("sidebar");
    let hover = rail.clone();
    // Closing a full-screen menu can fire mouseover under a stationary remote pointer.
    on(&rail, "mousemove", move |event| {
        if !hover.has_attribute("data-open")
            && event
                .target()
                .and_then(|el| el.dyn_into::<Element>().ok())
                .is_some_and(|el| el.tag_name() == "BUTTON")
        {
            let _ = hover.set_attribute("data-open", "pointer");
        }
    })?;
    let leave = rail.clone();
    on(&rail, "mouseleave", move |_| {
        if leave.get_attribute("data-open").as_deref() == Some("pointer") {
            let _ = leave.remove_attribute("data-open");
        }
    })?;
    let owner = app.clone();
    on(&app.borrow().document, "focusin", move |event| {
        if rail.has_attribute("data-open")
            && let Some(target) = event.target().and_then(|el| el.dyn_into::<Element>().ok())
            && !rail.contains(Some(&target))
            && let Ok(state) = owner.try_borrow()
        {
            hide(&state);
        }
    })
}

pub(super) fn hide(state: &App) {
    state.sidebar_origin.borrow_mut().take();
    let _ = state.element("sidebar").remove_attribute("data-open");
}

pub(super) fn open(state: &App) -> bool {
    if state.family.locked {
        return false;
    }
    if state.playback.is_some() || state.live_guide.is_open() {
        return false;
    }
    let rail = state.element("sidebar");
    let active = state.document.active_element();
    let target = active
        .as_ref()
        .filter(|el| rail.contains(Some(el)))
        .cloned()
        .or_else(|| rail.query_selector("[aria-current=page]").ok().flatten());
    let Some(target) = target else { return false };
    if let Some(origin) = active.filter(|el| state.element("content").contains(Some(el))) {
        state.sidebar_origin.replace(ui::focus_identity(&origin));
    }
    let _ = rail.set_attribute("data-open", "keys");
    focus(&state.document, &target);
    true
}

pub(super) fn enter_content(state: &App) {
    let remembered = state.sidebar_origin.borrow_mut().take();
    hide(state);
    let content = state.element("content");
    let first = || {
        let selector = match state.view {
            View::Live => ".result-row",
            View::Radio => ".radio-card[data-recent]",
            View::Library => ".library-tabs [aria-pressed=true]",
            View::Movies | View::Series if state.detail.is_none() => {
                ".catalog-sections [aria-pressed=true]"
            }
            _ => "button:not([disabled]), input:not([disabled])",
        };
        content.query_selector(selector).ok().flatten().or_else(|| {
            content
                .query_selector("button:not([disabled])")
                .ok()
                .flatten()
        })
    };
    if let Some(target) = remembered
        .and_then(|key| ui::find_control(&content, &key))
        .or_else(first)
        .or_else(|| {
            state
                .element("navigation")
                .query_selector("[aria-current=page]")
                .ok()
                .flatten()
        })
    {
        focus(&state.document, &target);
    }
}

pub(super) fn handle_key(state: &App, key: &str, back: bool) -> bool {
    if state.family.locked {
        return false;
    }
    if state.playback.is_some()
        || state.live_guide.is_open()
        || (!back && !key.starts_with("Arrow"))
    {
        return false;
    }
    let rail = state.element("sidebar");
    if back && rail.get_attribute("data-open").as_deref() == Some("pointer") {
        hide(state);
        return true;
    }
    let Some(active) = state
        .document
        .active_element()
        .filter(|el| rail.contains(Some(el)))
    else {
        return false;
    };
    let expanded = rail.has_attribute("data-open");
    if back {
        if expanded {
            enter_content(state);
        }
        return expanded;
    }
    match key {
        "ArrowLeft" => open(state),
        "ArrowRight" => {
            enter_content(state);
            true
        }
        "ArrowDown" if !expanded => {
            enter_content(state);
            true
        }
        "ArrowUp" | "ArrowDown" => {
            let Ok(buttons) = rail.query_selector_all("button:not([hidden])") else {
                return false;
            };
            let _ = rail.set_attribute("data-open", "keys");
            for index in 0..buttons.length() {
                if buttons
                    .item(index)
                    .is_some_and(|button| button.is_same_node(Some(&active)))
                {
                    let next = if key == "ArrowDown" {
                        index + 1
                    } else {
                        index.saturating_sub(1)
                    };
                    if let Some(target) = buttons
                        .item(next)
                        .and_then(|node| node.dyn_into::<Element>().ok())
                    {
                        focus(&state.document, &target);
                    }
                    break;
                }
            }
            true
        }
        _ => false,
    }
}
