use super::{
    App, Download, EmbeddedTrack, Playback, Shared, Subtitle, SubtitleBrowse, SubtitleLanguage,
    TextTrackMode, external_track, focus, message, preparation, render_results, show_panel,
    sidecar_subtitle, sources, subtitle_cache_key, subtitle_search_enabled, subtitles, tr,
};
use std::collections::HashSet;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

const PER_LANGUAGE: usize = 12;

fn language_label(language: SubtitleLanguage) -> &'static str {
    match language {
        SubtitleLanguage::EnglishCc => tr("Engelse CC"),
        SubtitleLanguage::Dutch => tr("Nederlands"),
    }
}

fn language_index(language: SubtitleLanguage) -> usize {
    usize::from(language == SubtitleLanguage::Dutch)
}

pub(super) fn merge_results(play: &mut Playback, results: Vec<Subtitle>) {
    play.subtitle_results.extend(results);
    subtitles::rank_versions(&play.item, &mut play.subtitle_results);
}

struct Entry {
    command: &'static str,
    index: usize,
    key: String,
    name: String,
    provider: &'static str,
    downloads: Option<u64>,
    selected: bool,
    quick: bool,
}

impl Entry {
    fn file(row: &Subtitle, index: usize, selected: bool, quick: bool) -> Self {
        let (command, provider) = match row.download {
            Download::Sidecar(_) => ("sidecar", tr("Aanbieder")),
            Download::OpenSubtitles(_) => ("subs-pick", "OpenSubtitles"),
            Download::SubDl(_) => ("subs-pick", "SubDL"),
        };
        Self {
            command,
            index,
            key: subtitle_cache_key("", &row.download),
            name: display_name(&row.name),
            provider,
            downloads: row.downloads,
            selected,
            quick,
        }
    }

    fn detail(&self) -> String {
        if self.name.is_empty() {
            self.provider.to_owned()
        } else {
            format!("{} · {}", self.provider, self.name)
        }
    }
}

fn display_name(name: &str) -> String {
    let name = name.trim();
    if name.contains("://") || name.contains('?') || name.starts_with('/') {
        return String::new();
    }
    name.chars().take(180).collect()
}

fn entries(state: &App, play: &Playback) -> [Vec<Entry>; 2] {
    let mut rows: [Vec<Entry>; 2] = Default::default();
    let current = play.selected_subtitle.as_ref().map(|(row, _)| row);
    let external = external_track(state);
    let tracks = state.video().text_tracks();
    for lang in SubtitleLanguage::ALL {
        let choices = &mut rows[language_index(lang)];
        if let Some(active) = current.filter(|row| lang.matches(row.language, row.cc)) {
            choices.push(Entry::file(active, 0, true, true));
        }
        if let Some(tracks) = &tracks {
            for index in 0..tracks.length() {
                let Some(track) = tracks.get(index) else {
                    continue;
                };
                if external.as_ref() == Some(&track) {
                    continue;
                }
                let Some(info) = EmbeddedTrack::from_track(&track) else {
                    continue;
                };
                if !lang.matches(info.language, info.cc)
                    || !subtitles::embedded_matches_edition(&play.item, &info.label)
                {
                    continue;
                }
                let selected = current.is_none() && track.mode() == TextTrackMode::Showing;
                if selected || choices.len() < PER_LANGUAGE {
                    choices.push(Entry {
                        command: "track",
                        index: index as usize,
                        key: format!("track-{index}"),
                        provider: tr("Ingebouwd"),
                        name: display_name(&info.label),
                        downloads: None,
                        selected,
                        quick: true,
                    });
                }
            }
        }
        let mut files: Vec<_> = play
            .item
            .sidecars
            .iter()
            .filter_map(sidecar_subtitle)
            .filter(|row| lang.matches(row.language, row.cc))
            .collect();
        subtitles::rank_versions(&play.item, &mut files);
        for row in files.iter().take(PER_LANGUAGE) {
            let Download::Sidecar(url) = &row.download else {
                continue;
            };
            if let Some(index) = play
                .item
                .sidecars
                .iter()
                .position(|file| super::http_url(&file.url).as_ref() == Some(url))
            {
                choices.push(Entry::file(
                    row,
                    index,
                    false,
                    subtitles::automatic_match(&play.item, row),
                ));
            }
        }
        for (index, row) in play.subtitle_results.iter().enumerate() {
            if lang.matches(row.language, row.cc) {
                choices.push(Entry::file(
                    row,
                    index,
                    false,
                    subtitles::automatic_match(&play.item, row),
                ));
            }
        }
        choices.sort_by_key(|row| !row.selected);
        let mut seen = HashSet::new();
        choices.retain(|row| seen.insert(row.key.clone()));
    }
    rows
}

