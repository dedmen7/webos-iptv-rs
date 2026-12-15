use super::{App, Shared, View, focus, i18n::tr, io};
use crate::source_import::{self, Import};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::Aead};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use qrcodegen::{QrCode, QrCodeEcc};
use serde::Deserialize;
use std::fmt::Write;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, HtmlElement};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = window, js_name = orbisSetup)]
    fn request(method: &str, token: &str) -> js_sys::Promise;
}

#[derive(Deserialize)]
struct Reply {
    #[serde(rename = "returnValue")]
    ok: bool,
    url: Option<String>,
    data: Option<String>,
}

pub(super) struct Session {
    token: String,
    pending: Option<Import>,
}

fn current(state: &App, token: &str) -> bool {
    state
        .phone
        .as_ref()
        .is_some_and(|session| session.token == token)
}

pub(super) fn available() -> bool {
    web_sys::window().is_some_and(|window| {
        js_sys::Reflect::get(&window, &"PalmServiceBridge".into())
            .is_ok_and(|value| value.is_function())
    })
}

async fn call(method: &str, token: &str) -> Option<Reply> {
    let value = JsFuture::from(request(method, token))
        .await
        .ok()?
        .as_string()?;
    let reply: Reply = serde_json::from_str(&value).ok()?;
    reply.ok.then_some(reply)
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    web_sys::window()?
        .crypto()
        .ok()?
        .get_random_values_with_u8_array(&mut bytes)
        .ok()?;
    Some(bytes)
}

fn decode(data: &str, key: &[u8; 32]) -> Option<Import> {
    if !(40..=11000).contains(&data.len()) {
        return None;
    }
    let raw = B64.decode(data).ok()?;
    let (nonce, payload) = raw.split_at_checked(12)?;
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    let clear = cipher.decrypt(Nonce::from_slice(nonce), payload).ok()?;
    source_import::parse(&clear)
}

fn qr(state: &App, url: &str) -> Option<Element> {
    let code = QrCode::encode_text(url, QrCodeEcc::Medium).ok()?;
    let size = code.size();
    let mut path = String::new();
    for y in 0..size {
        for x in 0..size {
            if code.get_module(x, y) {
                write!(path, "M{x} {y}h1v1h-1z").ok()?;
            }
        }
    }
    let element = |tag| {
        state
            .document
            .create_element_ns(Some("http://www.w3.org/2000/svg"), tag)
            .ok()
    };
    let svg = element("svg")?;
    let pixels = element("path")?;
    pixels.set_attribute("d", &path).ok()?;
    svg.set_attribute("viewBox", &format!("-4 -4 {} {}", size + 8, size + 8))
        .ok()?;
    svg.set_attribute("shape-rendering", "crispEdges").ok()?;
    svg.set_attribute("aria-hidden", "true").ok()?;
    svg.append_child(&pixels).ok()?;
    Some(svg)
}

fn show(state: &App, heading: &str, detail: &str, code: Option<Element>) {
    let dialog = state
        .element("phone-dialog")
        .unchecked_into::<HtmlElement>();
    dialog.set_hidden(false);
    let cancel = state.element("phone-cancel");
    state.element("phone-title").set_text_content(Some(heading));
    state.element("phone-help").set_text_content(Some(detail));
    let image = state.element("phone-code").unchecked_into::<HtmlElement>();
    image.set_text_content(None);
    image.set_hidden(code.is_none());
    if let Some(code) = code {
        let _ = image.append_child(&code);
    }
    let confirm = state
        .element("phone-confirm")
        .unchecked_into::<HtmlElement>();
    let pending = state
        .phone
        .as_ref()
        .and_then(|session| session.pending.as_ref());
    let origin = state.element("phone-origin");
    origin.set_text_content(pending.map(|draft| draft.origin.as_str()));
    confirm.set_hidden(pending.is_none());
    focus(&state.document, &cancel);
}

fn stop(token: String) {
    spawn_local(async move {
        let _ = call("stop", &token).await;
    });
}

