mod backup;
mod channel_hold;
mod discovery;
mod editions;
mod episode_cache;
mod evening;
mod home;
mod i18n;
mod io;
mod kids;
mod live;
mod live_preview;
mod monitor;
mod phone;
mod picker;
mod playback_report;
mod player;
mod poster;
mod profiles;
mod replica;
mod search_keyboard;
mod sidebar;
mod sources;
mod storage;
mod timing;
mod tmdb;
mod ui;
mod vault;
mod vod;

use self::i18n::{message, tr};
use crate::{
    catalog::{self, BrowseFilter, Catalog, Genre, Item, Kind, Source},
    guide::Programme,
    movie_discovery::RatingOrder,
    series::SeriesProgress,
    stable_hash::StableHasher,
    subtitles::Subtitle,
    watch_profile::{Viewers, WatchProfile},
};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    future::Future,
    hash::Hasher,
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    CustomEvent, Document, Element, Event, HtmlElement, HtmlInputElement, HtmlVideoElement,
    KeyboardEvent,
};

type Shared = Rc<RefCell<App>>;
const PAGE_SIZE: usize = 24;
const TV_VOD_PAGE_SIZE: usize = 12;

fn vod_page_size() -> usize {
    if timing::native_webos() {
        TV_VOD_PAGE_SIZE
    } else {
        PAGE_SIZE
    }
}

const CONFIG_KEY: &str = "iptv-rs.settings";
const LIBRARY_KEY: &str = "iptv-rs.library";