fn hidden(state: &App, id: &str, value: bool) {
    state
        .element(id)
        .unchecked_into::<HtmlElement>()
        .set_hidden(value);
}

pub(super) fn focus_main(state: &App) {
    let root = state.element("subtitle-panel");
    let button = [
        "#subtitle-results button[aria-pressed=true]",
        "#subtitle-results button",
        "#subtitle-search-button:not([hidden])",
        "#subtitle-tracks button",
    ]
    .into_iter()
    .find_map(|selector| root.query_selector(selector).ok().flatten())
    .unwrap_or_else(|| state.element("subtitle-close"));
    focus(&state.document, &button);
}

fn parse_language(value: &str) -> Option<SubtitleLanguage> {
    let index = value.parse::<usize>().ok()?;
    SubtitleLanguage::ALL.get(index).copied()
}

pub(super) fn browse(app: &Shared, value: &str) {
    let mut state = app.borrow_mut();
    let online = subtitle_search_enabled(&state);
    let dutch = state
        .element("subtitle-results")
        .query_selector("[data-lang='1'][aria-pressed=true]")
        .ok()
        .flatten()
        .is_some();
    let Some(play) = state.playback.as_mut().filter(|play| play.panel) else {
        return;
    };
    play.subtitle_origin = parse_language(value);
    play.subtitle_language = Some(play.subtitle_origin.unwrap_or(if dutch {
        SubtitleLanguage::Dutch
    } else {
        SubtitleLanguage::EnglishCc
    }));
    let search = online && play.subtitle_browse == SubtitleBrowse::Ready;
    state.element("subtitle-body").set_scroll_top(0);
    if search {
        drop(state);
        search_versions(app);
    } else {
        render_results(&state);
        drop(state);
    }
    focus_version(&app.borrow());
}

fn search_versions(app: &Shared) {
    let mut state = app.borrow_mut();
    let request = state.next_sequence();
    let Some(play) = state.playback.as_mut() else {
        return;
    };
    play.subtitle_browse = SubtitleBrowse::Loading;
    if play.subtitle_load == play.subtitle_search {
        play.subtitle_load = 0;
    }
    play.subtitle_search = request;
    play.subtitle_notice.clear();
    let item = play.item.clone();
    let version = play.version;
    let os = state.settings.opensubtitles.clone();
    let subdl = state.settings.subdl.clone();
    state.player_note(tr("Ondertitels zoeken…"));
    render_results(&state);
    drop(state);

    let owner = app.clone();
    preparation::spawn_job(app, async move {
        // Publish each provider as soon as it responds. Browsing never starts a download.
        let publish = |files| {
            let mut state = owner.borrow_mut();
            if let Some(play) = state.playback.as_mut()
                && play.version == version
                && play.subtitle_search == request
            {
                merge_results(play, files);
                render_results(&state);
            }
        };
        let (first, second) = futures::join!(
            async {
                if subdl.is_empty() {
                    return Ok(());
                }
                sources::find_subdl_with_title_fallback(&item, &subdl, None)
                    .await
                    .map(&publish)
                    .map_err(|error| format!("SubDL: {error}"))
            },
            async {
                if os.is_empty() {
                    return Ok(());
                }
                sources::find_opensubtitles(&item, &os, sources::SubtitleLookup::Browse)
                    .await
                    .map(&publish)
            }
        );
        let mut state = owner.borrow_mut();
        let Some(play) = state
            .playback
            .as_mut()
            .filter(|play| play.version == version && play.subtitle_search == request)
        else {
            return;
        };
        let error = first.and(second).err();
        play.subtitle_browse = if error.is_some() {
            SubtitleBrowse::Ready
        } else {
            SubtitleBrowse::Loaded
        };
        if play.subtitle_language.is_some() {
            play.subtitle_notice = error.unwrap_or_default();
            let notice = play.subtitle_notice.clone();
            state.player_note(&notice);
            render_results(&state);
        }
    });
}

