use super::{
    Download, Shared, Subtitle, SubtitleLanguage, cached_subtitle, io, sidecar_subtitle, sources,
    speed, subtitle_cache_key, subtitle_request_active, subtitles,
};
use futures::future::{Either, select};

const RETRY_LIMIT_MS: i32 = 1200;

pub(super) struct Replacement {
    pub subtitle: Subtitle,
    pub key: String,
    pub body: String,
    pub parsed: subtitles::ParsedSubtitles,
    pub selection: speed::Selection,
    pub cached: bool,
}

pub(super) struct Recovery<'a> {
    pub app: &'a Shared,
    pub version: u64,
    pub request: u64,
    pub original: &'a Subtitle,
}

impl Recovery<'_> {
    fn active(&self) -> bool {
        subtitle_request_active(&self.app.borrow(), self.version, self.request)
    }

    pub async fn try_next(&self) -> Option<Replacement> {
        match select(Box::pin(self.verify()), Box::pin(io::delay(RETRY_LIMIT_MS))).await {
            Either::Left((result, _)) => result,
            _ => None,
        }
    }

    async fn verify(&self) -> Option<Replacement> {
        let target = SubtitleLanguage::ALL
            .into_iter()
            .find(|lang| lang.matches(self.original.language, self.original.cc))?;
        let (item, title, mut choices, os, subdl) = {
            let state = self.app.borrow();
            let play = state.playback.as_ref()?;
            (
                play.item.clone(),
                play.subtitle_key.clone()?,
                play.subtitle_results.clone(),
                state.settings.opensubtitles.clone(),
                state.settings.subdl.clone(),
            )
        };
        let fresh_lookup = choices.is_empty();
        choices.extend(item.sidecars.iter().filter_map(sidecar_subtitle));
        let alternative = |mut entries: Vec<Subtitle>| {
            entries.retain(|candidate| {
                candidate.download != self.original.download
                    && target.matches(candidate.language, candidate.cc)
                    && subtitles::automatic_match(&item, candidate)
            });
            subtitles::rank_versions(&item, &mut entries);
            entries.into_iter().next()
        };
        let mut next = alternative(choices);
        if next.is_none()
            && !subdl.is_empty()
            && (fresh_lookup || !matches!(self.original.download, Download::SubDl(_)))
        {
            next = sources::find_subdl_with_title_fallback(&item, &subdl, Some(target))
                .await
                .ok()
                .and_then(alternative);
        }
        if next.is_none()
            && self.active()
            && !os.is_empty()
            && (fresh_lookup || !matches!(self.original.download, Download::OpenSubtitles(_)))
        {
            next =
                sources::find_opensubtitles(&item, &os, sources::SubtitleLookup::Language(target))
                    .await
                    .ok()
                    .and_then(alternative);
        }
        let subtitle = next?;
        let key = subtitle_cache_key(&title, &subtitle.download);
        let cached = cached_subtitle(&key).await;
        if !self.active() {
            return None;
        }
        let hit = cached.is_some();
        let body = match cached {
            Some(data) => data,
            None => sources::subtitle_file(&subtitle, &os).await.ok()?,
        };
        io::after_frame().await;
        if !self.active() {
            return None;
        }
        let parsed = subtitles::ParsedSubtitles::parse(&body);
        let state = self.app.borrow();
        let timing = state.library.subtitle_timings.get(&key).copied();
        let selection = speed::resolve(&state, &key, &body, &parsed, timing)?;
        // Unverified alternatives must never displace the original, even on a successful download.
        if !selection.timing.auto || selection.profile.is_none() {
            return None;
        }
        Some(Replacement {
            subtitle,
            key,
            body,
            parsed,
            selection,
            cached: hit,
        })
    }
}

// Delayed metadata can arrive after the initial file was displayed. Keep it until a better match is ready.
pub(super) fn when_ready(app: &Shared, play: &mut super::Playback) {
    let Some((subtitle, _)) = &play.selected_subtitle else {
        return;
    };
    let original = subtitle.clone();
    let version = play.version;
    let request = play.subtitle_load;
    let attempt = play.stream_attempt;
    let owner = app.clone();
    play.preparation.spawn(async move {
        let recovery = Recovery {
            app: &owner,
            version,
            request,
            original: &original,
        };
        if !recovery.active() {
            return;
        }
        let Some(better) = recovery.try_next().await else {
            return;
        };
        if !super::preparation::wait_to_apply(&owner, version, request).await {
            return;
        }
        let key = better.key;
        let cache =
            (!better.cached && better.body.len() <= 512 * 1024).then(|| better.body.clone());
        {
            let mut state = owner.borrow_mut();
            let Some(play) = &state.playback else {
                return;
            };
            if !play.sync_enabled
                || play.manual_subtitle
                || play.stream_attempt != attempt
                || play.subtitle_profile.is_some()
                || !play
                    .selected_subtitle
                    .as_ref()
                    .is_some_and(|(selected, _)| selected == &original)
            {
                return;
            }
            let chosen = super::SelectedFile {
                subtitle: better.subtitle,
                body: better.body,
                parsed: Some(better.parsed),
                timing: Some(better.selection.timing),
                profile: better.selection.profile,
                sections: speed::sections(&state, &key, better.selection.timing.scope).to_vec(),
                awaiting_duration: false,
                manual: false,
                recovered: true,
            };
            if !chosen.apply(&mut state, Some(&key)) {
                return;
            }
        }
        if let Some(body) = cache {
            io::put(&key, &body).await;
        }
    });
}
