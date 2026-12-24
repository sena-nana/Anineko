//! The parts of [`AninekoApp`](crate::AninekoApp), one per domain.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Instant;

use anineko_core::{
    AirDay, CollectionStatus, DanmakuComment, DanmakuFilterKind, DownloadId, LocalLibraryFilter,
    LocalLibraryViewMode, LocalMediaItem, RssSubscriptionRule, RssSubscriptionStore,
};
use anineko_danmaku::{DanmakuLayoutConfig, DanmakuLayoutEngine};

use crate::library::LocalBindingStore;
use crate::services::{PendingSystemNotification, ProxyTestResult};
use crate::types::*;

/// Current page and the way back.
pub struct NavState {
    pub route: Route,
    pub previous_route: Route,
    pub detail_return_route: Route,
    pub back_stack: Vec<Route>,
    pub forward_stack: Vec<Route>,
    pub detail_subject_id: SubjectId,
}

impl Default for NavState {
    fn default() -> Self {
        Self {
            route: Route::Tracking,
            previous_route: Route::Tracking,
            detail_return_route: Route::Tracking,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            detail_subject_id: 0,
        }
    }
}

/// Loading of the live Bangumi catalog.
#[derive(Default)]
pub struct HydrationState {
    pub done: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub retry_requested: bool,
    pub cover_retry_requested: bool,
    pub detail_error: Option<(SubjectId, String)>,
}

/// Bangumi app credentials built into a release. Bangumi requires the secret for the token
/// exchange, so anyone can read it out of the executable; it only identifies the app.
#[derive(Clone, Copy)]
pub(crate) struct BuiltinOauthClient {
    pub id: &'static str,
    pub secret: &'static str,
}

impl BuiltinOauthClient {
    fn from_build() -> Option<Self> {
        let id = option_env!("ANINEKO_BANGUMI_CLIENT_ID")?.trim();
        let secret = option_env!("ANINEKO_BANGUMI_CLIENT_SECRET")?.trim();
        (!id.is_empty() && !secret.is_empty()).then_some(Self { id, secret })
    }
}

/// Bangumi account dialog and sync. Secrets stay in memory and are cleared on close and submit.
pub struct AccountState {
    pub dialog_open: bool,
    pub auth_method: BangumiAuthMethod,
    pub(crate) builtin_client: Option<BuiltinOauthClient>,
    pub token_input: String,
    pub oauth_client_id: String,
    pub oauth_client_secret: String,
    pub auth_busy: bool,
    pub oauth_waiting: bool,
    pub auth_error: Option<String>,
    pub sync_busy: bool,
    pub session_checking: bool,
    pub(crate) cached_session_unverified: bool,
    pub pending_local_merge: Option<LocalBangumiMergeSummary>,
}

impl Default for AccountState {
    fn default() -> Self {
        let builtin_client = BuiltinOauthClient::from_build();
        Self {
            builtin_client,
            dialog_open: false,
            auth_method: if builtin_client.is_some() {
                BangumiAuthMethod::OneClick
            } else {
                BangumiAuthMethod::AccessToken
            },
            token_input: String::new(),
            oauth_client_id: String::new(),
            oauth_client_secret: String::new(),
            auth_busy: false,
            oauth_waiting: false,
            auth_error: None,
            sync_busy: false,
            session_checking: false,
            cached_session_unverified: false,
            pending_local_merge: None,
        }
    }
}

impl AccountState {
    /// Whether this build can sign in without the user creating anything on Bangumi.
    #[must_use]
    pub const fn one_click_available(&self) -> bool {
        self.builtin_client.is_some()
    }
}