pub(in crate::web) fn switch_subtitle_language(app: &Shared, value: &str) {
    let Some(language) = parse_language(value) else {
        return;
    };
    let mut state = app.borrow_mut();
    let Some(play) = state
        .playback
        .as_mut()
        .filter(|play| play.panel && play.subtitle_language.is_some())
    else {
        return;
    };
    if play.subtitle_language == Some(language) {
        if state
            .document
            .active_element()
            .is_some_and(|button| state.element("subtitle-languages").contains(Some(&button)))
        {
            focus_version(&state);
        }
        return;
    }
    play.subtitle_language = Some(language);
    state.element("subtitle-body").set_scroll_top(0);
    render_results(&state);
    focus_version(&state);
}

pub(in crate::web) fn back_from_subtitles(app: &Shared) {
    let mut state = app.borrow_mut();
    if let Some(play) = state.playback.as_mut()
        && play.subtitle_language.take().is_some()
    {
        if play.subtitle_load == play.subtitle_search {
            play.subtitle_load = 0;
        }
        let origin = play.subtitle_origin.take();
        play.subtitle_notice.clear();
        state.player_note("");
        state.element("subtitle-body").set_scroll_top(0);
        render_results(&state);
        let selector = match origin {
            Some(SubtitleLanguage::EnglishCc) => "#subtitle-results [data-lang='0']",
            Some(SubtitleLanguage::Dutch) => "#subtitle-results [data-lang='1']",
            None => "#subtitle-search-button:not([hidden])",
        };
        if let Ok(Some(button)) = state.document.query_selector(selector) {
            focus(&state.document, &button);
        } else {
            focus_main(&state);
        }
    } else {
        drop(state);
        show_panel(app, false);
    }
}

fn focus_version(state: &App) {
    let target = state
        .element("subtitle-versions")
        .query_selector("button")
        .ok()
        .flatten()
        .or_else(|| {
            state
                .element("subtitle-languages")
                .query_selector("[aria-pressed=true]")
                .ok()
                .flatten()
        })
        .unwrap_or_else(|| state.element("subtitle-close"));
    focus(&state.document, &target);
}

fn mark(button: &Element, selected: bool) {
    let _ = button.set_attribute("aria-pressed", if selected { "true" } else { "false" });
}