fn default_true() -> bool {
    true
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
struct Settings {
    source: Source,
    active_source: Option<u64>,
    next_source_id: u64,
    sources: Vec<SourceProfile>,
    preferred: bool,
    #[serde(default = "default_true")]
    english_vod: bool,
    show_sports: bool,
    alternate_audio: bool,
    subtitle_size: player::SubtitleSize,
    kids_subtitle_size: player::SubtitleSize,
    watch_profile: WatchProfile,
    #[serde(default = "Viewers::legacy")]
    viewers: Viewers,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    watch_subtitle_sizes: HashMap<WatchProfile, player::SubtitleSize>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    watch_genres: HashMap<WatchProfile, BTreeSet<Genre>>,
    opensubtitles: String,
    subdl: String,
    playback_webhook: String,
    tmdb_token: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            source: Source::default(),
            active_source: None,
            next_source_id: 0,
            sources: Vec::new(),
            preferred: false,
            english_vod: true,
            show_sports: false,
            alternate_audio: false,
            subtitle_size: player::SubtitleSize::default(),
            kids_subtitle_size: player::SubtitleSize::default(),
            watch_profile: WatchProfile::default(),
            viewers: Viewers::default(),
            watch_subtitle_sizes: HashMap::new(),
            watch_genres: HashMap::new(),
            opensubtitles: String::new(),
            subdl: String::new(),
            playback_webhook: String::new(),
            tmdb_token: String::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct SourceProfile {
    id: u64,
    name: String,
    source: Source,
    #[serde(default)]
    library_id: String,
}

impl SourceProfile {
    fn new(id: u64, name: String, source: Source) -> Self {
        Self {
            id,
            name,
            library_id: App::source_fingerprint(&source),
            source,
        }
    }

    fn same_account(&self, source: &Source) -> bool {
        self.source.server == source.server
            && self.source.username == source.username
            && self.source.playlist == source.playlist
    }
}

impl Settings {
    fn migrate_sources(&mut self) {
        if self.sources.is_empty() && self.source.configured() {
            self.active_source = Some(1);
            self.sources.push(SourceProfile::new(
                1,
                tr("Tv-bron").into(),
                self.source.clone(),
            ));
        }
        // Keep the old namespace intact, including per-viewer and Kids data.
        for profile in &mut self.sources {
            if profile.library_id.is_empty() {
                profile.library_id = App::source_fingerprint(&profile.source);
            }
        }
    }

    fn library_id(&self) -> String {
        self.active_profile()
            .filter(|profile| profile.same_account(&self.source) && !profile.library_id.is_empty())
            .map(|profile| profile.library_id.clone())
            .unwrap_or_else(|| App::source_fingerprint(&self.source))
    }

    fn active_profile(&self) -> Option<&SourceProfile> {
        self.sources
            .iter()
            .find(|profile| Some(profile.id) == self.active_source)
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Library {
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    sync_edits: HashMap<String, i64>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    playback_preferences: HashMap<String, player::continuity::Preferences>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    subtitle_cooldown: HashMap<String, i64>,
    favorites: HashMap<String, Item>,
    #[serde(skip_serializing_if = "HashSet::is_empty")]
    hidden_resume: HashSet<String>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    follows: HashMap<String, discovery::Follow>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    shared_matches: HashMap<String, Vec<Item>>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    progress_changes: HashMap<String, i64>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    opinions: HashMap<String, Vec<crate::movie_discovery::evening::Opinion>>,
    positions: HashMap<String, f64>,
    recent: HashMap<String, Item>,
    series: HashMap<String, SeriesProgress>,
    #[serde(skip_serializing_if = "HashSet::is_empty")]
    watched: HashSet<String>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    movie_seeds: HashMap<String, Vec<Item>>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    watching: HashMap<String, WatchDetails>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    online_matches: Vec<crate::movie_discovery::RelatedTitles>,
    #[serde(
        rename = "episode_subtitles",
        skip_serializing_if = "HashMap::is_empty"
    )]
    subtitle_choices: HashMap<String, player::SavedSubtitle>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    audio_choices: HashMap<String, player::audio::Choice>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    subtitle_timings: HashMap<String, player::SubtitleTiming>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    subtitle_sections: HashMap<String, Vec<crate::sync::TimingSection>>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    subtitle_profiles: HashMap<String, Vec<crate::subtitles::SubtitleProfile>>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    channels: HashMap<String, live::tools::Prefs>,
    last_channel: HashMap<u64, String>,
    #[serde(rename = "last_radio", skip_serializing_if = "Option::is_none")]
    legacy_radio: Option<Item>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    radio_history: HashMap<String, live::RadioHistory>,
    groups: HashMap<u64, catalog::LiveGroups>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    recent_searches: Vec<String>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    searches_by_view: HashMap<String, Vec<String>>,
}

impl Library {
    fn restore_finished_episodes(&mut self) {
        for (series_key, progress) in &self.series {
            if progress.finished
                && !progress.episode_id.is_empty()
                && let Some((source, _)) = series_key.split_once(':')
            {
                self.watched
                    .insert(format!("{source}:Episode:{}", progress.episode_id));
            }
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct WatchDetails {
    updated: i64,
    duration: f64,
    has_next: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    new_episode: Option<(u32, u32)>,
    #[serde(skip_serializing_if = "discovery::unset")]
    next_episode_check: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    Live,
    Guide,
    Radio,
    Movies,
    Series,
    Library,
    Settings,
}

impl View {
    const ALL: [Self; 6] = [
        Self::Live,
        Self::Radio,
        Self::Movies,
        Self::Series,
        Self::Library,
        Self::Settings,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Live => tr("Live"),
            Self::Guide => tr("Gids"),
            Self::Radio => tr("Radio"),
            Self::Movies => tr("Films"),
            Self::Series => tr("Series"),
            Self::Library => tr("Mijn lijst"),
            Self::Settings => tr("Instellingen"),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Guide => "guide",
            Self::Radio => "radio",
            Self::Movies => "movies",
            Self::Series => "series",
            Self::Library => "library",
            Self::Settings => "settings",
        }
    }

    fn kind(self) -> Option<Kind> {
        match self {
            Self::Live | Self::Guide => Some(Kind::Live),
            Self::Radio => Some(Kind::Radio),
            Self::Movies => Some(Kind::Movie),
            Self::Series => Some(Kind::Series),
            _ => None,
        }
    }
}

struct Detail {
    extra: Option<ui::Explore>,
    approval: Option<crate::audience::Approval>,
    item: Item,
    origin_page: usize,
    origin_rail: Option<ui::rails::Position>,
    resume_from_shelf: bool,
    resume_pending: bool,
    episodes: Vec<Item>,
    season_overviews: HashMap<u32, String>,
    season: Option<u32>,
    loading: bool,
    error: Option<String>,
    version: u64,
    suggested_titles: Vec<String>,
    online_titles: Vec<crate::movie_discovery::OnlineTitle>,
    previous_detail: Option<Box<Detail>>,
    evening_origin: Option<Box<evening::Origin>>,
    search_origin: Option<search_keyboard::DetailOrigin>,
    discovery_origin: Option<&'static str>,
}

struct Playback {
    transition: player::continuity::Transition,
    item: Item,
    version: u64,
    alternate_url: Option<url::Url>,
    early_retry_url: Option<url::Url>,
    live_route: Option<player::LiveRoute>,
    stream_attempt: u64,
    stream_failed: bool,
    stream_health: Option<player::StreamHealth>,
    vod_health: Option<player::VodHealth>,
    archive: Option<player::ArchivePlayback>,
    last_save_attempt: f64,
    movie_credits: player::MovieCredits,
    resume: Option<player::ResumePlayback>,
    manual_seek: Option<player::seek::Pending>,
    caption_clock: Option<player::caption_clock::Clock>,
    previous_episode_key: Option<String>,
    series: Option<Item>,
    started: bool,
    completed: bool,
    selected_subtitle: Option<(Subtitle, String)>,
    tracks_url: Option<String>,
    subtitle_timing: crate::sync::Timing,
    subtitle_scope: Option<[u8; 16]>,
    subtitle_awaiting_duration: Option<u64>,
    subtitle_sections: Vec<crate::sync::TimingSection>,
    subtitle_profile: Option<crate::subtitles::SubtitleProfile>,
    subtitle_profile_checked: bool,
    subtitle_key: Option<String>,
    subtitle_choice: Option<player::SavedSubtitle>,
    subtitle_restore_key: Option<String>,
    initial_subtitles_pending: bool,
    preparation: player::preparation::Preparation,
    opening: Option<player::opening::Opening>,
    subtitle_load: u64,
    subtitle_results: Vec<Subtitle>,
    subtitle_search: u64,
    subtitle_browse: player::SubtitleBrowse,
    subtitle_language: Option<crate::subtitles::SubtitleLanguage>,
    subtitle_origin: Option<crate::subtitles::SubtitleLanguage>,
    subtitle_notice: String,
    manual_subtitle: bool,
    panel: bool,
    audio: player::audio::Audio,
    controls_until: i64,
    sync_enabled: bool,
    sync_ready_since: Option<i64>,
    sync_attempted: bool,
    sync: Option<timing::AudioSync>,
    sync_notice: String,
    awaiting_cross_origin: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum BrowseCollection {
    All,
    SeasonalNew,
    SeasonalClassics,
    Seasonal(crate::movie_discovery::SeasonalTheme),
    Rated(RatingOrder),
    Latest,
    Category(String),
}

impl BrowseCollection {
    pub(super) fn parse(value: &str) -> Option<Self> {
        if let Some(category) = value.strip_prefix("cat:") {
            return (!category.is_empty()).then(|| Self::Category(category.to_owned()));
        }
        match value {
            "all" => Some(Self::All),
            "seasonal-new" => Some(Self::SeasonalNew),
            "seasonal-classics" => Some(Self::SeasonalClassics),
            "seasonal" => Some(Self::Seasonal(discovery::current_season())),
            "top-rated" => Some(Self::Rated(RatingOrder::Score)),
            "latest" => Some(Self::Latest),
            _ => None,
        }
    }
}

struct App {
    document: Document,
    settings: Settings,
    library: Library,
    storage: storage::State,
    editions: editions::State,
    monitor: monitor::Monitor,
    home: home::Home,
    sync: replica::Sync,
    live_routes: crate::live_routes::Routes,
    live_feeds: crate::live_feeds::Feeds,
    source_key: String,
    adding_source: bool,
    setup_m3u: bool,
    phone: Option<phone::Session>,
    evening: Option<evening::Panel>,
    family: kids::Family,
    viewer_screen: Option<profiles::Screen>,
    settings_from_startup: bool,
    editing_group: String,
    view: View,
    library_section: ui::LibrarySection,
    model: HashMap<Kind, Catalog>,
    rails: RefCell<ui::rails::Rails>,
    recommendations: RefCell<HashMap<(WatchProfile, Kind), discovery::Recommendations>>,
    taste_draft: Option<picker::TasteDraft>,
    series_check: Option<discovery::SeriesCheck>,
    weekly: HashMap<Kind, discovery::Weekly>,
    public_radio: Catalog,
    catalog_previews: HashMap<Kind, Catalog>,
    live_preview: live_preview::Cache,
    vod_partial: HashMap<Kind, Catalog>,
    pending: HashSet<Kind>,
    vod_jobs: HashMap<Kind, futures::future::AbortHandle>,
    vod_preview_waiters: HashMap<Kind, futures::channel::oneshot::Sender<()>>,
    failures: HashMap<Kind, String>,
    source_refresh: SourceRefresh,
    query: String,
    global_search: Option<search_keyboard::GlobalSearch>,
    keyboard_visible: Cell<bool>,
    catalog_filter: BrowseFilter<String>,
    collection: Option<BrowseCollection>,
    page: usize,
    detail: Option<Detail>,
    playback: Option<Playback>,
    live_preload: Option<player::LivePreload>,
    live_list_focus: RefCell<ui::LiveListFocus>,
    sidebar_origin: RefCell<Option<(String, String)>>,
    playlist_header: Option<sources::PlaylistHeader>,
    playlist_update_after: i64,
    guide: Option<HashMap<String, Vec<Programme>>>,
    live_programmes: HashMap<String, (i64, Vec<Programme>)>,
    live_programmes_pending: Option<(ProgrammeScope, futures::future::AbortHandle)>,
    guide_pending: bool,
    guide_error: Option<String>,
    channel_panel: Option<live::tools::Panel>,
    live_guide: live::State,
    last_live: Option<Item>,
    previous_live: Option<Item>,
    revision: u64,
    sequence: u64,
}

#[derive(Default)]
enum SourceRefresh {
    #[default]
    Idle,
    Loading {
        remaining: HashSet<Kind>,
        error: Option<String>,
    },
    Finished(Result<(), String>),
}

impl App {
    fn element(&self, id: &str) -> Element {
        self.document.get_element_by_id(id).expect("app element")
    }

    fn video(&self) -> HtmlVideoElement {
        self.element("video").unchecked_into()
    }

    fn language_filter(&self, kind: Kind) -> catalog::LanguageFilter {
        match kind {
            Kind::Movie | Kind::Series => {
                if !self.family.locked && self.settings.english_vod {
                    catalog::LanguageFilter::English
                } else {
                    catalog::LanguageFilter::All
                }
            }
            Kind::Live | Kind::Radio | Kind::Episode => catalog::LanguageFilter::All,
        }
    }

    fn browse_page_size(&self) -> usize {
        if self.detail.is_none() && matches!(self.view, View::Movies | View::Series) {
            vod_page_size()
        } else {
            PAGE_SIZE
        }
    }

    fn search_page(&self, kind: Kind, id: &str) -> Option<usize> {
        let catalog = self.browse_catalog(kind)?;
        let lang = self.language_filter(kind);
        if self.query.trim().is_empty() {
            return catalog
                .browse_position_for(self.catalog_filter.borrowed(), lang, id)
                .map(|position| position / self.browse_page_size());
        }
        let (hits, _) = catalog.search_filtered_language(
            &self.query,
            self.catalog_filter.borrowed(),
            lang,
            usize::MAX,
        );
        hits.iter()
            .position(|&index| catalog.items[index].id == id)
            .map(|position| position / self.browse_page_size())
    }

    fn browse_catalog(&self, kind: Kind) -> Option<&Catalog> {
        self.model
            .get(&kind)
            .or_else(|| (kind == Kind::Radio).then_some(&self.public_radio))
    }

    fn ranked_collection(&self) -> bool {
        matches!(
            self.collection,
            Some(BrowseCollection::Latest | BrowseCollection::Rated(_))
        )
    }

    fn sync_browse_filter(&mut self, kind: Kind) {
        if self.view.kind() != Some(kind) {
            return;
        }
        if !self.catalog_filter.is_all()
            && picker::Choice::for_filter(self, kind)
                .browse(self, kind)
                .is_none_or(|options| !options.selections.contains(&self.catalog_filter.borrowed()))
        {
            self.catalog_filter = BrowseFilter::All;
            self.page = 0;
        }
        if self.page > 0
            && let Some(catalog) = self.browse_catalog(kind)
        {
            let (_, count) = catalog.search_filtered_language(
                &self.query,
                self.catalog_filter.borrowed(),
                self.language_filter(kind),
                0,
            );
            self.page = self
                .page
                .min(count.saturating_sub(1) / self.browse_page_size());
        }
    }

    fn recent_radio_page(&self) -> Option<usize> {
        if self.view != View::Radio
            || !self.query.trim().is_empty()
            || !self.catalog_filter.is_all()
        {
            return None;
        }
        self.search_page(Kind::Radio, self.last_station()?)
    }

    fn reveal_station(&mut self, item: &Item) {
        if !matches!(self.view, View::Live | View::Radio) || self.view.kind() != Some(item.kind) {
            return;
        }
        if let Some(page) = self.search_page(item.kind, &item.id) {
            self.page = page;
        } else if (!self.query.is_empty() || !self.catalog_filter.is_all())
            && let Some(position) = self.browse_catalog(item.kind).and_then(|catalog| {
                catalog.browse_position_for(
                    BrowseFilter::All,
                    self.language_filter(item.kind),
                    &item.id,
                )
            })
        {
            // A previous station or a guide selection can be outside the current results.
            self.catalog_filter = BrowseFilter::All;
            self.query.clear();
            self.element("search")
                .unchecked_into::<HtmlInputElement>()
                .set_value("");
            self.page = position / self.browse_page_size();
        }
    }

    fn restore_catalog_page_for_focus(&mut self, kind: Kind) {
        if self.collection.is_none()
            && self.view.kind() == Some(kind)
            && self.detail.is_none()
            && let Some(active) = self.document.active_element()
            && let Some((command, key)) = ui::focus_identity(&active)
            && command == "item"
            && let Some((_, id)) = key.split_once(':')
            && let Some(page) = self.search_page(kind, id)
        {
            self.page = page;
        }
    }

    fn next_sequence(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }

    fn library_key(&self, item: &Item) -> String {
        self.library_key_for(&item.key())
    }

    fn watch_source(&self) -> std::borrow::Cow<'_, str> {
        if self.family.locked {
            return format!("kids-{}", self.source_key).into();
        }
        self.settings.watch_profile.source(&self.source_key)
    }

    fn invalidate_watch_recommendations(&mut self) {
        let current = self.settings.watch_profile;
        self.recommendations
            .get_mut()
            .retain(|(profile, _), _| *profile != current);
    }

    fn library_key_for(&self, key: &str) -> String {
        if key.starts_with("Live:") || key.starts_with("Radio:") {
            format!("{}:{key}", self.source_key)
        } else {
            format!("{}:{key}", self.watch_source())
        }
    }

    fn can_change_watch_profile(&self) -> bool {
        matches!(self.view, View::Movies | View::Series)
            && self.detail.is_none()
            && self.playback.is_none()
            && self.settings.source.configured()
    }

    fn save_watch_genres(&mut self, genres: BTreeSet<Genre>) -> bool {
        let profile = self.settings.watch_profile;
        let mut settings = self.settings.clone();
        settings.watch_genres.insert(profile, genres);
        if !io::save_private(CONFIG_KEY, &settings) {
            return false;
        }
        self.settings = settings;
        self.rails.get_mut().reset_categories();
        self.invalidate_watch_recommendations();
        true
    }

    fn position(&self, item: &Item) -> f64 {
        self.library
            .positions
            .get(&self.library_key(item))
            .copied()
            .unwrap_or(0.)
    }

    fn is_watched(&self, item: &Item) -> bool {
        matches!(item.kind, Kind::Movie | Kind::Episode)
            && self.library.watched.contains(&self.library_key(item))
    }

    fn series_progress(&self, series: &Item) -> Option<&SeriesProgress> {
        self.library.series.get(&self.library_key(series))
    }

    fn saved_episode_position(&self, progress: &SeriesProgress) -> f64 {
        self.library
            .positions
            .get(&format!(
                "{}:Episode:{}",
                self.watch_source(),
                progress.episode_id
            ))
            .copied()
            .unwrap_or_default()
    }

    fn series_target<'a>(&self, series: &Item, episodes: &'a [Item]) -> Option<(&'a Item, bool)> {
        if series.kind != Kind::Series {
            return None;
        }
        if let Some(progress) = self.series_progress(series) {
            return progress
                .target(episodes)
                .map(|episode| (episode, progress.finished));
        }
        episodes
            .iter()
            .rev()
            .find(|episode| self.position(episode) > 0.)
            .map(|episode| (episode, false))
    }

    fn align_series_page(&mut self) {
        let Some(detail) = &self.detail else { return };
        let Some((target, _)) = self.series_target(&detail.item, &detail.episodes) else {
            return;
        };
        let season = target.season;
        let index = detail
            .episodes
            .iter()
            .filter(|item| item.season == season)
            .position(|item| item.id == target.id)
            .unwrap_or_default();
        self.page = index / PAGE_SIZE;
        if let Some(detail) = &mut self.detail {
            detail.season = Some(season);
        }
    }

    fn previous_episode_key(&self, detail: &Detail, episode: &Item) -> Option<String> {
        if let Some(progress) = self.series_progress(&detail.item)
            && !progress.finished
            && progress.episode_id != episode.id
            && progress
                .target(&detail.episodes)
                .is_some_and(|target| target.id == episode.id)
        {
            return Some(format!(
                "{}:Episode:{}",
                self.watch_source(),
                progress.episode_id
            ));
        }
        None
    }

    fn episode_position(&self, detail: &Detail, episode: &Item) -> f64 {
        self.previous_episode_key(detail, episode)
            .and_then(|key| self.library.positions.get(&key).copied())
            .unwrap_or_else(|| self.position(episode))
    }

    fn note(&self, message: &str) {
        self.element("notice").set_text_content(Some(message));
    }

    fn source_catalog_kinds(&self) -> &'static [Kind] {
        if self.settings.source.server.trim().is_empty() {
            &[Kind::Live]
        } else {
            &[Kind::Live, Kind::Movie, Kind::Series]
        }
    }

    fn supports_view(&self, view: View) -> bool {
        !matches!(view, View::Movies | View::Series)
            || self.source_catalog_kinds().contains(&Kind::Movie)
    }

    fn source_refresh_busy(&self) -> bool {
        matches!(self.source_refresh, SourceRefresh::Loading { .. })
            || self
                .source_catalog_kinds()
                .iter()
                .any(|kind| self.pending.contains(kind))
    }

    fn catalog_loading(&self, kind: Kind) -> bool {
        let kind = if kind == Kind::Radio {
            Kind::Live
        } else {
            kind
        };
        self.pending.contains(&kind)
            || (matches!(self.source_refresh, SourceRefresh::Loading { .. })
                && self.source_catalog_kinds().contains(&kind))
    }

    fn finish_source_refresh<T>(&mut self, kind: Kind, result: &Result<T, String>) {
        if let SourceRefresh::Loading { remaining, error } = &mut self.source_refresh
            && remaining.remove(&kind)
            && error.is_none()
        {
            *error = result.as_ref().err().cloned();
        }
    }

    fn catalog_key(&self, kind: Kind) -> String {
        let key = Self::source_fingerprint(&self.settings.source);
        if kind == Kind::Live {
            format!("{key}:Live:groups-v3")
        } else {
            format!("{key}:{kind:?}")
        }
    }

    fn live_groups(&self) -> Option<&catalog::LiveGroups> {
        self.library.groups.get(&self.settings.active_source?)
    }

    fn source_fingerprint(source: &Source) -> String {
        let mut hash = StableHasher::new();
        for field in [
            &source.server,
            &source.username,
            &source.password,
            &source.playlist,
            &source.guide,
        ] {
            hash.write_text(field);
        }
        format!("{:016x}", hash.finish())
    }
}

fn public_radio_catalog() -> Catalog {
    let stations = [
        ("radio1", "NPO Radio 1"),
        ("radio2", "NPO Radio 2"),
        ("3fm", "NPO 3FM"),
        ("radio4", "NPO Klassiek"),
        ("radio5", "NPO Radio 5"),
        ("funx", "NPO FunX"),
    ];
    Catalog::new(
        stations
            .into_iter()
            .map(|(id, title)| Item {
                id: format!("npo-{id}"),
                kind: Kind::Radio,
                title: title.to_owned(),
                category: "NPO".to_owned(),
                stream: format!("https://icecast.omroep.nl/{id}-bb-mp3"),
                ..Item::default()
            })
            .collect(),
    )
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    let document = web_sys::window()
        .and_then(|window| window.document())
        .ok_or(tr("Document ontbreekt"))?;
    i18n::initialize(&document);
    spawn_local(async move {
        let loaded = async {
            vault::initialize().await?;
            let settings = vault::load(CONFIG_KEY).ok()?.unwrap_or_default();
            let library = vault::load(LIBRARY_KEY).map(Option::unwrap_or_default);
            io::remove("iptv-rs.poster-order");
            Some((settings, library))
        };
        if let Some((settings, library)) = loaded.await
            && boot(document.clone(), settings, library).is_ok()
        {
            return;
        }
        if let Some(initial) = document.get_element_by_id("initial") {
            let _ = initial.set_attribute("data-error", "");
        }
        if let Some(message) = document.get_element_by_id("initial-message") {
            message.set_text_content(Some(tr("SIERUS kon de beveiligde opslag niet openen.")));
        }
    });
    Ok(())
}

fn boot(
    document: Document,
    mut settings: Settings,
    library: Result<Library, ()>,
) -> Result<(), JsValue> {
    let recovery = library.is_err();
    let mut library = library.unwrap_or_default();
    settings.migrate_sources();
    settings
        .watch_subtitle_sizes
        .entry(WatchProfile::Together)
        .or_insert(settings.subtitle_size);
    let view = if !recovery && settings.source.configured() {
        View::Live
    } else {
        View::Settings
    };
    let source_key = settings.library_id();
    let migrate_radio = library.legacy_radio.is_some();
    if let Some(last) = library.legacy_radio.take()
        && last.kind == Kind::Radio
        && !last.id.is_empty()
    {
        library
            .radio_history
            .entry(source_key.clone())
            .or_insert_with(|| live::RadioHistory::from(last.id));
    }
    library.restore_finished_episodes();
    let migrate_searches = settings.source.configured() && !library.recent_searches.is_empty();
    if migrate_searches {
        // Old searches have no category or profile. Keep them in the shared library.
        library.searches_by_view.insert(
            format!("{source_key}:{}", View::Library.id()),
            std::mem::take(&mut library.recent_searches),
        );
    }
    if migrate_radio || migrate_searches {
        io::save_private(LIBRARY_KEY, &library);
    }
    let app = Rc::new(RefCell::new(App {
        document: document.clone(),
        settings,
        library,
        storage: storage::State::new(recovery),
        editions: editions::State::default(),
        monitor: monitor::Monitor::default(),
        home: home::Home::load(),
        sync: replica::Sync::load(),
        live_routes: vault::load(player::LIVE_ROUTES_KEY)
            .ok()
            .flatten()
            .unwrap_or_default(),
        live_feeds: vault::load(player::LIVE_FEEDS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default(),
        source_key,
        adding_source: false,
        setup_m3u: false,
        phone: None,
        evening: None,
        family: kids::Family::load()?,
        viewer_screen: None,
        settings_from_startup: false,
        editing_group: String::new(),
        view,
        library_section: ui::LibrarySection::default(),
        model: HashMap::new(),
        rails: RefCell::default(),
        recommendations: RefCell::default(),
        taste_draft: None,
        series_check: None,
        weekly: HashMap::new(),
        public_radio: public_radio_catalog(),
        catalog_previews: HashMap::new(),
        live_preview: live_preview::Cache::default(),
        vod_partial: HashMap::new(),
        pending: HashSet::new(),
        vod_jobs: HashMap::new(),
        vod_preview_waiters: HashMap::new(),
        failures: HashMap::new(),
        source_refresh: SourceRefresh::default(),
        query: String::new(),
        global_search: None,
        keyboard_visible: Cell::new(false),
        catalog_filter: BrowseFilter::All,
        collection: None,
        page: 0,
        detail: None,
        playback: None,
        live_preload: None,
        live_list_focus: RefCell::default(),
        sidebar_origin: RefCell::default(),
        playlist_header: None,
        playlist_update_after: 0,
        guide: None,
        live_programmes: HashMap::new(),
        live_programmes_pending: None,
        guide_pending: false,
        guide_error: None,
        channel_panel: None,
        live_guide: live::State::default(),
        last_live: None,
        previous_live: None,
        revision: 0,
        sequence: 0,
    }));
    app.borrow_mut().storage.owner = Rc::downgrade(&app);
    wire(&app)?;
    if !recovery {
        search_keyboard::build(&app.borrow());
        sidebar::wire(&app)?;
        player::wire(&app)?;
    }
    document
        .document_element()
        .ok_or(tr("Pagina ontbreekt"))?
        .set_attribute("data-ready", "true")?;
    profiles::open(&app, profiles::Origin::Startup);
    if !recovery {
        editions::restore(&app);
        live::tools::reminders(&app);
    }
    Ok(())
}

fn on(
    target: &web_sys::EventTarget,
    event: &str,
    handler: impl FnMut(Event) + 'static,
) -> Result<(), JsValue> {
    let callback = Closure::<dyn FnMut(Event)>::new(handler);
    target.add_event_listener_with_callback(event, callback.as_ref().unchecked_ref())?;
    callback.forget();
    Ok(())
}

fn channel_key(code: u32, key: &str) -> Option<&'static str> {
    match code {
        33 | 427 => Some("ChannelUp"),
        34 | 428 => Some("ChannelDown"),
        _ => match key {
            "PageUp" | "ChannelUp" => Some("ChannelUp"),
            "PageDown" | "ChannelDown" => Some("ChannelDown"),
            _ => None,
        },
    }
}

fn wire(app: &Shared) -> Result<(), JsValue> {
    let document = app.borrow().document.clone();
    let visible_app = app.clone();
    on(&document, "visibilitychange", move |_| {
        {
            let state = visible_app.borrow();
            if state.playback.is_none() {
                poster::visibility(&state.element("content"), state.document.hidden());
            }
        }
        if visible_app.borrow().document.hidden() && visible_app.borrow().phone.is_some() {
            phone::close(&visible_app);
        }
        if visible_app.borrow().document.hidden() {
            evening::close(&visible_app);
            home::flush(&mut visible_app.borrow_mut());
            kids::lock(&visible_app.borrow());
        }
    })?;
    let picker_app = app.clone();
    on(
        &app.borrow().element("catalog-picker-options"),
        "wheel",
        move |event| {
            if let Some(event) = event.dyn_ref::<web_sys::WheelEvent>() {
                picker::scroll(&picker_app.borrow(), event);
            }
        },
    )?;
    let slid = ui::rails::wire(app, &document)?;
    let click_app = app.clone();
    on(&document, "click", move |event| {
        let Some(target) = event
            .target()
            .and_then(|value| value.dyn_into::<Element>().ok())
        else {
            return;
        };
        if slid.replace(false)
            && event
                .dyn_ref::<web_sys::MouseEvent>()
                .is_some_and(|click| click.detail() > 0)
        {
            event.prevent_default();
            return;
        }
        if click_app.borrow().family.entering() {
            kids::pin_click(&click_app, &target);
            return;
        }
        if click_app.borrow().viewer_screen.is_some() {
            profiles::click(&click_app, &target);
            return;
        }
        if click_app.borrow().channel_panel.is_some() {
            live::tools::click(&click_app, &target);
            return;
        }
        if click_app.borrow().evening.is_some() {
            evening::click(&click_app, &target);
            return;
        }
        if click_app.borrow().phone.is_some()
            && target.closest("#phone-dialog").ok().flatten().is_none()
        {
            return;
        }
        let picker_open = picker::is_open(&click_app.borrow());
        if picker_open {
            if target.id() == "catalog-picker" {
                picker::close(&click_app);
                return;
            }
            if !picker::owns(&click_app.borrow(), &target) {
                return;
            }
        }
        let Ok(Some(button)) = target.closest("[data-cmd]") else {
            return;
        };
        let command = button.get_attribute("data-cmd").unwrap_or_default();
        let value = button.get_attribute("data-value").unwrap_or_default();
        if button
            .matches(".poster-rail > .poster-card")
            .unwrap_or(false)
        {
            focus(&click_app.borrow().document, &button);
        }
        dispatch(&click_app, &command, &value);
    })?;
    let selected = app.clone();
    let mut preview = episode_cache::Preview::default();
    on(&document, "focusin", move |event| {
        let Some(button) = event.target().and_then(|e| e.dyn_into::<Element>().ok()) else {
            return;
        };
        ui::finish_episode_rows(&selected, &button);
        preview.select(&selected, &button);
        if button.get_attribute("data-cmd").as_deref() == Some("episode") {
            let app = selected.clone();
            spawn_local(async move { editions::queue(&app, button.get_attribute("data-value")) });
        }
    })?;
    let input_app = app.clone();
    on(&document, "input", move |event| {
        let Some(input) = event
            .target()
            .and_then(|target| target.dyn_into::<HtmlInputElement>().ok())
        else {
            return;
        };
        if input.id() == "search" {
            set_search(&input_app, input.value());
        }
        if input.id() == "live-guide-search" {
            live::set_query(&input_app, input.value());
        }
    })?;
    let search = app
        .borrow()
        .element("search")
        .unchecked_into::<HtmlInputElement>();
    let change_app = app.clone();
    on(&search, "change", move |event| {
        if let Some(input) = event
            .target()
            .and_then(|target| target.dyn_into::<HtmlInputElement>().ok())
        {
            set_search(&change_app, input.value());
        }
    })?;
    let keyboard_app = app.clone();
    on(&document, "keyboardStateChange", move |event| {
        if let Ok(event) = event.dyn_into::<CustomEvent>()
            && let Ok(value) =
                js_sys::Reflect::get(&event.detail(), &JsValue::from_str("visibility"))
            && let Some(visible) = value.as_bool()
        {
            keyboard_app.borrow().keyboard_visible.set(visible);
        }
    })?;
    // A stationary Magic Remote can keep :hover after the viewer switches to the D-pad.
    let title_pointer = {
        let pointer = Rc::new(Cell::new(false));
        let content = app.borrow().element("content");
        move |enabled| {
            let previous = pointer.replace(enabled);
            if previous != enabled {
                let _ = if enabled {
                    content.set_attribute("data-title-pointer", "")
                } else {
                    content.remove_attribute("data-title-pointer")
                };
            }
            previous
        }
    };
    let mouse = title_pointer.clone();
    let pointer_app = app.clone();
    on(&document, "mousemove", move |event| {
        mouse(true);
        ui::track_live_list_focus(&pointer_app, &event, true);
    })?;
    let focus_app = app.clone();
    on(&document, "focusin", move |event| {
        ui::track_live_list_focus(&focus_app, &event, false);
    })?;
    let cursor = title_pointer.clone();
    let cursor_app = app.clone();
    on(&document, "cursorStateChange", move |event| {
        if let Ok(event) = event.dyn_into::<CustomEvent>()
            && js_sys::Reflect::get(&event.detail(), &JsValue::from_str("visibility"))
                .ok()
                .and_then(|value| value.as_bool())
                == Some(false)
        {
            cursor(false);
            ui::focus_pointed_live_row(&cursor_app);
        }
    })?;
    let key_app = app.clone();
    let mut back_started_in_player = false;
    let release_hold = channel_hold::Hold::default();
    let blur_hold = release_hold.clone();
    let press_hold = release_hold.clone();
    let keys = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
        let Ok(event) = event.dyn_into::<KeyboardEvent>() else {
            return;
        };
        let using_pointer = title_pointer(false);
        if event.key_code() == 1537 {
            ui::focus_pointed_live_row(&key_app);
            return;
        }
        let reported_key = event.key();
        let key = match event.key_code() {
            13 => "Enter",
            19 => "MediaPause",
            412 => "MediaRewind",
            413 => "MediaStop",
            415 => "MediaPlay",
            417 => "MediaFastForward",
            10252 => "MediaPlayPause",
            37 => "ArrowLeft",
            38 => "ArrowUp",
            39 => "ArrowRight",
            40 => "ArrowDown",
            48 | 96 => "0",
            49 | 97 => "1",
            50 | 98 => "2",
            51 | 99 => "3",
            52 | 100 => "4",
            53 | 101 => "5",
            54 | 102 => "6",
            55 | 103 => "7",
            56 | 104 => "8",
            57 | 105 => "9",
            _ => match reported_key.as_str() {
                "Left" => "ArrowLeft",
                "Up" => "ArrowUp",
                "Right" => "ArrowRight",
                "Down" => "ArrowDown",
                _ => channel_key(event.key_code(), &reported_key).unwrap_or(&reported_key),
            },
        };
        let canceled_tune = live::interrupt_tuning(&mut key_app.borrow_mut(), key);
        let target = event
            .target()
            .and_then(|element| element.dyn_into::<Element>().ok());
        let target_id = target.as_ref().map(Element::id).unwrap_or_default();
        let remote_back = matches!(event.key_code(), 461 | 10009);
        let back_key = key == "Escape" || remote_back;
        if press_hold.down(&key_app, key, event.repeat(), target.as_ref()) {
            event.prevent_default();
            return;
        }
        // A held OK must not activate the next screen's initial selection.
        if key == "Enter"
            && event.repeat()
            && target.as_ref().is_some_and(|el| el.tag_name() == "BUTTON")
        {
            event.prevent_default();
            return;
        }
        if key_app.borrow().family.entering() {
            event.prevent_default();
            event.stop_propagation();
            if !event.repeat() {
                kids::pin_key(&key_app, key, back_key, event.shift_key());
            }
            return;
        }
        if key_app.borrow().viewer_screen.is_some() {
            profiles::key(&key_app, &event, key, back_key);
            return;
        }
        if key_app.borrow().channel_panel.is_some() {
            live::tools::key(&key_app, &event, key, back_key);
            return;
        }
        if key_app.borrow().evening.is_some() {
            event.prevent_default();
            event.stop_propagation();
            if !event.repeat() || key.starts_with("Arrow") {
                evening::key(&key_app, key, back_key);
            }
            return;
        }
        if key_app.borrow().phone.is_some() {
            if target_id == "backup-code"
                && (event.is_composing()
                    || key_app.borrow().keyboard_visible.get()
                    || (!back_key && !matches!(key, "ArrowUp" | "ArrowDown" | "Tab" | "Enter")))
            {
                return;
            }
            event.prevent_default();
            if !event.repeat() {
                phone::key(&key_app, key, back_key);
            }
            return;
        }
        // A pointer caption can hide a different OK action, including a child permission.
        if matches!(key, "Enter" | " ")
            && (using_pointer || event.repeat())
            && let Some(control) = &target
            && let Ok(Some(row)) = control.closest(".title-actions")
            && (event.repeat()
                || matches!(
                    row.query_selector(".title-tools button:enabled:hover:not(:focus)"),
                    Ok(Some(_))
                ))
        {
            event.prevent_default();
            return;
        }
        let target_tag = target.as_ref().map(Element::tag_name);
        if key_app.borrow().family.locked
            && key_app.borrow().playback.is_none()
            && !back_key
            && !matches!(
                key,
                "ArrowUp"
                    | "ArrowDown"
                    | "ArrowLeft"
                    | "ArrowRight"
                    | "Enter"
                    | "ChannelUp"
                    | "ChannelDown"
                    | "Tab"
            )
        {
            event.prevent_default();
            return;
        }
        let remote_search = event.key_code() == 405
            || matches!(
                reported_key.as_str(),
                "ColorF2Yellow" | "Search" | "BrowserSearch"
            )
            || (reported_key == "/"
                && !event.ctrl_key()
                && !event.meta_key()
                && !event.alt_key()
                && target_tag.as_deref() != Some("INPUT"));
        if remote_search && !event.repeat() && key_app.borrow().playback.is_none() {
            event.prevent_default();
            trigger_remote_search(&key_app);
            return;
        }
        let remote_favorite = event.key_code() == 404 || reported_key == "ColorF1Green";
        if remote_favorite && !event.repeat() {
            let toggle_key = {
                let state = key_app.borrow();
                if let Some(play) = &state.playback {
                    play.item.kind.is_live_stream().then(|| play.item.key())
                } else if matches!(state.view, View::Live | View::Radio) && state.detail.is_none() {
                    state
                        .document
                        .active_element()
                        .and_then(|el| el.get_attribute("data-value"))
                        .filter(|v| v.starts_with("Live:") || v.starts_with("Radio:"))
                } else {
                    None
                }
            };
            if let Some(key) = toggle_key {
                event.prevent_default();
                flip_favorite(&key_app, &key);
                player::update_player_favorite(&key_app.borrow());
                return;
            }
        }
        if back_key && !event.repeat() {
            back_started_in_player = key_app.borrow().playback.is_some();
            if canceled_tune {
                event.prevent_default();
                return;
            }
        }
        if event.repeat()
            && ((back_key && back_started_in_player)
                || (key == "MediaPlayPause" && key_app.borrow().playback.is_some())
                || (matches!(key, "Enter" | "0")
                    && key_app
                        .borrow()
                        .playback
                        .as_ref()
                        .is_some_and(|play| play.item.kind.is_live_stream())))
        {
            event.prevent_default();
            return;
        }
        if picker::is_open(&key_app.borrow()) {
            match key {
                _ if back_key => picker::close(&key_app),
                "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "Tab" | "ChannelUp"
                | "ChannelDown" => picker::move_focus(&key_app, &event, key),
                "Enter" if picker::restore_focus(&key_app) => {}
                _ => return,
            }
            event.prevent_default();
            return;
        }
        if search_keyboard::is_open(&key_app.borrow()) {
            if target_id == "search"
                && (event.is_composing()
                    || (key_app.borrow().keyboard_visible.get()
                        && (back_key || key.starts_with("Arrow"))))
            {
                return;
            }
            if back_key {
                search_keyboard::close(&key_app, false);
            } else if key == "Tab" {
                search_keyboard::cycle(&key_app, event.shift_key());
            } else if target_id == "search" {
                match key {
                    "Enter" => search_keyboard::close(&key_app, true),
                    "ArrowDown" => search_keyboard::focus_first_key(&key_app.borrow()),
                    _ => return,
                }
            } else if !(ui::navigate(&key_app, key)
                || (!event.ctrl_key()
                    && !event.meta_key()
                    && !event.alt_key()
                    && search_keyboard::handle_physical_key(&key_app, &reported_key)))
            {
                return;
            }
            event.prevent_default();
            return;
        }
        if player::continuity::key(&key_app, key, back_key, event.repeat()) {
            event.prevent_default();
            return;
        }
        if player::preparation::active(&key_app.borrow()) {
            event.prevent_default();
            if !event.repeat() {
                if back_key || key == "MediaStop" {
                    player::stop(&key_app);
                } else if matches!(key, "Enter" | "MediaPlay" | "MediaPlayPause") {
                    player::preparation::play_now(&key_app);
                } else if player::can_seek_during_resume(&key_app.borrow()) {
                    player::seek_key(&key_app, key);
                }
            }
            return;
        }
        if sidebar::handle_key(&key_app.borrow(), key, back_key) {
            event.prevent_default();
            return;
        }
        if back_key {
            event.prevent_default();
            if !player::dismiss_controls(&key_app) && !back(&key_app) && remote_back {
                platform_back();
            }
            return;
        }
        if player::handle_media_key(&key_app, key) || live::handle_key(&key_app, key) {
            event.prevent_default();
            event.stop_propagation();
            return;
        }
        if player::handle_controls_key(&key_app, key, event.repeat()) {
            event.prevent_default();
            return;
        }
        if target_id == "player-seek" && player::seek_key(&key_app, key) {
            event.prevent_default();
            return;
        }
        let tag = target.as_ref().map(Element::tag_name);
        if tag.as_deref() == Some("INPUT") && !matches!(key, "ArrowUp" | "ArrowDown") {
            return;
        }
        if ui::navigate(&key_app, key) {
            event.prevent_default();
        }
    });
    document
        .default_view()
        .ok_or(tr("Browservenster ontbreekt"))?
        .add_event_listener_with_callback_and_bool(
            "keydown",
            keys.as_ref().unchecked_ref(),
            true,
        )?;
    keys.forget();
    let window = document
        .default_view()
        .ok_or(tr("Browservenster ontbreekt"))?;
    let release_app = app.clone();
    on(&window, "blur", move |_| blur_hold.cancel())?;
    on(&window, "keyup", move |event| {
        if event
            .dyn_ref::<KeyboardEvent>()
            .is_some_and(|key| key.key_code() == 13 || key.key() == "Enter")
        {
            release_hold.up(&release_app);
        }
        if let Some(key) = event.dyn_ref::<KeyboardEvent>()
            && let Some(direction) = channel_key(key.key_code(), &key.key())
        {
            live::release_channel(&release_app, direction == "ChannelUp");
        }
    })?;
    let scroll_app = app.clone();
    on(&window, "scroll", move |_| {
        load_visible_live_programmes(&scroll_app)
    })?;
    let live_app = app.clone();
    let refresh_programmes = Closure::<dyn FnMut()>::new(move || {
        ui::update_live_programmes(&live_app.borrow());
        load_visible_live_programmes(&live_app);
    });
    window.set_interval_with_callback_and_timeout_and_arguments_0(
        refresh_programmes.as_ref().unchecked_ref(),
        60_000,
    )?;
    refresh_programmes.forget();
    Ok(())
}