/// 找番: filters, results and running queries.
pub struct DiscoverState {
    pub hero_index: usize,
    pub tab: DiscoverTab,
    pub day: AirDay,
    pub search_query: String,
    pub season_year: DiscoverSeasonYear,
    pub quarter: DiscoverQuarter,
    pub index_year: DiscoverSeasonYear,
    pub index_quarter: DiscoverQuarter,
    pub featured_genre: String,
    pub genre: Option<String>,
    pub sort: DiscoverSort,
    pub search_results: Option<Vec<SubjectId>>,
    pub season_results: Option<Vec<SubjectId>>,
    pub featured_genre_results: Option<Vec<SubjectId>>,
    pub season_error: Option<String>,
    pub index_error: Option<String>,
    pub genre_error: Option<String>,
    pub season_has_more: bool,
    pub index_has_more: bool,
    pub trending_ids: Vec<SubjectId>,
    pub top_ranked_ids: Vec<SubjectId>,
    pub(crate) query_seq: u64,
    pub(crate) pending_season_query_id: Option<u64>,
    pub(crate) pending_index_query_id: Option<u64>,
    pub(crate) pending_genre_query_id: Option<u64>,
}

impl Default for DiscoverState {
    fn default() -> Self {
        Self {
            hero_index: 0,
            tab: DiscoverTab::Featured,
            day: AirDay::Friday,
            search_query: String::new(),
            season_year: DiscoverSeasonYear::All,
            quarter: DiscoverQuarter::All,
            index_year: DiscoverSeasonYear::All,
            index_quarter: DiscoverQuarter::All,
            featured_genre: "奇幻".to_owned(),
            genre: None,
            sort: DiscoverSort::Recommended,
            search_results: None,
            season_results: None,
            featured_genre_results: None,
            season_error: None,
            index_error: None,
            genre_error: None,
            season_has_more: false,
            index_has_more: false,
            trending_ids: Vec::new(),
            top_ranked_ids: Vec::new(),
            query_seq: 0,
            pending_season_query_id: None,
            pending_index_query_id: None,
            pending_genre_query_id: None,
        }
    }
}

/// 首页、放送表 and 我的追番.
pub struct TrackingState {
    pub home_layout_dialog_open: bool,
    /// Waiting for the user to choose what following does with new episodes.
    pub follow_prompt: Option<FollowTarget>,
    pub schedule_watching_only: bool,
    pub schedule_selected_day: AirDay,
    pub schedule_view_mode: ScheduleViewMode,
    pub collection_tab: CollectionStatus,
    pub show_history: bool,
    pub view_mode: TrackingViewMode,
    pub visible_limit: usize,
}

impl Default for TrackingState {
    fn default() -> Self {
        Self {
            home_layout_dialog_open: false,
            follow_prompt: None,
            schedule_watching_only: false,
            schedule_selected_day: AirDay::Monday,
            schedule_view_mode: ScheduleViewMode::DailyGrid,
            collection_tab: CollectionStatus::Watching,
            show_history: false,
            view_mode: TrackingViewMode::PosterGrid,
            visible_limit: 36,
        }
    }
}

/// Player runtime and automatic source fallback.
pub struct PlayerState {
    pub unavailable_reason: Option<String>,
    pub runtime_info: crate::services::PlayerRuntimeInfo,
    pub install_state: crate::runtime_installer::LibmpvInstallState,
    pub(crate) install_rx:
        Option<std::sync::mpsc::Receiver<crate::runtime_installer::LibmpvInstallState>>,
    pub(crate) current_source_id: Option<String>,
    pub(crate) fallback_attempts: u8,
    pub(crate) tried_source_ids: HashSet<String>,
    pub(crate) bt_stall_since: Option<std::time::Instant>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            unavailable_reason: None,
            runtime_info: Default::default(),
            install_state: crate::runtime_installer::LibmpvInstallState::Idle,
            install_rx: None,
            current_source_id: None,
            fallback_attempts: 0,
            tried_source_ids: HashSet::new(),
            bt_stall_since: None,
        }
    }
}

/// Loaded danmaku, its overlay and the filter rule being written.
pub struct DanmakuState {
    pub engine: DanmakuLayoutEngine,
    pub comments: Vec<DanmakuComment>,
    pub source_label: String,
    pub error: Option<String>,
    pub loading: bool,
    /// Rule being written in settings: kind and pattern.
    pub rule_draft: (DanmakuFilterKind, String),
    /// Why the rule was last refused.
    pub rule_error: Option<String>,
    pub(crate) fetched_key: Option<(SubjectId, u64)>,
    pub(crate) last_overlay_hash: u64,
    pub(crate) last_overlay_push_at: Option<Instant>,
}