pub(super) fn render(state: &App, play: &Playback) {
    let area = state.element("subtitle-results");
    let tabs = state.element("subtitle-languages");
    let versions = state.element("subtitle-versions");
    let active = state.document.active_element();
    let attr = |name| {
        active
            .as_ref()
            .and_then(|button| button.get_attribute(name))
    };
    let version = attr("data-version");
    let quick = attr("data-lang");
    let focused_tab = active
        .as_ref()
        .filter(|button| tabs.contains(Some(button)))
        .and_then(|button| button.get_attribute("data-value"));
    let opening = active.as_ref().is_some_and(|button| {
        area.contains(Some(button)) || button.id() == "subtitle-search-button"
    });
    let all = entries(state, play);
    let online = subtitle_search_enabled(state);
    let browse = online
        || all
            .iter()
            .any(|rows| rows.len() > 1 || rows.iter().any(|row| !row.quick));
    let expanded = play.subtitle_language.is_some();
    area.set_text_content(None);
    tabs.set_text_content(None);
    versions.set_text_content(None);
    hidden(state, "subtitle-quick", expanded);
    hidden(state, "subtitle-search-button", !browse);
    hidden(state, "subtitle-languages", !expanded);
    hidden(state, "subtitle-versions", !expanded);
    hidden(state, "subtitle-size", expanded);
    let panel = state.element("subtitle-panel");
    let _ = panel.set_attribute("data-view", if expanded { "versions" } else { "main" });
    state
        .element("subtitle-heading")
        .set_text_content(Some(if expanded {
            tr("Andere versies")
        } else {
            tr("Ondertitels")
        }));
    let mut restore = None;
    for (i, rows) in all.iter().enumerate() {
        let language = SubtitleLanguage::ALL[i];
        let label = language_label(language);
        let preferred = rows.iter().find(|entry| entry.quick);
        let (command, value, selected) = match preferred {
            Some(entry) if entry.selected => (
                if browse {
                    "subs-search"
                } else {
                    "subs-current"
                },
                i.to_string(),
                true,
            ),
            Some(entry) => (entry.command, entry.index.to_string(), false),
            None if online => (
                if i == 0 {
                    "subs-english-cc"
                } else {
                    "subs-dutch"
                },
                String::new(),
                false,
            ),
            None => continue,
        };
        let button = state.button(&area, "", command, &value, "subtitle-result");
        let _ = button.set_attribute("data-lang", &i.to_string());
        mark(&button, selected);
        state.node(&button, "strong", "", label);
        if let Some(row) = preferred {
            state.node(&button, "span", "release-name", &row.detail());
        }
        if !expanded && quick.as_ref() == Some(&i.to_string()) {
            restore = Some(button);
        }
    }
    if let Some(language) = play.subtitle_language {
        for (i, rows) in all.iter().enumerate() {
            let label = format!(
                "{}  ·  {}",
                language_label(SubtitleLanguage::ALL[i]),
                rows.len()
            );
            let tab = state.button(&tabs, &label, "subs-language", &i.to_string(), "");
            mark(&tab, i == language_index(language));
            if focused_tab.as_ref() == Some(&i.to_string()) {
                restore = Some(tab);
            }
        }
        let rows = &all[language_index(language)];
        for (index, entry) in rows.iter().enumerate() {
            let command = if entry.selected {
                "subs-current"
            } else {
                entry.command
            };
            let button = state.button(
                &versions,
                "",
                command,
                &entry.index.to_string(),
                "subtitle-result",
            );
            let _ = button.set_attribute("data-version", &entry.key);
            mark(&button, entry.selected);
            let _ = button.set_attribute("data-number", &format!("{:02}", index + 1));
            if !entry.name.is_empty() {
                state.node(&button, "strong", "release-name", &entry.name);
            }
            let meta = state.node(&button, "span", "release-source", entry.provider);
            if let Some(count) = entry.downloads {
                state.node(
                    &meta,
                    "span",
                    "release-count",
                    &message("{count} downloads", &[("count", &count.to_string())]),
                );
            }
            if version.as_ref() == Some(&entry.key) {
                restore = Some(button);
            }
        }
        if play.subtitle_browse != SubtitleBrowse::Loading
            && rows.iter().all(|row| row.selected)
            && play.subtitle_notice.is_empty()
        {
            state.node(&versions, "p", "muted", tr("Geen andere versie gevonden."));
        }
    }
    if let Some(button) = restore {
        focus(&state.document, &button);
    } else if expanded && (opening || version.is_some() || active.is_none()) {
        focus_version(state);
    }
}