pub(super) fn close(app: &Shared) {
    let Some(session) = app.borrow_mut().phone.take() else {
        return;
    };
    stop(session.token);
    let state = app.borrow();
    state
        .element("phone-dialog")
        .unchecked_into::<HtmlElement>()
        .set_hidden(true);
    state.element("phone-code").set_text_content(None);
    state.element("phone-origin").set_text_content(None);
    if let Some(trigger) = state.document.get_element_by_id("phone-start") {
        focus(&state.document, &trigger);
    }
}

pub(super) fn key(app: &Shared, key: &str, back: bool) {
    if back {
        close(app);
        return;
    }
    let state = app.borrow();
    let confirm = state.element("phone-confirm");
    let cancel = state.element("phone-cancel");
    let active = state.document.active_element();
    let has_offer = state
        .phone
        .as_ref()
        .is_some_and(|session| session.pending.is_some());
    if key == "Enter" {
        let accept = has_offer && active.as_ref() == Some(&confirm);
        drop(state);
        if accept {
            save(app);
        } else {
            close(app);
        }
    } else if key == "ArrowRight" || key == "ArrowLeft" || key == "Tab" {
        let right = key == "ArrowRight" || (key == "Tab" && active.as_ref() != Some(&confirm));
        focus(
            &state.document,
            if right && has_offer {
                &confirm
            } else {
                &cancel
            },
        );
    }
}

pub(super) fn save(app: &Shared) {
    let state = app.borrow();
    let Some(draft) = state
        .phone
        .as_ref()
        .and_then(|session| session.pending.as_ref())
    else {
        return;
    };
    let source = draft.source.clone();
    let name = draft.name.clone();
    let settings = state.settings.clone();
    drop(state);
    if super::save_source(app, settings, source, name, true) {
        close(app);
    } else {
        app.borrow()
            .element("phone-help")
            .set_text_content(Some(tr("Instellingen opslaan mislukt op dit apparaat.")));
    }
}

pub(super) fn start(app: &Shared) {
    let Some(token) = random::<24>().map(|bytes| B64.encode(bytes)) else {
        return;
    };
    {
        let mut state = app.borrow_mut();
        if state.view != View::Settings || state.phone.is_some() {
            return;
        }
        state.phone = Some(Session {
            token: token.clone(),
            pending: None,
        });
        show(
            &state,
            tr("Instellen met telefoon"),
            tr("QR-code maken…"),
            None,
        );
    }
    let app = app.clone();
    spawn_local(async move {
        let result = receive(&app, &token).await;
        let mut state = app.borrow_mut();
        if !current(&state, &token) {
            return;
        }
        stop(token);
        if let Some(draft) = result {
            let kind = if draft.source.server.is_empty() {
                tr("M3U-link")
            } else {
                tr("Xtream-account")
            };
            if let Some(session) = state.phone.as_mut() {
                session.pending = Some(draft);
            }
            drop(state);
            show(
                &app.borrow(),
                kind,
                tr("Controleer de aanbieder. Kies Opslaan om deze bron toe te voegen."),
                None,
            );
        } else {
            drop(state);
            show(
                &app.borrow(),
                tr("Geen verbinding"),
                tr("Maak een nieuwe QR-code of voer de gegevens op de tv in."),
                None,
            );
        }
    });
}

async fn receive(app: &Shared, token: &str) -> Option<Import> {
    let key = random::<32>()?;
    let url = call("begin", token).await?.url?;
    {
        let state = app.borrow();
        if !current(&state, token) {
            return None;
        }
        let code = qr(&state, &format!("{url}#{}", B64.encode(key)))?;
        show(
            &state,
            tr("Scan met je telefoon"),
            tr(
                "Gebruik hetzelfde vertrouwde thuisnetwerk. Scan de code en stuur binnen 3 minuten je M3U-link of Xtream-gegevens naar de tv.",
            ),
            Some(code),
        );
    }
    for _ in 0..180 {
        io::delay(1000).await;
        if !current(&app.borrow(), token) {
            return None;
        }
        if let Some(data) = call("take", token).await?.data {
            return decode(&data, &key);
        }
    }
    None
}
