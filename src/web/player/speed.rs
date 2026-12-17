use super::{App, SubtitleTiming, Timing, subtitle_cache_key};
use crate::subtitles::{ParsedSubtitles, SubtitleProfile};
use crate::sync::TimingSection;
use base64::{Engine as _, engine::general_purpose::STANDARD_NO_PAD};
use sha2::{Digest, Sha256};

pub(super) fn clock_key(key: &str, scope: Option<[u8; 16]>) -> String {
    match scope {
        Some(id) => format!("{key}:{}", STANDARD_NO_PAD.encode(id)),
        None => key.to_owned(),
    }
}

pub(super) fn sections<'a>(
    state: &'a App,
    key: &str,
    scope: Option<[u8; 16]>,
) -> &'a [TimingSection] {
    let sections = &state.library.subtitle_sections;
    scope
        .and_then(|id| sections.get(&clock_key(key, Some(id))))
        .or_else(|| sections.get(key))
        .map_or(&[], Vec::as_slice)
}

pub(super) struct Selection {
    pub timing: SubtitleTiming,
    pub profile: Option<SubtitleProfile>,
    pub unmatched: bool,
}

pub(super) fn resolve(
    state: &App,
    key: &str,
    text: &str,
    parsed: &ParsedSubtitles,
    previous: Option<SubtitleTiming>,
) -> Option<Selection> {
    let play = state.playback.as_ref()?;
    let index = play.preparation.index.as_ref()?;
    let duration = state.video().duration();
    if !duration.is_finite() || duration <= 0. {
        return None;
    }
    let subtitle = STANDARD_NO_PAD.encode(Sha256::digest(text.as_bytes()));
    let digest = Sha256::new()
        .chain_update(index.video.as_bytes())
        .chain_update(subtitle.as_bytes())
        .chain_update((duration * 1000.).round().to_le_bytes())
        .finalize();
    let scope = Some(digest[..16].try_into().ok()?);
    let mut timing = previous
        .filter(|t| t.scope == scope)
        .or_else(|| {
            state
                .library
                .subtitle_timings
                .get(&clock_key(key, scope))
                .copied()
        })
        .or_else(|| previous.filter(|t| t.scope.is_none()))
        .unwrap_or(SubtitleTiming {
            clock: Timing::default(),
            manual_choice: false,
            auto: true,
            scope,
        });
    timing.scope = scope;
    timing.manual_choice = previous.is_some_and(|t| t.manual_choice);
    let saved = state.library.subtitle_profiles.get(key);
    let mut unmatched = false;
    let url = super::stream_source(&state.video(), true);
    let explicit = STANDARD_NO_PAD.encode(Sha256::digest(url.as_bytes()));
    let profile = timing
        .auto
        .then(|| super::bundled_profile(&explicit, &subtitle, duration))
        .flatten()
        .or_else(|| {
            saved?
                .iter()
                .find(|p| p.matches(&explicit, &subtitle, duration))
                .or_else(|| {
                    saved?
                        .iter()
                        .find(|p| p.matches(&index.video, &subtitle, duration))
                })
                .cloned()
        })
        .or_else(|| {
            if !timing.auto
                || duration < 900.
                || index.tracks.is_empty()
                || !sections(state, key, scope).is_empty()
            {
                return None;
            }
            let cues = parsed.cues();
            let sections = match crate::cue_rate::analyze(&cues, &index.tracks) {
                crate::cue_rate::Alignment::Insufficient => return None,
                crate::cue_rate::Alignment::Unmatched => {
                    unmatched = true;
                    return None;
                }
                crate::cue_rate::Alignment::Verified(sections) => sections,
            };
            let result = SubtitleProfile {
                video: index.video.clone(),
                subtitle,
                duration,
                sections,
            };
            if result.valid() && result.sections.first()?.video_range().start >= 0. {
                Some(result)
            } else {
                unmatched = true;
                None
            }
        });
    if profile.is_some() && timing.auto {
        timing.clock = Timing::default();
    }
    Some(Selection {
        timing,
        profile,
        unmatched,
    })
}

pub(super) fn remember(state: &mut App, key: String, profile: SubtitleProfile) {
    let profiles = state.library.subtitle_profiles.entry(key).or_default();
    if profiles.contains(&profile) {
        return;
    }
    profiles.retain(|entry| !entry.matches(&profile.video, &profile.subtitle, profile.duration));
    if profiles.len() >= 8 {
        profiles.remove(0);
    }
    profiles.push(profile);
    super::io::save_private(super::LIBRARY_KEY, &state.library);
}

pub(super) fn metadata(app: &super::Shared, state: &mut App) {
    if state.playback.as_ref().is_some_and(|play| {
        play.preparation.index.is_some()
            && play.subtitle_awaiting_duration == Some(play.subtitle_load)
            && play.selected_subtitle.is_some()
            && !play.stream_failed
    }) && state.video().duration().is_finite()
        && state.video().duration() > 0.
    {
        retry(app, state);
        super::remember_external(state);
        super::refresh_tracks(state);
    }
}

pub(super) fn retry(app: &super::Shared, state: &mut App) {
    let Some(play) = &state.playback else { return };
    let (Some(key), Some((subtitle, body))) = (&play.subtitle_key, &play.selected_subtitle) else {
        return;
    };
    if play.preparation.index.is_none() {
        return;
    }
    let key = subtitle_cache_key(key, &subtitle.download);
    let parsed = ParsedSubtitles::parse(body);
    let current = play.current_timing();
    let Some(Selection {
        timing,
        profile,
        unmatched,
    }) = resolve(state, &key, body, &parsed, Some(current))
    else {
        return;
    };
    let saved_sections = sections(state, &key, timing.scope).to_vec();
    let play = state.playback.as_mut().unwrap();
    let previous = std::mem::replace(&mut play.subtitle_profile, profile.clone());
    let previous_sections = std::mem::replace(&mut play.subtitle_sections, saved_sections);
    play.subtitle_timing = timing.clock;
    if (previous != profile
        || current.clock != timing.clock
        || previous_sections != play.subtitle_sections)
        && !super::apply_parsed(state, Some(parsed))
    {
        let play = state.playback.as_mut().unwrap();
        play.subtitle_profile = previous;
        play.subtitle_sections = previous_sections;
        play.subtitle_timing = current.clock;
        return;
    }
    let play = state.playback.as_mut().unwrap();
    play.subtitle_scope = timing.scope;
    play.subtitle_awaiting_duration = None;
    play.sync_enabled = timing.auto;
    if let Some(profile) = profile {
        play.sync = None;
        if timing.auto {
            play.sync_notice = super::tr("Timing gecontroleerd").to_owned();
        }
        remember(state, key, profile);
    } else if unmatched && timing.auto && !play.manual_subtitle {
        super::recovery::when_ready(app, play);
    }
}
