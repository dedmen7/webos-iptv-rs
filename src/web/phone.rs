mod direct;

use super::{
    App, Shared, View,
    backup::{self, Backup},
    focus,
    i18n::tr,
    io,
};
use crate::source_import::{self, Import};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::Aead};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use qrcodegen::{QrCode, QrCodeEcc};
use serde::Deserialize;
use std::fmt::Write;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, HtmlElement, HtmlInputElement};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = window, js_name = orbisSetup)]
    fn request(method: &str, token: &str, data: &str) -> js_sys::Promise;
    #[wasm_bindgen(js_namespace = window, js_name = sierusBackup)]
    fn local_file(file: &str) -> js_sys::Promise;
}

#[derive(Deserialize)]
pub(super) struct Reply {
    #[serde(rename = "returnValue")]
    ok: bool,
    pub(super) url: Option<String>,
    pub(super) data: Option<String>,
    peer: Option<String>,
    #[serde(default)]
    more: bool,
}

enum Transfer {
    Waiting,
    Verify,
    Approved,
    Locked(String),
    Confirm(Box<Backup>),
}

pub(super) struct Session {
    token: String,
    trigger: &'static str,
    pending: Option<Import>,
    transfer: Transfer,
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
    send(method, token, "").await
}

pub(super) async fn send(method: &str, token: &str, data: &str) -> Option<Reply> {
    let value = JsFuture::from(request(method, token, data))
        .await
        .ok()?
        .as_string()?;
    let reply: Reply = serde_json::from_str(&value).ok()?;
    reply.ok.then_some(reply)
}

