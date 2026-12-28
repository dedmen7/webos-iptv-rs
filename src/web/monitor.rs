use super::{App, Shared, editions, on, poster, tr};
use wasm_bindgen::JsValue;
use web_sys::Element;

#[derive(Default)]
pub(super) struct Monitor {
    start: f64,
    first: Option<u32>,
    width: u32,
    height: u32,
    attempt: u64,
    progress: Option<f64>,
    stable: f64,
    learned: bool,
    problem: Option<&'static str>,
    pub repairs: u32,
    pub habit_seconds: u32,
    pub habit_clock: Option<f64>,
    pub habit_recorded: bool,
}

impl Monitor {
    pub fn start(start: f64) -> Self {
        Self {
            start,
            ..Default::default()
        }
    }
}

pub fn playing(state: &mut App, now: f64) {
    if state.playback.is_none() {
        return;
    }
    let video = state.video();
    let m = &mut state.monitor;
    m.first.get_or_insert((now - m.start) as u32);
    m.width = video.video_width();
    m.height = video.video_height();
}

pub fn tick(state: &mut App) {
    let Some(play) = &state.playback else { return };
    let v = state.video();
    let m = &mut state.monitor;
    if m.attempt != play.stream_attempt {
        m.attempt = play.stream_attempt;
        m.progress = None;
        m.stable = 0.;
        m.learned = false;
    }
    if m.learned || play.audio.format.is_empty() {
        return;
    }
    if !play.started
        || play.resume.is_some()
        || !play.preparation.startup_done
        || state.document.hidden()
        || v.seeking()
        || v.paused()
        || v.ready_state() < 2
    {
        m.progress = None;
        m.stable = 0.;
        return;
    }
    let time = v.current_time();
    if let Some(last) = m.progress.replace(time) {
        let diff = time - last;
        if (0.05..=3.).contains(&diff) {
            m.stable += diff
        } else {
            m.stable = 0.;
        }
    }
    if m.stable >= 45. {
        m.learned = true;
        editions::stable(state)
    }
}

pub fn wire(app: &Shared) -> Result<(), JsValue> {
    let video = app.borrow().video();
    for event in ["error", "stalled"] {
        let shared = app.clone();
        let v = video.clone();
        on(&video, event, move |_| {
            let mut state = shared.borrow_mut();
            if state.playback.is_none() || state.document.hidden() {
                return;
            }
            let problem = match v.error().map(|e| e.code()) {
                Some(2) => "Netwerkfout",
                Some(3) => "Decoderfout",
                Some(4) => "Bron of formaat niet ondersteund",
                _ if event == "stalled" && !v.seeking() && !v.paused() && v.ready_state() < 3 => {
                    "Wachten op mediagegevens"
                }
                _ => return,
            };
            state.monitor.problem = Some(problem);
        })?;
    }
    let window = web_sys::window().unwrap();
    for event in ["memorypressure", "webOSMemoryWarning", "webOSMemoryManager"] {
        let shared = app.clone();
        let doc = app.borrow().document.clone();
        let target: &web_sys::EventTarget = if event == "memorypressure" {
            &window
        } else {
            &doc
        };
        on(target, event, move |_| {
            let mut state = shared.borrow_mut();
            state.recommendations.borrow_mut().clear();
            state.editions.trim();
            super::episode_cache::trim();
            super::live::secondary_stop(&state);
            poster::pressure();
        })?;
    }
    Ok(())
}

pub fn card(state: &App, parent: &Element) {
    let m = &state.monitor;
    if m.first.is_none() && m.problem.is_none() {
        return;
    }
    let card = state.node(parent, "section", "settings-card", "");
    state.node(&card, "h2", "", tr("Laatste weergave"));
    let mut parts = Vec::new();
    if let Some(ms) = m.first {
        parts.push(format!("{} {} ms", tr("Starttijd"), ms));
    }
    if m.width > 0 {
        parts.push(format!("{} × {}", m.width, m.height));
    }
    if let Some(msg) = m.problem {
        parts.push(tr(msg).to_owned());
    }
    if m.repairs > 0 {
        parts.push(format!("{} {}", tr("Herstelde ondertitels"), m.repairs));
    }
    state.node(&card, "p", "notice", &parts.join(" · "));
}
