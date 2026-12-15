use super::{
    B64, Backup, Session, Shared, Transfer, View, action, append_file, available, backup, call,
    confirm_backup, current, io, qr, random, receive_file, send, show, spawn_local, stop, tr,
};
use crate::pairing::{Link, Pairing};
use base64::Engine as _;

pub(super) fn start(app: &Shared, sending: bool) {
    let Some(token) = random::<24>().map(|bytes| B64.encode(bytes)) else {
        return;
    };
    {
        let mut state = app.borrow_mut();
        if !available() || state.view != View::Settings || state.phone.is_some() {
            return;
        }
        state.phone = Some(Session {
            token: token.clone(),
            pending: None,
            transfer: Transfer::Waiting,
            trigger: if sending {
                "direct-send"
            } else {
                "direct-receive"
            },
        });
        show(&state, tr("Naar een andere tv"), tr("QR-code maken…"), None);
    }
    let app = app.clone();
    spawn_local(async move {
        let result = transfer(&app, &token, sending).await;
        stop(token.clone());
        let mut state = app.borrow_mut();
        if !current(&state, &token) || result.is_some() {
            return;
        }
        if let Some(session) = state.phone.as_mut() {
            session.transfer = Transfer::Waiting;
        }
        show(
            &state,
            tr("Overdracht mislukt"),
            tr(
                "Controleer of beide tv’s op hetzelfde thuisnetwerk zitten. Begin opnieuw of gebruik een bestand.",
            ),
            None,
        );
    });
}

async fn peer(app: &Shared, token: &str) -> Option<String> {
    for _ in 0..360 {
        io::delay(500).await;
        if !current(&app.borrow(), token) {
            return None;
        }
        if let Some(key) = call("take", token).await?.peer {
            return Some(key);
        }
    }
    None
}

async fn transfer(app: &Shared, token: &str, sending: bool) -> Option<()> {
    let pair = Pairing::new(random()?);
    let public = pair.public_key();
    let mode = if sending { "send" } else { "receive" };
    let url = send("begin", token, mode).await?.url?;
    {
        let state = app.borrow();
        if !current(&state, token) {
            return None;
        }
        let (heading, detail, ticket) = if sending {
            (
                tr("1. Scan met je telefoon"),
                tr(
                    "Gebruik hetzelfde thuisnetwerk. Scan deze code en open de link. Kies op de nieuwe tv binnen 3 minuten Ontvangen.",
                ),
                format!("{url}#pair"),
            )
        } else {
            (
                tr("2. Scan de nieuwe tv"),
                tr(
                    "Open eerst de link van de oude tv. Maak via die pagina een foto van deze QR-code. De code is 3 minuten geldig.",
                ),
                format!("SIERUS-TV1 {url} {public}"),
            )
        };
        show(&state, heading, detail, Some(qr(&state, &ticket)?));
    }
    let remote = peer(app, token).await?;
    if !current(&app.borrow(), token) {
        return None;
    }
    let link = pair.connect(&remote, sending)?;
    if sending {
        send("pair", token, &public).await?;
    }
    {
        let mut state = app.borrow_mut();
        if !current(&state, token) {
            return None;
        }
        let detail = if sending {
            state.phone.as_mut()?.transfer = Transfer::Verify;
            tr(
                "Verstuur je profielen, kijkgeschiedenis en IPTV-inloggegevens alleen als de code op beide tv’s gelijk is.",
            )
        } else {
            tr(
                "Vergelijk deze code met de oude tv. Kies daar Versturen als de codes gelijk zijn. Annuleer bij twijfel.",
            )
        };
        show(&state, tr("Vergelijk de codes"), detail, None);
        state
            .element("phone-origin")
            .set_text_content(Some(&link.code));
        let _ = state
            .element("phone-dialog")
            .set_attribute("data-export", "pair");
        if sending {
            action(&state, "Versturen");
        }
    }
    if sending {
        return send_confirmed(app, token, link).await;
    }
    let file = receive_file(app, token).await?;
    if !current(&app.borrow(), token) {
        return None;
    }
    let backup = Backup::decrypt(&file, &link.key, &app.borrow().settings)?;
    confirm_backup(app, backup, Some(&link.code));
    Some(())
}

async fn send_confirmed(app: &Shared, token: &str, link: Link) -> Option<()> {
    for _ in 0..360 {
        io::delay(500).await;
        if !current(&app.borrow(), token) {
            return None;
        }
        if app
            .borrow()
            .phone
            .as_ref()
            .is_some_and(|session| matches!(session.transfer, Transfer::Approved))
        {
            let file = match backup::seal(&app.borrow(), &link.key) {
                Ok(file) => file,
                Err(reason) => {
                    super::preparation_failed(&app.borrow(), reason);
                    return Some(());
                }
            };
            append_file(app, token, &file).await?;
            let state = app.borrow();
            if !current(&state, token) {
                return None;
            }
            show(
                &state,
                tr("Kopie verstuurd"),
                tr("Controleer de gegevens en bevestig op de nieuwe tv."),
                None,
            );
            state
                .element("phone-cancel")
                .set_text_content(Some(tr("Sluiten")));
            return Some(());
        }
        call("take", token).await?;
    }
    None
}