fn set_search(app: &Shared, query: String) {
    {
        let state = app.borrow();
        // Blurring a native input can synchronously repeat its last change during focus restoration.
        if state.family.locked || search_keyboard::current_query(&state) == query {
            return;
        }
    }
    if !query.trim().is_empty() {
        let mut state = app.borrow_mut();
        if let Some(kind) = state.view.kind()
            && let Some(wake) = state.vod_preview_waiters.remove(&kind)
        {
            let _ = wake.send(());
        }
    }
    if app.borrow().global_search.is_some() {
        search_keyboard::set_global_query(app, query);
        return;
    }
    let mut state = app.borrow_mut();
    discovery::cancel_series(&mut state);
    state.query = query;
    state.collection = None;
    state.page = 0;
    *state.live_list_focus.get_mut() = ui::LiveListFocus::default();
    if state.view == View::Guide {
        state.live_guide.clear_selection_for_search();
    }
    if search_keyboard::is_open(&state) {
        search_keyboard::refresh(&state);
        return;
    }
    drop(state);
    ui::render_search(app);
    discovery::check_series(app);
}

fn dispatch(app: &Shared, cmd: &str, value: &str) {
    if !kids::accepts(&app.borrow(), cmd, value) {
        return;
    }
    match cmd {
        "sync-enable" | "sync-now" | "sync-disable" => replica::command(app, cmd),
        cmd if cmd.starts_with("home-") => home::command(app, cmd),
        "credit-person" | "show-trailer" => ui::explore(app, cmd, value),
        "kids-approved" | "kids-revoke" => kids::review(app, cmd, value),
        cmd if cmd.starts_with("kids-") => kids::command(app, cmd),
        "alternate-audio" => {
            let mut state = app.borrow_mut();
            if state.view != View::Settings || state.playback.is_some() {
                return;
            }
            let enabled = !state.settings.alternate_audio;
            state.settings.alternate_audio = enabled;
            if !io::save_private(CONFIG_KEY, &state.settings) {
                state.settings.alternate_audio = !enabled;
                state.note(tr("Opslaan mislukt."));
                return;
            }
            state.editions.cancel();
            ui::set_alternate_audio(&state.element("alternate-audio"), enabled);
        }
        "show-sports" => {
            let mut state = app.borrow_mut();
            let show = !state.settings.show_sports;
            state.settings.show_sports = show;
            if !io::save_private(CONFIG_KEY, &state.settings) {
                state.settings.show_sports = !show;
                state.note(tr("Opslaan mislukt."));
                return;
            }
            vod::forget(&mut state, Kind::Movie);
            ui::set_discovery_filter(&state.element(cmd), show);
            state.note("");
        }
        "picker-open" => picker::open(app, value),
        "picker-select" => picker::select(app, value),
        "browse-shortcut" => picker::shortcut(app, value),
        "picker-close" => picker::close(app),
        "view" => {
            if let Some(view) = View::ALL.into_iter().find(|view| view.id() == value) {
                let from_keys = app
                    .borrow()
                    .element("sidebar")
                    .get_attribute("data-open")
                    .as_deref()
                    == Some("keys");
                open_view(app, view);
                if from_keys {
                    sidebar::enter_content(&app.borrow());
                }
            }
        }
        "english-vod" => {
            let mut state = app.borrow_mut();
            let english = !state.settings.english_vod;
            state.settings.english_vod = english;
            if !io::save_private(CONFIG_KEY, &state.settings) {
                state.settings.english_vod = !english;
                state.note(tr("Opslaan mislukt."));
                return;
            }
            state.catalog_filter = BrowseFilter::All;
            state.page = 0;
            state.recommendations.get_mut().clear();
            refresh_title_suggestions(&mut state);
            ui::set_discovery_filter(&state.element(cmd), english);
            state.note("");
        }
        "open-guide" => {
            open_view(app, View::Guide);
            live::focus_guide(&app.borrow());
        }
        "select-season" => {
            if let Ok(season) = value.parse::<u32>() {
                let changed = {
                    let mut state = app.borrow_mut();
                    if let Some(detail) = &mut state.detail
                        && detail.season != Some(season)
                    {
                        detail.season = Some(season);
                        state.page = 0;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    ui::render_content(app);
                }
            }
        }
        "player-favorite" => {
            let key = app.borrow().playback.as_ref().map(|play| play.item.key());
            if let Some(key) = key {
                flip_favorite(app, &key);
                player::update_player_favorite(&app.borrow());
            }
        }
        "profile-menu" => profiles::open(app, profiles::Origin::Sidebar),
        "evening" | "opinion" => evening::open(app, cmd),
        "phone-start" => phone::start(app),
        "direct-send" => phone::direct(app, true),
        "direct-receive" => phone::direct(app, false),
        "backup-export" => phone::transfer(app, true),
        "backup-import" => phone::transfer(app, false),
        "phone-cancel" => phone::close(app),
        "phone-confirm" => phone::save(app),
        "progress-sync" => phone::sync(app),
        "save" => save_settings(app),
        "privacy" => ui::toggle_privacy(&app.borrow()),
        "setup-method" => {
            let mut state = app.borrow_mut();
            if state.view == View::Settings && !state.settings.source.configured() {
                state.setup_m3u = value == "m3u";
                ui::show_setup_fields(&state);
                let field = if state.setup_m3u {
                    "source-m3u"
                } else {
                    "source-server"
                };
                focus(&state.document, &state.element(field));
            }
        }
        "live-resume" => live::resume(app),
        "source-switch" => switch_source(app, value),
        "source-new" | "source-cancel" => {
            app.borrow_mut().adding_source = cmd == "source-new";
            ui::render_content(app);
            let state = app.borrow();
            let target = state
                .document
                .get_element_by_id("source-new")
                .unwrap_or_else(|| state.element("source-name"));
            focus(&state.document, &target);
        }
        "source-remove" => remove_source(app, value),
        "group-toggle" | "group-up" | "group-down" => change_group(app, cmd),
        "source-refresh" => refresh_source_catalogs(app),
        "retry-episodes" => {
            {
                let mut state = app.borrow_mut();
                let Some(detail) = &mut state.detail else {
                    return;
                };
                if detail.item.kind != Kind::Series || detail.error.take().is_none() {
                    return;
                }
                detail.loading = true;
                detail.resume_pending = detail.resume_from_shelf;
            }
            load_detail(app, false);
        }
        "catalog-retry" => {
            let Some(kind @ (Kind::Movie | Kind::Series)) = app.borrow().view.kind() else {
                return;
            };
            if app.borrow_mut().failures.remove(&kind).is_some() {
                load_catalog(app, kind, false);
                ui::focus_catalog(app);
            }
        }
        "item" | "continue-item" | "discover-movie" | "discover-series" | "recommend-movie"
        | "seasonal-movie" | "seasonal-series" | "because-movie" | "because-series"
        | "top-movie" | "top-series" | "hero-info" => select_item(app, value, cmd),
        "hero-play" => {
            let item = {
                let state = app.borrow();
                value
                    .strip_prefix("Movie:")
                    .and_then(|id| discovery_item(&state, Kind::Movie, id).cloned())
                    .or_else(|| {
                        value
                            .strip_prefix("Series:")
                            .and_then(|id| discovery_item(&state, Kind::Series, id).cloned())
                    })
                    .or_else(|| find_item(&state, value))
            };
            if let Some(item) = item {
                if item.kind == Kind::Movie {
                    player::start(app, item, false);
                } else {
                    select_item(app, value, "hero-info");
                }
            }
        }
        "search-scope" => search_keyboard::switch_scope(app, value),
        "search-more" => search_keyboard::show_group(app, value),
        "search-close" => search_keyboard::close(app, false),
        "search-keys" => search_keyboard::open_all(app),
        "search-key" => search_keyboard::press(app, value),
        "search-chip" => search_keyboard::apply_chip(app, value),
        "search-pick" => search_keyboard::pick_result(app, value),
        "episode" | "series-start" => {
            let item = {
                let state = app.borrow();
                state.detail.as_ref().and_then(|detail| {
                    if cmd == "series-start" {
                        detail.episodes.first()
                    } else {
                        detail.episodes.iter().find(|item| item.id == value)
                    }
                    .cloned()
                })
            };
            if let Some(item) = item {
                player::start(app, item, false);
            }
        }
        "watch" | "watch-subtitles" => {
            let item = app
                .borrow()
                .detail
                .as_ref()
                .map(|detail| detail.item.clone());
            if let Some(item) = item {
                player::start(app, item, cmd == "watch-subtitles");
            }
        }
        "catalog-section" | "rating-sort" | "close-collection" => {
            let selection = if cmd == "close-collection" || value == "home" {
                None
            } else if cmd == "rating-sort" {
                let order = match value {
                    "score" => RatingOrder::Score,
                    "votes" if crate::imdb::with_index(|source| source.is_some()) => {
                        RatingOrder::Votes
                    }
                    "newest" => RatingOrder::Newest,
                    _ => return,
                };
                Some(BrowseCollection::Rated(order))
            } else if let Some(collection) = BrowseCollection::parse(value) {
                Some(collection)
            } else {
                return;
            };
            let mut state = app.borrow_mut();
            state.collection = selection;
            state.page = 0;
            if !state.ranked_collection() && cmd != "close-collection" {
                state.catalog_filter = BrowseFilter::All;
            }
            state.query.clear();
            state
                .element("search")
                .unchecked_into::<HtmlInputElement>()
                .set_value("");
            drop(state);
            ui::render_content(app);
            if cmd == "close-collection" || value == "home" || !ui::focus_first_result(app) {
                ui::focus_catalog(app);
            }
        }
        "save-title" => flip_favorite(app, value),
        "library-section" => ui::select_library_section(app, value),
        "toggle-watched" => toggle_movie_watched(app),
        "follow-series" | "resume-visibility" => discovery::action(app, cmd),
        "back" => {
            back(app);
        }
        command if command.starts_with("live-") || command == "previous-live" => {
            live::dispatch(app, command, value)
        }
        command => player::dispatch(app, command, value),
    }
}

fn trigger_remote_search(app: &Shared) {
    if search_keyboard::is_open(&app.borrow()) {
        search_keyboard::close(app, true);
        return;
    }
    if picker::is_open(&app.borrow()) {
        picker::close(app);
    }
    let (had_detail, switch_to_movies) = {
        let state = app.borrow();
        (
            state.detail.is_some(),
            state.view == View::Settings && state.settings.source.configured(),
        )
    };
    if had_detail {
        search_keyboard::remember_detail(app);
    } else if switch_to_movies {
        open_view(app, View::Movies);
    }
    search_keyboard::open(app);
}

fn platform_back() {
    let Some(window) = web_sys::window() else {
        return;
    };
    if let Ok(exit) = js_sys::Reflect::get(&window, &"sierusExit".into())
        && let Ok(exit) = exit.dyn_into::<js_sys::Function>()
    {
        let _ = exit.call0(&window);
        return;
    }
    for name in ["webOSSystem", "PalmSystem"] {
        if let Ok(system) = js_sys::Reflect::get(window.as_ref(), &JsValue::from_str(name))
            && let Ok(method) = js_sys::Reflect::get(&system, &JsValue::from_str("platformBack"))
            && let Ok(method) = method.dyn_into::<js_sys::Function>()
        {
            let _ = method.call0(&system);
            return;
        }
    }
}

fn back(app: &Shared) -> bool {
    if app.borrow().evening.is_some() {
        evening::key(app, "", true);
        return true;
    }
    if live::back(app) {
        return true;
    }
    if app.borrow().playback.is_some() {
        if app.borrow().playback.as_ref().is_some_and(|p| p.audio.open) {
            player::audio::show(app, false);
        } else if app.borrow().playback.as_ref().is_some_and(|p| p.panel) {
            player::back_from_subtitles(app);
        } else {
            player::stop(app);
        }
        return true;
    }
    let mut state = app.borrow_mut();
    if let Some(extra) = state.detail.as_mut().and_then(|d| d.extra.take()) {
        drop(state);
        ui::render_content(app);
        let state = app.borrow();
        if let Some(el) = ui::find_control(&state.element("content"), &extra.origin) {
            focus(&state.document, &el)
        }
        return true;
    }
    if let Some(mut detail) = state.detail.take() {
        if let Some(position) = &detail.origin_rail {
            position.prepare(&state);
        }
        state.page = detail.origin_page;
        if let Some(previous) = detail.previous_detail.take() {
            state.detail = Some(*previous);
            refresh_title_suggestions(&mut state);
            drop(state);
            ui::render_content(app);
            let key = detail.item.key();
            let restored = detail.origin_rail.as_ref().is_some_and(|position| {
                ui::rails::restore(&app.borrow().document, &position.id, &key)
            }) || detail
                .discovery_origin
                .is_some_and(|command| ui::focus_shelf(app, &key, command));
            if !restored {
                ui::focus_catalog(app);
            }
            return true;
        }
        let reload_kind = state.view.kind().filter(|kind| {
            let model_kind = if *kind == Kind::Radio {
                Kind::Live
            } else {
                *kind
            };
            !state.model.contains_key(&model_kind)
        });
        if let Some(kind) = state.view.kind() {
            state.sync_browse_filter(kind);
        } else {
            ui::clamp_library_page(&mut state);
        }
        drop(state);
        ui::render(app);
        if let Some(kind) = reload_kind {
            load_catalog(app, kind, false);
        }
        if let Some(origin) = detail.evening_origin.take()
            && evening::restore(app, *origin)
        {
            return true;
        }
        let key = detail.item.key();
        let shelf = if detail.resume_from_shelf {
            Some("continue-item")
        } else {
            detail.discovery_origin
        };
        let focused =
            detail.origin_rail.as_ref().is_some_and(|position| {
                ui::rails::restore(&app.borrow().document, &position.id, &key)
            }) || shelf.is_some_and(|command| ui::focus_shelf(app, &key, command))
                || ui::focus_result(app, &key);
        if !focused && !ui::reveal_library_card(app, &key) {
            locate_search_page(app, &detail.item);
            if !ui::focus_result(app, &key) && !ui::focus_first_result(app) {
                ui::focus_catalog(app);
            }
        }
        discovery::check_series(app);
        true
    } else if state.family.locked && state.page == 0 {
        drop(state);
        kids::profiles(app);
        true
    } else if state.collection.take().is_some()
        || (matches!(state.view, View::Movies | View::Series)
            && state.page > 0
            && state.query.is_empty()
            && state.catalog_filter.is_all())
    {
        state.page = 0;
        drop(state);
        ui::render_content(app);
        ui::focus_catalog(app);
        true
    } else if !state.query.is_empty() {
        state
            .element("search")
            .unchecked_into::<HtmlInputElement>()
            .set_value("");
        drop(state);
        set_search(app, String::new());
        ui::focus_catalog(app);
        true
    } else if !state.catalog_filter.is_all() {
        state.catalog_filter = BrowseFilter::All;
        state.page = 0;
        drop(state);
        ui::render_content(app);
        ui::focus_catalog(app);
        true
    } else if state.view == View::Settings && state.settings_from_startup {
        state.settings_from_startup = false;
        state.element("content").set_text_content(None);
        state.view = if state.settings.source.configured() {
            View::Live
        } else {
            View::Settings
        };
        drop(state);
        profiles::open(app, profiles::Origin::Startup);
        true
    } else if state.view != View::Live && state.settings.source.configured() {
        let from_guide = state.view == View::Guide;
        drop(state);
        open_view(app, View::Live);
        if from_guide {
            let state = app.borrow();
            if let Ok(Some(button)) = state
                .element("content")
                .query_selector("[data-cmd=open-guide]")
            {
                focus(&state.document, &button);
            }
        }
        true
    } else {
        false
    }
}

fn locate_search_page(app: &Shared, item: &Item) {
    let mut state = app.borrow_mut();
    if state.view == View::Library {
        return;
    }
    let Some(page) = state.search_page(item.kind, &item.id) else {
        return;
    };
    if page != state.page {
        state.page = page;
        drop(state);
        ui::render_content(app);
    }
}

fn evict_inactive_catalogs(
    state: &mut App,
    keep_vod: Option<Kind>,
    keep_live: bool,
    keep_guide: bool,
) {
    if !keep_live && !state.pending.contains(&Kind::Live) {
        state.model.remove(&Kind::Live);
        state.model.remove(&Kind::Radio);
        state.catalog_previews.remove(&Kind::Live);
        state.live_programmes.clear();
    }
    if !keep_guide && !state.guide_pending {
        if keep_live && !state.settings.source.playlist.is_empty() {
            keep_playlist_programmes(state);
        } else {
            state.guide = None;
            state.playlist_update_after = 0;
        }
    }
    vod::trim(state, keep_vod);
}

fn open_view(app: &Shared, view: View) {
    if app.borrow().family.locked && !matches!(view, View::Movies | View::Series) {
        return;
    }
    {
        let mut state = app.borrow_mut();
        state.query.clear();
        search_keyboard::hide(&mut state);
        state
            .element("search")
            .unchecked_into::<HtmlInputElement>()
            .set_value("");
    }
    switch_view(app, view);
}

fn retain_view_catalogs(state: &mut App, view: View) {
    let keep_vod = match view {
        View::Movies => Some(Kind::Movie),
        View::Series => Some(Kind::Series),
        _ => None,
    };
    let keep_live = matches!(
        view,
        View::Live | View::Radio | View::Guide | View::Settings
    );
    evict_inactive_catalogs(state, keep_vod, keep_live, view == View::Guide);
}

fn switch_view(app: &Shared, view: View) {
    let view = if app.borrow().supports_view(view) {
        view
    } else {
        View::Live
    };
    {
        let mut state = app.borrow_mut();
        discovery::cancel_series(&mut state);
        retain_view_catalogs(&mut state, view);
        sidebar::hide(&state);
        state.settings_from_startup = false;
        state.view = view;
        if let Some(kind @ (Kind::Movie | Kind::Series)) = view.kind() {
            state.failures.remove(&kind);
        }
        *state.rails.get_mut() = Default::default();
        *state.live_list_focus.get_mut() = ui::LiveListFocus::default();
        state.adding_source = false;
        state.detail = None;
        state.live_guide.reset();
        state.catalog_filter = BrowseFilter::All;
        state.collection = None;
        state.page = state.recent_radio_page().unwrap_or_default();
        picker::hide(&state);
        state.note("");
    }
    ui::render(app);
    if let Some(window) = app.borrow().document.default_view() {
        window.scroll_to_with_x_and_y(0., 0.);
    }
    if let Some(kind) = view.kind() {
        load_catalog(app, kind, false);
        if kind == Kind::Series {
            discovery::check_series(app);
        }
    } else if view == View::Settings {
        load_catalog(app, Kind::Live, false);
    }
    if view == View::Guide {
        load_guide(app, false);
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ProgrammeScope {
    LiveList,
    QuickGuide(usize),
    Timeline(usize),
    Playing(u64),
}

fn programme_scope(state: &App) -> Option<ProgrammeScope> {
    if let Some(page) = state.live_guide.quick_page() {
        return (!state.document.hidden()).then_some(ProgrammeScope::QuickGuide(page));
    }
    if let Some(page) = live::timeline_page(state) {
        return Some(ProgrammeScope::Timeline(page));
    }
    if let Some(play) = &state.playback {
        return (play.item.kind == Kind::Live
            && play.started
            && !play.stream_failed
            && play.archive.is_none()
            && !state.document.hidden()
            && !state.live_guide.is_open())
        .then_some(ProgrammeScope::Playing(play.version));
    }
    live_list_visible(state).then_some(ProgrammeScope::LiveList)
}

fn keep_playlist_programmes(state: &mut App) {
    let Some(guide) = state.guide.take() else {
        return;
    };
    let Some(catalog) = state.model.get(&Kind::Live) else {
        return;
    };
    let now = io::now();
    state.live_programmes.clear();
    state.playlist_update_after = now + 3600;
    for item in catalog
        .guide_channels()
        .filter(|item| !item.epg_id.is_empty())
    {
        let Some(schedule) = guide.get(&item.epg_id.trim().to_ascii_lowercase()) else {
            continue;
        };
        let (current, next) = crate::guide::now_and_next(schedule, now);
        let Some(expires) = current
            .map(|p| p.stop_unix)
            .or_else(|| next.map(|p| p.start_unix))
        else {
            continue;
        };
        state.playlist_update_after = state.playlist_update_after.min(expires.max(now + 60));
        let programmes = current
            .into_iter()
            .chain(next)
            .map(|p| Programme {
                channel: String::new(),
                catchup_id: String::new(),
                start: String::new(),
                stop: String::new(),
                title: vec![p.name().to_owned()],
                category: p.category.clone(),
                description: Vec::new(),
                start_unix: p.start_unix,
                stop_unix: p.stop_unix,
            })
            .collect();
        state
            .live_programmes
            .insert(item.id.clone(), (expires, programmes));
    }
}

fn load_visible_live_programmes(app: &Shared) {
    let (scope, revision, registration) = {
        let mut state = app.borrow_mut();
        let scope = programme_scope(&state);
        if state
            .live_programmes_pending
            .as_ref()
            .is_some_and(|(pending, _)| Some(*pending) == scope)
        {
            return;
        }
        if let Some((_, pending)) = state.live_programmes_pending.take() {
            pending.abort();
        }
        let Some(scope) = scope else { return };
        if !state.settings.source.playlist.is_empty() {
            if scope != ProgrammeScope::LiveList
                || state.pending.contains(&Kind::Live)
                || state.guide_pending
                || state.guide.is_some()
                || state.guide_error.is_some()
                || state.playlist_update_after > io::now()
                || (state.settings.source.guide.is_empty()
                    && state
                        .playlist_header
                        .as_ref()
                        .is_none_or(|header| header.guide.is_none()))
            {
                return;
            }
        } else if state.settings.source.server.is_empty() {
            return;
        }
        if let ProgrammeScope::Timeline(page) = scope {
            let now = io::now();
            if !live::timeline_channels(&state, page).iter().any(|id| {
                state
                    .live_programmes
                    .get(id)
                    .is_none_or(|(expires, _)| *expires <= now)
            }) {
                return;
            }
        }
        let (handle, registration) = futures::future::AbortHandle::new_pair();
        state.live_programmes_pending = Some((scope, handle));
        (scope, state.revision, registration)
    };
    let app = app.clone();
    let load = async move {
        io::delay(300).await;
        let (source, candidates) = {
            let mut state = app.borrow_mut();
            if state.revision != revision {
                return;
            }
            if !state.settings.source.playlist.is_empty() {
                state.live_programmes_pending = None;
                if programme_scope(&state) == Some(scope) && state.guide_error.is_none() {
                    drop(state);
                    load_guide(&app, false);
                }
                return;
            }
            let now = io::now();
            state.live_programmes.retain(|_, (expires, programmes)| {
                *expires > now || programmes.iter().any(|programme| programme.stop_unix > now)
            });
            let mut candidates = match scope {
                ProgrammeScope::LiveList => ui::visible_channels_needing_programmes(&state),
                ProgrammeScope::QuickGuide(page) => live::quick_page_channels(&state, page),
                ProgrammeScope::Timeline(page) => live::timeline_channels(&state, page),
                ProgrammeScope::Playing(version) => state
                    .playback
                    .iter()
                    .filter(|play| play.version == version)
                    .filter(|play| {
                        let (current, next) =
                            live::programmes_for(&state, &play.item.id, &play.item.epg_id, now);
                        current.is_none() || next.is_none()
                    })
                    .map(|play| play.item.id.clone())
                    .collect(),
            };
            candidates.retain(|id| {
                state
                    .live_programmes
                    .get(id)
                    .is_none_or(|(expires, _)| *expires <= now)
            });
            candidates.truncate(12);
            (state.settings.source.clone(), candidates)
        };
        use futures::StreamExt;
        let mut requests = futures::stream::iter(candidates.into_iter().map(|id| {
            let source = &source;
            async move {
                let programmes = sources::short_epg(source, &id).await;
                (id, programmes)
            }
        }))
        .buffer_unordered(3);
        let mut requested = false;
        while let Some((id, programmes)) = requests.next().await {
            let mut state = app.borrow_mut();
            if state.revision != revision {
                return;
            }
            if programme_scope(&state) != Some(scope) {
                break;
            }
            requested = true;
            let now = io::now();
            if let Some(mut programmes) = programmes {
                live::normalize_programmes(&mut programmes);
                let (current, next) = crate::guide::now_and_next(&programmes, now);
                let expires = current
                    .map(|programme| programme.stop_unix)
                    .or_else(|| next.map(|programme| programme.start_unix.min(now + 180)))
                    .unwrap_or(now + 180);
                state
                    .live_programmes
                    .insert(id.clone(), (expires, programmes));
                state.live_guide.invalidate_sport();
            } else {
                let cached = state.live_programmes.entry(id.clone()).or_default();
                cached.0 = now + 180;
            }
            if scope == ProgrammeScope::LiveList {
                ui::update_live_programme(&state, &id);
            }
        }
        let current = {
            let mut state = app.borrow_mut();
            state.live_programmes_pending = None;
            programme_scope(&state)
        };
        if current == Some(scope) {
            match scope {
                ProgrammeScope::QuickGuide(_) => live::refresh(&app),
                ProgrammeScope::Timeline(_) if requested => {
                    if app.borrow().live_guide.is_open() {
                        live::refresh(&app);
                    } else {
                        ui::render_content(&app);
                    }
                }
                ProgrammeScope::Playing(_) if requested => live::render_now(&app.borrow()),
                ProgrammeScope::LiveList if requested => load_visible_live_programmes(&app),
                _ => {}
            }
        } else if current.is_some() {
            load_visible_live_programmes(&app);
        }
    };
    spawn_local(async move {
        let _ = futures::future::Abortable::new(load, registration).await;
    });
}

fn live_list_visible(state: &App) -> bool {
    state.view == View::Live
        && state.viewer_screen.is_none()
        && state.playback.is_none()
        && !state.document.hidden()
}

fn save_settings(app: &Shared) {
    let state = app.borrow();
    let field = |id| {
        state
            .element(id)
            .unchecked_into::<HtmlInputElement>()
            .value()
            .trim()
            .to_owned()
    };
    let source = Source {
        server: field("source-server"),
        username: field("source-user"),
        password: field("source-pass"),
        playlist: field("source-m3u"),
        guide: field("source-epg"),
    };
    let source = if state.settings.source.configured() {
        source
    } else if state.setup_m3u {
        Source {
            playlist: source.playlist,
            ..Source::default()
        }
    } else {
        Source {
            playlist: String::new(),
            ..source
        }
    };
    if !source.configured() {
        state.note(tr("Vul een Xtream-server of een M3U-link in."));
        return;
    }
    if [&source.server, &source.playlist, &source.guide]
        .iter()
        .any(|url| !url.is_empty() && catalog::http_url(url).is_none())
    {
        state.note(tr("Gebruik een geldige HTTP- of HTTPS-link."));
        return;
    }
    if !source.server.is_empty() && (source.username.is_empty() || source.password.is_empty()) {
        state.note(tr("Vul ook de Xtream-gebruikersnaam en het wachtwoord in."));
        return;
    }
    let mut settings = state.settings.clone();
    settings.opensubtitles = field("source-os");
    settings.subdl = field("source-subdl");
    settings.tmdb_token = field("source-tmdb");
    settings.playback_webhook = field("playback-webhook");
    if !settings.playback_webhook.is_empty()
        && playback_report::endpoint(&settings.playback_webhook).is_none()
    {
        state.note(tr("Gebruik de volledige Home Assistant-webhooklink."));
        return;
    }
    let name = field("source-name");
    let new_source = state.adding_source;
    drop(state);
    save_source(app, settings, source, name, new_source);
}

fn save_source(
    app: &Shared,
    mut settings: Settings,
    source: Source,
    mut name: String,
    new_source: bool,
) -> bool {
    let id = if new_source || settings.active_source.is_none() {
        settings.next_source_id.max(
            settings
                .sources
                .iter()
                .map(|profile| profile.id)
                .max()
                .unwrap_or(0)
                + 1,
        )
    } else {
        settings.active_source.unwrap_or(1)
    };
    if name.is_empty() {
        name = message("Tv-bron {id}", &[("id", &id.to_string())]);
    }
    if let Some(profile) = settings.sources.iter_mut().find(|profile| profile.id == id) {
        if !profile.same_account(&source) {
            profile.library_id = App::source_fingerprint(&source);
        }
        profile.name = name;
        profile.source = source.clone();
    } else {
        settings
            .sources
            .push(SourceProfile::new(id, name, source.clone()));
    }
    settings.active_source = Some(id);
    settings.next_source_id = settings.next_source_id.max(id + 1);
    settings.source = source;
    activate_source(app, settings)
}

fn switch_source(app: &Shared, value: &str) {
    let Ok(id) = value.parse::<u64>() else {
        return;
    };
    let mut settings = app.borrow().settings.clone();
    let Some(profile) = settings.sources.iter().find(|profile| profile.id == id) else {
        return;
    };
    settings.source = profile.source.clone();
    settings.active_source = Some(id);
    activate_source(app, settings);
}

fn remove_source(app: &Shared, value: &str) {
    let Ok(id) = value.parse::<u64>() else {
        return;
    };
    let state = app.borrow();
    let mut settings = state.settings.clone();
    settings.sources.retain(|profile| profile.id != id);
    drop(state);
    if settings.active_source == Some(id) {
        settings.active_source = settings.sources.first().map(|profile| profile.id);
        settings.source = settings
            .sources
            .first()
            .map(|profile| profile.source.clone())
            .unwrap_or_default();
        activate_source(app, settings);
        return;
    }
    if io::save_private(CONFIG_KEY, &settings) {
        app.borrow_mut().settings = settings;
        let state = app.borrow();
        ui::refresh_source_actions(&state);
        if let Some(target) = state.document.get_element_by_id("source-new") {
            focus(&state.document, &target);
        }
    } else {
        app.borrow()
            .note(tr("Instellingen opslaan mislukt op dit apparaat."));
    }
}

fn change_group(app: &Shared, command: &str) {
    let mut state = app.borrow_mut();
    let Some(id) = state.settings.active_source else {
        return;
    };
    let group = state.editing_group.clone();
    let Some(catalog) = state.model.get(&Kind::Live) else {
        return;
    };
    let available = catalog.categories(false);
    if !available.contains(&group) {
        return;
    }
    let mut settings = state.library.groups.get(&id).cloned().unwrap_or_default();
    if command == "group-toggle" {
        if !settings.hidden.remove(&group) {
            settings.hidden.insert(group);
        }
    } else {
        let mut order: Vec<_> = settings
            .ordered(available)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let Some(index) = order.iter().position(|name| name == &group) else {
            return;
        };
        let other = if command == "group-up" {
            index.saturating_sub(1)
        } else {
            (index + 1).min(order.len() - 1)
        };
        order.swap(index, other);
        order.extend(
            settings
                .order
                .iter()
                .filter(|name| !available.contains(name))
                .cloned(),
        );
        settings.order = order;
    }
    let old = state.library.groups.insert(id, settings.clone());
    if !io::save_private(LIBRARY_KEY, &state.library) {
        if let Some(old) = old {
            state.library.groups.insert(id, old);
        } else {
            state.library.groups.remove(&id);
        }
        state.note(tr("Instellingen opslaan mislukt op dit apparaat."));
        return;
    }
    if let Some(mut catalog) = state.model.remove(&Kind::Live) {
        live::tools::arrange(&state, &mut catalog);
        state.model.insert(Kind::Live, catalog);
    }
    if let Some(timestamp) = state.live_preview.timestamp() {
        let key = format!("{}:first:{id}", state.catalog_key(Kind::Live));
        live_preview::rebuild(app, &mut state, &key, timestamp);
    }
    ui::refresh_group_editor(&state);
}

fn activate_source(app: &Shared, settings: Settings) -> bool {
    let mut state = app.borrow_mut();
    if !io::save_private(CONFIG_KEY, &settings) {
        if state.phone.is_none() {
            state.note(tr("Instellingen opslaan mislukt op dit apparaat."));
        }
        return false;
    }
    let view = if settings.source.configured() {
        View::Live
    } else {
        View::Settings
    };
    state.source_key = settings.library_id();
    state.settings = settings;
    state.library_section = ui::LibrarySection::default();
    state.adding_source = false;
    state.editing_group.clear();
    clear_catalogs(&mut state);
    drop(state);
    open_view(app, view);
    let state = app.borrow();
    if let Ok(Some(selected)) = state
        .element("navigation")
        .query_selector("[aria-current=page]")
    {
        focus(&state.document, &selected);
    }
    true
}

fn clear_catalogs(state: &mut App) {
    state.revision += 1;
    state.model.clear();
    *state.rails.get_mut() = Default::default();
    state.recommendations.get_mut().clear();
    discovery::cancel_series(state);
    state.catalog_previews.clear();
    state.live_preview.forget_current();
    state.vod_partial.clear();
    vod::cancel(state);
    state.pending.clear();
    state.failures.clear();
    state.source_refresh = SourceRefresh::default();
    state.playlist_header = None;
    state.playlist_update_after = 0;
    state.guide = None;
    state.live_programmes.clear();
    if let Some((_, pending)) = state.live_programmes_pending.take() {
        pending.abort();
    }
    state.guide_pending = false;
    state.guide_error = None;
    state.live_guide = live::State::default();
    state.last_live = None;
    state.previous_live = None;
}

fn maybe_render(app: &Shared, kind: Kind) {
    let update = {
        let state = app.borrow();
        (state.global_search.is_some()
            || state.view.kind() == Some(kind)
            || (kind == Kind::Live && state.view == View::Radio))
            && state.detail.is_none()
            && state.playback.is_none()
    };
    if update {
        ui::render_content(app);
    }
    ui::update_source_refresh(&app.borrow());
    if app.borrow().global_search.is_some() && !app.borrow().source_refresh_busy() {
        let mut state = app.borrow_mut();
        let active = state
            .view
            .kind()
            .filter(|kind| matches!(kind, Kind::Movie | Kind::Series));
        vod::trim(&mut state, active);
        drop(state);
        search_keyboard::load_next(app);
    }
    if kind == Kind::Live {
        ui::refresh_group_editor(&app.borrow());
        live::refresh(app);
        if app.borrow().live_guide.quick_page().is_some() {
            load_visible_live_programmes(app);
        }
    }
}

fn refresh_source_catalogs(app: &Shared) {
    let (kinds, revision) = {
        let mut state = app.borrow_mut();
        if state.view != View::Settings
            || state.adding_source
            || !state.settings.source.configured()
            || state.source_refresh_busy()
        {
            return;
        }
        let kinds = state.source_catalog_kinds();
        state.source_refresh = SourceRefresh::Loading {
            remaining: kinds.iter().copied().collect(),
            error: None,
        };
        (kinds, state.revision)
    };
    let app = app.clone();
    spawn_local(async move {
        for &kind in kinds {
            if app.borrow().revision != revision {
                return;
            }
            if let Some(job) = catalog_job(&app, kind, true) {
                job.await;
            }
            io::after_frame().await;
        }
        let view_kind = {
            let mut state = app.borrow_mut();
            if state.revision != revision {
                return;
            }
            if let SourceRefresh::Loading { error, .. } = &mut state.source_refresh {
                state.source_refresh = SourceRefresh::Finished(error.take().map_or(Ok(()), Err));
                ui::update_source_refresh(&state);
            }
            state.view.kind()
        };
        if let Some(kind @ (Kind::Movie | Kind::Series)) = view_kind {
            load_catalog(&app, kind, false);
        }
        if app.borrow().global_search.is_some() {
            search_keyboard::refresh(&app.borrow());
            search_keyboard::load_next(&app);
        }
    });
}

fn load_catalog(app: &Shared, kind: Kind, refresh: bool) {
    if app.borrow().family.locked && !app.borrow().child_titles(kind) {
        return;
    }
    if matches!(app.borrow().source_refresh, SourceRefresh::Loading { .. }) {
        return;
    }
    if let Some(job) = catalog_job(app, kind, refresh) {
        spawn_local(job);
    }
}

fn catalog_job(
    app: &Shared,
    kind: Kind,
    refresh: bool,
) -> Option<impl Future<Output = ()> + use<>> {
    let kind = if kind == Kind::Radio {
        Kind::Live
    } else {
        kind
    };
    let (source, key, revision, preference, show_sports, needs_preview, profile_id) = {
        let mut state = app.borrow_mut();
        if !state.settings.source.configured()
            || !state.source_catalog_kinds().contains(&kind)
            || state.pending.contains(&kind)
            || (!refresh && (state.model.contains_key(&kind) || state.failures.contains_key(&kind)))
        {
            return None;
        }
        state.pending.insert(kind);
        state.failures.remove(&kind);
        state.vod_partial.remove(&kind);
        (
            state.settings.source.clone(),
            state.catalog_key(kind),
            state.revision,
            !state.family.locked && state.settings.english_vod,
            state.settings.show_sports,
            !state.family.locked && !state.model.contains_key(&kind),
            state.settings.active_source.unwrap_or(0),
        )
    };
    let vod_job = matches!(kind, Kind::Movie | Kind::Series).then(|| {
        let (handle, registration) = futures::future::AbortHandle::new_pair();
        if let Some(previous) = app.borrow_mut().vod_jobs.insert(kind, handle) {
            previous.abort();
        }
        registration
    });
    maybe_render(app, kind);
    let app = app.clone();
    Some(async move {
        if let Some(registration) = vod_job {
            vod::load(
                &app,
                vod::Load {
                    source,
                    key,
                    kind,
                    revision,
                    preference,
                    show_sports,
                    refresh,
                    needs_preview,
                },
                registration,
            )
            .await;
            return;
        }
        let preview_key = format!("{key}:first:{profile_id}");
        if needs_preview {
            let mut preview =
                io::read_recent::<live_preview::Preview>(&preview_key, io::CATALOG_RETENTION_MS)
                    .await;
            let has_routes = preview
                .as_ref()
                .is_some_and(|entry| entry.value.has_routes());
            let needs_upgrade = !has_routes && {
                let state = app.borrow();
                preview
                    .as_ref()
                    .is_some_and(|entry| entry.value.has_measured_candidate(&state))
            };
            let shown = !needs_upgrade
                && preview.take().is_some_and(|entry| {
                    live_preview::publish(&app, &preview_key, revision, entry)
                });
            if shown {
                io::after_frame().await;
            }
            let preview_opened = shown.then(js_sys::Date::now);
            let mut legacy = false;
            let mut cached = read_live_snapshot(&app, &key, revision, preview_opened).await;
            if cached.is_none() && app.borrow().revision == revision {
                let old_key = key.trim_end_matches("groups-v3").to_owned() + "groups-v2";
                cached = read_live_snapshot(&app, &old_key, revision, preview_opened).await;
                legacy = true;
            }
            if let Some(entry) = cached
                && !entry.value.is_empty()
            {
                let refreshing = refresh || legacy || entry.age_ms > io::CATALOG_FRESH_MS;
                publish_live_catalog(&app, revision, Ok(entry.value), refreshing);
                let same_snapshot =
                    app.borrow().live_preview.timestamp() == Some(entry.timestamp_ms);
                if (!shown || !has_routes || !same_snapshot) && !legacy {
                    store_live_cache(&app, revision, &key, &preview_key, Some(entry.timestamp_ms))
                        .await;
                } else if shown && has_routes && app.borrow().revision == revision {
                    app.borrow_mut().live_preview.refresh(&app);
                }
                if !refreshing {
                    return;
                }
                io::after_frame().await;
            } else if let Some(entry) = preview {
                live_preview::publish(&app, &preview_key, revision, entry);
            }
        }
        let live_active = || {
            let state = app.borrow();
            state.revision == revision && state.pending.contains(&Kind::Live)
        };
        if !live_active() {
            return;
        }
        let result = sources::live_catalog(&source, live_active).await;
        if !live_active() {
            return;
        }
        let downloaded = result
            .as_ref()
            .is_ok_and(|download| download.categorized && !download.items.is_empty());
        let data = result.and_then(|download| {
            if download.items.is_empty() {
                Err(tr("Geen zenders beschikbaar.").into())
            } else if !download.categorized && app.borrow().model.contains_key(&Kind::Live) {
                Err(tr("Zendergroepen konden niet worden geladen.").into())
            } else {
                app.borrow_mut().playlist_header = download.header;
                Ok(download.items)
            }
        });
        publish_live_catalog(&app, revision, data, false);
        if downloaded {
            store_live_cache(&app, revision, &key, &preview_key, None).await;
        }
    })
}

async fn read_live_snapshot(
    app: &Shared,
    key: &str,
    revision: u64,
    preview_opened: Option<f64>,
) -> Option<io::CacheEntry<Vec<Item>>> {
    let raw = io::cached_raw(key).await?;
    if let Some(opened) = preview_opened {
        // Give a first-page click a chance to reach the player before synchronous JSON parsing.
        let remaining = (opened + 250. - js_sys::Date::now()).clamp(0., 250.) as i32;
        if remaining > 0 {
            io::delay(remaining).await;
        }
        io::after_frame().await;
        // On webOS the native video plane can present its first picture well after “playing”.
        // Let it settle before indexing, unless the viewer opens the guide or leaves playback.
        let mut playing_since = None;
        for _ in 0..50 {
            let hold_catalog = {
                let state = app.borrow();
                state.revision == revision
                    && !state.document.hidden()
                    && !state.live_guide.is_open()
                    && state.playback.as_ref().is_some_and(|play| {
                        play.item.kind == Kind::Live
                            && !play.stream_failed
                            && (!play.started
                                || js_sys::Date::now()
                                    - *playing_since.get_or_insert_with(js_sys::Date::now)
                                    < 1500.)
                    })
            };
            if !hold_catalog {
                break;
            }
            io::delay(100).await;
        }
    }
    let mut state = app.borrow_mut();
    if state.revision != revision || !state.pending.contains(&Kind::Live) {
        return None;
    }
    if state.settings.source.playlist.is_empty() {
        return io::decode_recent(&raw, io::CATALOG_RETENTION_MS);
    }
    // A legacy playlist without its header needs a single refresh to restore the guide URL.
    let entry =
        io::decode_recent::<(sources::PlaylistHeader, Vec<Item>)>(&raw, io::CATALOG_RETENTION_MS)?;
    let (header, items) = entry.value;
    state.playlist_header = Some(header);
    Some(io::CacheEntry {
        timestamp_ms: entry.timestamp_ms,
        age_ms: entry.age_ms,
        value: items,
    })
}

async fn store_live_cache(
    app: &Shared,
    revision: u64,
    key: &str,
    preview_key: &str,
    snapshot_time: Option<f64>,
) {
    io::after_frame().await;
    let timestamp = snapshot_time.unwrap_or_else(js_sys::Date::now);
    let encoded = {
        let mut state = app.borrow_mut();
        if state.revision != revision || !state.model.contains_key(&Kind::Live) {
            return;
        }
        live_preview::rebuild(app, &mut state, preview_key, timestamp);
        snapshot_time.is_none().then(|| {
            let refs: Vec<&Item> = state
                .model
                .get(&Kind::Live)
                .into_iter()
                .flat_map(|catalog| catalog.original_channels())
                .chain(
                    state
                        .model
                        .get(&Kind::Radio)
                        .into_iter()
                        .flat_map(|radio| &radio.items),
                )
                .collect();
            if let Some(header) = &state.playlist_header {
                serde_json::to_string(&(timestamp, (header, refs))).ok()
            } else {
                serde_json::to_string(&(timestamp, refs)).ok()
            }
        })
    }
    .flatten();
    if let Some(encoded) = encoded
        && app.borrow().revision == revision
    {
        io::put_encoded(key, encoded).await;
    }
}

fn publish_live_catalog(
    app: &Shared,
    revision: u64,
    data: Result<Vec<Item>, String>,
    refreshing: bool,
) {
    {
        let mut state = app.borrow_mut();
        if state.revision != revision || !state.pending.contains(&Kind::Live) {
            return;
        }
        if !refreshing {
            state.pending.remove(&Kind::Live);
            state.finish_source_refresh(Kind::Live, &data);
        }
        match data {
            Ok(items) => {
                let (radio, tv): (Vec<_>, Vec<_>) =
                    items.into_iter().partition(|item| item.kind == Kind::Radio);
                let mut catalog = Catalog::new(tv);
                live::tools::arrange(&state, &mut catalog);
                state.catalog_previews.remove(&Kind::Live);
                let first_load = state.model.insert(Kind::Live, catalog).is_none();
                live::radio_catalog_changed(&mut state);
                state.model.remove(&Kind::Radio);
                if !radio.is_empty() {
                    state.model.insert(Kind::Radio, Catalog::new(radio));
                }
                if first_load && let Some(page) = state.recent_radio_page() {
                    state.page = page;
                }
                for kind in [Kind::Live, Kind::Radio] {
                    state.sync_browse_filter(kind);
                    state.restore_catalog_page_for_focus(kind);
                }
            }
            Err(error) => {
                if !state.model.contains_key(&Kind::Live) {
                    state.failures.insert(Kind::Live, error);
                }
            }
        }
    }
    maybe_render(app, Kind::Live);
}

fn load_guide(app: &Shared, refresh: bool) {
    let (source, revision, key) = {
        let mut state = app.borrow_mut();
        if !state.settings.source.configured()
            || state.guide_pending
            || (!refresh && state.guide.is_some())
        {
            return;
        }
        state.guide_pending = true;
        state.guide_error = None;
        (
            state.settings.source.clone(),
            state.revision,
            format!(
                "{}:guide:archive",
                App::source_fingerprint(&state.settings.source)
            ),
        )
    };
    if app.borrow().view == View::Guide {
        ui::render_content(app);
    }
    live::refresh(app);
    let app = app.clone();
    spawn_local(async move {
        if !refresh
            && let Some(entry) =
                io::read_recent::<Vec<Programme>>(&key, io::GUIDE_RETENTION_MS).await
        {
            let refreshing = entry.age_ms > io::GUIDE_FRESH_MS;
            publish_guide(&app, revision, Ok(entry.value), refreshing);
            if !refreshing {
                return;
            }
            io::after_frame().await;
        }
        // The channel download also supplies the XMLTV header, including an explicit absence.
        if !source.playlist.is_empty() && source.guide.is_empty() {
            while app.borrow().revision == revision && app.borrow().pending.contains(&Kind::Live) {
                io::delay(50).await;
            }
        }
        if app.borrow().revision != revision {
            return;
        }
        let header = app.borrow().playlist_header.clone();
        let result = sources::guide(&source, header).await;
        if app.borrow().revision != revision {
            return;
        }
        let mut encoded = result
            .as_ref()
            .ok()
            .filter(|rows| !rows.is_empty())
            .and_then(|rows| serde_json::to_string(&(js_sys::Date::now(), rows)).ok());
        // Persist compact playlist guides before a quick restart. Large feeds yield to the UI first.
        if !source.playlist.is_empty()
            && let Some(data) = encoded.take_if(|data| data.len() <= 64 * 1024)
        {
            io::put_encoded(&key, data).await;
        }
        publish_guide(&app, revision, result, false);
        if let Some(encoded) = encoded {
            io::after_frame().await;
            if app.borrow().revision == revision {
                io::put_encoded(&key, encoded).await;
            }
        }
    });
}

fn publish_guide(
    app: &Shared,
    revision: u64,
    result: Result<Vec<Programme>, String>,
    refreshing: bool,
) {
    let visible = {
        let mut state = app.borrow_mut();
        if state.revision != revision {
            return;
        }
        state.guide_pending = refreshing;
        match result {
            Ok(programmes) if programmes.is_empty() && state.guide.is_some() => {}
            Ok(programmes) => {
                let mut map: HashMap<String, Vec<Programme>> = HashMap::new();
                for programme in programmes {
                    map.entry(programme.channel.trim().to_ascii_lowercase())
                        .or_default()
                        .push(programme);
                }
                for rows in map.values_mut() {
                    live::normalize_programmes(rows);
                }
                state.guide = Some(map);
                state.live_guide.invalidate_sport();
            }
            Err(error) => {
                if state.guide.is_none() {
                    state.guide_error = Some(error);
                }
            }
        }
        if !state.settings.source.playlist.is_empty()
            && state.view != View::Guide
            && !state.live_guide.is_open()
        {
            keep_playlist_programmes(&mut state);
            ui::update_live_programmes(&state);
            false
        } else {
            matches!(state.view, View::Guide | View::Live) && state.playback.is_none()
        }
    };
    if visible {
        ui::render_content(app);
    }
    live::refresh(app);
}

fn find_item(state: &App, key: &str) -> Option<Item> {
    state
        .view
        .kind()
        .and_then(|kind| {
            let (_, id) = key.split_once(':')?;
            [
                state.browse_catalog(kind),
                state.vod_partial.get(&kind),
                state.catalog_previews.get(&kind),
            ]
            .into_iter()
            .flatten()
            .find_map(|catalog| {
                catalog
                    .items
                    .iter()
                    .find(|item| item.id == id && item.key() == key)
            })
        })
        .cloned()
        .or_else(|| {
            if state.family.locked {
                return None;
            }
            let key = state.library_key_for(key);
            state
                .library
                .favorites
                .get(&key)
                .or_else(|| state.library.recent.get(&key))
                .or_else(|| {
                    state
                        .library
                        .series
                        .get(&key)
                        .map(|progress| &progress.series)
                })
                .cloned()
        })
}

fn flip_favorite(app: &Shared, key: &str) {
    let mut state = app.borrow_mut();
    let item = if let Some(play) = &state.playback {
        (play.item.key() == key).then(|| play.item.clone())
    } else if let Some(detail) = &state.detail {
        (detail.item.key() == key).then(|| detail.item.clone())
    } else {
        find_item(&state, key)
    };
    let Some(item) = item else {
        return;
    };
    let in_player = state.playback.is_some();
    let key = state.library_key(&item);
    let stamp = format!("{key}:list");
    let previous = if matches!(item.kind, Kind::Movie | Kind::Series) {
        Some(state.library.stamp(&stamp))
    } else {
        None
    };
    let removed = state.library.favorites.remove(&key);
    if removed.is_none() {
        state.library.favorites.insert(key.clone(), item);
    }
    if !io::save_private(LIBRARY_KEY, &state.library) {
        if let Some(before) = previous {
            state.library.undo_stamp(&stamp, before);
        }
        if let Some(original) = removed {
            state.library.favorites.insert(key, original);
        } else {
            state.library.favorites.remove(&key);
        }
        state.note(tr("Mijn lijst opslaan mislukt op dit apparaat."));
        return;
    }
    state.sync.soon();
    state.invalidate_watch_recommendations();
    drop(state);
    if !in_player {
        ui::render_content(app);
    }
}

fn toggle_movie_watched(app: &Shared) {
    let mut state = app.borrow_mut();
    let Some(detail) = state.detail.as_ref().filter(|detail| {
        detail.item.kind == Kind::Movie && !detail.item.id.is_empty() && state.playback.is_none()
    }) else {
        return;
    };
    let key = state.library_key(&detail.item);
    let movie = detail.item.clone();
    let scope = state.watch_source().into_owned();
    let library = &mut state.library;
    let previous_change = library.progress_changes.insert(key.clone(), io::now());
    if library.watched.remove(&key) {
        if !io::save_private(LIBRARY_KEY, library) {
            library.restore_change(&key, previous_change);
            library.watched.insert(key);
            state.note(tr("Mijn lijst opslaan mislukt op dit apparaat."));
            return;
        }
    } else {
        library.watched.insert(key.clone());
        let position = library.positions.remove(&key);
        let recent = library.recent.remove(&key);
        let watching = library.watching.remove(&key);
        let previous_seeds = library.movie_seeds.get(&scope).cloned();
        discovery::remember_movie(library, &scope, &movie);
        if !io::save_private(LIBRARY_KEY, library) {
            library.restore_change(&key, previous_change);
            library.watched.remove(&key);
            if let Some(previous) = previous_seeds {
                library.movie_seeds.insert(scope, previous);
            } else {
                library.movie_seeds.remove(&scope);
            }
            library
                .positions
                .extend(position.map(|value| (key.clone(), value)));
            library
                .recent
                .extend(recent.map(|value| (key.clone(), value)));
            library.watching.extend(watching.map(|value| (key, value)));
            state.note(tr("Mijn lijst opslaan mislukt op dit apparaat."));
            return;
        }
    }
    state.invalidate_watch_recommendations();
    state.note("");
    drop(state);
    ui::render_content(app);
}

fn select_item(app: &Shared, key: &str, command: &str) {
    let resume = command == "continue-item";
    let item = {
        let state = app.borrow();
        if matches!(
            command,
            "discover-movie" | "recommend-movie" | "seasonal-movie" | "because-movie" | "top-movie"
        ) {
            key.strip_prefix("Movie:")
                .and_then(|id| discovery_item(&state, Kind::Movie, id).cloned())
        } else if matches!(
            command,
            "discover-series" | "seasonal-series" | "because-series" | "top-series"
        ) {
            key.strip_prefix("Series:")
                .and_then(|id| discovery_item(&state, Kind::Series, id).cloned())
        } else if command == "hero-info" {
            key.strip_prefix("Movie:")
                .and_then(|id| discovery_item(&state, Kind::Movie, id).cloned())
                .or_else(|| {
                    key.strip_prefix("Series:")
                        .and_then(|id| discovery_item(&state, Kind::Series, id).cloned())
                })
                .or_else(|| find_item(&state, key))
        } else {
            resume
                .then(|| {
                    state
                        .library
                        .recent
                        .get(&state.library_key_for(key))
                        .cloned()
                })
                .flatten()
                .or_else(|| find_item(&state, key))
        }
    };
    let Some(item) = item else {
        return;
    };
    open_item(app, item, command);
}

impl Detail {
    // Each series page owns its episode list. Keep the catalog origin and the most recent pages.
    fn bounded_history(mut self) -> Box<Self> {
        const RETAIN_RECENT: usize = 4;
        let mut oldest = &mut self;
        for _ in 1..RETAIN_RECENT {
            let Some(ref mut parent) = oldest.previous_detail else {
                return Box::new(self);
            };
            oldest = parent;
        }
        if let Some(parent) = &mut oldest.previous_detail
            && let Some(root) = parent.previous_detail.take()
        {
            oldest.origin_rail = parent.origin_rail.take();
            oldest.origin_page = parent.origin_page;
            oldest.previous_detail = Some(root);
        }
        Box::new(self)
    }
}

fn open_item(app: &Shared, item: Item, command: &str) {
    {
        let state = app.borrow();
        if state.family.locked && !state.family.allows(&state.source_key, &item) {
            return;
        }
    }
    if matches!(command, "discover-movie" | "discover-series")
        && app
            .borrow()
            .detail
            .as_ref()
            .is_some_and(|d| d.item.kind == item.kind && d.item.id == item.id)
    {
        return;
    }
    let resume = command == "continue-item";
    let discovery_origin = match command {
        "discover-movie" => Some("discover-movie"),
        "discover-series" => Some("discover-series"),
        "recommend-movie" => Some("recommend-movie"),
        "seasonal-movie" => Some("seasonal-movie"),
        "seasonal-series" => Some("seasonal-series"),
        "because-movie" => Some("because-movie"),
        "because-series" => Some("because-series"),
        "top-movie" => Some("top-movie"),
        "top-series" => Some("top-series"),
        "hero-info" => Some("hero-info"),
        _ => None,
    };
    if item.kind.is_live_stream()
        || item.kind == Kind::Episode
        || (resume && item.kind == Kind::Movie)
    {
        discovery::cancel_series(&mut app.borrow_mut());
        player::start(app, item, false);
        return;
    }
    let needs_catalog = {
        let mut state = app.borrow_mut();
        let version = state.next_sequence();
        let needs_catalog = state.view == View::Library
            && !state.settings.source.server.is_empty()
            && discovery_catalog(&state, item.kind).is_none();
        let origin_page = state.page;
        let previous_detail = if matches!(command, "discover-movie" | "discover-series") {
            state.detail.take().map(Detail::bounded_history)
        } else {
            None
        };
        state.page = 0;
        let origin_rail = ui::rails::Position::capture(&state);
        state.rails.get_mut().enter_detail();
        state.detail = Some(Detail {
            extra: None,
            approval: catalog_approval(&state, &item),
            item,
            origin_page,
            origin_rail,
            resume_from_shelf: resume,
            resume_pending: resume,
            episodes: Vec::new(),
            season_overviews: HashMap::new(),
            season: None,
            loading: true,
            error: None,
            version,
            suggested_titles: Vec::new(),
            online_titles: Vec::new(),
            previous_detail,
            evening_origin: None,
            search_origin: None,
            discovery_origin,
        });
        needs_catalog
    };
    load_detail(app, needs_catalog);
}

fn load_detail(app: &Shared, needs_catalog: bool) {
    let (version, source, item, resume) = {
        let state = app.borrow();
        let Some(detail) = &state.detail else { return };
        (
            detail.version,
            state.settings.source.clone(),
            detail.item.clone(),
            detail.resume_pending,
        )
    };
    let lookup = (item.kind == Kind::Series).then(|| episode_cache::Lookup::new(&source, &item));
    discovery::cancel_series(&mut app.borrow_mut());
    ui::render(app);
    ui::focus_catalog(app);
    if needs_catalog {
        load_catalog(app, item.kind, false);
    }
    let app = app.clone();
    spawn_local(async move {
        let mut item = item;
        let mut refresh = None;
        let mut episodes = if let Some(lookup) = lookup {
            async {
                let lookup = lookup?;
                let data = if app.borrow().family.locked {
                    lookup.latest().await?
                } else {
                    let (data, update) = lookup.load().await?;
                    refresh = update;
                    data
                };
                Ok(sources::episode_list(&source, &mut item, &data))
            }
            .await
        } else {
            let _ = sources::movie(&source, &mut item).await;
            Ok((Vec::new(), HashMap::new()))
        };
        let (visible, resume_target, lookup, focus_resume) = {
            let mut state = app.borrow_mut();
            if state.family.locked
                && let Ok((list, _)) = &mut episodes
            {
                list.retain(|episode| !crate::audience::restricted(episode));
            }
            let focus_resume = (state.family.locked || item.kind == Kind::Series)
                && state.document.active_element().is_some_and(|active| {
                    matches!(
                        active.get_attribute("data-cmd").as_deref(),
                        Some("back" | "save-title")
                    )
                });
            if state
                .detail
                .as_ref()
                .is_none_or(|detail| detail.version != version)
            {
                return;
            }
            if item.kind == Kind::Series
                && refresh.is_none()
                && let Ok((list, _)) = &episodes
            {
                confirm_episodes(&mut state, &item, list);
            }
            let lookup = (episodes.is_ok()
                && !state.family.locked
                && !resume
                && !state.settings.tmdb_token.is_empty())
            .then(|| (item.clone(), state.settings.tmdb_token.clone()));
            let Some(detail) = &mut state.detail else {
                return;
            };
            detail.item = item;
            detail.loading = false;
            match episodes {
                Ok((list, overviews)) => {
                    detail.season = list.first().map(|episode| episode.season);
                    detail.episodes = list;
                    detail.season_overviews = overviews;
                }
                Err(error) => detail.error = Some(error),
            }
            let resume_pending = std::mem::take(&mut detail.resume_pending);
            state.align_series_page();
            let visible = state.playback.is_none();
            let resume_target = if resume_pending && visible && state.viewer_screen.is_none() {
                state.detail.as_ref().and_then(|detail| {
                    state
                        .series_target(&detail.item, &detail.episodes)
                        .map(|(item, _)| item.clone())
                })
            } else {
                None
            };
            (visible, resume_target, lookup, focus_resume)
        };
        if let Some(update) = refresh {
            let app = app.clone();
            spawn_local(async move {
                if let Ok(data) = update.await {
                    refresh_episodes(&app, version, &source, &data);
                }
            });
        }
        if let Some(episode) = resume_target {
            player::start(&app, episode, false);
        } else if visible {
            editions::queue(&app, None);
            ui::render_content(&app);
            if focus_resume {
                ui::focus_catalog(&app);
            }
            io::after_frame().await;
            let changed = {
                let mut state = app.borrow_mut();
                state
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail.version == version)
                    && refresh_title_suggestions(&mut state)
            };
            if changed {
                ui::render_content(&app);
            }
        }
        if let Some((item, token)) = lookup {
            tmdb::update_suggestions(&app, version, &item, &token).await;
        }
    });
}

fn confirm_episodes(state: &mut App, item: &Item, episodes: &[Item]) {
    discovery::opened_series(state, item, episodes);
    if let Some(progress) = state
        .series_progress(item)
        .filter(|progress| discovery::check_progress(state, progress))
    {
        let watched_episode = progress
            .matched_episode(episodes)
            .filter(|episode| progress.finished && !episode.id.is_empty())
            .map(|episode| state.library_key(episode));
        let restored = watched_episode.is_some_and(|key| state.library.watched.insert(key));
        let key = state.library_key(item);
        let App { library, .. } = state;
        if let Some(progress) = library.series.get(&key) {
            let watch = library.watching.entry(key).or_default();
            let before = (watch.has_next, watch.new_episode, watch.next_episode_check);
            discovery::observe_episodes(watch, progress, episodes, io::now());
            if restored || before != (watch.has_next, watch.new_episode, watch.next_episode_check) {
                io::save_private(LIBRARY_KEY, library);
            }
        }
    }
}

fn refresh_episodes(app: &Shared, version: u64, source: &Source, data: &serde_json::Value) {
    let mut state = app.borrow_mut();
    let Some(detail) = &state.detail else { return };
    if detail.version != version
        || state.playback.is_some()
        || state.family.locked
        || state.viewer_screen.is_some()
        || detail.extra.is_some()
    {
        return;
    }
    let mut item = detail.item.clone();
    let (episodes, overviews) = sources::episode_list(source, &mut item, data);
    confirm_episodes(&mut state, &item, &episodes);
    let focus = state
        .document
        .active_element()
        .and_then(|el| ui::focus_identity(&el));
    let page = state.page;
    let Some(detail) = state.detail.as_mut() else {
        return;
    };
    if detail.episodes == episodes && detail.season_overviews == overviews && detail.item == item {
        return;
    }
    let season = detail
        .season
        .filter(|s| episodes.iter().any(|e| e.season == *s))
        .or_else(|| episodes.first().map(|e| e.season));
    let current = episodes.iter().filter(|e| Some(e.season) == season);
    let selected = focus
        .as_ref()
        .filter(|(cmd, _)| cmd == "episode")
        .and_then(|(_, id)| current.clone().position(|e| e.id == *id));
    let last_page = current.count().saturating_sub(1) / PAGE_SIZE;
    detail.season = season;
    detail.item = item;
    detail.episodes = episodes;
    detail.season_overviews = overviews;
    state.page = selected.map_or(page.min(last_page), |index| index / PAGE_SIZE);
    drop(state);
    ui::render_content(app);
    if focus.is_some()
        && app
            .borrow()
            .document
            .active_element()
            .is_none_or(|el| el.tag_name() == "BODY")
    {
        ui::focus_catalog(app);
    }
}

fn discovery_catalog(state: &App, kind: Kind) -> Option<&Catalog> {
    state
        .browse_catalog(kind)
        .or_else(|| state.vod_partial.get(&kind))
        .or_else(|| state.catalog_previews.get(&kind))
}

fn discovery_item<'a>(state: &'a App, kind: Kind, id: &str) -> Option<&'a Item> {
    [
        state.browse_catalog(kind),
        state.vod_partial.get(&kind),
        state.catalog_previews.get(&kind),
    ]
    .into_iter()
    .flatten()
    .find_map(|catalog| catalog.items.iter().find(|item| item.id == id))
}

