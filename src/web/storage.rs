use super::{App, LIBRARY_KEY, focus, io, spawn_local, tr};
use std::cell::RefCell;
use std::rc::Weak;
use web_sys::Element;

#[derive(Default)]
pub(super) struct State {
    pub(super) recovery: bool,
    pub(super) owner: Weak<RefCell<App>>,
    warning: Option<Element>,
}

impl State {
    pub(super) fn new(recovery: bool) -> Self {
        Self {
            recovery,
            ..Default::default()
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.warning.is_some()
    }

    pub(super) fn clear_warning(&mut self) {
        if let Some(warning) = self.warning.take() {
            warning.remove();
        }
    }
}

impl App {
    pub(super) fn persist_progress(&mut self) -> bool {
        if self.storage.recovery {
            return false;
        }
        if io::save_private(LIBRARY_KEY, &self.library) {
            self.sync.soon();
            self.storage.clear_warning();
            return true;
        }
        if self.storage.pending() {
            return false;
        }
        let warning = self.node(
            &self.element("app"),
            "div",
            "",
            tr("Je kijkgegevens zijn nog niet opgeslagen. SIERUS probeert het opnieuw."),
        );
        warning.set_id("storage-warning");
        let _ = warning.set_attribute("role", "alert");
        self.storage.warning = Some(warning.clone());
        let owner = self.storage.owner.clone();
        spawn_local(async move {
            let mut delay = 3000;
            loop {
                io::delay(delay).await;
                let Some(app) = owner.upgrade() else { return };
                let mut state = app.borrow_mut();
                // A later save or import may already have resolved this particular failure.
                if state.storage.warning.as_ref() != Some(&warning) || state.persist_progress() {
                    return;
                }
                delay = (delay * 4).min(60_000);
            }
        });
        false
    }

    pub(super) fn show_recovery(&mut self) {
        self.family.locked = self.family.enabled();
        self.element("viewer-title")
            .set_text_content(Some(tr("Bibliotheek niet beschikbaar")));
        let grid = self.element("viewer-grid");
        grid.set_text_content(None);
        self.node(
            &grid,
            "p",
            "muted",
            tr("Probeer opnieuw of importeer een back-up. De bestaande gegevens blijven bewaard."),
        );
        let tools = self.element("viewer-tools");
        tools.set_text_content(None);
        let retry = self.button(&tools, tr("Opnieuw proberen"), "storage-retry", "", "");
        retry.set_id("storage-retry");
        self.button(&tools, tr("Importeren"), "backup-import", "", "")
            .set_id("backup-import");
        focus(&self.document, &retry);
    }
}