pub(super) fn random<const N: usize>() -> Option<[u8; N]> {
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

pub(super) fn qr(state: &App, url: &str) -> Option<Element> {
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
    if let Some(sync) = state.document.get_element_by_id("progress-sync") {
        sync.remove();
    }
    let _ = dialog.remove_attribute("data-export");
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
    confirm.set_text_content(Some(tr("Opslaan")));
    confirm.set_hidden(pending.is_none());
    state
        .element("backup-unlock")
        .unchecked_into::<HtmlElement>()
        .set_hidden(true);
    state
        .element("phone-cancel")
        .set_text_content(Some(tr("Annuleren")));
    focus(&state.document, &cancel);
}

pub(super) fn stop(token: String) {
    spawn_local(async move {
        let _ = call("stop", &token).await;
    });
}

pub(super) fn close(app: &Shared) {
    let Some(session) = app.borrow_mut().phone.take() else {
        return;
    };
    if available() {
        stop(session.token);
    }
    let state = app.borrow();
    state
        .element("phone-dialog")
        .unchecked_into::<HtmlElement>()
        .set_hidden(true);
    state.element("phone-code").set_text_content(None);
    state.element("phone-origin").set_text_content(None);
    code_input(&state).set_value("");
    if state.storage.recovery {
        drop(state);
        super::profiles::open(app, super::profiles::Origin::Startup);
        return;
    }
    if let Some(trigger) = state.document.get_element_by_id(session.trigger) {
        focus(&state.document, &trigger);
    }
}

fn code_input(state: &App) -> HtmlInputElement {
    state.element("backup-code").unchecked_into()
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
    if let Some(merge) = state.document.get_element_by_id("progress-sync") {
        let options = [&cancel, &merge, &confirm];
        let index = options
            .iter()
            .position(|&b| Some(b) == active.as_ref())
            .unwrap_or_default();
        let next = match key {
            "ArrowRight" => (index + 1).min(2),
            "ArrowLeft" => index.saturating_sub(1),
            "Tab" => (index + 1) % 3,
            "Enter" => {
                drop(state);
                match index {
                    1 => sync(app),
                    2 => save(app),
                    _ => close(app),
                }
                return;
            }
            _ => return,
        };
        focus(&state.document, options[next]);
        return;
    }
    let has_offer = !confirm.has_attribute("hidden");
    let entering = active.as_ref().is_some_and(|el| el.id() == "backup-code");
    if entering && matches!(key, "ArrowDown" | "Tab") {
        focus(&state.document, &confirm);
    } else if key == "ArrowUp" && !state.element("backup-unlock").has_attribute("hidden") {
        focus(&state.document, &state.element("backup-code"));
    } else if key == "Enter" {
        let accept = has_offer && (entering || active.as_ref() == Some(&confirm));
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

fn confirm_backup(app: &Shared, backup: Box<Backup>, code: Option<&str>) {
    let summary = backup.summary();
    let mut state = app.borrow_mut();
    let updates = backup.newer_progress(&state).len();
    let Some(session) = &mut state.phone else {
        return;
    };
    session.transfer = Transfer::Confirm(backup);
    show(
        &state,
        if code.is_some() {
            tr("Kopie overnemen?")
        } else {
            tr("Back-up terugzetten?")
        },
        tr(
            "Dit vervangt alle profielen, tv-bronnen en kijkgeschiedenis op dit apparaat. SIERUS start daarna opnieuw.",
        ),
        None,
    );
    let description = match code {
        Some(code) => format!("{code}\n{summary}"),
        None => summary,
    };
    state
        .element("phone-origin")
        .set_text_content(Some(&description));
    action(&state, "Alles vervangen");
    if updates > 0 {
        state.element("phone-help").set_text_content(Some(tr(
            "Neem alleen nieuwere kijkposities over voor dezelfde bron en profielen. Alles vervangen overschrijft ook je instellingen.",
        )));
        let replace = state.element("phone-confirm");
        if let Some(actions) = replace.parent_element() {
            let label = super::message(
                "Kijkposities bijwerken ({count})",
                &[("count", &updates.to_string())],
            );
            let button = state.button(&actions, &label, "progress-sync", "", "");
            button.set_id("progress-sync");
            let _ = actions.insert_before(&button, Some(&replace));
        }
    }
}

pub(super) fn sync(app: &Shared) {
    let mut state = app.borrow_mut();
    let Some(Transfer::Confirm(backup)) = state.phone.as_ref().map(|session| &session.transfer)
    else {
        return;
    };
    let Some((library, count)) = backup.merge_progress(&state) else {
        state
            .element("phone-help")
            .set_text_content(Some(tr("Opslaan mislukt.")));
        return;
    };
    state.library = library;
    state.storage.clear_warning();
    state.recommendations.get_mut().clear();
    drop(state);
    close(app);
    app.borrow().note(&super::message(
        "Kijkposities bijgewerkt ({count})",
        &[("count", &count.to_string())],
    ));
}

pub(super) fn direct(app: &Shared, sending: bool) {
    direct::start(app, sending);
}

pub(super) fn save(app: &Shared) {
    let state = app.borrow();
    if let Some(session) = &state.phone {
        match &session.transfer {
            Transfer::Locked(file) => {
                let input = code_input(&state);
                let Some(backup) = Backup::open(file, &input.value(), &state.settings) else {
                    state
                        .element("phone-help")
                        .set_text_content(Some(tr("Controleer de herstelcode en het bestand.")));
                    focus(&state.document, &input);
                    input.select();
                    return;
                };
                input.set_value("");
                drop(state);
                confirm_backup(app, backup, None);
                return;
            }
            Transfer::Verify => {
                drop(state);
                let mut state = app.borrow_mut();
                if let Some(session) = &mut state.phone {
                    session.transfer = Transfer::Approved;
                }
                show(
                    &state,
                    tr("Kopie versturen…"),
                    tr("Houd SIERUS open op beide tv’s."),
                    None,
                );
                return;
            }
            Transfer::Confirm(backup) => {
                if backup.install(state.storage.recovery).is_none() {
                    state.element("phone-help").set_text_content(Some(tr(
                        "Instellingen opslaan mislukt op dit apparaat.",
                    )));
                } else if let Some(window) = web_sys::window() {
                    drop(state);
                    app.borrow_mut().storage.clear_warning();
                    let _ = window.location().reload();
                }
                return;
            }
            _ => {}
        }
    }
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
            transfer: Transfer::Waiting,
            trigger: "phone-start",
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

fn action(state: &App, label: &str) {
    let confirm = state
        .element("phone-confirm")
        .unchecked_into::<HtmlElement>();
    confirm.set_text_content(Some(tr(label)));
    confirm.set_hidden(false);
}

pub(super) fn transfer(app: &Shared, export: bool) {
    let Some(token) = random::<24>().map(|bytes| B64.encode(bytes)) else {
        return;
    };
    let mobile = available();
    {
        let mut state = app.borrow_mut();
        if state.view != View::Settings || state.phone.is_some() {
            return;
        }
        state.phone = Some(Session {
            token: token.clone(),
            pending: None,
            transfer: Transfer::Waiting,
            trigger: if export {
                "backup-export"
            } else {
                "backup-import"
            },
        });
        show(
            &state,
            tr("Naar een andere tv"),
            tr("Back-up voorbereiden…"),
            None,
        );
    }
    let file = (!mobile && !export).then(|| local_file(""));
    let app = app.clone();
    spawn_local(async move {
        let result = if export {
            io::after_frame().await;
            send_backup(&app, &token, mobile).await
        } else {
            let data = match file {
                Some(file) => JsFuture::from(file)
                    .await
                    .ok()
                    .and_then(|value| value.as_string()),
                None => receive_backup(&app, &token).await,
            };
            data.filter(|data| data.starts_with("SIERUS1_") && data.len() <= backup::MAX_FILE)
                .map(|data| {
                    let mut state = app.borrow_mut();
                    let Some(session) = state
                        .phone
                        .as_mut()
                        .filter(|session| session.token == token)
                    else {
                        return;
                    };
                    session.transfer = Transfer::Locked(data);
                    show(
                        &state,
                        tr("Back-up openen"),
                        tr("Voer de herstelcode van de andere tv in."),
                        None,
                    );
                    state
                        .element("backup-unlock")
                        .unchecked_into::<HtmlElement>()
                        .set_hidden(false);
                    action(&state, "Controleren");
                    focus(&state.document, &state.element("backup-code"));
                })
        };
        if mobile {
            stop(token.clone());
        }
        let state = app.borrow();
        if current(&state, &token) && result.is_none() {
            show(
                &state,
                tr("Overdracht mislukt"),
                tr("Controleer het bestand of begin opnieuw."),
                None,
            );
        }
    });
}

async fn append_file(app: &Shared, token: &str, file: &str) -> Option<()> {
    for part in file.as_bytes().chunks(24576) {
        if !current(&app.borrow(), token) {
            return None;
        }
        send("append", token, std::str::from_utf8(part).ok()?).await?;
    }
    if !current(&app.borrow(), token) {
        return None;
    }
    send("append", token, "").await?;
    Some(())
}

fn preparation_failed(state: &App, reason: backup::PrepareError) {
    let detail = match reason {
        backup::PrepareError::TooLarge => tr(
            "Deze kopie is te groot. De limiet is 8 MiB aan gegevens en 2 MiB na compressie en versleuteling.",
        ),
        backup::PrepareError::Unavailable => {
            tr("SIERUS kon geen kopie maken. Controleer je profielen en tv-bronnen.")
        }
    };
    show(state, tr("Overdracht mislukt"), detail, None);
}

async fn send_backup(app: &Shared, token: &str, mobile: bool) -> Option<()> {
    if !current(&app.borrow(), token) {
        return None;
    }
    let (file, code) = match backup::export(&app.borrow()) {
        Ok(value) => value,
        Err(reason) => {
            preparation_failed(&app.borrow(), reason);
            return Some(());
        }
    };
    let url = if mobile {
        let url = send("begin", token, "export").await?.url?;
        append_file(app, token, &file).await?;
        Some(format!("{url}#export"))
    } else {
        JsFuture::from(local_file(&file)).await.ok()?;
        None
    };
    drop(file);
    {
        let state = app.borrow();
        if !current(&state, token) {
            return None;
        }
        let image = match &url {
            Some(url) => Some(qr(&state, url)?),
            None => None,
        };
        let detail = if mobile {
            tr(
                "Scan binnen 3 minuten op je thuisnetwerk. Download de back-up en bewaar de herstelcode apart.",
            )
        } else {
            tr("Bewaar de herstelcode apart van het gedownloade bestand.")
        };
        show(&state, tr("Herstelcode"), detail, image);
        let _ = state
            .element("phone-dialog")
            .set_attribute("data-export", "");
        state.element("phone-origin").set_text_content(Some(&code));
        state
            .element("phone-cancel")
            .set_text_content(Some(tr("Sluiten")));
    }
    if mobile {
        for _ in 0..180 {
            io::delay(1000).await;
            if !current(&app.borrow(), token) {
                return None;
            }
            if call("take", token).await.is_none() {
                break;
            }
        }
        let state = app.borrow();
        if current(&state, token) {
            state.element("phone-code").set_text_content(None);
            state.element("phone-help").set_text_content(Some(tr(
                "QR-code verlopen. Bewaar de herstelcode apart als je het bestand al hebt.",
            )));
        }
    }
    Some(())
}

async fn receive_backup(app: &Shared, token: &str) -> Option<String> {
    let url = send("begin", token, "import").await?.url?;
    {
        let state = app.borrow();
        if !current(&state, token) {
            return None;
        }
        let code = qr(&state, &format!("{url}#import"))?;
        show(
            &state,
            tr("Back-up openen"),
            tr(
                "Scan op je thuisnetwerk en kies binnen 3 minuten het .sierus-bestand op je telefoon.",
            ),
            Some(code),
        );
    }
    receive_file(app, token).await
}

async fn receive_file(app: &Shared, token: &str) -> Option<String> {
    let mut file = String::new();
    for _ in 0..180 {
        io::delay(1000).await;
        loop {
            if !current(&app.borrow(), token) {
                return None;
            }
            let reply = call("take", token).await?;
            let Some(chunk) = reply.data else { break };
            if chunk.is_empty() || file.len() + chunk.len() > backup::MAX_FILE {
                return None;
            }
            file.push_str(&chunk);
            if !reply.more {
                return Some(file);
            }
        }
    }
    None
}
