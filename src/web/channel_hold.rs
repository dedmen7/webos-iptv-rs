use super::{Element, HtmlElement, JsCast, Rc, RefCell, Shared, View, io, live, spawn_local};

#[derive(Clone, Default)]
pub(super) struct Hold(Rc<RefCell<Option<Rc<Element>>>>);

impl Hold {
    pub(super) fn down(
        &self,
        app: &Shared,
        key: &str,
        repeat: bool,
        target: Option<&Element>,
    ) -> bool {
        if key != "Enter" {
            self.cancel();
            return false;
        }
        if repeat {
            return self.0.borrow().is_some();
        }
        let Some(row) = target else {
            return false;
        };
        let state = app.borrow();
        if !matches!(state.view, View::Live | View::Guide)
            || state.playback.is_some()
            || state.channel_panel.is_some()
            || state.viewer_screen.is_some()
            || state.family.locked
            || !row
                .matches(".live-results .result-row[data-value^='Live:'],.guide-channel")
                .unwrap_or(false)
        {
            return false;
        }
        let row = Rc::new(row.clone());
        self.0.replace(Some(row.clone()));
        let held = self.clone();
        let app = app.clone();
        spawn_local(async move {
            io::delay(600).await;
            if held
                .0
                .borrow()
                .as_ref()
                .is_some_and(|el| Rc::ptr_eq(el, &row))
            {
                held.cancel();
                if Self::active(&app, &row) {
                    live::edit_focused(&app);
                }
            }
        });
        true
    }

    fn active(app: &Shared, row: &Element) -> bool {
        let state = app.borrow();
        !state.document.hidden()
            && state.document.active_element().as_ref() == Some(row)
            && !state.family.locked
            && state.channel_panel.is_none()
            && state.playback.is_none()
            && matches!(state.view, View::Live | View::Guide)
    }

    pub(super) fn up(&self, app: &Shared) {
        let pressed = self.0.take();
        if let Some(row) = pressed
            && Self::active(app, &row)
        {
            row.unchecked_ref::<HtmlElement>().click();
        }
    }

    pub(super) fn cancel(&self) {
        self.0.take();
    }
}