impl Default for DanmakuState {
    fn default() -> Self {
        Self {
            engine: DanmakuLayoutEngine::new(DanmakuLayoutConfig::default()),
            comments: Vec::new(),
            source_label: String::new(),
            error: None,
            loading: false,
            rule_draft: (DanmakuFilterKind::Keyword, String::new()),
            rule_error: None,
            fetched_key: None,
            last_overlay_hash: 0,
            last_overlay_push_at: None,
        }
    }
}

/// 观影页: panels, episode list and source filters.
pub struct WatchState {
    pub side_tab: WatchSideTab,
    pub episode_display_mode: EpisodeDisplayMode,
    pub detail_episode_mode: DetailEpisodeMode,
    pub detail_episode_limit: usize,
    pub viewport_mode: WatchViewportMode,
    pub stage_hovered: bool,
    pub overlay_panel: WatchOverlayPanel,
    pub osd_message: Option<(String, Instant)>,
    pub source_search_query: String,
    pub source_protocol_filter: Option<WatchSourceProtocolFilter>,
    pub source_resolution_filter: Option<String>,
    pub source_subtitle_filter: Option<String>,
    pub source_fansub_filter: Option<String>,
    pub source_filters_open: bool,
    pub source_advanced_open: bool,
}

impl Default for WatchState {
    fn default() -> Self {
        Self {
            side_tab: WatchSideTab::Episodes,
            episode_display_mode: EpisodeDisplayMode::List,
            detail_episode_mode: DetailEpisodeMode::Cards,
            detail_episode_limit: 48,
            viewport_mode: WatchViewportMode::Normal,
            stage_hovered: false,
            overlay_panel: WatchOverlayPanel::None,
            osd_message: None,
            source_search_query: String::new(),
            source_protocol_filter: None,
            source_resolution_filter: None,
            source_subtitle_filter: None,
            source_fansub_filter: None,
            source_filters_open: false,
            source_advanced_open: false,
        }
    }
}

/// Source queries, subscriptions and the source dialog.
pub struct SourcesState {
    pub(crate) pending_queries: usize,
    pub(crate) pending_target: Option<(SubjectId, f32)>,
    pub(crate) pending_autoplay_target: Option<(SubjectId, f32)>,
    pub subject_id: Option<SubjectId>,
    pub episode: Option<f32>,
    pub last_failures: Vec<(String, String)>,
    /// Whether the last search for an episode (number × 10) found a release.
    pub(crate) releases: BTreeMap<(SubjectId, i32), bool>,
    pub(crate) pending_subscription_syncs: usize,
    pub dialog_open: bool,
    pub dialog_tab: SourceDialogTab,
    pub editing_id: Option<String>,
    pub test_busy: HashSet<String>,
    pub test_results: HashMap<String, ProxyTestResult>,
    pub show_all: bool,
}

impl Default for SourcesState {
    fn default() -> Self {
        Self {
            pending_queries: 0,
            pending_target: None,
            pending_autoplay_target: None,
            subject_id: None,
            episode: None,
            last_failures: Vec::new(),
            releases: BTreeMap::new(),
            pending_subscription_syncs: 0,
            dialog_open: false,
            dialog_tab: SourceDialogTab::CustomServer,
            editing_id: None,
            test_busy: HashSet::new(),
            test_results: HashMap::new(),
            show_all: false,
        }
    }
}

/// 下载任务: list, selection, dialogs and storage figures.
pub struct DownloadsState {
    pub section: CacheViewSection,
    pub selected_id: Option<DownloadId>,
    /// Tasks picked for a batch operation; `None` outside multi-select.
    pub selection: Option<BTreeSet<DownloadId>>,
    pub filter: DownloadFilter,
    pub search: String,
    pub inspector_tab: DownloadInspectorTab,
    pub inspector_open: bool,
    pub sequential: bool,
    pub delete_confirm_target: Option<DeleteConfirmTarget>,
    pub delete_confirm_remove_files: bool,
    pub new_dialog_open: bool,
    pub new_draft: NewDownloadDraft,
    pub(crate) pending_ops: usize,
    pub(crate) pending_stream_target: Option<(SubjectId, u64)>,
    pub dht_nodes: u32,
    pub free_disk_gib: f32,
    pub free_disk_bytes: u64,
    pub stream_cache_used_bytes: u64,
    pub permanent_library_used_bytes: u64,
    pub(crate) next_task_seq: u64,
}