// Saved favorites can contain a year enriched by the details API. Only approve the original feed identity.
fn catalog_approval(state: &App, item: &Item) -> Option<crate::audience::Approval> {
    discovery_item(state, item.kind, &item.id)
        .filter(|entry| entry.title == item.title && entry.category == item.category)
        .and_then(crate::audience::Approval::for_title)
}

fn refresh_title_suggestions(state: &mut App) -> bool {
    if state.family.locked || state.playback.is_some() {
        return false;
    }
    let Some(detail) = state.detail.as_ref().filter(|detail| !detail.loading) else {
        return false;
    };
    let kind = detail.item.kind;
    let Some(catalog) = discovery_catalog(state, kind) else {
        return false;
    };
    let lang = state.language_filter(kind);
    let online =
        crate::movie_discovery::available_online(catalog, &detail.item, &detail.online_titles);
    let english_subset = catalog.english_subset;
    let visible_matches = online.ids_for(lang);
    let suggestions = discovery::suggestions(state, catalog, &detail.item, visible_matches);
    if !online.ids(false).is_empty() && state.model.contains_key(&kind) {
        let seed = &detail.item.id;
        let matches = &mut state.library.online_matches;
        let cached = matches.iter().position(|row| {
            row.source == state.source_key && row.kind == kind && &row.seed == seed
        });
        let online =
            online.for_storage(cached.map(|index| &matches[index].matches), english_subset);
        if cached.is_none_or(|index| matches[index].matches != online) {
            if let Some(index) = cached {
                matches.remove(index);
            }
            matches.push(crate::movie_discovery::RelatedTitles {
                source: state.source_key.clone(),
                kind,
                seed: seed.clone(),
                matches: online,
            });
            if matches.len() > 24 {
                matches.remove(0);
            }
            state.recommendations.get_mut().clear();
            io::save_private(LIBRARY_KEY, &state.library);
        }
    }
    let Some(detail) = &mut state.detail else {
        return false;
    };
    if detail.suggested_titles == suggestions {
        return false;
    }
    detail.suggested_titles = suggestions;
    state.playback.is_none()
}

fn focus(_document: &Document, element: &Element) {
    let Some(element) = element.dyn_ref::<HtmlElement>() else {
        return;
    };
    let _ = element.focus();
    let options = web_sys::ScrollIntoViewOptions::new();
    options.set_block(web_sys::ScrollLogicalPosition::Nearest);
    options.set_inline(web_sys::ScrollLogicalPosition::Nearest);
    element.scroll_into_view_with_scroll_into_view_options(&options);
}