impl Default for DownloadsState {
    fn default() -> Self {
        Self {
            section: CacheViewSection::Tasks,
            selected_id: None,
            selection: None,
            filter: DownloadFilter::All,
            search: String::new(),
            inspector_tab: DownloadInspectorTab::Overview,
            inspector_open: false,
            sequential: true,
            delete_confirm_target: None,
            delete_confirm_remove_files: false,
            new_dialog_open: false,
            new_draft: NewDownloadDraft::default(),
            pending_ops: 0,
            pending_stream_target: None,
            dht_nodes: 0,
            free_disk_gib: 0.0,
            free_disk_bytes: 0,
            stream_cache_used_bytes: 0,
            permanent_library_used_bytes: 0,
            next_task_seq: 100,
        }
    }
}

/// 本地番剧: files, bindings and scans.
pub struct LibraryState {
    pub filter: LocalLibraryFilter,
    pub view_mode: LocalLibraryViewMode,
    pub items: Vec<LocalMediaItem>,
    pub bindings: LocalBindingStore,
    pub search: String,
    pub sort: LocalLibrarySort,
    pub add_dialog_open: bool,
    pub drawer_group: Option<String>,
    pub bind_dialog_group: Option<String>,
    pub bind_query: String,
    pub(crate) pending_scan: bool,
    pub(crate) notify_scan_complete: bool,
}

impl Default for LibraryState {
    fn default() -> Self {
        Self {
            filter: LocalLibraryFilter::All,
            view_mode: LocalLibraryViewMode::PosterGrid,
            items: Vec::new(),
            bindings: LocalBindingStore::default(),
            search: String::new(),
            sort: LocalLibrarySort::Title,
            add_dialog_open: false,
            drawer_group: None,
            bind_dialog_group: None,
            bind_query: String::new(),
            pending_scan: false,
            notify_scan_complete: false,
        }
    }
}

/// 自动追新: rules, editor and polling.
#[derive(Default)]
pub struct RssState {
    pub store: RssSubscriptionStore,
    pub dialog_open: bool,
    pub editing_rule: Option<RssSubscriptionRule>,
    pub poll_busy: bool,
    pub(crate) poll_manual: bool,
    pub(crate) last_poll_at: Option<Instant>,
    pub(crate) notified_complete_uris: HashSet<String>,
}

/// Command palette.
#[derive(Default)]
pub struct PaletteState {
    pub open: bool,
    pub query: String,
    pub remote_results: Vec<SubjectId>,
    pub(crate) pending_query_id: Option<u64>,
}

/// Settings page, updates, proxy checks and window prompts.
pub struct SystemState {
    pub settings_section: SettingsSection,
    pub update_state: crate::updater::UpdateState,
    pub(crate) update_rx: Option<std::sync::mpsc::Receiver<crate::updater::UpdateState>>,
    pub close_confirm_dialog_open: bool,
    pub proxy_test_busy: bool,
    pub proxy_test_result: Option<ProxyTestResult>,
    pub detected_system_proxy: Option<String>,
    pub(crate) pending_external_urls: Vec<String>,
    pub(crate) pending_system_notifications: Vec<PendingSystemNotification>,
}

impl Default for SystemState {
    fn default() -> Self {
        Self {
            settings_section: SettingsSection::default(),
            update_state: crate::updater::UpdateState::Idle,
            update_rx: None,
            close_confirm_dialog_open: false,
            proxy_test_busy: false,
            proxy_test_result: None,
            detected_system_proxy: None,
            pending_external_urls: Vec::new(),
            pending_system_notifications: Vec::new(),
        }
    }
}
