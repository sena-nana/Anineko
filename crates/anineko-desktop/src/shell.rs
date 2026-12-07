//! Production NanaUI NanaDesign v3 Desktop Shell for Anineko.
//!
//! Architecture:
//! - Full Anineko NanaDesign `ThemeDefinition`s registered in `ThemeRegistry` and installed via
//!   `RuntimeProgram::theme` + `set_theme_tokens` in both Light (Editorial Zinc `#FAFAFB` canvas,
//!   `#FFFFFF` elevated surfaces, `#0969C6` sky blue) and Dark (Obsidian Cinema `#09090B`
//!   canvas, `#111114` flat surfaces, `#74BCFF` luminous sky blue), with `zh-CN` default language
//!   shaping for Noto Sans SC.
//! - Frameless Seanime-inspired immersion: main workspace spans from `y = 0` with a floating
//!   transparent `36px` `AppTitleBar` (`controls_capsule(false)`, `over_media` toggled per route)
//!   hovering cleanly over the top-right edge of the primary workspace.
//! - Collapsible left navigation rail (`56px` icon rail / `180px` expanded `SidebarFrame` with
//!   `28px Small` `SidebarRow`s, Search `Ctrl+K`, Bangumi account, and Dark/Light toggle).
//! - Full-window `OverlayHost` (`CommandPalette` + `Dialog` / `ConfirmDialog`) and `ToastStack`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anineko_app::{
    AninekoApp, AppAction, BangumiAuthMethod, BangumiHydrationPayload, DiscoverTab,
    LiveServiceHooks, NoopServiceHooks, PlaybackState, Route, ScheduleViewMode, ToastSeverity,
    WatchOverlayPanel, WatchViewportMode, fetch_bangumi_hydration,
};
use anineko_core::{
    AppPaths, BangumiSubject, CloseBehavior, CollectionStatus, HomeSectionKind, RssRuleAction,
    StreamingSourceKind, ThemePreference, WindowMaterialPreference,
};
use nana_ui::runtime::view::{self, IntoView, Signal, signal};
use nana_ui::runtime::{
    Activate, AlignSpec, AppTitleBar, Button, CommandPalette, CommandPaletteEvent,
    CommandPaletteItem, ConfirmDialog, ConfirmIntent, ControlSize, Dialog, DialogToggled,
    DocumentId, Entity, FrameworkError, IconButton, LanguageTag, LayoutBox, LengthSpec,
    MountedView, OverflowSpec, OverlayHost, PanelInsets, PopoverAlignment, PositionSpec,
    RuntimeDocument, SemanticColorRole, StableNodeId, Stack, Toast, ToastDismissed, ToastStack,
    ToastTone, View, WhiteSpaceSpec,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};
use nana_ui::{
    ButtonKind, CompiledTheme, DialogSize, FileDialogKind, FileDialogRequest, FileFilter,
    GpuBackendPolicy, GpuContext, HostTextureRegistry, MaterialEffect, RoutedInput, RuntimeProgram,
    RuntimeProgramContext, RuntimeProgramUpdate, ThemeAppearance,
};
use nana_ui_platform::host::WindowCommand;
use nana_ui_platform::{FullscreenMode, FullscreenRequest, WindowEvent, WindowGeometry, WindowId};

use crate::capsule::{
    NavSidebarSnapshot, SidebarRouteHandles, mount_nav_sidebar, sidebar_width_for,
    sync_nav_sidebar_active_route,
};
use crate::design::{
    BACK_ICON, FORWARD_ICON, HAIRLINE, apply_media_scrim_style, media_secondary_button,
    on_media_text,
};
use crate::dialogs::*;
use crate::notify::{ToastNavEvent, ToastRequest};
use crate::smtc::{SmtcController, SmtcSnapshot, build_smtc_snapshot, should_push_smtc_update};
use crate::textures::TextureStore;
use crate::theme::{self, compile_anineko_theme};
use crate::tray::{SystemTrayHandle, TrayEvent};
use crate::views::watch::WatchPlaybackHandle;
use crate::views::{self, UiMsg, send_action};

const NORMAL_MIN_WINDOW_SIZE: (f64, f64) = (960.0, 640.0);
const PIP_MIN_WINDOW_SIZE: (f64, f64) = (320.0, 180.0);
const PIP_WINDOW_SIZE: (f32, f32) = (480.0, 270.0);
pub(crate) const PIP_DRAG_THRESHOLD_PX: f32 = 5.0;
pub(crate) const DOUBLE_CLICK_MAX_INTERVAL: Duration = Duration::from_millis(400);
pub(crate) const DOUBLE_CLICK_MAX_DISTANCE_PX: f32 = 6.0;
pub(crate) const POINTER_MOVE_EPSILON_PX: f32 = 1.0;
const WAKE_CADENCE_WATCH_PLAYING: Duration = Duration::from_millis(16);
const WAKE_CADENCE_SESSION_CHECK: Duration = Duration::from_millis(50);
const WAKE_CADENCE_ACTIVE_WORK: Duration = Duration::from_millis(250);
const WAKE_CADENCE_IDLE: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq, Eq)]
struct ChromeSnapshot {
    sidebar: NavSidebarSnapshot,
    leading_title: Option<String>,
    over_media: bool,
    can_go_back: bool,
    can_go_forward: bool,
}

fn is_hero_over_media_route(app: &AninekoApp) -> bool {
    match app.route {
        Route::Detail(_) | Route::Watch(_) => true,
        Route::Tracking => {
            app.settings
                .home_sections
                .iter()
                .find(|s| s.visible)
                .is_some_and(|s| s.kind == HomeSectionKind::Hero)
                && app.has_home_hero_subjects()
        }
        Route::Discover => false,
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum CachedPageKey {
    Tracking,
    Schedule,
    Discover,
    Library,
    Cache,
    Settings,
}

impl CachedPageKey {
    const ALL: [Self; 6] = [
        Self::Tracking,
        Self::Schedule,
        Self::Discover,
        Self::Library,
        Self::Cache,
        Self::Settings,
    ];

    const fn from_route(route: Route) -> Option<Self> {
        match route {
            Route::Tracking => Some(Self::Tracking),
            Route::Schedule => Some(Self::Schedule),
            Route::Discover => Some(Self::Discover),
            Route::Library => Some(Self::Library),
            Route::Cache => Some(Self::Cache),
            Route::Settings => Some(Self::Settings),
            Route::Detail(_) | Route::Watch(_) => None,
        }
    }

    const fn is_responsive_grid(self) -> bool {
        matches!(
            self,
            Self::Tracking | Self::Schedule | Self::Discover | Self::Library
        )
    }
}

struct CachedPageSlot {
    #[allow(dead_code)]
    slot_mounted: MountedView,
    host_node: StableNodeId,
    visible_sig: Signal<bool>,
    content: Option<MountedView>,
    dirty: bool,
    grid_bucket: (usize, usize),
}

impl ChromeSnapshot {
    fn capture(app: &AninekoApp, appearance: ThemeAppearance) -> Self {
        let bangumi_display_name = app
            .settings
            .bangumi
            .nickname
            .as_deref()
            .or(app.settings.bangumi.username.as_deref())
            .map(ToOwned::to_owned);
        let sidebar = NavSidebarSnapshot {
            route: app.route,
            previous_route: app.previous_route,
            detail_return_route: app.detail_return_route,
            active_dl_count: app.active_download_count(),
            failed_dl_count: app.failed_download_count(),
            today_schedule_count: app.today_schedule_count(),
            expanded: app.settings.sidebar_expanded,
            appearance,
            bangumi_connected: app.settings.bangumi.connected,
            bangumi_assumed_logged_in: app.is_bangumi_assumed_logged_in(),
            bangumi_sync_busy: app.bangumi_sync_busy,
            bangumi_session_checking: app.bangumi_session_checking,
            bangumi_display_name,
        };
        let leading_title = match app.route {
            Route::Watch(_) => Some(
                app.active_watch_subject_opt()
                    .map(|s| s.display_title().to_owned())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| "观看".to_owned()),
            ),
            Route::Detail(_) => {
                let title = app.active_detail_subject().display_title();
                Some(if title.trim().is_empty() {
                    "作品详情".to_owned()
                } else {
                    title.to_owned()
                })
            }
            _ => None,
        };
        Self {
            sidebar,
            leading_title,
            over_media: is_hero_over_media_route(app),
            can_go_back: app.can_go_back(),
            can_go_forward: app.can_go_forward(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BangumiDialogSnapshot {
    connected: bool,
    session_checking: bool,
    user_id: Option<u64>,
    username: Option<String>,
    nickname: Option<String>,
    auth_method: BangumiAuthMethod,
    auth_busy: bool,
    oauth_waiting: bool,
    sync_busy: bool,
    auth_error: Option<String>,
    collection_counts: [usize; 5],
    last_sync_unix: Option<u64>,
}

impl BangumiDialogSnapshot {
    fn capture(app: &AninekoApp) -> Self {
        let statuses = CollectionStatus::all();
        Self {
            connected: app.settings.bangumi.connected,
            session_checking: app.bangumi_session_checking,
            user_id: app.settings.bangumi.user_id,
            username: app.settings.bangumi.username.clone(),
            nickname: app.settings.bangumi.nickname.clone(),
            auth_method: app.bangumi_auth_method,
            auth_busy: app.bangumi_auth_busy,
            oauth_waiting: app.bangumi_oauth_waiting,
            sync_busy: app.bangumi_sync_busy,
            auth_error: app.bangumi_auth_error.clone(),
            collection_counts: std::array::from_fn(|i| {
                app.subjects_in_collection(statuses[i]).len()
            }),
            last_sync_unix: app.settings.bangumi_last_sync_unix,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileDialogPurpose {
    LocalLibraryFolder,
    LocalLibraryFile,
    StreamCacheDir,
    PermanentLibraryDir,
    SourceJsonFile,
    ExternalSubtitle,
    LocalDanmakuFile,
    CustomLibmpvDll,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SavedWindowBounds {
    position: (f32, f32),
    size: (f32, f32),
    maximized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SavedPipBounds {
    position: (f32, f32),
    size: (f32, f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StagePress {
    pub(crate) down_pos: (f32, f32),
    pub(crate) in_pip: bool,
    pub(crate) drag_started: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StageClick {
    pub(crate) at: Instant,
    pub(crate) pos: (f32, f32),
    pub(crate) in_pip: bool,
    pub(crate) pre_click_playing: bool,
}

/// Top-level desktop shell & NanaUI `RuntimeProgram`.
pub(crate) struct AninekoShell {
    pub(crate) app: AninekoApp,
    pub(crate) document: RuntimeDocument,
    pub(crate) textures: TextureStore,
    theme_registry: nana_ui::theme::ThemeRegistry,
    compiled_theme: Arc<CompiledTheme>,
    chrome_visible: Signal<bool>,
    root_shell: Entity<Stack>,
    primary_workspace: Entity<Stack>,
    sidebar_slot: Entity<Stack>,
    title_bar: Entity<AppTitleBar>,
    title_leading_host: StableNodeId,
    sidebar_host: StableNodeId,
    primary_host: StableNodeId,
    overlay_host: Entity<OverlayHost>,
    mounted_leading: Option<MountedView>,
    mounted_sidebar: Option<MountedView>,
    sidebar_route_handles: Option<SidebarRouteHandles>,
    cached_pages: HashMap<CachedPageKey, CachedPageSlot>,
    transient_page_view: Option<MountedView>,
    last_chrome_snapshot: Option<ChromeSnapshot>,
    last_grid_bucket: (usize, usize),
    visible_textures_dirty: bool,
    pub(crate) watch_playback_handle: Option<WatchPlaybackHandle>,
    page_remount_count: u64,
    palette_entity: Entity<CommandPalette>,
    new_dl_dialog: Entity<Dialog>,
    add_lib_dialog: Entity<Dialog>,
    bangumi_dialog: Entity<Dialog>,
    bangumi_dialog_body_host: StableNodeId,
    bangumi_dialog_footer_host: StableNodeId,
    mounted_bangumi_body: Option<MountedView>,
    mounted_bangumi_footer: Option<MountedView>,
    bangumi_token_sig: Signal<String>,
    bangumi_oauth_id_sig: Signal<String>,
    bangumi_oauth_secret_sig: Signal<String>,
    delete_dialog: Entity<ConfirmDialog>,
    delete_dialog_body_host: StableNodeId,
    mounted_delete_body: Option<MountedView>,
    delete_files_sig: Signal<bool>,
    source_dialog: Entity<Dialog>,
    source_dialog_body_host: StableNodeId,
    source_dialog_footer_host: StableNodeId,
    mounted_source_body: Option<MountedView>,
    mounted_source_footer: Option<MountedView>,
    src_sub_name_sig: Signal<String>,
    src_sub_url_sig: Signal<String>,
    src_url_err_sig: Signal<bool>,
    src_json_sig: Signal<String>,
    src_custom_kind_sig: Signal<Option<Arc<str>>>,
    src_custom_name_sig: Signal<String>,
    src_custom_url_sig: Signal<String>,
    src_custom_key_sig: Signal<String>,
    src_custom_user_sig: Signal<String>,
    src_custom_root_sig: Signal<String>,
    rss_dialog: Entity<Dialog>,
    rss_dialog_body_host: StableNodeId,
    rss_dialog_footer_host: StableNodeId,
    mounted_rss_body: Option<MountedView>,
    mounted_rss_footer: Option<MountedView>,
    rss_name_sig: Signal<String>,
    rss_name_err_sig: Signal<bool>,
    rss_url_sig: Signal<String>,
    rss_include_sig: Signal<String>,
    rss_exclude_sig: Signal<String>,
    rss_fansub_sig: Signal<String>,
    rss_res_sig: Signal<String>,
    rss_autodl_sig: Signal<bool>,
    merge_dialog: Entity<Dialog>,
    merge_dialog_body_host: StableNodeId,
    merge_dialog_footer_host: StableNodeId,
    mounted_merge_body: Option<MountedView>,
    mounted_merge_footer: Option<MountedView>,
    home_layout_dialog: Entity<Dialog>,
    home_layout_dialog_body_host: StableNodeId,
    home_layout_dialog_footer_host: StableNodeId,
    mounted_home_layout_body: Option<MountedView>,
    mounted_home_layout_footer: Option<MountedView>,
    local_episodes_dialog: Entity<Dialog>,
    local_episodes_dialog_body_host: StableNodeId,
    local_episodes_dialog_footer_host: StableNodeId,
    mounted_local_episodes_body: Option<MountedView>,
    mounted_local_episodes_footer: Option<MountedView>,
    bangumi_bind_dialog: Entity<Dialog>,
    bangumi_bind_dialog_body_host: StableNodeId,
    bangumi_bind_dialog_footer_host: StableNodeId,
    mounted_bangumi_bind_body: Option<MountedView>,
    mounted_bangumi_bind_footer: Option<MountedView>,
    close_confirm_dialog: Entity<Dialog>,
    close_confirm_dialog_body_host: StableNodeId,
    close_confirm_dialog_footer_host: StableNodeId,
    mounted_close_confirm_body: Option<MountedView>,
    mounted_close_confirm_footer: Option<MountedView>,
    close_confirm_remember_sig: Signal<bool>,
    toast_stack: Entity<ToastStack>,
    last_toast_id: u64,
    file_dialog_req_id: u64,
    pending_file_dialogs: HashMap<u64, FileDialogPurpose>,
    viewport_size: (f32, f32),
    last_window_geometry: Option<WindowGeometry>,
    saved_normal_bounds: Option<SavedWindowBounds>,
    saved_pip_bounds: Option<SavedPipBounds>,
    applied_viewport_mode: WatchViewportMode,
    mounted_watch_panel: Option<MountedView>,
    pub(crate) watch_last_pointer_pos: Option<(f32, f32)>,
    pub(crate) watch_control_pointer_down: bool,
    pub(crate) stage_pending_press: Option<StagePress>,
    pub(crate) stage_last_click: Option<StageClick>,
    live_polling: bool,
    next_service_tick: Instant,
    hydration_started: bool,
    hydration_rx: Option<mpsc::Receiver<BangumiHydrationPayload>>,
    pub(crate) tray: Option<SystemTrayHandle>,
    pub(crate) hidden_to_tray: bool,
    pub(crate) start_minimized: bool,
    pub(crate) smtc: Option<SmtcController>,
    last_smtc_pushed_at: Option<Instant>,
    last_smtc_snapshot: Option<SmtcSnapshot>,
}

impl AninekoShell {
    /// Creates a mounted `AninekoShell` suitable for both live windowed execution and
    /// `--visual-capture` offscreen rendering.
    pub(crate) fn mount(app: AninekoApp) -> Result<Self, FrameworkError> {
        let doc_id = DocumentId::new(1).expect("non-zero document id");
        let mut document = RuntimeDocument::new(doc_id);
        let appearance = resolve_theme(app.settings.theme);
        let theme_registry = theme::build_theme_registry();
        let compiled_theme = theme_registry
            .get(&theme::theme_id_for(appearance))
            .unwrap_or_else(|| compile_anineko_theme(appearance));
        document
            .context_mut()
            .set_default_language(LanguageTag::new("zh-CN"));
        document
            .context_mut()
            .set_theme_tokens(Arc::clone(&compiled_theme))?;

        let initial_commands = build_palette_items(&app, "");
        let chrome_visible_sig = signal(!app.is_special_watch_viewport());
        let bangumi_token_sig = signal(String::new());
        let bangumi_oauth_id_sig = signal(app.bangumi_oauth_client_id.clone());
        let bangumi_oauth_secret_sig = signal(String::new());
        let delete_files_sig = signal(app.delete_confirm_remove_files);
        let src_sub_name_sig = signal(String::new());
        let src_sub_url_sig = signal(String::new());
        let src_url_err_sig = signal(false);
        let src_json_sig = signal(String::new());
        let src_custom_kind_sig = signal(Some(Arc::<str>::from("jellyfin")));
        let src_custom_name_sig = signal(String::new());
        let src_custom_url_sig = signal(String::new());
        let src_custom_key_sig = signal(String::new());
        let src_custom_user_sig = signal(String::new());
        let src_custom_root_sig = signal(String::from("/"));
        let rss_name_sig = signal(String::new());
        let rss_name_err_sig = signal(false);
        let rss_url_sig = signal(String::new());
        let rss_include_sig = signal(String::new());
        let rss_exclude_sig = signal(String::new());
        let rss_fansub_sig = signal(String::new());
        let rss_res_sig = signal(String::from("1080p"));
        let rss_autodl_sig = signal(true);
        let close_confirm_remember_sig = signal(false);

        let (
            _,
            (
                (
                    (
                        leading_host,
                        sidebar_host,
                        primary_host,
                        bangumi_body_host,
                        bangumi_footer_host,
                        delete_body_host,
                    ),
                    (
                        (source_body_host, source_footer_host),
                        (rss_body_host, rss_footer_host),
                        (merge_body_host, merge_footer_host),
                        (home_layout_body_host, home_layout_footer_host),
                        (local_episodes_body_host, local_episodes_footer_host),
                        (
                            (bangumi_bind_body_host, bangumi_bind_footer_host),
                            (close_confirm_body_host, close_confirm_footer_host),
                        ),
                    ),
                ),
                (
                    (
                        overlay_entity,
                        palette_entity,
                        dialog_entity,
                        add_lib_dialog_entity,
                        bangumi_dialog_entity,
                        delete_dialog_entity,
                        source_dialog_entity,
                        rss_dialog_entity,
                    ),
                    (
                        (
                            (merge_dialog_entity, home_layout_dialog_entity),
                            (
                                local_episodes_dialog_entity,
                                (bangumi_bind_dialog_entity, close_confirm_dialog_entity),
                            ),
                            toast_entity,
                        ),
                        (
                            root_shell_entity,
                            primary_workspace_entity,
                            sidebar_slot_entity,
                            title_bar_entity,
                        ),
                    ),
                ),
            ),
        ) = document.context_mut().mount_view_root(doc_id, || {
            let leading_ref = view::node_ref();
            let sidebar_ref = view::node_ref();
            let primary_ref = view::node_ref();
            let bangumi_body_ref = view::node_ref();
            let bangumi_footer_ref = view::node_ref();
            let delete_body_ref = view::node_ref();
            let source_body_ref = view::node_ref();
            let source_footer_ref = view::node_ref();
            let rss_body_ref = view::node_ref();
            let rss_footer_ref = view::node_ref();
            let merge_body_ref = view::node_ref();
            let merge_footer_ref = view::node_ref();
            let home_layout_body_ref = view::node_ref();
            let home_layout_footer_ref = view::node_ref();
            let local_episodes_body_ref = view::node_ref();
            let local_episodes_footer_ref = view::node_ref();
            let bangumi_bind_body_ref = view::node_ref();
            let bangumi_bind_footer_ref = view::node_ref();
            let close_confirm_body_ref = view::node_ref();
            let close_confirm_footer_ref = view::node_ref();
            let overlay_ref = view::entity_ref::<OverlayHost>();
            let palette_ref = view::entity_ref::<CommandPalette>();
            let dialog_ref = view::entity_ref::<Dialog>();
            let add_lib_dialog_ref = view::entity_ref::<Dialog>();
            let bangumi_dialog_ref = view::entity_ref::<Dialog>();
            let delete_dialog_ref = view::entity_ref::<ConfirmDialog>();
            let source_dialog_ref = view::entity_ref::<Dialog>();
            let rss_dialog_ref = view::entity_ref::<Dialog>();
            let merge_dialog_ref = view::entity_ref::<Dialog>();
            let home_layout_dialog_ref = view::entity_ref::<Dialog>();
            let local_episodes_dialog_ref = view::entity_ref::<Dialog>();
            let bangumi_bind_dialog_ref = view::entity_ref::<Dialog>();
            let close_confirm_dialog_ref = view::entity_ref::<Dialog>();
            let toast_ref = view::entity_ref::<ToastStack>();
            let root_shell_ref = view::entity_ref::<Stack>();
            let primary_workspace_ref = view::entity_ref::<Stack>();
            let sidebar_slot_ref = view::entity_ref::<Stack>();
            let title_bar_ref = view::entity_ref::<AppTitleBar>();

            let leading_slot = view::widget(Stack::row(0.0).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }))
            .node_ref(leading_ref);

            // Floating transparent 36px AppTitleBar hovering over the top edge of the right workspace.
            let initial_over_media = is_hero_over_media_route(&app);
            let title_bar = view::widget(
                AppTitleBar::new("")
                    .transparent(true)
                    .controls_capsule(false)
                    .over_media(initial_over_media)
                    .edge_inset(SpacingStep::Md),
            )
            .entity_ref(title_bar_ref)
            .leading(leading_slot);

            let floating_title_bar =
                view::widget(Stack::row(0.0).width(LengthSpec::Fill).with_layout(|l| {
                    l.position = PositionSpec::Absolute;
                    l.offset_top = Some(LengthSpec::Px(0.0));
                    l.offset_left = Some(LengthSpec::Px(0.0));
                    l.offset_right = Some(LengthSpec::Px(0.0));
                    l.align_items = AlignSpec::Center;
                    l.z_index = Some(50);
                }))
                .visible(chrome_visible_sig)
                .children((title_bar,));

            // Collapsible left navigation sidebar host (56px icon rail / 180px labeled sidebar)
            let initial_sidebar_width = sidebar_width_for(app.settings.sidebar_expanded);
            let sidebar_slot = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Px(initial_sidebar_width))
                    .height(LengthSpec::Fill)
                    .border(SemanticColorRole::BorderSoft, HAIRLINE)
                    .with_layout(move |l| {
                        l.min_width = Some(LengthSpec::Px(initial_sidebar_width));
                        l.flex_shrink = Some(0.0);
                        l.align_items = AlignSpec::Stretch;
                        l.border_sides.top_width = Some(0.0);
                        l.border_sides.left_width = Some(0.0);
                        l.border_sides.bottom_width = Some(0.0);
                    }),
            )
            .visible(chrome_visible_sig)
            .entity_ref(sidebar_slot_ref)
            .node_ref(sidebar_ref);

            // Right primary page workspace: 100% opaque `Background` spanning from y = 0.
            let framed_workspace = !app.is_special_watch_viewport();
            let primary_body_stack = apply_workspace_frame_style(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .height(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.flex_grow = Some(1.0);
                        l.min_width = Some(LengthSpec::Px(0.0));
                        l.min_height = Some(LengthSpec::Px(0.0));
                        l.align_items = AlignSpec::Stretch;
                    }),
                framed_workspace,
            );
            let primary_body = view::widget(primary_body_stack)
                .entity_ref(primary_workspace_ref)
                .node_ref(primary_ref);

            let right_stage = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .height(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.position = PositionSpec::Relative;
                        l.flex_grow = Some(1.0);
                        l.min_width = Some(LengthSpec::Px(0.0));
                        l.min_height = Some(LengthSpec::Px(0.0));
                        l.align_items = AlignSpec::Stretch;
                    }),
            )
            .children((primary_body, floating_title_bar));

            let main_row = view::widget(
                Stack::row(0.0)
                    .width(LengthSpec::Fill)
                    .height(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.flex_grow = Some(1.0);
                        l.min_width = Some(LengthSpec::Px(0.0));
                        l.min_height = Some(LengthSpec::Px(0.0));
                        l.align_items = AlignSpec::Stretch;
                    }),
            )
            .children((sidebar_slot, right_stage));

            // Modal overlays (CommandPalette + New Download Dialog)
            let palette_view = view::widget(
                CommandPalette::new("Anineko 命令面板", initial_commands)
                    .placeholder("搜索番剧名、跳转页面或快捷命令…")
                    .empty_label("没有匹配的番剧或命令"),
            )
            .entity_ref(palette_ref)
            .on_cx::<CommandPaletteEvent>(|_, ev, cx| match ev {
                CommandPaletteEvent::Select(action_id) => {
                    send_action(cx, AppAction::ExecuteCommand(action_id.as_str().to_owned()));
                }
                CommandPaletteEvent::Dismiss => {
                    send_action(cx, AppAction::CloseCommandPalette);
                }
                CommandPaletteEvent::Search(q) => {
                    send_action(cx, AppAction::SetCommandQuery(q.clone()));
                }
                CommandPaletteEvent::Navigate(_) => {}
            });

            let new_dl_view = build_new_download_dialog(dialog_ref);
            let add_lib_view = build_add_library_dialog(add_lib_dialog_ref);
            let bangumi_body_slot = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .node_ref(bangumi_body_ref);
            let bangumi_footer_slot = view::widget(
                Stack::row(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
            .node_ref(bangumi_footer_ref);
            let bangumi_dialog_view =
                view::widget(Dialog::new("Bangumi 账号").size(DialogSize::Medium))
                    .entity_ref(bangumi_dialog_ref)
                    .body(bangumi_body_slot)
                    .footer(bangumi_footer_slot)
                    .on_cx::<DialogToggled>(|_, ev, cx| {
                        if !ev.open {
                            send_action(cx, AppAction::CloseBangumiAccountDialog);
                        }
                    });

            let delete_body_slot = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .node_ref(delete_body_ref);
            let delete_dialog_view = view::widget(
                ConfirmDialog::new("确认移除 / 删除", "")
                    .size(DialogSize::Medium)
                    .cancel_label("取消")
                    .confirm_label("仅移除任务"),
            )
            .entity_ref(delete_dialog_ref)
            .body(delete_body_slot)
            .on_cx::<ConfirmIntent>(|_, intent, cx| match intent {
                ConfirmIntent::Confirm { .. } => send_action(cx, AppAction::ConfirmDeleteDialog),
                ConfirmIntent::Cancel | ConfirmIntent::Secondary => {
                    send_action(cx, AppAction::CloseDeleteConfirmDialog)
                }
            })
            .on_cx::<DialogToggled>(|_, ev, cx| {
                if !ev.open {
                    send_action(cx, AppAction::CloseDeleteConfirmDialog);
                }
            });

            let source_body_slot = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .node_ref(source_body_ref);
            let source_footer_slot = view::widget(
                Stack::row(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
            .node_ref(source_footer_ref);
            let source_dialog_view =
                view::widget(Dialog::new("配置流媒体数据源").size(DialogSize::Medium))
                    .entity_ref(source_dialog_ref)
                    .body(source_body_slot)
                    .footer(source_footer_slot)
                    .on_cx::<DialogToggled>(|_, ev, cx| {
                        if !ev.open {
                            send_action(cx, AppAction::CloseSourceDialog);
                        }
                    });

            let rss_body_slot = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .node_ref(rss_body_ref);
            let rss_footer_slot = view::widget(
                Stack::row(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
            .node_ref(rss_footer_ref);
            let rss_dialog_view =
                view::widget(Dialog::new("编辑 RSS 自动追新规则").size(DialogSize::Medium))
                    .entity_ref(rss_dialog_ref)
                    .body(rss_body_slot)
                    .footer(rss_footer_slot)
                    .on_cx::<DialogToggled>(|_, ev, cx| {
                        if !ev.open {
                            send_action(cx, AppAction::CloseRssRuleDialog);
                        }
                    });

            let merge_body_slot = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .node_ref(merge_body_ref);
            let merge_footer_slot = view::widget(
                Stack::row(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
            .node_ref(merge_footer_ref);
            let merge_dialog_view =
                view::widget(Dialog::new("合并本地追番记录").size(DialogSize::Medium))
                    .entity_ref(merge_dialog_ref)
                    .body(merge_body_slot)
                    .footer(merge_footer_slot)
                    .on_cx::<DialogToggled>(|_, ev, cx| {
                        if !ev.open {
                            send_action(cx, AppAction::DismissLocalBangumiMerge);
                        }
                    });

            let home_layout_body_slot = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .node_ref(home_layout_body_ref);
            let home_layout_footer_slot = view::widget(
                Stack::row(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
            .node_ref(home_layout_footer_ref);
            let home_layout_dialog_view =
                view::widget(Dialog::new("自定义首页模块").size(DialogSize::Medium))
                    .entity_ref(home_layout_dialog_ref)
                    .body(home_layout_body_slot)
                    .footer(home_layout_footer_slot)
                    .on_cx::<DialogToggled>(|_, ev, cx| {
                        if !ev.open {
                            send_action(cx, AppAction::CloseHomeLayoutDialog);
                        }
                    });

            let local_episodes_body_slot = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .node_ref(local_episodes_body_ref);
            let local_episodes_footer_slot = view::widget(
                Stack::row(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
            .node_ref(local_episodes_footer_ref);
            let local_episodes_dialog_view =
                view::widget(Dialog::new("本地剧集列表").size(DialogSize::Medium))
                    .entity_ref(local_episodes_dialog_ref)
                    .body(local_episodes_body_slot)
                    .footer(local_episodes_footer_slot)
                    .on_cx::<DialogToggled>(|_, ev, cx| {
                        if !ev.open {
                            send_action(cx, AppAction::CloseLocalEpisodesDrawer);
                        }
                    });

            let bangumi_bind_body_slot = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .node_ref(bangumi_bind_body_ref);
            let bangumi_bind_footer_slot = view::widget(
                Stack::row(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
            .node_ref(bangumi_bind_footer_ref);
            let bangumi_bind_dialog_view =
                view::widget(Dialog::new("关联 Bangumi 条目").size(DialogSize::Medium))
                    .entity_ref(bangumi_bind_dialog_ref)
                    .body(bangumi_bind_body_slot)
                    .footer(bangumi_bind_footer_slot)
                    .on_cx::<DialogToggled>(|_, ev, cx| {
                        if !ev.open {
                            send_action(cx, AppAction::CloseBangumiBindDialog);
                        }
                    });

            let close_confirm_body_slot = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .node_ref(close_confirm_body_ref);
            let close_confirm_footer_slot = view::widget(
                Stack::row(0.0)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
            .node_ref(close_confirm_footer_ref);
            let close_confirm_dialog_view =
                view::widget(Dialog::new("关闭主窗口").size(DialogSize::Medium))
                    .entity_ref(close_confirm_dialog_ref)
                    .body(close_confirm_body_slot)
                    .footer(close_confirm_footer_slot)
                    .on_cx::<DialogToggled>(|_, ev, cx| {
                        if !ev.open {
                            send_action(cx, AppAction::CloseCloseConfirmDialog);
                        }
                    });

            let mut overlay_host = OverlayHost::new();
            {
                let l = Arc::make_mut(&mut overlay_host.style.layout);
                l.set_absolute_fill();
                l.z_index = Some(900);
            }
            let overlay_view = view::widget(overlay_host)
                .entity_ref(overlay_ref)
                .children(vec![
                    palette_view.into_any(),
                    new_dl_view.into_any(),
                    add_lib_view.into_any(),
                    bangumi_dialog_view.into_any(),
                    delete_dialog_view.into_any(),
                    source_dialog_view.into_any(),
                    rss_dialog_view.into_any(),
                    merge_dialog_view.into_any(),
                    home_layout_dialog_view.into_any(),
                    local_episodes_dialog_view.into_any(),
                    bangumi_bind_dialog_view.into_any(),
                    close_confirm_dialog_view.into_any(),
                ]);

            // Toast stack
            let mut toast_corner = ToastStack::new().max_visible(3).label("Anineko 通知");
            toast_corner.style.layout_mut().position = PositionSpec::Absolute;
            toast_corner.style.layout_mut().z_index = Some(1200);
            let toast_view = view::widget(toast_corner).entity_ref(toast_ref);

            let initial_material = app.settings.window_material;
            let chrome_paint = theme::chrome_backdrop_paint(appearance, initial_material);
            let mut root_stack = Stack::column(0.0)
                .width(LengthSpec::Fill)
                .height(LengthSpec::Fill)
                .with_layout(move |l| {
                    l.position = PositionSpec::Relative;
                    l.align_items = AlignSpec::Stretch;
                    if let Some(bg) = chrome_paint {
                        l.paint_colors.background = Some(bg);
                    }
                });
            if chrome_paint.is_none() {
                root_stack = root_stack.surface(SemanticColorRole::Header);
            }
            let root = view::widget(root_stack)
                .entity_ref(root_shell_ref)
                .children((main_row, overlay_view, toast_view));

            view::with_refs(
                root,
                (
                    (
                        (
                            leading_ref,
                            sidebar_ref,
                            primary_ref,
                            bangumi_body_ref,
                            bangumi_footer_ref,
                            delete_body_ref,
                        ),
                        (
                            (source_body_ref, source_footer_ref),
                            (rss_body_ref, rss_footer_ref),
                            (merge_body_ref, merge_footer_ref),
                            (home_layout_body_ref, home_layout_footer_ref),
                            (local_episodes_body_ref, local_episodes_footer_ref),
                            (
                                (bangumi_bind_body_ref, bangumi_bind_footer_ref),
                                (close_confirm_body_ref, close_confirm_footer_ref),
                            ),
                        ),
                    ),
                    (
                        (
                            overlay_ref,
                            palette_ref,
                            dialog_ref,
                            add_lib_dialog_ref,
                            bangumi_dialog_ref,
                            delete_dialog_ref,
                            source_dialog_ref,
                            rss_dialog_ref,
                        ),
                        (
                            (
                                (merge_dialog_ref, home_layout_dialog_ref),
                                (
                                    local_episodes_dialog_ref,
                                    (bangumi_bind_dialog_ref, close_confirm_dialog_ref),
                                ),
                                toast_ref,
                            ),
                            (
                                root_shell_ref,
                                primary_workspace_ref,
                                sidebar_slot_ref,
                                title_bar_ref,
                            ),
                        ),
                    ),
                ),
            )
        })?;

        let mut shell = Self {
            app,
            document,
            textures: TextureStore::new(),
            theme_registry,
            compiled_theme,
            chrome_visible: chrome_visible_sig,
            root_shell: root_shell_entity,
            primary_workspace: primary_workspace_entity,
            sidebar_slot: sidebar_slot_entity,
            title_bar: title_bar_entity,
            title_leading_host: leading_host,
            sidebar_host,
            primary_host,
            overlay_host: overlay_entity,
            mounted_leading: None,
            mounted_sidebar: None,
            sidebar_route_handles: None,
            cached_pages: HashMap::new(),
            transient_page_view: None,
            watch_playback_handle: None,
            page_remount_count: 0,
            palette_entity,
            new_dl_dialog: dialog_entity,
            add_lib_dialog: add_lib_dialog_entity,
            bangumi_dialog: bangumi_dialog_entity,
            bangumi_dialog_body_host: bangumi_body_host,
            bangumi_dialog_footer_host: bangumi_footer_host,
            mounted_bangumi_body: None,
            mounted_bangumi_footer: None,
            bangumi_token_sig,
            bangumi_oauth_id_sig,
            bangumi_oauth_secret_sig,
            delete_dialog: delete_dialog_entity,
            delete_dialog_body_host: delete_body_host,
            mounted_delete_body: None,
            delete_files_sig,
            source_dialog: source_dialog_entity,
            source_dialog_body_host: source_body_host,
            source_dialog_footer_host: source_footer_host,
            mounted_source_body: None,
            mounted_source_footer: None,
            src_sub_name_sig,
            src_sub_url_sig,
            src_url_err_sig,
            src_json_sig,
            src_custom_kind_sig,
            src_custom_name_sig,
            src_custom_url_sig,
            src_custom_key_sig,
            src_custom_user_sig,
            src_custom_root_sig,
            rss_dialog: rss_dialog_entity,
            rss_dialog_body_host: rss_body_host,
            rss_dialog_footer_host: rss_footer_host,
            mounted_rss_body: None,
            mounted_rss_footer: None,
            rss_name_sig,
            rss_name_err_sig,
            rss_url_sig,
            rss_include_sig,
            rss_exclude_sig,
            rss_fansub_sig,
            rss_res_sig,
            rss_autodl_sig,
            merge_dialog: merge_dialog_entity,
            merge_dialog_body_host: merge_body_host,
            merge_dialog_footer_host: merge_footer_host,
            mounted_merge_body: None,
            mounted_merge_footer: None,
            home_layout_dialog: home_layout_dialog_entity,
            home_layout_dialog_body_host: home_layout_body_host,
            home_layout_dialog_footer_host: home_layout_footer_host,
            mounted_home_layout_body: None,
            mounted_home_layout_footer: None,
            local_episodes_dialog: local_episodes_dialog_entity,
            local_episodes_dialog_body_host: local_episodes_body_host,
            local_episodes_dialog_footer_host: local_episodes_footer_host,
            mounted_local_episodes_body: None,
            mounted_local_episodes_footer: None,
            bangumi_bind_dialog: bangumi_bind_dialog_entity,
            bangumi_bind_dialog_body_host: bangumi_bind_body_host,
            bangumi_bind_dialog_footer_host: bangumi_bind_footer_host,
            mounted_bangumi_bind_body: None,
            mounted_bangumi_bind_footer: None,
            close_confirm_dialog: close_confirm_dialog_entity,
            close_confirm_dialog_body_host: close_confirm_body_host,
            close_confirm_dialog_footer_host: close_confirm_footer_host,
            mounted_close_confirm_body: None,
            mounted_close_confirm_footer: None,
            close_confirm_remember_sig,
            toast_stack: toast_entity,
            last_chrome_snapshot: None,
            last_grid_bucket: (0, 0),
            visible_textures_dirty: true,
            last_toast_id: 0,
            file_dialog_req_id: 0,
            pending_file_dialogs: HashMap::new(),
            viewport_size: (1440.0, 900.0),
            last_window_geometry: None,
            saved_normal_bounds: None,
            saved_pip_bounds: None,
            applied_viewport_mode: WatchViewportMode::Normal,
            mounted_watch_panel: None,
            watch_last_pointer_pos: None,
            watch_control_pointer_down: false,
            stage_pending_press: None,
            stage_last_click: None,
            live_polling: false,
            next_service_tick: Instant::now() + Duration::from_millis(250),
            hydration_started: false,
            hydration_rx: None,
            tray: None,
            hidden_to_tray: false,
            start_minimized: false,
            smtc: None,
            last_smtc_pushed_at: None,
            last_smtc_snapshot: None,
        };
        shell.textures.set_cover_proxy(
            shell
                .app
                .settings
                .proxy
                .effective_http_proxy_url()
                .as_deref(),
        );
        shell
            .app
            .set_watch_surface_active(matches!(shell.app.route, Route::Watch(_)));
        shell.remount_chrome()?;
        shell.activate_route_page()?;
        shell.remount_bangumi_dialog()?;
        shell.remount_delete_dialog()?;
        shell.remount_source_dialog()?;
        shell.remount_merge_dialog()?;
        shell.remount_home_layout_dialog()?;
        shell.remount_local_episodes_dialog()?;
        shell.remount_bangumi_bind_dialog()?;
        shell.remount_close_confirm_dialog()?;
        if shell.app.pending_local_bangumi_merge.is_some() {
            shell.sync_overlay(shell.merge_dialog, true)?;
        }
        shell.place_toast_stack();
        Ok(shell)
    }

    /// Enables throttled background polling (`DownloadManager`, `MediaPlayer`, async cover uploads)
    /// and starts saved session restore off the UI thread (idempotent if startup session restore
    /// was already started before mount). Discover hydration starts immediately only if already on
    /// `Route::Discover`; otherwise it defers until navigating to Discover or until initial
    /// Bangumi account/collection sync settles.
    pub(crate) fn enable_live_polling(&mut self) {
        self.live_polling = true;
        self.next_service_tick = Instant::now() + Duration::from_millis(16);
        self.app
            .set_watch_surface_active(matches!(self.app.route, Route::Watch(_)));
        let started_restore = self.app.request_bangumi_session_restore();
        if started_restore {
            self.mark_all_cached_pages_dirty();
            self.visible_textures_dirty = true;
            let _ = self.remount_chrome();
            let _ = self.activate_route_page();
            let _ = self.remount_bangumi_dialog();
            let _ = self.document.context_mut().flush_reactive();
        }
        if matches!(self.app.route, Route::Discover) {
            self.ensure_bangumi_hydration_started();
        }
    }

    fn ensure_bangumi_hydration_started(&mut self) {
        if self.hydration_started || self.hydration_rx.is_some() {
            return;
        }
        self.hydration_started = true;
        if !self.app.bangumi_hydrated {
            self.app.bangumi_hydrating = true;
        }
        let services = self.app.services();
        let (tx, rx) = mpsc::channel();
        self.hydration_rx = Some(rx);
        let _ = std::thread::Builder::new()
            .name("anineko-bangumi-hydrate".into())
            .spawn(move || {
                let payload = fetch_bangumi_hydration(services.as_ref(), &[]);
                let _ = tx.send(payload);
            });
    }

    /// Reinstalls Anineko's compiled NanaDesign `ThemeDefinition` from [`ThemeRegistry`] for
    /// the current appearance and syncs titlebar chrome translucency with `window_material`.
    pub(crate) fn install_theme(&mut self) -> Result<(), FrameworkError> {
        let appearance = resolve_theme(self.app.settings.theme);
        let compiled = self
            .theme_registry
            .get(&theme::theme_id_for(appearance))
            .unwrap_or_else(|| compile_anineko_theme(appearance));
        self.document
            .context_mut()
            .set_theme_tokens(Arc::clone(&compiled))?;
        self.compiled_theme = compiled;
        let chrome_paint =
            theme::chrome_backdrop_paint(appearance, self.app.settings.window_material);
        let framed_workspace = !self.app.is_special_watch_viewport();
        self.document
            .context_mut()
            .update_component(self.root_shell, |root, _| {
                let mut style = root.node_style();
                if let Some(bg) = chrome_paint {
                    style.background = None;
                    Arc::make_mut(&mut style.layout).paint_colors.background = Some(bg);
                } else {
                    style.background = Some(SemanticColorRole::Header);
                    Arc::make_mut(&mut style.layout).paint_colors.background = None;
                }
                *root = root.clone().style(style);
            })?;
        self.document
            .context_mut()
            .update_component(self.primary_workspace, |ws, _| {
                *ws = apply_workspace_frame_style(ws.clone(), framed_workspace);
            })?;
        Ok(())
    }

    /// Applies an [`AppAction`], refreshes chrome, remounts the active page view,
    /// synchronizes overlays & toasts, and installs theme updates immediately.
    pub(crate) fn apply_action(&mut self, action: AppAction) -> Result<(), FrameworkError> {
        let prev_route = self.app.route;
        if matches!(&action, AppAction::Navigate(target) if *target == prev_route && CachedPageKey::from_route(*target).is_some())
        {
            return Ok(());
        }
        let prev_viewport_mode = self.app.watch_viewport_mode;
        let prev_special_viewport =
            matches!(prev_route, Route::Watch(_)) && prev_viewport_mode.is_special();
        let prev_playback_state = self.app.playback.state;
        let prev_theme = self.app.settings.theme;
        let prev_material = self.app.settings.window_material;
        let prev_palette = self.app.command_palette_open;
        let prev_dialog = self.app.new_download_dialog_open;
        let prev_add_lib_dialog = self.app.add_library_dialog_open;
        let prev_bangumi_dialog = self.app.bangumi_dialog_open;
        let prev_delete_dialog = self.app.delete_confirm_target.is_some();
        let prev_source_dialog = self.app.source_dialog_open;
        let prev_rss_dialog = self.app.rss_rule_dialog_open;
        let prev_merge_dialog = self.app.pending_local_bangumi_merge.is_some();
        let prev_home_layout_dialog = self.app.home_layout_dialog_open;
        let prev_local_episodes_dialog = self.app.local_episodes_drawer_group.is_some();
        let prev_bangumi_bind_dialog = self.app.bangumi_bind_dialog_group.is_some();
        let prev_close_confirm_dialog = self.app.close_confirm_dialog_open;
        let prev_sidebar_expanded = self.app.settings.sidebar_expanded;
        let prev_proxy = self.app.settings.proxy.clone();
        let prev_auto_next = self.app.playback.auto_next_countdown_secs;

        let is_bangumi_text_edit = matches!(
            action,
            AppAction::SetBangumiTokenInput(_)
                | AppAction::SetBangumiOAuthClientId(_)
                | AppAction::SetBangumiOAuthClientSecret(_)
        );
        let is_inline_text_edit = matches!(
            action,
            AppAction::SetProxyHost(_)
                | AppAction::SetProxyPort(_)
                | AppAction::SetProxyUsername(_)
                | AppAction::SetProxyPassword(_)
                | AppAction::SetWatchSourceSearchQuery(_)
                | AppAction::SetPreferredFansubGroups(_)
                | AppAction::SetPreferredSubtitleLangs(_)
        );
        let clear_bangumi_secrets = matches!(
            action,
            AppAction::OpenBangumiAccountDialog
                | AppAction::CloseBangumiAccountDialog
                | AppAction::SubmitBangumiTokenLogin
                | AppAction::StartBangumiOAuthLogin
                | AppAction::CancelBangumiOAuthLogin
                | AppAction::DisconnectBangumi
        );
        let needs_bangumi_dialog_remount = matches!(
            action,
            AppAction::OpenBangumiAccountDialog
                | AppAction::CloseBangumiAccountDialog
                | AppAction::SetBangumiAuthMethod(_)
                | AppAction::SubmitBangumiTokenLogin
                | AppAction::StartBangumiOAuthLogin
                | AppAction::CancelBangumiOAuthLogin
                | AppAction::SyncBangumiCollections
                | AppAction::ConnectBangumiToken { .. }
                | AppAction::DisconnectBangumi
        );
        let is_hover_action = matches!(action, AppAction::SetWatchStageHovered(_));
        let watch_hover_action = match &action {
            AppAction::SetWatchStageHovered(hovered) => Some(*hovered),
            _ => None,
        };
        let is_watch_panel_action = matches!(
            action,
            AppAction::ToggleWatchOverlayPanel(_)
                | AppAction::CloseWatchOverlayPanel
                | AppAction::ToggleWatchSourceFilters
                | AppAction::SetWatchSourceProtocolFilter(_)
                | AppAction::SetWatchSourceResolutionFilter(_)
                | AppAction::SetWatchSourceSubtitleFilter(_)
                | AppAction::SetWatchSourceFansubFilter(_)
                | AppAction::ClearWatchSourceFilters
                | AppAction::TriggerWatchSourceCustomSearch
                | AppAction::SaveWatchSourceAlias
                | AppAction::ToggleDanmaku
                | AppAction::SetDanmakuEnabled(_)
                | AppAction::SetDanmakuOpacity(_)
                | AppAction::SetDanmakuDensity(_)
                | AppAction::SetDanmakuFontSize(_)
                | AppAction::SetDanmakuModeFilter { .. }
                | AppAction::ImportLocalDanmakuFile(_)
                | AppAction::SendLocalDanmaku(_)
                | AppAction::ReloadDanmaku
        ) || (matches!(self.app.route, Route::Watch(_))
            && matches!(
                action,
                AppAction::SetEpisodeDisplayMode(_) | AppAction::SelectWatchSideTab(_)
            ));
        let is_in_place_playback_action = matches!(
            action,
            AppAction::SeekPlayback(_)
                | AppAction::SeekRelative(_)
                | AppAction::SetVolume(_)
                | AppAction::AdjustVolume(_)
                | AppAction::ToggleMute
                | AppAction::TogglePlayback
                | AppAction::SetPlaybackPlaying(_)
                | AppAction::StopPlayback
        );
        let is_in_place_watch_control = matches!(self.app.route, Route::Watch(_))
            && self.watch_playback_handle.is_some()
            && (is_hover_action
                || is_watch_panel_action
                || (is_in_place_playback_action
                    && !matches!(
                        prev_playback_state,
                        PlaybackState::Idle | PlaybackState::Buffering
                    )));
        let is_non_page_overlay_action = matches!(
            action,
            AppAction::ToggleCommandPalette
                | AppAction::CloseCommandPalette
                | AppAction::SetCommandQuery(_)
                | AppAction::OpenNewDownloadDialog(_)
                | AppAction::CloseNewDownloadDialog
                | AppAction::OpenAddLibraryDialog
                | AppAction::CloseAddLibraryDialog
                | AppAction::OpenBangumiAccountDialog
                | AppAction::CloseBangumiAccountDialog
                | AppAction::SetBangumiAuthMethod(_)
                | AppAction::SetBangumiTokenInput(_)
                | AppAction::SetBangumiOAuthClientId(_)
                | AppAction::SetBangumiOAuthClientSecret(_)
                | AppAction::OpenDeleteDownloadDialog(_)
                | AppAction::OpenDeleteLibraryEntryDialog(_)
                | AppAction::OpenDeleteUserLibraryDirDialog(_)
                | AppAction::OpenDeleteRssRuleDialog(_)
                | AppAction::OpenDeleteStreamingSourceDialog(_)
                | AppAction::OpenDeleteSourceSubscriptionDialog(_)
                | AppAction::SetDeleteConfirmRemoveFiles(_)
                | AppAction::CloseDeleteConfirmDialog
                | AppAction::OpenSourceDialog(_)
                | AppAction::EditStreamingSource(_)
                | AppAction::CloseSourceDialog
                | AppAction::SetSourceDialogTab(_)
                | AppAction::OpenRssRuleDialog(_)
                | AppAction::CloseRssRuleDialog
                | AppAction::OpenHomeLayoutDialog
                | AppAction::CloseHomeLayoutDialog
                | AppAction::OpenLocalEpisodesDrawer(_)
                | AppAction::CloseLocalEpisodesDrawer
                | AppAction::OpenBangumiBindDialog { .. }
                | AppAction::CloseBangumiBindDialog
                | AppAction::SetBangumiBindQuery(_)
                | AppAction::DismissLocalBangumiMerge
                | AppAction::OpenCloseConfirmDialog
                | AppAction::CloseCloseConfirmDialog
                | AppAction::ConfirmMinimizeToTray { .. }
                | AppAction::ConfirmExitApp { .. }
                | AppAction::DismissToast(_)
        );
        let needs_local_episodes_dialog_remount = matches!(
            action,
            AppAction::OpenLocalEpisodesDrawer(_) | AppAction::CloseLocalEpisodesDrawer
        );
        let needs_bangumi_bind_dialog_remount = matches!(
            action,
            AppAction::OpenBangumiBindDialog { .. }
                | AppAction::CloseBangumiBindDialog
                | AppAction::SetBangumiBindQuery(_)
                | AppAction::BindLocalGroupToBangumi { .. }
                | AppAction::UnbindLocalGroup(_)
        );
        let is_close_confirm_action = matches!(
            action,
            AppAction::OpenCloseConfirmDialog
                | AppAction::CloseCloseConfirmDialog
                | AppAction::ConfirmMinimizeToTray { .. }
                | AppAction::ConfirmExitApp { .. }
        );
        let is_autostart_sync = matches!(
            action,
            AppAction::SetAutoStart(_) | AppAction::SetStartMinimized(_)
        );
        let needs_home_layout_dialog_remount = matches!(
            action,
            AppAction::OpenHomeLayoutDialog
                | AppAction::CloseHomeLayoutDialog
                | AppAction::ToggleHomeSection(_)
                | AppAction::MoveHomeSection { .. }
                | AppAction::ReorderHomeSection { .. }
                | AppAction::ResetHomeSections
        );
        let needs_source_dialog_remount = matches!(
            action,
            AppAction::OpenSourceDialog(_)
                | AppAction::EditStreamingSource(_)
                | AppAction::CloseSourceDialog
                | AppAction::SetSourceDialogTab(_)
        );
        let editing_source_id = match &action {
            AppAction::EditStreamingSource(id) => Some(id.clone()),
            _ => None,
        };
        let needs_rss_dialog_remount = matches!(
            action,
            AppAction::OpenRssRuleDialog(_) | AppAction::CloseRssRuleDialog
        );
        let needs_delete_dialog_remount = matches!(
            action,
            AppAction::OpenDeleteDownloadDialog(_)
                | AppAction::OpenDeleteLibraryEntryDialog(_)
                | AppAction::OpenDeleteUserLibraryDirDialog(_)
                | AppAction::OpenDeleteRssRuleDialog(_)
                | AppAction::OpenDeleteStreamingSourceDialog(_)
                | AppAction::OpenDeleteSourceSubscriptionDialog(_)
                | AppAction::SetDeleteConfirmRemoveFiles(_)
                | AppAction::CloseDeleteConfirmDialog
                | AppAction::ConfirmDeleteDialog
        );

        let is_sync_action = matches!(action, AppAction::SyncBangumiCollections);
        let is_opening_bangumi = matches!(action, AppAction::OpenBangumiAccountDialog);
        let is_bangumi_bind_query = matches!(action, AppAction::SetBangumiBindQuery(_));

        self.mark_dirty_for_action(&action);
        self.app.dispatch(action);
        if is_sync_action {
            self.textures.clear_failed_cover_cooldowns();
        }
        if self.app.settings.proxy != prev_proxy {
            self.textures.set_cover_proxy(
                self.app
                    .settings
                    .proxy
                    .effective_http_proxy_url()
                    .as_deref(),
            );
        }
        if self.live_polling && matches!(self.app.route, Route::Discover) {
            self.ensure_bangumi_hydration_started();
        }
        if self.app.route != prev_route {
            self.app
                .set_watch_surface_active(matches!(self.app.route, Route::Watch(_)));
        }
        if self.app.route != prev_route || self.app.watch_viewport_mode != prev_viewport_mode {
            self.reset_watch_overlay_interaction();
        }
        let special_viewport = self.app.is_special_watch_viewport();
        if special_viewport != prev_special_viewport {
            self.chrome_visible.set(!special_viewport);
            self.document
                .context_mut()
                .update_component(self.primary_workspace, |ws, _| {
                    *ws = apply_workspace_frame_style(ws.clone(), !special_viewport);
                })?;
        }

        let state_crossed_notice_boundary = (prev_playback_state != self.app.playback.state)
            && (matches!(
                prev_playback_state,
                PlaybackState::Idle | PlaybackState::Buffering
            ) || matches!(
                self.app.playback.state,
                PlaybackState::Idle | PlaybackState::Buffering
            ));
        let auto_next_boundary = prev_auto_next != self.app.playback.auto_next_countdown_secs;
        let needs_page_remount =
            (!is_in_place_watch_control || state_crossed_notice_boundary || auto_next_boundary)
                && !is_non_page_overlay_action
                && !is_inline_text_edit;

        if needs_page_remount
            || self.app.settings.theme != prev_theme
            || self.app.settings.proxy != prev_proxy
        {
            self.visible_textures_dirty = true;
        }

        if clear_bangumi_secrets {
            self.bangumi_token_sig.set(String::new());
            self.bangumi_oauth_secret_sig.set(String::new());
        }
        if is_opening_bangumi {
            self.bangumi_oauth_id_sig
                .set(self.app.bangumi_oauth_client_id.clone());
        }
        if let Some(edit_id) = editing_source_id
            && let Some(src) = self
                .app
                .settings
                .streaming_sources
                .iter()
                .find(|s| s.id == edit_id)
        {
            self.src_custom_name_sig.set(src.name.clone());
            match &src.kind {
                StreamingSourceKind::Jellyfin {
                    server_url,
                    api_key,
                    user_id,
                } => {
                    self.src_custom_kind_sig.set(Some(Arc::from("jellyfin")));
                    self.src_custom_url_sig.set(server_url.clone());
                    self.src_custom_key_sig.set(api_key.clone());
                    self.src_custom_user_sig
                        .set(user_id.clone().unwrap_or_default());
                    self.src_custom_root_sig.set("/".to_owned());
                }
                StreamingSourceKind::Emby {
                    server_url,
                    api_key,
                    user_id,
                } => {
                    self.src_custom_kind_sig.set(Some(Arc::from("emby")));
                    self.src_custom_url_sig.set(server_url.clone());
                    self.src_custom_key_sig.set(api_key.clone());
                    self.src_custom_user_sig
                        .set(user_id.clone().unwrap_or_default());
                    self.src_custom_root_sig.set("/".to_owned());
                }
                StreamingSourceKind::WebDav {
                    base_url,
                    username,
                    password,
                    root_path,
                } => {
                    self.src_custom_kind_sig.set(Some(Arc::from("webdav")));
                    self.src_custom_url_sig.set(base_url.clone());
                    self.src_custom_key_sig
                        .set(password.clone().unwrap_or_default());
                    self.src_custom_user_sig
                        .set(username.clone().unwrap_or_default());
                    self.src_custom_root_sig.set(root_path.clone());
                }
                StreamingSourceKind::Alist {
                    server_url,
                    token,
                    root_path,
                } => {
                    self.src_custom_kind_sig.set(Some(Arc::from("alist")));
                    self.src_custom_url_sig.set(server_url.clone());
                    self.src_custom_key_sig
                        .set(token.clone().unwrap_or_default());
                    self.src_custom_user_sig.set(String::new());
                    self.src_custom_root_sig.set(root_path.clone());
                }
                StreamingSourceKind::CustomHttpApi {
                    endpoint_url,
                    api_key,
                    ..
                } => {
                    self.src_custom_kind_sig.set(Some(Arc::from("custom_api")));
                    self.src_custom_url_sig.set(endpoint_url.clone());
                    self.src_custom_key_sig
                        .set(api_key.clone().unwrap_or_default());
                    self.src_custom_user_sig.set(String::new());
                    self.src_custom_root_sig.set("/".to_owned());
                }
                StreamingSourceKind::GenericRss { feed_url } => {
                    self.src_custom_kind_sig.set(Some(Arc::from("rss")));
                    self.src_custom_url_sig.set(feed_url.clone());
                    self.src_custom_key_sig.set(String::new());
                    self.src_custom_user_sig.set(String::new());
                    self.src_custom_root_sig.set("/".to_owned());
                }
                StreamingSourceKind::Mikan { base_url } => {
                    self.src_custom_kind_sig.set(Some(Arc::from("mikan")));
                    self.src_custom_url_sig.set(base_url.clone());
                    self.src_custom_key_sig.set(String::new());
                    self.src_custom_user_sig.set(String::new());
                    self.src_custom_root_sig.set("/".to_owned());
                }
                StreamingSourceKind::Dmhy { base_url } => {
                    self.src_custom_kind_sig.set(Some(Arc::from("dmhy")));
                    self.src_custom_url_sig.set(base_url.clone());
                    self.src_custom_key_sig.set(String::new());
                    self.src_custom_user_sig.set(String::new());
                    self.src_custom_root_sig.set("/".to_owned());
                }
                StreamingSourceKind::AnimesGarden { base_url } => {
                    self.src_custom_kind_sig
                        .set(Some(Arc::from("animes_garden")));
                    self.src_custom_url_sig.set(base_url.clone());
                    self.src_custom_key_sig.set(String::new());
                    self.src_custom_user_sig.set(String::new());
                    self.src_custom_root_sig.set("/".to_owned());
                }
                StreamingSourceKind::AcgRip { base_url } => {
                    self.src_custom_kind_sig.set(Some(Arc::from("acg_rip")));
                    self.src_custom_url_sig.set(base_url.clone());
                    self.src_custom_key_sig.set(String::new());
                    self.src_custom_user_sig.set(String::new());
                    self.src_custom_root_sig.set("/".to_owned());
                }
                StreamingSourceKind::Nyaa { base_url } => {
                    self.src_custom_kind_sig.set(Some(Arc::from("nyaa")));
                    self.src_custom_url_sig.set(base_url.clone());
                    self.src_custom_key_sig.set(String::new());
                    self.src_custom_user_sig.set(String::new());
                    self.src_custom_root_sig.set("/".to_owned());
                }
                StreamingSourceKind::BangumiMoe { base_url } => {
                    self.src_custom_kind_sig.set(Some(Arc::from("bangumi_moe")));
                    self.src_custom_url_sig.set(base_url.clone());
                    self.src_custom_key_sig.set(String::new());
                    self.src_custom_user_sig.set(String::new());
                    self.src_custom_root_sig.set("/".to_owned());
                }
                StreamingSourceKind::Kisssub { base_url } => {
                    self.src_custom_kind_sig.set(Some(Arc::from("kisssub")));
                    self.src_custom_url_sig.set(base_url.clone());
                    self.src_custom_key_sig.set(String::new());
                    self.src_custom_user_sig.set(String::new());
                    self.src_custom_root_sig.set("/".to_owned());
                }
                _ => {
                    if let Some(u) = src.kind.probe_url() {
                        self.src_custom_url_sig.set(u.to_owned());
                    }
                }
            }
        }

        if self.app.settings.theme != prev_theme
            || self.app.settings.window_material != prev_material
        {
            self.install_theme()?;
        }

        if self.app.settings.sidebar_expanded != prev_sidebar_expanded {
            let w = sidebar_width_for(self.app.settings.sidebar_expanded);
            self.document
                .context_mut()
                .update_component(self.sidebar_slot, |slot, _| {
                    *slot = slot.clone().width(LengthSpec::Px(w)).with_layout(|l| {
                        l.min_width = Some(LengthSpec::Px(w));
                    });
                })?;
        }

        if needs_page_remount {
            self.remount_chrome()?;
            self.activate_route_page()?;
        } else if is_in_place_watch_control {
            if let Some(hovered) = watch_hover_action {
                let now = Instant::now();
                if hovered {
                    let _ = self.reveal_watch_overlay(now);
                } else if !self.watch_control_pointer_down {
                    let _ = self.conceal_watch_overlay();
                }
            } else {
                if is_watch_panel_action {
                    self.sync_watch_overlay_panel()?;
                }
                self.sync_watch_playback_in_place()?;
            }
        }

        if needs_bangumi_dialog_remount && !is_bangumi_text_edit {
            self.remount_bangumi_dialog()?;
        }

        let delete_dialog_open = self.app.delete_confirm_target.is_some();
        if needs_delete_dialog_remount {
            self.delete_files_sig
                .set(self.app.delete_confirm_remove_files);
            self.remount_delete_dialog()?;
        }

        if needs_source_dialog_remount {
            self.remount_source_dialog()?;
        }
        if needs_rss_dialog_remount {
            if self.app.rss_rule_dialog_open {
                self.sync_rss_dialog_signals();
            }
            self.remount_rss_dialog()?;
        }

        if self.app.cover_retry_requested {
            self.app.cover_retry_requested = false;
            self.textures.clear_failed_cover_cooldowns();
            self.visible_textures_dirty = true;
        }
        if self.app.hydration_retry_requested {
            self.app.hydration_retry_requested = false;
            self.hydration_started = false;
            self.ensure_bangumi_hydration_started();
        }

        if self.app.command_palette_open != prev_palette {
            self.sync_overlay(self.palette_entity, self.app.command_palette_open)?;
        }
        if self.app.command_palette_open {
            let items = build_palette_items(&self.app, &self.app.command_query);
            self.document
                .context_mut()
                .update_component(self.palette_entity, |pal, _| {
                    pal.items = items;
                })?;
        }

        if self.app.new_download_dialog_open != prev_dialog {
            self.sync_overlay(self.new_dl_dialog, self.app.new_download_dialog_open)?;
        }

        if self.app.add_library_dialog_open != prev_add_lib_dialog {
            self.sync_overlay(self.add_lib_dialog, self.app.add_library_dialog_open)?;
        }

        if self.app.bangumi_dialog_open != prev_bangumi_dialog {
            self.sync_overlay(self.bangumi_dialog, self.app.bangumi_dialog_open)?;
        }

        if delete_dialog_open != prev_delete_dialog {
            self.sync_overlay(self.delete_dialog, delete_dialog_open)?;
        }

        if self.app.source_dialog_open != prev_source_dialog {
            self.sync_overlay(self.source_dialog, self.app.source_dialog_open)?;
        }

        if self.app.rss_rule_dialog_open != prev_rss_dialog {
            self.sync_overlay(self.rss_dialog, self.app.rss_rule_dialog_open)?;
        }

        let merge_dialog_open = self.app.pending_local_bangumi_merge.is_some();
        if merge_dialog_open != prev_merge_dialog {
            if merge_dialog_open {
                self.remount_merge_dialog()?;
            }
            self.sync_overlay(self.merge_dialog, merge_dialog_open)?;
        }

        if needs_home_layout_dialog_remount {
            self.remount_home_layout_dialog()?;
        }
        if self.app.home_layout_dialog_open != prev_home_layout_dialog {
            self.sync_overlay(self.home_layout_dialog, self.app.home_layout_dialog_open)?;
        }

        if needs_local_episodes_dialog_remount {
            self.remount_local_episodes_dialog()?;
        }
        let local_episodes_open = self.app.local_episodes_drawer_group.is_some();
        if local_episodes_open != prev_local_episodes_dialog {
            self.sync_overlay(self.local_episodes_dialog, local_episodes_open)?;
        }

        if needs_bangumi_bind_dialog_remount && !is_bangumi_bind_query {
            self.remount_bangumi_bind_dialog()?;
        }
        let bangumi_bind_open = self.app.bangumi_bind_dialog_group.is_some();
        if bangumi_bind_open != prev_bangumi_bind_dialog {
            self.sync_overlay(self.bangumi_bind_dialog, bangumi_bind_open)?;
        } else if bangumi_bind_open && is_bangumi_bind_query {
            self.remount_bangumi_bind_dialog()?;
        }

        if is_close_confirm_action {
            if self.app.close_confirm_dialog_open && !prev_close_confirm_dialog {
                self.close_confirm_remember_sig.set(false);
                self.remount_close_confirm_dialog()?;
            }
            if self.app.close_confirm_dialog_open != prev_close_confirm_dialog {
                self.sync_overlay(
                    self.close_confirm_dialog,
                    self.app.close_confirm_dialog_open,
                )?;
            }
        }

        if is_autostart_sync
            && self.live_polling
            && let Err(err) = crate::autostart::sync_autostart_registry(
                self.app.settings.auto_start,
                self.app.settings.start_minimized,
            )
        {
            self.app
                .push_toast("更新开机自启失败", Some(err), ToastSeverity::Error);
        }

        self.drain_pending_external_urls();
        self.drain_pending_system_notifications();
        self.sync_toasts()?;
        self.sync_smtc(false);
        self.document.context_mut().flush_reactive()?;
        Ok(())
    }

    /// Uploads viewport-scoped Bangumi cover textures (shared placeholders + newly decoded real
    /// covers under VRAM LRU), active BT Piece Map on `Cache`, and live media frames on `Watch`.
    pub(crate) fn sync_textures(&mut self, gpu: &GpuContext) {
        self.textures
            .set_appearance(resolve_theme(self.app.settings.theme));
        self.textures.ensure_brand_icon(gpu);
        if self.visible_textures_dirty {
            let plan = collect_visible_texture_plan(&self.app);
            self.textures
                .ensure_visible_textures(gpu, &plan.posters, &plan.backdrops);
            self.visible_textures_dirty = false;
        } else if self.textures.has_ready_covers() {
            self.textures.poll_ready_uploads_only(gpu);
        }
        if matches!(self.app.route, Route::Cache)
            && let Some(task) = self.app.selected_download()
        {
            self.textures.sync_piece_map(gpu, &task.piece_states);
        }
        if matches!(self.app.route, Route::Watch(_)) {
            self.textures.ensure_player_frame(gpu);
            if let Some(slot) = self.app.video_frame_slot() {
                self.textures.sync_video_frame(gpu, &slot);
            }
            self.sync_smtc(false);
        }
    }

    fn watch_overlay_may_hide(&self) -> bool {
        if !matches!(self.app.route, Route::Watch(_))
            || self.app.watch_overlay_panel != WatchOverlayPanel::None
            || self.app.playback.state != PlaybackState::Playing
            || self.watch_control_pointer_down
        {
            return false;
        }
        if !self.app.is_special_watch_viewport() && self.app.watch_stage_hovered {
            return false;
        }
        true
    }

    /// Computes whether the Watch stage overlay (top badge / controls) should currently be visible.
    #[must_use]
    pub(crate) fn watch_overlay_visible(&self) -> bool {
        if let Some(handle) = self.watch_playback_handle
            && let Ok(shown) = self
                .document
                .context()
                .read(handle.transport, |bar| bar.shown())
        {
            return shown;
        }
        if matches!(self.app.route, Route::Watch(_))
            && self.app.watch_overlay_panel != WatchOverlayPanel::None
        {
            return true;
        }
        if self.app.is_special_watch_viewport() {
            self.app.playback.state != PlaybackState::Playing || self.watch_control_pointer_down
        } else {
            self.app.should_show_watch_overlay()
        }
    }

    #[cfg(feature = "visual-capture")]
    #[must_use]
    pub(crate) fn watch_stage_node(&self) -> Option<StableNodeId> {
        self.watch_playback_handle.map(|h| h.stage_node)
    }

    fn reset_watch_overlay_interaction(&mut self) {
        self.watch_last_pointer_pos = None;
        self.watch_control_pointer_down = false;
        self.stage_pending_press = None;
        self.stage_last_click = None;
    }

    fn apply_overlay_visibility_signals(&mut self, handle: WatchPlaybackHandle, visible: bool) {
        handle.overlay_visible.set_if_changed(visible);
        if let Some(edge_vis) = handle.edge_progress_visible {
            edge_vis.set_if_changed(!visible);
        }
        let _ = self.document.context_mut().flush_reactive();
    }

    fn sync_watch_overlay_visibility(&mut self, now: Instant) -> bool {
        let Some(handle) = self.watch_playback_handle else {
            return false;
        };
        let before = self.watch_overlay_visible();
        let may_hide = self.watch_overlay_may_hide();
        let special = self.app.is_special_watch_viewport();
        {
            let cx = self.document.context_mut();
            if !may_hide {
                let _ = cx.reveal_overlay(handle.transport, now);
                let _ = cx.sync_overlay_visibility(handle.transport, now, false);
            } else if !special {
                let _ = cx.conceal_overlay(handle.transport);
                let _ = cx.sync_overlay_visibility(handle.transport, now, true);
            } else {
                let _ = cx.sync_overlay_visibility(handle.transport, now, true);
            }
        }
        let after = self.watch_overlay_visible();
        self.apply_overlay_visibility_signals(handle, after);
        before != after
    }

    pub(crate) fn reveal_watch_overlay(&mut self, now: Instant) -> bool {
        let Some(handle) = self.watch_playback_handle else {
            return false;
        };
        let before = self.watch_overlay_visible();
        self.app.watch_stage_hovered = true;
        let may_hide = self.watch_overlay_may_hide();
        {
            let cx = self.document.context_mut();
            let _ = cx.sync_overlay_visibility(handle.transport, now, may_hide);
            let _ = cx.reveal_overlay(handle.transport, now);
        }
        let after = self.watch_overlay_visible();
        self.apply_overlay_visibility_signals(handle, after);
        before != after
    }

    fn conceal_watch_overlay(&mut self) -> bool {
        if !self.watch_overlay_may_hide() {
            return false;
        }
        let Some(handle) = self.watch_playback_handle else {
            return false;
        };
        let before = self.watch_overlay_visible();
        self.app.watch_stage_hovered = false;
        {
            let cx = self.document.context_mut();
            let _ = cx.conceal_overlay(handle.transport);
        }
        let after = self.watch_overlay_visible();
        self.apply_overlay_visibility_signals(handle, after);
        before != after
    }

    fn sync_watch_overlay_panel(&mut self) -> Result<(), FrameworkError> {
        let Some(handle) = self.watch_playback_handle else {
            self.mounted_watch_panel = None;
            return Ok(());
        };
        let cx = self.document.context_mut();
        if let Some(triggers) = handle.panel_triggers {
            views::watch::sync_transport_panel_triggers(cx, triggers, &self.app)?;
        }
        if let Some(prev) = self.mounted_watch_panel.take() {
            prev.unmount(cx)?;
        }
        if let (Some(content_host), Some(card_view)) = (
            handle.panel_content_host,
            views::watch::build_watch_overlay_card(&self.app),
        ) {
            self.mounted_watch_panel = Some(cx.mount_view(content_host, || card_view)?);
        }
        Ok(())
    }

    fn sync_smtc(&mut self, force: bool) {
        let Some(smtc) = &self.smtc else {
            return;
        };
        let now = Instant::now();
        let next = build_smtc_snapshot(&self.app, &self.textures);
        if force
            || should_push_smtc_update(
                self.last_smtc_snapshot.as_ref(),
                &next,
                self.last_smtc_pushed_at,
                now,
            )
        {
            smtc.update(next.clone());
            self.last_smtc_snapshot = Some(next);
            self.last_smtc_pushed_at = Some(now);
        }
    }

    /// Updates the mounted Watch `MediaTransportBar`, overlay visibility signals, and PiP 3px edge
    /// progress fill in-place without unmounting `GpuTextureView`, episode lists, or chrome.
    pub(crate) fn sync_watch_playback_in_place(&mut self) -> Result<bool, FrameworkError> {
        let Some(handle) = self.watch_playback_handle else {
            return Ok(false);
        };
        let pb = &self.app.playback;
        let playing = pb.state == PlaybackState::Playing;
        let position = pb.position_secs;
        let duration = pb.duration_secs;
        let volume = f64::from(pb.volume) * 100.0;
        let muted = pb.muted;

        let markers = views::watch::build_skip_markers(&self.app);
        self.document
            .context_mut()
            .update_component(handle.transport, |bar, _| {
                bar.playing = playing;
                bar.position = position;
                bar.duration = duration;
                bar.markers = markers.clone();
                bar.volume = volume;
                bar.muted = muted;
            })?;

        if let Some(buf_entity) = handle.buffer_fill {
            let buf_pct = if duration > 0.0 && pb.buffered_until_secs > 0.0 {
                ((pb.buffered_until_secs / duration) * 100.0).clamp(0.0, 100.0) as f32
            } else {
                0.0
            };
            self.document
                .context_mut()
                .update_component(buf_entity, |stack, _| {
                    stack.layout_mut().width = Some(LengthSpec::Percent(buf_pct));
                })?;
        }

        if let (Some(osd_vis), Some(osd_lbl)) = (handle.osd_visible, handle.osd_label) {
            if let Some(msg) = self.app.active_watch_osd_text() {
                let text = crate::design::on_media_text(
                    msg,
                    nana_ui::theme::TypeRole::Body,
                    nana_ui::theme::TextWeight::Semibold,
                    Some(1),
                );
                self.document
                    .context_mut()
                    .update_component(osd_lbl, |lbl, _| {
                        *lbl = text;
                    })?;
                osd_vis.set_if_changed(true);
            } else {
                osd_vis.set_if_changed(false);
            }
        }

        if let Some(fill_entity) = handle.pip_edge_progress {
            let progress_pct = if duration > 0.0 {
                ((position / duration) * 100.0).clamp(0.0, 100.0) as f32
            } else {
                0.0
            };
            self.document
                .context_mut()
                .update_component(fill_entity, |stack, _| {
                    stack.layout_mut().width = Some(LengthSpec::Percent(progress_pct));
                })?;
        }
        self.sync_watch_overlay_visibility(Instant::now());
        Ok(true)
    }

    pub(crate) fn tick_watch_overlay_timers(&mut self, now: Instant) -> bool {
        if self.watch_playback_handle.is_none() {
            return false;
        }
        self.sync_watch_overlay_visibility(now)
    }

    /// Adaptive background wake cadence:
    /// - `33ms` (~30 FPS) during active Watch playback
    /// - `50ms` during startup Bangumi credential verification
    /// - `250ms` while background downloads, async queries, Bangumi sync, or covers are active
    /// - `1500ms` when completely idle
    #[must_use]
    pub(crate) fn compute_wake_cadence(&self) -> Duration {
        if matches!(self.app.route, Route::Watch(_))
            && self.app.playback.state == PlaybackState::Playing
        {
            return WAKE_CADENCE_WATCH_PLAYING;
        }
        if self.app.bangumi_session_checking {
            return WAKE_CADENCE_SESSION_CHECK;
        }
        let has_bg_work = self.app.has_active_background_work()
            || self.hydration_rx.is_some()
            || self.textures.has_pending_covers()
            || self.textures.has_ready_covers();
        if has_bg_work {
            WAKE_CADENCE_ACTIVE_WORK
        } else {
            WAKE_CADENCE_IDLE
        }
    }

    fn workspace_content_width(&self) -> f32 {
        (self.viewport_size.0 - sidebar_width_for(self.app.settings.sidebar_expanded)).max(640.0)
    }

    pub(crate) fn set_viewport_size(&mut self, size: (f32, f32)) {
        self.viewport_size = size;
        let scale = self
            .last_window_geometry
            .map_or(1.0_f32, |g| g.scale_factor.max(1.0));
        let target_w = (size.0 * scale).round().clamp(320.0, 3840.0) as u32;
        let target_h = (size.1 * scale).round().clamp(180.0, 2160.0) as u32;
        self.app.dispatch(AppAction::SetWatchViewportSize {
            width: target_w,
            height: target_h,
        });
        let cw = self.workspace_content_width();
        let next_bucket = (
            views::poster_cols_for_width(cw),
            views::continue_watching_cols_for_width(cw),
        );
        if next_bucket != self.last_grid_bucket {
            self.last_grid_bucket = next_bucket;
            if CachedPageKey::from_route(self.app.route)
                .is_some_and(CachedPageKey::is_responsive_grid)
                || matches!(self.app.route, Route::Detail(_))
            {
                let _ = self.activate_route_page();
                let _ = self.document.context_mut().flush_reactive();
            }
        }
    }

    fn mark_cached_page_dirty(&mut self, key: CachedPageKey) {
        if let Some(slot) = self.cached_pages.get_mut(&key) {
            slot.dirty = true;
        }
    }

    fn mark_all_cached_pages_dirty(&mut self) {
        for key in CachedPageKey::ALL {
            self.mark_cached_page_dirty(key);
        }
    }

    fn mark_dirty_for_action(&mut self, action: &AppAction) {
        match action {
            AppAction::Navigate(_)
            | AppAction::GoBack
            | AppAction::GoForward
            | AppAction::OpenAnimeDetail(_)
            | AppAction::ToggleSidebarExpanded
            | AppAction::CycleTheme
            | AppAction::OpenHomeLayoutDialog
            | AppAction::CloseHomeLayoutDialog
            | AppAction::OpenLocalEpisodesDrawer(_)
            | AppAction::CloseLocalEpisodesDrawer
            | AppAction::OpenBangumiBindDialog { .. }
            | AppAction::CloseBangumiBindDialog
            | AppAction::SetBangumiBindQuery(_)
            | AppAction::TogglePlayback
            | AppAction::SetPlaybackPlaying(_)
            | AppAction::StopPlayback
            | AppAction::SeekPlayback(_)
            | AppAction::SeekRelative(_)
            | AppAction::SetVolume(_)
            | AppAction::AdjustVolume(_)
            | AppAction::ToggleMute
            | AppAction::SetPlaybackSpeed(_)
            | AppAction::CyclePlaybackSpeed(_)
            | AppAction::SelectAudioTrack(_)
            | AppAction::SelectSubtitleTrack(_)
            | AppAction::CycleAudioTrack
            | AppAction::CycleSubtitleTrack
            | AppAction::AddExternalSubtitle(_)
            | AppAction::ToggleWatchOverlayPanel(_)
            | AppAction::CloseWatchOverlayPanel
            | AppAction::CancelAutoNext
            | AppAction::TriggerAutoNextNow
            | AppAction::PlayNextEpisode
            | AppAction::PlayPreviousEpisode
            | AppAction::SelectWatchSideTab(_)
            | AppAction::SetEpisodeDisplayMode(_)
            | AppAction::SetDetailEpisodeMode(_)
            | AppAction::SetWatchViewportMode(_)
            | AppAction::TogglePageFullscreen
            | AppAction::ToggleMonitorFullscreen
            | AppAction::TogglePip
            | AppAction::ExitSpecialViewportMode
            | AppAction::ClosePipAndPause
            | AppAction::SetWatchStageHovered(_)
            | AppAction::SkipOpEd
            | AppAction::LoadMoreDetailEpisodes
            | AppAction::OpenAddLibraryDialog
            | AppAction::CloseAddLibraryDialog
            | AppAction::OpenBangumiAccountDialog
            | AppAction::CloseBangumiAccountDialog
            | AppAction::SetBangumiAuthMethod(_)
            | AppAction::SetBangumiTokenInput(_)
            | AppAction::SetBangumiOAuthClientId(_)
            | AppAction::SetBangumiOAuthClientSecret(_)
            | AppAction::ToggleCommandPalette
            | AppAction::CloseCommandPalette
            | AppAction::SetCommandQuery(_)
            | AppAction::OpenNewDownloadDialog(_)
            | AppAction::CloseNewDownloadDialog
            | AppAction::DismissToast(_)
            | AppAction::OpenSourceDialog(_)
            | AppAction::CloseSourceDialog
            | AppAction::SetSourceDialogTab(_)
            | AppAction::OpenDeleteDownloadDialog(_)
            | AppAction::OpenDeleteLibraryEntryDialog(_)
            | AppAction::OpenDeleteUserLibraryDirDialog(_)
            | AppAction::OpenDeleteRssRuleDialog(_)
            | AppAction::OpenDeleteStreamingSourceDialog(_)
            | AppAction::OpenDeleteSourceSubscriptionDialog(_)
            | AppAction::SetDeleteConfirmRemoveFiles(_)
            | AppAction::CloseDeleteConfirmDialog
            | AppAction::EditStreamingSource(_)
            | AppAction::OpenRssRuleDialog(_)
            | AppAction::CloseRssRuleDialog
            | AppAction::DismissLocalBangumiMerge
            | AppAction::SetWatchSourceSearchQuery(_)
            | AppAction::TriggerWatchSourceCustomSearch
            | AppAction::SaveWatchSourceAlias
            | AppAction::SetWatchSourceProtocolFilter(_)
            | AppAction::SetWatchSourceResolutionFilter(_)
            | AppAction::SetWatchSourceSubtitleFilter(_)
            | AppAction::SetWatchSourceFansubFilter(_)
            | AppAction::ClearWatchSourceFilters
            | AppAction::ToggleWatchSourceFilters
            | AppAction::RefreshEpisodeSources { .. }
            | AppAction::SetWatchViewportSize { .. }
            | AppAction::TakeScreenshot
            | AppAction::SetSubtitleDelay(_)
            | AppAction::SetSubtitleScale(_)
            | AppAction::ToggleDanmaku
            | AppAction::SetDanmakuEnabled(_)
            | AppAction::SetDanmakuOpacity(_)
            | AppAction::SetDanmakuDensity(_)
            | AppAction::SetDanmakuFontSize(_)
            | AppAction::SetDanmakuModeFilter { .. }
            | AppAction::SetDanmakuApiBaseUrl(_)
            | AppAction::SetDanmakuAppId(_)
            | AppAction::SetDanmakuAppSecret(_)
            | AppAction::ImportLocalDanmakuFile(_)
            | AppAction::SendLocalDanmaku(_)
            | AppAction::ReloadDanmaku => {}

            AppAction::PlayEpisode { .. }
            | AppAction::PlayLocalFile { .. }
            | AppAction::ResumeWatchHistory(_)
            | AppAction::PlayDownloadTask(_)
            | AppAction::ToggleHomeSection(_)
            | AppAction::MoveHomeSection { .. }
            | AppAction::ReorderHomeSection { .. }
            | AppAction::ResetHomeSections
            | AppAction::DismissOnboarding
            | AppAction::SetHeroCarouselIndex(_)
            | AppAction::SetCollectionTab(_)
            | AppAction::OpenTrackingHistoryTab
            | AppAction::SetTrackingViewMode(_)
            | AppAction::RemoveWatchHistoryEntry(_)
            | AppAction::ClearWatchHistory
            | AppAction::LoadMoreTracking => {
                self.mark_cached_page_dirty(CachedPageKey::Tracking);
            }

            AppAction::SetScheduleWatchingOnly(_)
            | AppAction::SetScheduleSelectedDay(_)
            | AppAction::SetScheduleViewMode(_) => {
                self.mark_cached_page_dirty(CachedPageKey::Schedule);
            }

            AppAction::SetDiscoverHeroIndex(_)
            | AppAction::SetDiscoverTab(_)
            | AppAction::SearchBangumi(_)
            | AppAction::LoadMoreDiscover
            | AppAction::RetryDiscoverQuery
            | AppAction::SetDiscoverSeasonYear(_)
            | AppAction::SetDiscoverQuarter(_)
            | AppAction::SelectFeaturedSeason { .. }
            | AppAction::BrowseDiscoverSeason { .. }
            | AppAction::SetFeaturedGenre(_)
            | AppAction::BrowseDiscoverGenre(_)
            | AppAction::BrowseDiscoverTopRanked
            | AppAction::SetDiscoverGenre(_)
            | AppAction::SetDiscoverIndexYear(_)
            | AppAction::SetDiscoverIndexQuarter(_)
            | AppAction::SetDiscoverSort(_) => {
                self.mark_cached_page_dirty(CachedPageKey::Discover);
            }

            AppAction::RetrySubjectDetail(_) => {}
            AppAction::RetryBangumiHydration => {
                self.mark_cached_page_dirty(CachedPageKey::Discover);
                self.mark_cached_page_dirty(CachedPageKey::Tracking);
            }
            AppAction::RetryFailedCovers => {}

            AppAction::SetSubjectCollection { .. }
            | AppAction::UpdateSubjectReview { .. }
            | AppAction::SetEpisodeStatus { .. }
            | AppAction::QuickCheckInNext(_)
            | AppAction::MarkCurrentEpisodeWatched
            | AppAction::ConfirmMergeLocalToBangumi => {
                self.mark_cached_page_dirty(CachedPageKey::Tracking);
                self.mark_cached_page_dirty(CachedPageKey::Schedule);
                self.mark_cached_page_dirty(CachedPageKey::Discover);
            }

            AppAction::SetCacheSection(_)
            | AppAction::SelectDownload(_)
            | AppAction::SetDownloadFilter(_)
            | AppAction::SetDownloadSearch(_)
            | AppAction::SelectDownloadInspectorTab(_)
            | AppAction::ToggleCacheInspector
            | AppAction::PauseDownload(_)
            | AppAction::ResumeDownload(_)
            | AppAction::PauseAllDownloads
            | AppAction::ResumeAllDownloads
            | AppAction::SetFilePriority { .. }
            | AppAction::SetSpeedLimitMode(_)
            | AppAction::SetSequentialDownload(_)
            | AppAction::QuickFollowCurrentAnimeRss
            | AppAction::QuickFollowAnimeRss(_)
            | AppAction::SaveRssRule(_)
            | AppAction::DeleteRssRule(_)
            | AppAction::ToggleRssRuleEnabled(_)
            | AppAction::TriggerRssCheckNow
            | AppAction::SetRssPollIntervalMins(_)
            | AppAction::SetRssWindowsNotifications(_) => {
                self.mark_cached_page_dirty(CachedPageKey::Cache);
            }

            AppAction::RemoveDownload { .. }
            | AppAction::ConfirmDeleteDialog
            | AppAction::RemoveLibraryEntry { .. }
            | AppAction::PromoteDownloadToPermanent(_)
            | AppAction::EnqueueDownload(_)
            | AppAction::BatchCacheUnwatched(_)
            | AppAction::ClearStreamCache
            | AppAction::HardlinkDownload(_)
            | AppAction::PromoteActiveStreamToPermanent
            | AppAction::PromoteSubjectStreamToPermanent(_)
            | AppAction::CacheSingleEpisode { .. } => {
                self.mark_cached_page_dirty(CachedPageKey::Cache);
                self.mark_cached_page_dirty(CachedPageKey::Library);
                self.mark_cached_page_dirty(CachedPageKey::Tracking);
            }

            AppAction::SetLibraryFilter(_)
            | AppAction::SetLibraryViewMode(_)
            | AppAction::SetLocalLibrarySearch(_)
            | AppAction::SetLocalLibrarySort(_)
            | AppAction::AddUserLibraryPath(_)
            | AppAction::RemoveUserLibraryPath(_)
            | AppAction::BindLocalGroupToBangumi { .. }
            | AppAction::UnbindLocalGroup(_)
            | AppAction::RescanLocalLibrary => {
                self.mark_cached_page_dirty(CachedPageKey::Library);
                self.mark_cached_page_dirty(CachedPageKey::Tracking);
            }

            AppAction::SetStreamCacheQuota(_)
            | AppAction::SetStreamCacheDir(_)
            | AppAction::SetPermanentLibraryDir(_)
            | AppAction::ResetDownloadDirsToDefault
            | AppAction::SetDhtEnabled(_)
            | AppAction::SetAutoHardlink(_) => {
                self.mark_cached_page_dirty(CachedPageKey::Settings);
                self.mark_cached_page_dirty(CachedPageKey::Cache);
            }

            AppAction::SetSettingsSection(_)
            | AppAction::ToggleStreamingSource { .. }
            | AppAction::RemoveStreamingSource(_)
            | AppAction::TestStreamingSource(_)
            | AppAction::UpsertStreamingSource(_)
            | AppAction::ResetDefaultStreamingSources
            | AppAction::ImportSourcesFromJson(_)
            | AppAction::AddSourceSubscription { .. }
            | AppAction::ToggleSourceSubscription { .. }
            | AppAction::RefreshSourceSubscription(_)
            | AppAction::RefreshAllSourceSubscriptions
            | AppAction::RemoveSourceSubscription(_)
            | AppAction::SetDx12ZeroCopy(_)
            | AppAction::SetAspectRatio(_)
            | AppAction::CycleAspectRatio
            | AppAction::ReloadPlayerRuntime
            | AppAction::InstallLibmpvRuntime
            | AppAction::RetryCurrentPlaybackSource
            | AppAction::SetCustomLibmpvPath(_)
            | AppAction::SetSuperResolution(_)
            | AppAction::SetVsrQuality(_)
            | AppAction::SetAnime4kPreset(_)
            | AppAction::SetHdrMode(_)
            | AppAction::CycleSuperResolution
            | AppAction::CycleHdrMode
            | AppAction::SetDefaultPlaybackSpeed(_)
            | AppAction::SetAutoPlayNext(_)
            | AppAction::SetAutoMarkWatched(_)
            | AppAction::SetAutoMarkThreshold(_)
            | AppAction::SetProxyMode(_)
            | AppAction::SetProxyProtocol(_)
            | AppAction::SetProxyHost(_)
            | AppAction::SetProxyPort(_)
            | AppAction::SetProxyUsername(_)
            | AppAction::SetProxyPassword(_)
            | AppAction::SetProxyBtSocks5(_)
            | AppAction::TestProxyConnectivity
            | AppAction::SaveSettings
            | AppAction::SetPreferredFansubGroups(_)
            | AppAction::SetPreferredSubtitleLangs(_)
            | AppAction::SetAutoSkipOpEd(_)
            | AppAction::SetFixedSkipSecs(_)
            | AppAction::ToggleSettingsShowAllSources
            | AppAction::SetCloseBehavior(_)
            | AppAction::SetAutoStart(_)
            | AppAction::SetStartMinimized(_) => {
                self.mark_cached_page_dirty(CachedPageKey::Settings);
            }

            AppAction::ResetOnboarding => {
                self.mark_cached_page_dirty(CachedPageKey::Tracking);
                self.mark_cached_page_dirty(CachedPageKey::Settings);
            }

            AppAction::OpenCloseConfirmDialog | AppAction::CloseCloseConfirmDialog => {}

            AppAction::ConfirmMinimizeToTray { remember }
            | AppAction::ConfirmExitApp { remember } => {
                if *remember {
                    self.mark_cached_page_dirty(CachedPageKey::Settings);
                }
            }

            AppAction::SetTheme(_)
            | AppAction::SetColorfulDomains(_)
            | AppAction::SetWindowMaterial(_)
            | AppAction::ReloadSettings
            | AppAction::SubmitBangumiTokenLogin
            | AppAction::StartBangumiOAuthLogin
            | AppAction::CancelBangumiOAuthLogin
            | AppAction::SyncBangumiCollections
            | AppAction::ConnectBangumiToken { .. }
            | AppAction::DisconnectBangumi
            | AppAction::ExecuteCommand(_) => {
                self.mark_all_cached_pages_dirty();
            }
        }
    }

    fn remount_chrome(&mut self) -> Result<(), FrameworkError> {
        let appearance = resolve_theme(self.app.settings.theme);
        let snap = ChromeSnapshot::capture(&self.app, appearance);
        if self.last_chrome_snapshot.as_ref() == Some(&snap) {
            return Ok(());
        }

        let prev = self.last_chrome_snapshot.take();
        let over_media_changed = prev
            .as_ref()
            .is_none_or(|p| p.over_media != snap.over_media);
        let leading_changed = over_media_changed
            || prev.as_ref().is_none_or(|p| {
                p.leading_title != snap.leading_title
                    || p.can_go_back != snap.can_go_back
                    || p.can_go_forward != snap.can_go_forward
                    || p.sidebar.route != snap.sidebar.route
            });
        let sidebar_needs_remount = prev
            .as_ref()
            .is_none_or(|p| !p.sidebar.same_non_route_state(&snap.sidebar))
            || self.sidebar_route_handles.is_none();

        if over_media_changed {
            let over_media = snap.over_media;
            self.document
                .context_mut()
                .update_component(self.title_bar, |tb, _| {
                    *tb = tb.clone().over_media(over_media).transparent(true);
                })?;
        }

        if leading_changed {
            let leading_view = build_top_leading(&self.app);
            let cx = self.document.context_mut();
            if let Some(prev_leading) = self.mounted_leading.take() {
                prev_leading.unmount(cx)?;
            }
            self.mounted_leading = Some(cx.mount_view(self.title_leading_host, || leading_view)?);
        }

        if sidebar_needs_remount {
            let sidebar_snap = snap.sidebar.clone();
            let cx = self.document.context_mut();
            if let Some(prev_sidebar) = self.mounted_sidebar.take() {
                prev_sidebar.unmount(cx)?;
            }
            self.sidebar_route_handles = None;
            let (mounted, handles) = mount_nav_sidebar(cx, self.sidebar_host, sidebar_snap)?;
            self.mounted_sidebar = Some(mounted);
            self.sidebar_route_handles = Some(handles);
        } else if let Some(handles) = self.sidebar_route_handles {
            let cx = self.document.context_mut();
            sync_nav_sidebar_active_route(cx, &handles, &snap.sidebar)?;
        }

        self.last_chrome_snapshot = Some(snap);
        Ok(())
    }

    /// Activates `self.app.route`, reusing mounted KeepAlive pages for the 6 top-level routes
    /// unless marked dirty or resized across a responsive grid breakpoint.
    fn activate_route_page(&mut self) -> Result<(), FrameworkError> {
        self.watch_playback_handle = None;
        self.mounted_watch_panel = None;
        let initial_overlay_visible = self.watch_overlay_visible();
        let content_width = self.workspace_content_width();
        let current_grid_bucket = (
            views::poster_cols_for_width(content_width),
            views::continue_watching_cols_for_width(content_width),
        );
        self.last_grid_bucket = current_grid_bucket;

        let target_key = CachedPageKey::from_route(self.app.route);
        for (&key, slot) in &self.cached_pages {
            if Some(key) != target_key {
                slot.visible_sig.set_if_changed(false);
            }
        }

        if let Some(key) = target_key {
            let cx = self.document.context_mut();
            if let Some(prev) = self.transient_page_view.take() {
                prev.unmount(cx)?;
            }

            if !self.cached_pages.contains_key(&key) {
                let visible_sig = signal(true);
                let (slot_mounted, host_node) = cx.mount_view(self.primary_host, || {
                    let host_ref = view::node_ref();
                    let slot_view = view::widget(
                        Stack::column(0.0)
                            .width(LengthSpec::Fill)
                            .height(LengthSpec::Fill)
                            .with_layout(|l| {
                                l.flex_grow = Some(1.0);
                                l.min_width = Some(LengthSpec::Px(0.0));
                                l.min_height = Some(LengthSpec::Px(0.0));
                                l.align_items = AlignSpec::Stretch;
                            }),
                    )
                    .visible(visible_sig)
                    .node_ref(host_ref);
                    view::with_refs(slot_view, host_ref)
                })?;
                self.cached_pages.insert(
                    key,
                    CachedPageSlot {
                        slot_mounted,
                        host_node,
                        visible_sig,
                        content: None,
                        dirty: true,
                        grid_bucket: (0, 0),
                    },
                );
            }

            let needs_rebuild = {
                let slot = self.cached_pages.get(&key).expect("slot just ensured");
                slot.visible_sig.set_if_changed(true);
                slot.content.is_none()
                    || slot.dirty
                    || (key.is_responsive_grid() && slot.grid_bucket != current_grid_bucket)
            };

            if needs_rebuild {
                let host_node = self.cached_pages.get(&key).expect("slot exists").host_node;
                if let Some(prev_content) = self
                    .cached_pages
                    .get_mut(&key)
                    .and_then(|s| s.content.take())
                {
                    prev_content.unmount(cx)?;
                }
                let app_ref = &self.app;
                let mounted =
                    cx.mount_view(host_node, || views::build_page(app_ref, content_width))?;
                if let Some(slot) = self.cached_pages.get_mut(&key) {
                    slot.content = Some(mounted);
                    slot.dirty = false;
                    slot.grid_bucket = current_grid_bucket;
                }
                self.page_remount_count = self.page_remount_count.saturating_add(1);
            }
            return Ok(());
        }

        let cx = self.document.context_mut();
        if let Some(prev) = self.transient_page_view.take() {
            prev.unmount(cx)?;
        }
        let app_ref = &self.app;
        if matches!(app_ref.route, Route::Watch(_)) {
            let (mounted, handle) =
                views::watch::mount_watch(cx, self.primary_host, app_ref, initial_overlay_visible)?;
            self.transient_page_view = Some(mounted);
            self.watch_playback_handle = Some(handle);
            if !initial_overlay_visible {
                let _ = self
                    .document
                    .context_mut()
                    .conceal_overlay(handle.transport);
            }
            self.sync_watch_overlay_panel()?;
            let _ = self.sync_watch_overlay_visibility(Instant::now());
        } else {
            let mounted = cx.mount_view(self.primary_host, || {
                views::build_page(app_ref, content_width)
            })?;
            self.transient_page_view = Some(mounted);
        }
        self.page_remount_count = self.page_remount_count.saturating_add(1);
        Ok(())
    }

    fn remount_bangumi_dialog(&mut self) -> Result<(), FrameworkError> {
        let body_view = build_bangumi_dialog_body(
            &self.app,
            self.bangumi_token_sig,
            self.bangumi_oauth_id_sig,
            self.bangumi_oauth_secret_sig,
        );
        let footer_view = build_bangumi_dialog_footer(&self.app);
        let cx = self.document.context_mut();
        if let Some(prev) = self.mounted_bangumi_body.take() {
            prev.unmount(cx)?;
        }
        if let Some(prev) = self.mounted_bangumi_footer.take() {
            prev.unmount(cx)?;
        }
        self.mounted_bangumi_body =
            Some(cx.mount_view(self.bangumi_dialog_body_host, || body_view)?);
        self.mounted_bangumi_footer =
            Some(cx.mount_view(self.bangumi_dialog_footer_host, || footer_view)?);
        Ok(())
    }

    fn remount_delete_dialog(&mut self) -> Result<(), FrameworkError> {
        let remove_files = self.app.delete_confirm_remove_files;
        let confirm_label: Arc<str> = Arc::from(if remove_files {
            "确认删除本地文件"
        } else {
            "仅移除任务"
        });
        let body_view = build_delete_dialog_body(&self.app, self.delete_files_sig);
        let cx = self.document.context_mut();
        cx.update_component(self.delete_dialog, |d, _| {
            d.danger = remove_files;
            d.confirm_label = Some(Arc::clone(&confirm_label));
        })?;
        cx.assemble_confirm_dialog(self.delete_dialog)?;
        if let Some(confirm_id) =
            cx.read(self.delete_dialog, |d| d.confirm_slots().map(|s| s.confirm))?
        {
            cx.update_component(Entity::<Button>::from_stable_id(confirm_id), |btn, _| {
                *btn = btn.clone().kind(if remove_files {
                    ButtonKind::Danger
                } else {
                    ButtonKind::Primary
                });
            })?;
        }
        if let Some(prev) = self.mounted_delete_body.take() {
            prev.unmount(cx)?;
        }
        self.mounted_delete_body = Some(cx.mount_view(self.delete_dialog_body_host, || body_view)?);
        Ok(())
    }

    fn remount_source_dialog(&mut self) -> Result<(), FrameworkError> {
        self.src_url_err_sig.set(false);
        let body_view = build_source_dialog_body(
            &self.app,
            self.src_sub_name_sig,
            self.src_sub_url_sig,
            self.src_url_err_sig,
            self.src_json_sig,
            self.src_custom_kind_sig,
            self.src_custom_name_sig,
            self.src_custom_url_sig,
            self.src_custom_key_sig,
            self.src_custom_user_sig,
            self.src_custom_root_sig,
        );
        let footer_view = build_source_dialog_footer(
            &self.app,
            self.src_sub_name_sig,
            self.src_sub_url_sig,
            self.src_url_err_sig,
            self.src_json_sig,
            self.src_custom_kind_sig,
            self.src_custom_name_sig,
            self.src_custom_url_sig,
            self.src_custom_key_sig,
            self.src_custom_user_sig,
            self.src_custom_root_sig,
        );
        let cx = self.document.context_mut();
        if let Some(prev) = self.mounted_source_body.take() {
            prev.unmount(cx)?;
        }
        if let Some(prev) = self.mounted_source_footer.take() {
            prev.unmount(cx)?;
        }
        self.mounted_source_body = Some(cx.mount_view(self.source_dialog_body_host, || body_view)?);
        self.mounted_source_footer =
            Some(cx.mount_view(self.source_dialog_footer_host, || footer_view)?);
        Ok(())
    }

    fn sync_rss_dialog_signals(&self) {
        self.rss_name_err_sig.set(false);
        if let Some(rule) = &self.app.rss_editing_rule {
            self.rss_name_sig.set(rule.name.clone());
            self.rss_url_sig
                .set(rule.rss_url.clone().unwrap_or_default());
            self.rss_include_sig.set(rule.include_regex.clone());
            self.rss_exclude_sig.set(rule.exclude_regex.clone());
            self.rss_fansub_sig
                .set(rule.preferred_fansub.clone().unwrap_or_default());
            self.rss_res_sig
                .set(rule.preferred_resolution.clone().unwrap_or_default());
            self.rss_autodl_sig
                .set(rule.action == RssRuleAction::AutoDownload);
        } else {
            self.rss_name_sig.set(String::new());
            self.rss_url_sig.set(String::new());
            self.rss_include_sig.set(String::new());
            self.rss_exclude_sig.set(String::new());
            self.rss_fansub_sig.set(String::new());
            self.rss_res_sig.set("1080p".to_owned());
            self.rss_autodl_sig.set(true);
        }
    }

    fn remount_rss_dialog(&mut self) -> Result<(), FrameworkError> {
        let body_view = build_rss_dialog_body(
            self.rss_name_sig,
            self.rss_name_err_sig,
            self.rss_url_sig,
            self.rss_include_sig,
            self.rss_exclude_sig,
            self.rss_fansub_sig,
            self.rss_res_sig,
            self.rss_autodl_sig,
        );
        let footer_view = build_rss_dialog_footer(
            &self.app,
            self.rss_name_sig,
            self.rss_name_err_sig,
            self.rss_url_sig,
            self.rss_include_sig,
            self.rss_exclude_sig,
            self.rss_fansub_sig,
            self.rss_res_sig,
            self.rss_autodl_sig,
        );
        let cx = self.document.context_mut();
        if let Some(prev) = self.mounted_rss_body.take() {
            prev.unmount(cx)?;
        }
        if let Some(prev) = self.mounted_rss_footer.take() {
            prev.unmount(cx)?;
        }
        self.mounted_rss_body = Some(cx.mount_view(self.rss_dialog_body_host, || body_view)?);
        self.mounted_rss_footer = Some(cx.mount_view(self.rss_dialog_footer_host, || footer_view)?);
        Ok(())
    }

    fn remount_merge_dialog(&mut self) -> Result<(), FrameworkError> {
        let body_view = build_merge_dialog_body(&self.app);
        let footer_view = build_merge_dialog_footer();
        let cx = self.document.context_mut();
        if let Some(prev) = self.mounted_merge_body.take() {
            prev.unmount(cx)?;
        }
        if let Some(prev) = self.mounted_merge_footer.take() {
            prev.unmount(cx)?;
        }
        self.mounted_merge_body = Some(cx.mount_view(self.merge_dialog_body_host, || body_view)?);
        self.mounted_merge_footer =
            Some(cx.mount_view(self.merge_dialog_footer_host, || footer_view)?);
        Ok(())
    }

    fn remount_home_layout_dialog(&mut self) -> Result<(), FrameworkError> {
        let body_view = build_home_layout_dialog_body(&self.app);
        let footer_view = build_home_layout_dialog_footer();
        let cx = self.document.context_mut();
        if let Some(prev) = self.mounted_home_layout_body.take() {
            prev.unmount(cx)?;
        }
        if let Some(prev) = self.mounted_home_layout_footer.take() {
            prev.unmount(cx)?;
        }
        self.mounted_home_layout_body =
            Some(cx.mount_view(self.home_layout_dialog_body_host, || body_view)?);
        self.mounted_home_layout_footer =
            Some(cx.mount_view(self.home_layout_dialog_footer_host, || footer_view)?);
        Ok(())
    }

    fn remount_local_episodes_dialog(&mut self) -> Result<(), FrameworkError> {
        let body_view = build_local_episodes_dialog_body(&self.app);
        let footer_view = build_local_episodes_dialog_footer();
        let cx = self.document.context_mut();
        if let Some(prev) = self.mounted_local_episodes_body.take() {
            prev.unmount(cx)?;
        }
        if let Some(prev) = self.mounted_local_episodes_footer.take() {
            prev.unmount(cx)?;
        }
        self.mounted_local_episodes_body =
            Some(cx.mount_view(self.local_episodes_dialog_body_host, || body_view)?);
        self.mounted_local_episodes_footer =
            Some(cx.mount_view(self.local_episodes_dialog_footer_host, || footer_view)?);
        Ok(())
    }

    fn remount_bangumi_bind_dialog(&mut self) -> Result<(), FrameworkError> {
        let body_view = build_bangumi_bind_dialog_body(&self.app);
        let footer_view = build_bangumi_bind_dialog_footer(&self.app);
        let cx = self.document.context_mut();
        if let Some(prev) = self.mounted_bangumi_bind_body.take() {
            prev.unmount(cx)?;
        }
        if let Some(prev) = self.mounted_bangumi_bind_footer.take() {
            prev.unmount(cx)?;
        }
        self.mounted_bangumi_bind_body =
            Some(cx.mount_view(self.bangumi_bind_dialog_body_host, || body_view)?);
        self.mounted_bangumi_bind_footer =
            Some(cx.mount_view(self.bangumi_bind_dialog_footer_host, || footer_view)?);
        Ok(())
    }

    fn remount_close_confirm_dialog(&mut self) -> Result<(), FrameworkError> {
        let body_view = build_close_confirm_dialog_body(&self.app, self.close_confirm_remember_sig);
        let footer_view = build_close_confirm_dialog_footer(self.close_confirm_remember_sig);
        let cx = self.document.context_mut();
        if let Some(prev) = self.mounted_close_confirm_body.take() {
            prev.unmount(cx)?;
        }
        if let Some(prev) = self.mounted_close_confirm_footer.take() {
            prev.unmount(cx)?;
        }
        self.mounted_close_confirm_body =
            Some(cx.mount_view(self.close_confirm_dialog_body_host, || body_view)?);
        self.mounted_close_confirm_footer =
            Some(cx.mount_view(self.close_confirm_dialog_footer_host, || footer_view)?);
        Ok(())
    }

    fn drain_pending_system_notifications(&mut self) {
        let pending = self.app.take_pending_system_notifications();
        if !self.live_polling {
            return;
        }
        for item in pending {
            let launch_args = match item.target_route {
                Some(Route::Detail(sid)) => Some(format!("action=open_detail&subject_id={sid}")),
                Some(Route::Cache) => Some("action=open_cache".to_owned()),
                _ => item
                    .subject_id
                    .map(|sid| format!("action=open_detail&subject_id={sid}")),
            };
            let resolved_cover = item.cover_path.map(std::path::PathBuf::from).or_else(|| {
                item.subject_id.and_then(|sid| {
                    let url = self.app.subject(sid)?.cover_url().to_owned();
                    self.textures.cached_cover_path(sid, &url)
                })
            });
            crate::notify::send_toast_rich(&ToastRequest {
                title: &item.title,
                body: &item.body,
                launch_args: launch_args.as_deref(),
                image_path: resolved_cover.as_deref(),
            });
        }
    }

    fn drain_pending_external_urls(&mut self) {
        for url in self.app.take_pending_external_urls() {
            if let Err(err) = open_external_https_url(&url) {
                self.app
                    .push_toast("无法打开系统浏览器", Some(err), ToastSeverity::Error);
            }
        }
    }

    fn sync_overlay<O: View>(
        &mut self,
        overlay: Entity<O>,
        open: bool,
    ) -> Result<(), FrameworkError> {
        let host = self.overlay_host;
        let overlay_node = overlay.stable_id();
        let cx = self.document.context_mut();
        if open {
            cx.activate_overlay(host, overlay)?;
        } else if cx
            .world()
            .overlay_host(host.stable_id())
            .and_then(|state| state.active)
            == Some(overlay_node)
        {
            cx.dismiss_overlay(host)?;
        }
        Ok(())
    }

    fn sync_toasts(&mut self) -> Result<(), FrameworkError> {
        let pending: Vec<_> = self
            .app
            .toasts
            .iter()
            .filter(|t| t.id > self.last_toast_id)
            .cloned()
            .collect();
        if pending.is_empty() {
            return Ok(());
        }
        let stack = self.toast_stack;
        for msg in pending {
            self.last_toast_id = self.last_toast_id.max(msg.id);
            let tone = match msg.severity {
                ToastSeverity::Info => ToastTone::Info,
                ToastSeverity::Success => ToastTone::Success,
                ToastSeverity::Warning => ToastTone::Warning,
                ToastSeverity::Error => ToastTone::Danger,
            };
            let mut toast = Toast::new(msg.title, tone).dismissible(true);
            if let Some(detail) = msg.detail {
                toast = toast.description(detail);
            }
            let cx = self.document.context_mut();
            let toast_entity = cx.push_toast(stack, toast)?;
            let id = msg.id;
            cx.on(toast_entity, move |_, _: &ToastDismissed, cx| {
                cx.dispatch_program_all(UiMsg::RemoveToast {
                    id,
                    entity: toast_entity,
                });
            })?;
        }
        Ok(())
    }

    fn place_toast_stack(&mut self) {
        let (w, h) = self.viewport_size;
        let viewport = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: w,
            height: h,
        };
        let insets = PanelInsets {
            top: 56.0,
            right: 18.0,
            bottom: 24.0,
            left: 18.0,
        };
        let _ = self
            .document
            .context_mut()
            .update_component(self.toast_stack, |stack, _| {
                stack.place_in(viewport, PopoverAlignment::End, 360.0, insets, 320.0);
            });
    }

    fn snapshot_normal_window_bounds(&mut self) {
        if self.hidden_to_tray {
            return;
        }
        if let Some(geom) = self.last_window_geometry {
            let valid_pos = geom
                .logical_position
                .filter(|(x, y)| x.is_finite() && y.is_finite() && *x > -10000.0 && *y > -10000.0);
            let pos = valid_pos.unwrap_or((120.0, 80.0));
            let size = (
                geom.logical_size.0.max(NORMAL_MIN_WINDOW_SIZE.0 as f32),
                geom.logical_size.1.max(NORMAL_MIN_WINDOW_SIZE.1 as f32),
            );
            self.saved_normal_bounds = Some(SavedWindowBounds {
                position: pos,
                size,
                maximized: geom.maximized,
            });
            self.app.settings.window_maximized = geom.maximized;
            if !geom.maximized {
                self.app.settings.window_width = f64::from(size.0);
                self.app.settings.window_height = f64::from(size.1);
                if let Some((px, py)) = valid_pos {
                    self.app.settings.window_x = Some(f64::from(px));
                    self.app.settings.window_y = Some(f64::from(py));
                }
            }
        }
    }

    fn persist_window_bounds_into_settings(&mut self) {
        self.snapshot_normal_window_bounds();
        if self.live_polling {
            let _ = anineko_app::save_settings(&self.app.paths, &self.app.settings);
        }
    }

    fn minimize_to_tray_commands(&mut self) -> Vec<WindowCommand> {
        self.hidden_to_tray = true;
        vec![
            WindowCommand::SetMinimized {
                id: WindowId::PRIMARY,
                minimized: true,
            },
            WindowCommand::SetSkipTaskbar {
                id: WindowId::PRIMARY,
                skip_taskbar: true,
            },
        ]
    }

    fn restore_from_tray_commands(&mut self) -> Vec<WindowCommand> {
        self.hidden_to_tray = false;
        vec![
            WindowCommand::SetSkipTaskbar {
                id: WindowId::PRIMARY,
                skip_taskbar: false,
            },
            WindowCommand::SetMinimized {
                id: WindowId::PRIMARY,
                minimized: false,
            },
            WindowCommand::Focus(WindowId::PRIMARY),
        ]
    }

    fn process_system_events(&mut self) -> Option<RuntimeProgramUpdate> {
        let tray_events = self
            .tray
            .as_ref()
            .map(SystemTrayHandle::poll_events)
            .unwrap_or_default();
        let toast_events = crate::notify::drain_toast_nav_events();
        if tray_events.is_empty() && toast_events.is_empty() {
            return None;
        }

        let mut window_commands = Vec::new();
        for ev in tray_events {
            match ev {
                TrayEvent::ShowWindow => {
                    window_commands.extend(self.restore_from_tray_commands());
                }
                TrayEvent::TogglePlayPause => {
                    let _ = self.apply_action(AppAction::TogglePlayback);
                }
                TrayEvent::OpenDownloads => {
                    window_commands.extend(self.restore_from_tray_commands());
                    let _ = self.apply_action(AppAction::Navigate(Route::Cache));
                }
                TrayEvent::Quit => {
                    self.persist_window_bounds_into_settings();
                    return Some(RuntimeProgramUpdate::exit());
                }
            }
        }

        for nav in toast_events {
            window_commands.extend(self.restore_from_tray_commands());
            match nav {
                ToastNavEvent::OpenDetail(sid) => {
                    let _ = self.apply_action(AppAction::OpenAnimeDetail(sid));
                }
                ToastNavEvent::OpenCache => {
                    let _ = self.apply_action(AppAction::Navigate(Route::Cache));
                }
                ToastNavEvent::ShowApp => {}
            }
        }

        Some(RuntimeProgramUpdate {
            window_commands,
            ..RuntimeProgramUpdate::redraw_all()
        })
    }

    fn snapshot_pip_window_bounds(&mut self) {
        if let Some(geom) = self.last_window_geometry
            && let Some(pos) = geom.logical_position
            && geom.logical_size.0 >= PIP_MIN_WINDOW_SIZE.0 as f32
            && geom.logical_size.1 >= PIP_MIN_WINDOW_SIZE.1 as f32
        {
            self.saved_pip_bounds = Some(SavedPipBounds {
                position: pos,
                size: geom.logical_size,
            });
        }
    }

    fn take_viewport_window_commands(&mut self) -> Vec<WindowCommand> {
        let target = if matches!(self.app.route, Route::Watch(_)) {
            self.app.watch_viewport_mode
        } else {
            WatchViewportMode::Normal
        };
        if target == self.applied_viewport_mode {
            return Vec::new();
        }

        let prev = self.applied_viewport_mode;
        self.applied_viewport_mode = target;
        let mut cmds = Vec::new();

        // 1. Cleanly leave the previous special OS window state.
        if prev == WatchViewportMode::MonitorFullscreen {
            cmds.push(WindowCommand::SetFullscreen {
                id: WindowId::PRIMARY,
                fullscreen: None,
            });
        }
        if prev == WatchViewportMode::Pip {
            cmds.push(WindowCommand::SetAlwaysOnTop {
                id: WindowId::PRIMARY,
                always_on_top: false,
            });
            cmds.push(WindowCommand::SetContentAspectRatio {
                id: WindowId::PRIMARY,
                ratio: None,
            });
            cmds.push(WindowCommand::SetSizeLimits {
                id: WindowId::PRIMARY,
                minimum: Some(NORMAL_MIN_WINDOW_SIZE),
                maximum: None,
            });
            if target != WatchViewportMode::MonitorFullscreen {
                let restore = self.saved_normal_bounds.unwrap_or(SavedWindowBounds {
                    position: (120.0, 80.0),
                    size: (
                        self.app.settings.window_width.max(1280.0) as f32,
                        self.app.settings.window_height.max(820.0) as f32,
                    ),
                    maximized: false,
                });
                cmds.push(WindowCommand::SetBounds {
                    id: WindowId::PRIMARY,
                    position: restore.position,
                    size: restore.size,
                });
                if restore.maximized {
                    cmds.push(WindowCommand::SetMaximized {
                        id: WindowId::PRIMARY,
                        maximized: true,
                    });
                }
            }
        }

        // 2. Enter the requested OS window state.
        match target {
            WatchViewportMode::MonitorFullscreen => {
                if matches!(
                    prev,
                    WatchViewportMode::Normal | WatchViewportMode::PageFullscreen
                ) {
                    self.snapshot_normal_window_bounds();
                }
                cmds.push(WindowCommand::SetFullscreen {
                    id: WindowId::PRIMARY,
                    fullscreen: Some(FullscreenRequest {
                        mode: FullscreenMode::Borderless,
                        display: None,
                    }),
                });
            }
            WatchViewportMode::Pip => {
                if matches!(
                    prev,
                    WatchViewportMode::Normal | WatchViewportMode::PageFullscreen
                ) {
                    self.snapshot_normal_window_bounds();
                }
                let base = self.saved_normal_bounds.unwrap_or(SavedWindowBounds {
                    position: (120.0, 80.0),
                    size: self.viewport_size,
                    maximized: false,
                });
                if base.maximized {
                    cmds.push(WindowCommand::SetMaximized {
                        id: WindowId::PRIMARY,
                        maximized: false,
                    });
                }
                let (pip_pos, pip_size) = if let Some(saved) = self.saved_pip_bounds {
                    (saved.position, saved.size)
                } else {
                    let pip_x =
                        (base.position.0 + base.size.0 - PIP_WINDOW_SIZE.0 - 28.0).max(24.0);
                    let pip_y =
                        (base.position.1 + base.size.1 - PIP_WINDOW_SIZE.1 - 28.0).max(24.0);
                    ((pip_x, pip_y), PIP_WINDOW_SIZE)
                };
                cmds.push(WindowCommand::SetSizeLimits {
                    id: WindowId::PRIMARY,
                    minimum: Some(PIP_MIN_WINDOW_SIZE),
                    maximum: None,
                });
                cmds.push(WindowCommand::SetBounds {
                    id: WindowId::PRIMARY,
                    position: pip_pos,
                    size: pip_size,
                });
                cmds.push(WindowCommand::SetContentAspectRatio {
                    id: WindowId::PRIMARY,
                    ratio: Some(16.0 / 9.0),
                });
                cmds.push(WindowCommand::SetAlwaysOnTop {
                    id: WindowId::PRIMARY,
                    always_on_top: true,
                });
            }
            WatchViewportMode::Normal | WatchViewportMode::PageFullscreen => {}
        }

        cmds
    }

    pub(crate) fn redraw_with_viewport_sync(&mut self) -> RuntimeProgramUpdate {
        let window_commands = self.take_viewport_window_commands();
        RuntimeProgramUpdate {
            window_commands,
            ..RuntimeProgramUpdate::redraw_all()
        }
    }

    fn handle_window_event(&mut self, event: WindowEvent) -> RuntimeProgramUpdate {
        match event {
            WindowEvent::CloseRequested {
                id: WindowId::PRIMARY,
            } => {
                self.persist_window_bounds_into_settings();
                return match self.app.settings.close_behavior {
                    CloseBehavior::ExitImmediately => RuntimeProgramUpdate::exit(),
                    CloseBehavior::MinimizeToTray => RuntimeProgramUpdate {
                        window_commands: self.minimize_to_tray_commands(),
                        ..RuntimeProgramUpdate::default()
                    },
                    CloseBehavior::AskWhenActive => {
                        if self.app.has_active_tasks_for_close_prompt() {
                            let _ = self.apply_action(AppAction::OpenCloseConfirmDialog);
                            RuntimeProgramUpdate::redraw_all()
                        } else {
                            RuntimeProgramUpdate::exit()
                        }
                    }
                };
            }
            WindowEvent::CloseRequested { id } => {
                return RuntimeProgramUpdate {
                    window_commands: vec![WindowCommand::Close(id)],
                    ..RuntimeProgramUpdate::default()
                };
            }
            WindowEvent::Ready {
                id: WindowId::PRIMARY,
                geometry,
            } => {
                self.set_viewport_size((geometry.logical_size.0, geometry.logical_size.1));
                self.last_window_geometry = Some(geometry);
                if matches!(
                    self.applied_viewport_mode,
                    WatchViewportMode::Normal | WatchViewportMode::PageFullscreen
                ) {
                    self.snapshot_normal_window_bounds();
                }
                self.place_toast_stack();
                if self.start_minimized {
                    self.start_minimized = false;
                    return RuntimeProgramUpdate {
                        window_commands: self.minimize_to_tray_commands(),
                        ..RuntimeProgramUpdate::redraw_all()
                    };
                }
                return RuntimeProgramUpdate::redraw_all();
            }
            WindowEvent::Resized {
                id: WindowId::PRIMARY,
                geometry,
            } => {
                self.set_viewport_size((geometry.logical_size.0, geometry.logical_size.1));
                self.last_window_geometry = Some(geometry);
                if self.applied_viewport_mode == WatchViewportMode::Pip {
                    self.snapshot_pip_window_bounds();
                } else if matches!(
                    self.applied_viewport_mode,
                    WatchViewportMode::Normal | WatchViewportMode::PageFullscreen
                ) {
                    self.snapshot_normal_window_bounds();
                }
                self.place_toast_stack();
                return RuntimeProgramUpdate::redraw_all();
            }
            WindowEvent::Moved {
                id: WindowId::PRIMARY,
                geometry,
            } => {
                self.last_window_geometry = Some(geometry);
                if self.applied_viewport_mode == WatchViewportMode::Pip {
                    self.snapshot_pip_window_bounds();
                } else if matches!(
                    self.applied_viewport_mode,
                    WatchViewportMode::Normal | WatchViewportMode::PageFullscreen
                ) {
                    self.snapshot_normal_window_bounds();
                }
            }
            WindowEvent::PointerPresenceChanged {
                id: WindowId::PRIMARY,
                inside: true,
            } => {
                if self.app.is_special_watch_viewport() && self.reveal_watch_overlay(Instant::now())
                {
                    return self.redraw_with_viewport_sync();
                }
            }
            WindowEvent::PointerPresenceChanged {
                id: WindowId::PRIMARY,
                inside: false,
            } => {
                self.stage_pending_press = None;
                self.watch_control_pointer_down = false;
                if self.app.is_special_watch_viewport() {
                    if self.conceal_watch_overlay() {
                        return self.redraw_with_viewport_sync();
                    }
                } else if self.app.watch_stage_hovered {
                    if let Err(err) = self.apply_action(AppAction::SetWatchStageHovered(false)) {
                        eprintln!("Anineko pointer presence reset error: {err}");
                    }
                    return self.redraw_with_viewport_sync();
                }
            }
            WindowEvent::FileDialogCompleted {
                id: WindowId::PRIMARY,
                result,
            } => {
                let purpose = self.pending_file_dialogs.remove(&result.id);
                if let Some(picked) = result.paths.into_iter().next() {
                    if purpose == Some(FileDialogPurpose::SourceJsonFile) {
                        match std::fs::read_to_string(&picked) {
                            Ok(contents) => {
                                if let Err(err) =
                                    self.apply_action(AppAction::ImportSourcesFromJson(contents))
                                {
                                    eprintln!("Anineko import JSON error: {err}");
                                }
                            }
                            Err(err) => {
                                self.app.push_toast(
                                    "读取本地 JSON 规则文件失败",
                                    Some(err.to_string()),
                                    ToastSeverity::Error,
                                );
                                let _ = self.sync_toasts();
                                let _ = self.document.context_mut().flush_reactive();
                            }
                        }
                        return self.redraw_with_viewport_sync();
                    }
                    let path_str = picked.to_string_lossy().into_owned();
                    let action = match purpose {
                        Some(FileDialogPurpose::StreamCacheDir) => {
                            AppAction::SetStreamCacheDir(path_str)
                        }
                        Some(FileDialogPurpose::PermanentLibraryDir) => {
                            AppAction::SetPermanentLibraryDir(path_str)
                        }
                        Some(FileDialogPurpose::ExternalSubtitle) => {
                            AppAction::AddExternalSubtitle(path_str)
                        }
                        Some(FileDialogPurpose::LocalDanmakuFile) => {
                            AppAction::ImportLocalDanmakuFile(path_str)
                        }
                        Some(FileDialogPurpose::CustomLibmpvDll) => {
                            AppAction::SetCustomLibmpvPath(Some(path_str))
                        }
                        Some(
                            FileDialogPurpose::LocalLibraryFolder
                            | FileDialogPurpose::LocalLibraryFile,
                        )
                        | None => AppAction::AddUserLibraryPath(path_str),
                        Some(FileDialogPurpose::SourceJsonFile) => unreachable!(),
                    };
                    if let Err(err) = self.apply_action(action) {
                        eprintln!("Anineko folder pick error: {err}");
                    }
                    return self.redraw_with_viewport_sync();
                }
            }
            _ => {}
        }
        RuntimeProgramUpdate::default()
    }

    pub(crate) fn tick_background_work(&mut self) -> bool {
        let mut needs_redraw = false;

        // 1. Check if background live Bangumi hydration completed.
        if let Some(rx) = &self.hydration_rx {
            match rx.try_recv() {
                Ok(payload) => {
                    self.hydration_rx = None;
                    self.app.bangumi_hydrating = false;
                    let empty_payload = payload.trending_subjects.is_empty()
                        && payload.top_ranked_subjects.is_empty()
                        && payload.calendar_subjects.is_empty();
                    let _ = self.app.apply_bangumi_hydration(payload);
                    if !empty_payload {
                        self.app.bangumi_hydration_error = None;
                    } else if self.app.services().is_live_runtime()
                        && self.app.catalog.subjects.is_empty()
                    {
                        self.app.bangumi_hydration_error =
                            Some("无法连接到 Bangumi 服务器或未返回推荐数据".to_owned());
                    }
                    self.mark_cached_page_dirty(CachedPageKey::Tracking);
                    self.mark_cached_page_dirty(CachedPageKey::Schedule);
                    self.mark_cached_page_dirty(CachedPageKey::Discover);
                    self.visible_textures_dirty = true;
                    let _ = self.remount_chrome();
                    let _ = self.activate_route_page();
                    let _ = self.document.context_mut().flush_reactive();
                    needs_redraw = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.hydration_rx = None;
                    self.app.bangumi_hydrating = false;
                    self.app.bangumi_hydration_error =
                        Some("Bangumi 数据初始化任务意外中止，请点击重试".to_owned());
                    self.mark_cached_page_dirty(CachedPageKey::Discover);
                    let _ = self.activate_route_page();
                    let _ = self.document.context_mut().flush_reactive();
                    needs_redraw = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        // 2. Poll live DownloadManager, MediaPlayer, async Discover, RSS Sources, Local Library,
        //    and Bangumi Account/Sync events with granular `TickChanges` so pure playback time
        //    ticks update in-place with ZERO page/chrome remounts.
        let prev_bangumi_dialog = self.app.bangumi_dialog_open;
        let prev_bangumi_snap = BangumiDialogSnapshot::capture(&self.app);
        let prev_merge_dialog = self.app.pending_local_bangumi_merge.is_some();
        let changes = self.app.tick_live_services_detailed();
        if changes.any() {
            let bangumi_dialog_changed =
                BangumiDialogSnapshot::capture(&self.app) != prev_bangumi_snap;
            let bangumi_dialog_toggled = self.app.bangumi_dialog_open != prev_bangumi_dialog;
            if bangumi_dialog_toggled {
                if self.app.bangumi_dialog_open {
                    self.bangumi_oauth_id_sig
                        .set(self.app.bangumi_oauth_client_id.clone());
                } else {
                    self.bangumi_token_sig.set(String::new());
                    self.bangumi_oauth_secret_sig.set(String::new());
                }
            }
            if self.app.bangumi_dialog_open && (bangumi_dialog_changed || bangumi_dialog_toggled) {
                let _ = self.remount_bangumi_dialog();
                needs_redraw = true;
            }
            if bangumi_dialog_toggled {
                let _ = self.sync_overlay(self.bangumi_dialog, self.app.bangumi_dialog_open);
                needs_redraw = true;
            }

            let merge_dialog_open = self.app.pending_local_bangumi_merge.is_some();
            if merge_dialog_open != prev_merge_dialog {
                if merge_dialog_open {
                    let _ = self.remount_merge_dialog();
                }
                let _ = self.sync_overlay(self.merge_dialog, merge_dialog_open);
                needs_redraw = true;
            }

            if changes.bangumi_changed {
                self.mark_cached_page_dirty(CachedPageKey::Tracking);
                self.mark_cached_page_dirty(CachedPageKey::Schedule);
                self.mark_cached_page_dirty(CachedPageKey::Discover);
                self.mark_cached_page_dirty(CachedPageKey::Library);
                self.mark_cached_page_dirty(CachedPageKey::Settings);
                self.visible_textures_dirty = true;
            }
            if changes.discover_changed {
                self.mark_cached_page_dirty(CachedPageKey::Discover);
                self.mark_cached_page_dirty(CachedPageKey::Schedule);
                self.visible_textures_dirty = true;
            }
            if changes.downloads_changed {
                self.mark_cached_page_dirty(CachedPageKey::Cache);
                self.mark_cached_page_dirty(CachedPageKey::Library);
            }
            if changes.library_changed {
                self.mark_cached_page_dirty(CachedPageKey::Library);
                self.mark_cached_page_dirty(CachedPageKey::Tracking);
                self.visible_textures_dirty = true;
            }
            if changes.sources_changed || changes.playback_structural {
                self.mark_cached_page_dirty(CachedPageKey::Settings);
            }
            if self.app.cover_retry_requested {
                self.app.cover_retry_requested = false;
                self.textures.clear_failed_cover_cooldowns();
                self.visible_textures_dirty = true;
            }
            if self.app.hydration_retry_requested {
                self.app.hydration_retry_requested = false;
                self.hydration_started = false;
                self.ensure_bangumi_hydration_started();
            }
            if changes.discover_changed && self.app.command_palette_open {
                let items = build_palette_items(&self.app, &self.app.command_query);
                let _ =
                    self.document
                        .context_mut()
                        .update_component(self.palette_entity, |pal, _| {
                            pal.items = items;
                        });
            }
            if changes.discover_changed && self.app.bangumi_bind_dialog_group.is_some() {
                let _ = self.remount_bangumi_bind_dialog();
                needs_redraw = true;
            }

            if changes.needs_chrome_remount() || bangumi_dialog_changed {
                let _ = self.remount_chrome();
                needs_redraw = true;
            }

            if changes.needs_page_remount(self.app.route) {
                let _ = self.activate_route_page();
                needs_redraw = true;
            } else if changes.playback_time_only
                && matches!(self.app.route, Route::Watch(_))
                && self.sync_watch_playback_in_place().unwrap_or(false)
            {
                needs_redraw = true;
            }

            self.drain_pending_external_urls();
            self.drain_pending_system_notifications();
            let _ = self.sync_toasts();
            self.sync_smtc(false);
            let _ = self.document.context_mut().flush_reactive();
        }

        // 3. Once initial Bangumi session/collection sync settles, warm up Discover hydration gently.
        if self.live_polling && !self.hydration_started && !self.app.has_pending_bangumi_activity()
        {
            self.ensure_bangumi_hydration_started();
        }

        // 4. Only redraw for covers when at least one newly decoded cover is actually ready to upload.
        if self.textures.has_ready_covers() {
            needs_redraw = true;
        }

        // 5. On Watch, redraw immediately when the background player has published a newer video frame.
        if matches!(self.app.route, Route::Watch(_))
            && let Some(slot) = self.app.video_frame_slot()
            && self.textures.has_new_video_frame(&slot)
        {
            needs_redraw = true;
        }

        needs_redraw
    }
    fn handle_ui_msg(&mut self, message: UiMsg) -> RuntimeProgramUpdate {
        match message {
            UiMsg::RemoveToast { id, entity } => {
                let _ = self
                    .document
                    .context_mut()
                    .remove_toast(self.toast_stack, entity);
                let _ = self.apply_action(AppAction::DismissToast(id));
                return RuntimeProgramUpdate::redraw_all();
            }
            UiMsg::Action(action) => {
                if let AppAction::SetWatchStageHovered(hovered) = action {
                    let now = Instant::now();
                    if self.app.is_special_watch_viewport() {
                        if hovered {
                            if self.reveal_watch_overlay(now) {
                                return self.redraw_with_viewport_sync();
                            }
                        } else if !self.watch_control_pointer_down && self.conceal_watch_overlay() {
                            return self.redraw_with_viewport_sync();
                        }
                        return RuntimeProgramUpdate::default();
                    }
                    if self.app.watch_stage_hovered == hovered {
                        return RuntimeProgramUpdate::default();
                    }
                }
                let is_min_to_tray = matches!(action, AppAction::ConfirmMinimizeToTray { .. });
                let is_confirm_exit = matches!(action, AppAction::ConfirmExitApp { .. });
                if let Err(err) = self.apply_action(action) {
                    eprintln!("Anineko UI update error: {err}");
                }
                if is_min_to_tray {
                    return RuntimeProgramUpdate {
                        window_commands: self.minimize_to_tray_commands(),
                        ..RuntimeProgramUpdate::redraw_all()
                    };
                }
                if is_confirm_exit {
                    self.persist_window_bounds_into_settings();
                    return RuntimeProgramUpdate::exit();
                }
            }
            UiMsg::ProcessSystemEvents => {
                if let Some(update) = self.process_system_events() {
                    return update;
                }
                return RuntimeProgramUpdate::default();
            }
            UiMsg::SyncWatchOverlay => {
                if self.sync_watch_overlay_visibility(Instant::now()) {
                    return self.redraw_with_viewport_sync();
                }
                return RuntimeProgramUpdate::default();
            }
            UiMsg::ToggleThemeQuick => {
                let next = match self.app.settings.theme {
                    ThemePreference::Light => ThemePreference::Dark,
                    ThemePreference::Dark | ThemePreference::System => ThemePreference::Light,
                };
                if let Err(err) = self.apply_action(AppAction::SetTheme(next)) {
                    eprintln!("Anineko theme switch error: {err}");
                }
            }
            UiMsg::PickLocalLibraryFolder => {
                self.file_dialog_req_id = self.file_dialog_req_id.saturating_add(1);
                let req_id = self.file_dialog_req_id;
                self.pending_file_dialogs
                    .insert(req_id, FileDialogPurpose::LocalLibraryFolder);
                let request = FileDialogRequest::new(req_id, FileDialogKind::PickFolder)
                    .title("选择本地番剧目录");
                return RuntimeProgramUpdate {
                    window_commands: vec![WindowCommand::OpenFileDialog {
                        id: WindowId::PRIMARY,
                        request,
                    }],
                    ..Default::default()
                };
            }
            UiMsg::PickLocalLibraryFile => {
                self.file_dialog_req_id = self.file_dialog_req_id.saturating_add(1);
                let req_id = self.file_dialog_req_id;
                self.pending_file_dialogs
                    .insert(req_id, FileDialogPurpose::LocalLibraryFile);
                let request = FileDialogRequest::new(req_id, FileDialogKind::OpenFile)
                    .title("选择本地动画视频文件")
                    .filters([FileFilter::new(
                        "视频文件",
                        ["mkv", "mp4", "webm", "avi", "mov", "m4v"],
                    )]);
                return RuntimeProgramUpdate {
                    window_commands: vec![WindowCommand::OpenFileDialog {
                        id: WindowId::PRIMARY,
                        request,
                    }],
                    ..Default::default()
                };
            }
            UiMsg::PickStreamCacheDir => {
                self.file_dialog_req_id = self.file_dialog_req_id.saturating_add(1);
                let req_id = self.file_dialog_req_id;
                self.pending_file_dialogs
                    .insert(req_id, FileDialogPurpose::StreamCacheDir);
                let mut request = FileDialogRequest::new(req_id, FileDialogKind::PickFolder)
                    .title("选择临时流缓存文件夹");
                let cur = Path::new(&self.app.settings.download.stream_cache_dir);
                if cur.is_dir() {
                    request = request.directory(cur);
                }
                return RuntimeProgramUpdate {
                    window_commands: vec![WindowCommand::OpenFileDialog {
                        id: WindowId::PRIMARY,
                        request,
                    }],
                    ..Default::default()
                };
            }
            UiMsg::PickPermanentLibraryDir => {
                self.file_dialog_req_id = self.file_dialog_req_id.saturating_add(1);
                let req_id = self.file_dialog_req_id;
                self.pending_file_dialogs
                    .insert(req_id, FileDialogPurpose::PermanentLibraryDir);
                let mut request = FileDialogRequest::new(req_id, FileDialogKind::PickFolder)
                    .title("选择永久媒体库根目录");
                let cur = Path::new(&self.app.settings.download.permanent_library_dir);
                if cur.is_dir() {
                    request = request.directory(cur);
                }
                return RuntimeProgramUpdate {
                    window_commands: vec![WindowCommand::OpenFileDialog {
                        id: WindowId::PRIMARY,
                        request,
                    }],
                    ..Default::default()
                };
            }
            UiMsg::PickSourceJsonFile => {
                self.file_dialog_req_id = self.file_dialog_req_id.saturating_add(1);
                let req_id = self.file_dialog_req_id;
                self.pending_file_dialogs
                    .insert(req_id, FileDialogPurpose::SourceJsonFile);
                let request = FileDialogRequest::new(req_id, FileDialogKind::OpenFile)
                    .title("选择数据源 JSON 文件")
                    .filters([FileFilter::new("JSON 配置文件", ["json"])]);
                return RuntimeProgramUpdate {
                    window_commands: vec![WindowCommand::OpenFileDialog {
                        id: WindowId::PRIMARY,
                        request,
                    }],
                    ..Default::default()
                };
            }
            UiMsg::PickExternalSubtitle => {
                self.file_dialog_req_id = self.file_dialog_req_id.saturating_add(1);
                let req_id = self.file_dialog_req_id;
                self.pending_file_dialogs
                    .insert(req_id, FileDialogPurpose::ExternalSubtitle);
                let request = FileDialogRequest::new(req_id, FileDialogKind::OpenFile)
                    .title("选择外挂字幕文件")
                    .filters([FileFilter::new(
                        "字幕文件 (ASS / SSA / SRT / VTT)",
                        ["ass", "ssa", "srt", "vtt"],
                    )]);
                return RuntimeProgramUpdate {
                    window_commands: vec![WindowCommand::OpenFileDialog {
                        id: WindowId::PRIMARY,
                        request,
                    }],
                    ..Default::default()
                };
            }
            UiMsg::PickLocalDanmakuFile => {
                self.file_dialog_req_id = self.file_dialog_req_id.saturating_add(1);
                let req_id = self.file_dialog_req_id;
                self.pending_file_dialogs
                    .insert(req_id, FileDialogPurpose::LocalDanmakuFile);
                let request = FileDialogRequest::new(req_id, FileDialogKind::OpenFile)
                    .title("导入本地弹幕文件")
                    .filters([FileFilter::new("弹幕文件 (XML / JSON)", ["xml", "json"])]);
                return RuntimeProgramUpdate {
                    window_commands: vec![WindowCommand::OpenFileDialog {
                        id: WindowId::PRIMARY,
                        request,
                    }],
                    ..Default::default()
                };
            }
            UiMsg::PickCustomLibmpvDll => {
                self.file_dialog_req_id = self.file_dialog_req_id.saturating_add(1);
                let req_id = self.file_dialog_req_id;
                self.pending_file_dialogs
                    .insert(req_id, FileDialogPurpose::CustomLibmpvDll);
                let request = FileDialogRequest::new(req_id, FileDialogKind::OpenFile)
                    .title("选择 libmpv-2.dll")
                    .filters([FileFilter::new("Windows 动态链接库", ["dll"])]);
                return RuntimeProgramUpdate {
                    window_commands: vec![WindowCommand::OpenFileDialog {
                        id: WindowId::PRIMARY,
                        request,
                    }],
                    ..Default::default()
                };
            }
            UiMsg::OpenLibmpvRuntimeDir => {
                let dir = anineko_app::managed_runtime_dir()
                    .unwrap_or_else(|| self.app.paths.data_dir.join("runtime"));
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.to_string_lossy().into_owned();
                if let Err(err) = open_local_path_in_explorer(&path) {
                    self.app
                        .push_toast("无法打开播放内核目录", Some(err), ToastSeverity::Error);
                    let _ = self.sync_toasts();
                    let _ = self.document.context_mut().flush_reactive();
                }
            }
            UiMsg::OpenLocalPath(path) => {
                if let Err(err) = open_local_path_in_explorer(&path) {
                    self.app
                        .push_toast("无法打开本地目录", Some(err), ToastSeverity::Error);
                    let _ = self.sync_toasts();
                    let _ = self.document.context_mut().flush_reactive();
                }
            }
            UiMsg::OpenExternalUrl(url) => {
                if let Err(err) = open_external_https_url(&url) {
                    self.app
                        .push_toast("无法打开外部链接", Some(err), ToastSeverity::Error);
                    let _ = self.sync_toasts();
                    let _ = self.document.context_mut().flush_reactive();
                }
            }
            UiMsg::CoversReady => {
                return if self.textures.has_ready_covers() {
                    RuntimeProgramUpdate::redraw_all()
                } else {
                    RuntimeProgramUpdate::default()
                };
            }
        }
        self.redraw_with_viewport_sync()
    }
}

impl RuntimeProgram for AninekoShell {
    type Message = UiMsg;
    type Error = FrameworkError;

    fn initialize(
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<(Self, Vec<Self::Message>), Self::Error> {
        if let nana_ui::SplashOutcome::Failed(err) = context.startup().status().splash {
            eprintln!("Anineko early splash fallback: {err}");
        }
        let paths = AppPaths::resolve();
        let loaded_settings = anineko_app::load_settings(&paths).unwrap_or_default();
        let services: Arc<dyn anineko_app::AppServiceHooks> =
            match LiveServiceHooks::start_default(paths.clone(), loaded_settings) {
                Ok(live) => live,
                Err(err) => {
                    eprintln!("Anineko live backend startup fallback: {err}");
                    Arc::new(NoopServiceHooks)
                }
            };
        let mut app = match AninekoApp::load_or_default(paths.clone(), Arc::clone(&services)) {
            Ok(app) => app,
            Err(err) => {
                eprintln!("Anineko settings load error (using defaults): {err}");
                AninekoApp::new(paths, services)
            }
        };
        // Start checking Bangumi credentials immediately before mounting frame 0 so the UI
        // optimistically renders cached state or the checking placeholder without flashing "未登录".
        app.request_bangumi_session_restore();
        let mut shell = Self::mount(app)?;
        let args: Vec<String> = std::env::args().collect();
        shell.start_minimized =
            crate::should_start_minimized(&args, shell.app.settings.start_minimized);
        let cover_ctx = context.clone();
        shell.textures.set_cover_wake_callback(Arc::new(move || {
            cover_ctx.dispatch(UiMsg::CoversReady);
        }));
        let ctx_dispatch = context.clone();
        shell.smtc = SmtcController::start(Arc::new(move |action| {
            ctx_dispatch.dispatch(UiMsg::Action(action));
        }));
        let tray_ctx = context.clone();
        shell.tray = SystemTrayHandle::spawn(Arc::new(move || {
            tray_ctx.dispatch(UiMsg::ProcessSystemEvents);
        }));
        let toast_ctx = context.clone();
        crate::notify::set_toast_wake_callback(Arc::new(move || {
            toast_ctx.dispatch(UiMsg::ProcessSystemEvents);
        }));
        shell.sync_smtc(true);
        shell.enable_live_polling();
        Ok((shell, Vec::new()))
    }

    fn with_document<R>(
        &self,
        id: WindowId,
        f: impl FnOnce(&RuntimeDocument) -> R,
    ) -> Result<Option<R>, nana_ui::DocumentAccessError> {
        Ok((id == WindowId::PRIMARY).then(|| f(&self.document)))
    }

    fn with_document_mut<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut RuntimeDocument) -> R,
    ) -> Result<Option<R>, nana_ui::DocumentAccessError> {
        Ok((id == WindowId::PRIMARY).then(|| f(&mut self.document)))
    }

    fn update(
        &mut self,
        message: Self::Message,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.handle_ui_msg(message)
    }

    fn input_event(
        &mut self,
        id: WindowId,
        input: RoutedInput<'_>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        self.handle_routed_input(id, input, Instant::now())
    }

    fn window_event(
        &mut self,
        event: WindowEvent,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.handle_window_event(event)
    }

    fn host_textures(&self, id: WindowId) -> Option<HostTextureRegistry> {
        (id == WindowId::PRIMARY).then(|| self.textures.registry())
    }

    fn prepare_window_frame(
        &mut self,
        id: WindowId,
        context: &RuntimeProgramContext<Self::Message>,
    ) {
        if id == WindowId::PRIMARY {
            self.sync_textures(context.gpu());
            if self.textures.has_ready_covers() {
                context.dispatch(UiMsg::CoversReady);
            }
        }
    }

    fn rebuild_gpu(&mut self, _context: &RuntimeProgramContext<Self::Message>) {
        self.textures.reset_for_device_loss();
        self.visible_textures_dirty = true;
    }

    fn next_wakeup(&self) -> Option<Instant> {
        let mut earliest = self.live_polling.then_some(self.next_service_tick);
        if let Some(overlay_wakeup) = self.watch_playback_handle.and_then(|handle| {
            self.document
                .context()
                .overlay_wakeup(handle.transport)
                .ok()
                .flatten()
        }) {
            earliest = Some(match earliest {
                Some(cur) => cur.min(overlay_wakeup),
                None => overlay_wakeup,
            });
        }
        earliest
    }

    fn wake(
        &mut self,
        now: Instant,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        if let Some(sys_update) = self.process_system_events() {
            return sys_update;
        }
        let mut needs_redraw = self.tick_watch_overlay_timers(now);

        if self.live_polling {
            let cadence = self.compute_wake_cadence();
            self.next_service_tick = now + cadence;
            if self.tick_background_work() {
                needs_redraw = true;
            }
            // Recompute cadence in case playback/background work state transitioned on this tick.
            self.next_service_tick = now + self.compute_wake_cadence();
        }

        if needs_redraw {
            RuntimeProgramUpdate::redraw_all()
        } else {
            RuntimeProgramUpdate::default()
        }
    }

    fn gpu_backend_policy() -> GpuBackendPolicy {
        // On Windows, narrows GPU adapter selection to DX12 (aligning with the DX12
        // video pipeline and avoiding NVIDIA Vulkan swapchain/DWM drag stalls), while
        // still falling back cleanly if no DX12 adapter is available.
        GpuBackendPolicy::CompositionCapable
    }

    fn continuous_presentation(&self, id: WindowId) -> bool {
        // Keeps DX12 swapchain maximum frame latency steadily at 2 while leaving
        // `frame_demand` OnDemand (zero idle wakeups). This avoids swapchain
        // reconfiguration on WM_ENTERSIZEMOVE / WM_EXITSIZEMOVE when dragging the
        // window and prevents DXGI latency-1 waitable stalls during video playback.
        id == WindowId::PRIMARY
    }

    fn theme(&self) -> Arc<CompiledTheme> {
        Arc::clone(&self.compiled_theme)
    }

    fn theme_mode(&self) -> ThemeAppearance {
        resolve_theme(self.app.settings.theme)
    }

    fn window_background(&self) -> Option<nana_ui::SemanticColor> {
        Some(theme::palette(self.theme_mode()).background)
    }

    fn startup_window_material_mode() -> MaterialEffect {
        MaterialEffect::Mica
    }

    fn window_material_mode(&self) -> MaterialEffect {
        match self.app.settings.window_material {
            WindowMaterialPreference::Mica => MaterialEffect::Mica,
            WindowMaterialPreference::Acrylic => MaterialEffect::Acrylic,
            WindowMaterialPreference::Solid => MaterialEffect::Solid,
        }
    }
}

fn apply_workspace_frame_style(stack: Stack, framed: bool) -> Stack {
    let mut style = stack.node_style();
    style.clear_corners();
    style.background = Some(SemanticColorRole::Background);
    style.border = None;
    let l = Arc::make_mut(&mut style.layout);
    l.paint_colors.background = None;
    l.overflow_x = if framed {
        OverflowSpec::Hidden
    } else {
        OverflowSpec::Visible
    };
    l.overflow_y = if framed {
        OverflowSpec::Hidden
    } else {
        OverflowSpec::Visible
    };
    l.border_width = None;
    l.theme.border_width = None;
    l.theme.border_top_width = None;
    l.theme.border_left_width = None;
    l.border_sides = Default::default();
    stack.style(style)
}

/// Top-left floating title bar slot:
/// - Primary routes: completely clean (zero logo/search noise over Heroes).
/// - Detail / Watch views: compact translucent `← 返回` + active anime title.
fn build_top_leading(app: &AninekoApp) -> view::AnyView {
    let over_media = is_hero_over_media_route(app);
    let make_nav_btn = |icon: nana_ui::Icon, tip: &'static str, disabled: bool| {
        let mut btn = IconButton::new(icon, tip)
            .kind(ButtonKind::Ghost)
            .size(ControlSize::Small);
        btn.icon_size = Some(15.0);
        btn.disabled = disabled;
        if over_media {
            btn = btn.colors_from_style();
            btn.style.foreground = Some(if disabled {
                SemanticColorRole::Muted
            } else {
                SemanticColorRole::OnMedia
            });
            btn.style.interaction.hovered.foreground = Some(SemanticColorRole::OnMedia);
            btn.style.interaction.hovered.background_mix = Some(
                nana_ui::theme::SemanticColorMix::alpha(SemanticColorRole::OnMedia, 0.16),
            );
            let l = Arc::make_mut(&mut btn.style.layout);
            apply_media_scrim_style(l, 0.42, 0.12);
        }
        btn
    };

    let back_btn = make_nav_btn(BACK_ICON, "后退 (Alt+Left)", !app.can_go_back());
    let fwd_btn = make_nav_btn(FORWARD_ICON, "前进 (Alt+Right)", !app.can_go_forward());

    let nav_history_row =
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs).with_layout(|l| {
            l.align_items = AlignSpec::Center;
        }))
        .children((
            view::widget(back_btn).on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::GoBack)),
            view::widget(fwd_btn)
                .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::GoForward)),
        ));

    if matches!(app.route, Route::Watch(_) | Route::Detail(_)) {
        let subject = if matches!(app.route, Route::Watch(_)) {
            app.active_watch_subject_opt()
        } else {
            Some(app.active_detail_subject())
        };
        let fallback = if matches!(app.route, Route::Watch(_)) {
            "观看"
        } else {
            "作品详情"
        };
        let title = subject
            .map(|s| s.display_title().to_owned())
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| fallback.to_owned());
        let back_btn = media_secondary_button("返回", ControlSize::Small).icon(BACK_ICON);

        let mut title_text = on_media_text(title, TypeRole::Body, TextWeight::Semibold, Some(1));
        {
            let l = Arc::make_mut(&mut title_text.style.layout);
            l.max_width = Some(LengthSpec::Px(280.0));
            l.white_space = WhiteSpaceSpec::Nowrap;
        }

        return view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Sm)
                .padding_step(SpacingStep::Xs, SpacingStep::Xxs)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                }),
        )
        .children((
            view::widget(back_btn).on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::GoBack);
            }),
            view::widget(title_text),
        ))
        .into_any();
    }

    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .padding_step(SpacingStep::Xs, SpacingStep::Xxs)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
            }),
    )
    .children((nav_history_row,))
    .into_any()
}

/// Opens a directory in the OS file manager, or reveals a specific file when `raw_path` is a file.
fn open_local_path_in_explorer(raw_path: &str) -> Result<(), String> {
    let trimmed = raw_path.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return Err("路径为空".into());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("路径包含非法控制字符".into());
    }
    let path = Path::new(trimmed);
    let target = if path.is_file() {
        (true, path.to_path_buf())
    } else if path.is_dir() {
        (false, path.to_path_buf())
    } else if let Some(parent) = path.parent().filter(|p| p.is_dir()) {
        (false, parent.to_path_buf())
    } else {
        return Err(format!("目标路径不存在：{trimmed}"));
    };

    #[cfg(windows)]
    {
        if target.0 {
            use std::os::windows::process::CommandExt;
            let sanitized = target.1.to_string_lossy().replace('"', "");
            std::process::Command::new("explorer.exe")
                .raw_arg(format!("/select,\"{sanitized}\""))
                .spawn()
                .map_err(|e| format!("无法启动资源管理器：{e}"))?;
            return Ok(());
        }
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{PCWSTR, w};

        let wide: Vec<u16> = OsStr::new(target.1.as_os_str())
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is NUL-terminated UTF-16 and lives across the synchronous ShellExecuteW call.
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if (result.0 as isize) <= 32 {
            return Err(format!("ShellExecuteW 返回错误码 {}", result.0 as isize));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        Err("当前平台暂不支持打开本地文件夹".into())
    }
}

/// Strictly validates an HTTPS URL and launches it in the OS default browser.
fn open_external_https_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") {
        return Err("仅允许打开安全的 https:// 链接".into());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("链接包含非法控制字符".into());
    }
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{PCWSTR, w};

        let wide: Vec<u16> = OsStr::new(trimmed)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is NUL-terminated UTF-16 and lives across the synchronous ShellExecuteW call.
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if (result.0 as isize) <= 32 {
            return Err(format!("ShellExecuteW 返回错误码 {}", result.0 as isize));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(format!("当前平台不支持直接打开浏览器：{trimmed}"))
    }
}

fn build_palette_items(app: &AninekoApp, query: &str) -> Vec<CommandPaletteItem> {
    app.search_commands(query)
        .into_iter()
        .map(|entry| {
            let mut item = CommandPaletteItem::new(
                entry.id,
                format!("{}  —  {}", entry.title, entry.subtitle),
            )
            .category(entry.category);
            if let Some(sc) = entry.shortcut {
                item = item.shortcut(sc);
            }
            item
        })
        .collect()
}

struct VisibleTexturesPlan<'a> {
    posters: Vec<&'a BangumiSubject>,
    backdrops: Vec<&'a BangumiSubject>,
}

/// Collects viewport-scoped posters and backdrops separately so poster walls do not synthesize
/// 16:9 backdrops or query AniList banners, and Schedule only loads the 7 day-column headers.
fn collect_visible_texture_plan(app: &AninekoApp) -> VisibleTexturesPlan<'_> {
    fn extend_unique<'a>(
        seen: &mut HashSet<u64>,
        out: &mut Vec<&'a BangumiSubject>,
        items: impl IntoIterator<Item = &'a BangumiSubject>,
        limit: usize,
    ) {
        for s in items.into_iter().take(limit) {
            if seen.insert(s.id) {
                out.push(s);
            }
        }
    }

    let mut posters = Vec::new();
    let mut backdrops = Vec::new();
    let mut seen_posters = HashSet::new();
    let mut seen_backdrops = HashSet::new();

    match app.route {
        Route::Tracking => {
            for sec in &app.settings.home_sections {
                if !sec.visible {
                    continue;
                }
                match sec.kind {
                    HomeSectionKind::Hero => {
                        extend_unique(
                            &mut seen_backdrops,
                            &mut backdrops,
                            app.home_hero_subjects(),
                            5,
                        );
                    }
                    HomeSectionKind::ContinueWatching => {
                        let cw = app
                            .continue_watching_items()
                            .into_iter()
                            .filter_map(|item| app.subject(item.subject_id));
                        extend_unique(&mut seen_backdrops, &mut backdrops, cw, 8);
                    }
                    HomeSectionKind::TrackingGrid => {
                        extend_unique(
                            &mut seen_posters,
                            &mut posters,
                            app.subjects_in_collection(app.selected_collection_tab),
                            app.tracking_visible_limit,
                        );
                    }
                    HomeSectionKind::TodaySchedule => {
                        let today = app
                            .schedule_for_day(AninekoApp::today_air_day())
                            .iter()
                            .filter_map(|entry| app.subject(entry.subject_id));
                        extend_unique(&mut seen_posters, &mut posters, today, 12);
                    }
                    HomeSectionKind::LocalLibraryQuick => {
                        let local = app
                            .filtered_local_library_groups()
                            .into_iter()
                            .filter_map(|g| g.subject_id.and_then(|sid| app.subject(sid)));
                        extend_unique(&mut seen_posters, &mut posters, local, 12);
                    }
                }
            }
        }
        Route::Schedule => {
            if app.schedule_view_mode == ScheduleViewMode::DailyGrid {
                let day_subjects = app
                    .schedule_for_day(app.schedule_selected_day)
                    .iter()
                    .filter_map(|entry| app.subject(entry.subject_id))
                    .filter(|sub| {
                        !app.schedule_watching_only
                            || sub.collection == Some(CollectionStatus::Watching)
                    });
                extend_unique(&mut seen_posters, &mut posters, day_subjects, usize::MAX);
            }
        }
        Route::Discover => match app.discover_tab {
            DiscoverTab::Featured => {
                let mut seasonal =
                    app.seasonal_subjects(app.discover_season_year, app.discover_quarter);
                let trending = app.trending_subjects();
                if seasonal.is_empty() {
                    seasonal = trending.clone();
                }
                extend_unique(
                    &mut seen_backdrops,
                    &mut backdrops,
                    seasonal.iter().copied(),
                    5,
                );
                extend_unique(&mut seen_posters, &mut posters, seasonal.iter().copied(), 8);
                extend_unique(&mut seen_posters, &mut posters, trending.iter().copied(), 8);

                let (_, _, recs) = app.same_type_recommendations_detailed();
                extend_unique(&mut seen_posters, &mut posters, recs, 8);

                let mut genre_items = app.featured_genre_subjects();
                if genre_items.is_empty() {
                    genre_items = trending;
                }
                extend_unique(&mut seen_posters, &mut posters, genre_items, 8);

                extend_unique(
                    &mut seen_posters,
                    &mut posters,
                    app.top_ranked_subjects(),
                    8,
                );
            }
            DiscoverTab::Seasonal => {
                let seasonal =
                    app.seasonal_subjects(app.discover_season_year, app.discover_quarter);
                extend_unique(&mut seen_posters, &mut posters, seasonal, usize::MAX);
            }
            DiscoverTab::Index => {
                extend_unique(
                    &mut seen_posters,
                    &mut posters,
                    app.filtered_index_subjects(),
                    usize::MAX,
                );
            }
        },
        Route::Detail(_) => {
            let sub = app.active_detail_subject();
            posters.push(sub);
            backdrops.push(sub);
        }
        Route::Watch(_) => {
            if let Some(sub) = app.active_watch_subject_opt() {
                posters.push(sub);
            }
        }
        Route::Library => {
            let local = app
                .filtered_local_library_groups()
                .into_iter()
                .filter_map(|g| g.subject_id.and_then(|sid| app.subject(sid)));
            extend_unique(&mut seen_posters, &mut posters, local, usize::MAX);
        }
        Route::Cache | Route::Settings => {}
    }

    VisibleTexturesPlan { posters, backdrops }
}

#[cfg(test)]
/// Collects only the Bangumi subjects whose posters are actually rendered by the active route/tab
/// so cover downloads and GPU uploads stay viewport-scoped instead of downloading the whole catalog.
fn collect_visible_subjects(app: &AninekoApp) -> Vec<&BangumiSubject> {
    let plan = collect_visible_texture_plan(app);
    let mut seen = HashSet::with_capacity(plan.posters.len() + plan.backdrops.len());
    let mut out = Vec::with_capacity(plan.posters.len() + plan.backdrops.len());
    for s in plan.backdrops.into_iter().chain(plan.posters) {
        if seen.insert(s.id) {
            out.push(s);
        }
    }
    out
}

pub(crate) fn resolve_theme(pref: ThemePreference) -> ThemeAppearance {
    match pref {
        ThemePreference::Light => ThemeAppearance::Light,
        ThemePreference::Dark => ThemeAppearance::Dark,
        ThemePreference::System => {
            #[cfg(windows)]
            {
                use winreg::RegKey;
                use winreg::enums::HKEY_CURRENT_USER;
                let hkcu = RegKey::predef(HKEY_CURRENT_USER);
                if let Ok(key) = hkcu
                    .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
                    && let Ok(val) = key.get_value::<u32, _>("AppsUseLightTheme")
                {
                    return if val == 0 {
                        ThemeAppearance::Dark
                    } else {
                        ThemeAppearance::Light
                    };
                }
            }
            ThemeAppearance::Dark
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui::runtime::RadiusTier;
    use nana_ui_platform::{InputPayload, KeyState, PointerPhase};

    #[test]
    fn primary_close_requested_exits_runtime() {
        let mut app = AninekoApp::default();
        app.catalog.downloads.clear();
        app.playback.state = PlaybackState::Idle;
        let mut shell = AninekoShell::mount(app).expect("mount shell");
        let update = shell.handle_window_event(WindowEvent::CloseRequested {
            id: WindowId::PRIMARY,
        });
        assert_eq!(update, RuntimeProgramUpdate::exit());
    }

    #[test]
    fn secondary_close_requested_closes_that_window() {
        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        let secondary = WindowId(2);
        let update = shell.handle_window_event(WindowEvent::CloseRequested { id: secondary });
        assert!(!update.exit);
        assert_eq!(
            update.window_commands,
            vec![WindowCommand::Close(secondary)]
        );
    }

    #[test]
    fn sync_overlay_dismiss_ignores_inactive_overlay() {
        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        shell
            .apply_action(AppAction::OpenAddLibraryDialog)
            .expect("open add library dialog");

        let active = |shell: &AninekoShell| {
            shell
                .document
                .context()
                .world()
                .overlay_host(shell.overlay_host.stable_id())
                .and_then(|state| state.active)
        };
        assert_eq!(active(&shell), Some(shell.add_lib_dialog.stable_id()));

        shell
            .sync_overlay(shell.new_dl_dialog, false)
            .expect("dismiss inactive overlay should be a no-op");
        assert_eq!(active(&shell), Some(shell.add_lib_dialog.stable_id()));
    }

    #[test]
    fn bangumi_dialog_snapshot_ignores_text_typing_and_detects_state_changes() {
        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        shell
            .apply_action(AppAction::OpenBangumiAccountDialog)
            .expect("open bangumi dialog");
        let snap_open = BangumiDialogSnapshot::capture(&shell.app);

        // Typing into the token input must not change the dialog structural snapshot.
        shell
            .apply_action(AppAction::SetBangumiTokenInput("typing-in-progress".into()))
            .expect("type token");
        assert_eq!(BangumiDialogSnapshot::capture(&shell.app), snap_open);

        // Switching auth method or triggering an error changes the snapshot.
        shell
            .apply_action(AppAction::SetBangumiAuthMethod(BangumiAuthMethod::OAuth2))
            .expect("switch to oauth2");
        assert_ne!(BangumiDialogSnapshot::capture(&shell.app), snap_open);

        // Closing clears in-memory secrets and dismisses overlay.
        shell
            .apply_action(AppAction::CloseBangumiAccountDialog)
            .expect("close bangumi dialog");
        assert!(!shell.app.bangumi_dialog_open);
        assert!(shell.app.bangumi_token_input.is_empty());
        assert!(shell.app.bangumi_oauth_client_secret.is_empty());
    }

    #[test]
    fn watch_playback_updates_in_place_without_remounting_page() {
        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        let first_sid = shell.app.catalog.subjects[0].id;
        shell
            .apply_action(AppAction::Navigate(Route::Watch(first_sid)))
            .expect("navigate to watch");

        let bar_entity = shell
            .watch_playback_handle
            .expect("WatchPlaybackHandle in Normal watch mode")
            .transport;
        let remounts_before = shell.page_remount_count;

        // Seeking, volume, mute, and in-place playback ticks must NOT remount the Watch page.
        shell
            .apply_action(AppAction::SeekPlayback(125.5))
            .expect("seek playback");
        shell
            .apply_action(AppAction::SetVolume(0.45))
            .expect("set volume");
        shell
            .apply_action(AppAction::ToggleMute)
            .expect("toggle mute");
        shell.app.playback.position_secs = 142.0;
        shell.app.playback.duration_secs = 1440.0;
        shell.app.playback.state = PlaybackState::Playing;
        assert!(shell.sync_watch_playback_in_place().expect("in-place sync"));

        assert_eq!(
            shell.page_remount_count, remounts_before,
            "playback time/seek/volume updates must NEVER remount the Watch page"
        );
        let mut observed = None;
        shell
            .document
            .context_mut()
            .update_component(bar_entity, |bar, _| {
                observed = Some((
                    bar.playing,
                    bar.position,
                    bar.duration,
                    bar.volume,
                    bar.muted,
                ));
            })
            .expect("read mounted MediaTransportBar");
        let (playing, pos, dur, vol, muted) = observed.expect("bar state");
        assert!(playing);
        assert!((pos - 142.0).abs() < 1e-6);
        assert!((dur - 1440.0).abs() < 1e-6);
        assert!((vol - 45.0).abs() < 1e-4);
        assert!(muted);
    }

    #[test]
    fn watch_pip_unhovered_updates_edge_progress_in_place_without_remounting() {
        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        let first_sid = shell.app.catalog.subjects[0].id;
        shell
            .apply_action(AppAction::Navigate(Route::Watch(first_sid)))
            .expect("navigate to watch");
        shell
            .apply_action(AppAction::SetWatchViewportMode(WatchViewportMode::Pip))
            .expect("enter PiP");
        if shell.app.playback.state != PlaybackState::Playing {
            shell
                .apply_action(AppAction::TogglePlayback)
                .expect("start playing");
        }
        shell
            .apply_action(AppAction::SetWatchStageHovered(false))
            .expect("unhover PiP");

        let handle = shell
            .watch_playback_handle
            .expect("WatchPlaybackHandle in PiP watch mode");
        let fill_entity = handle
            .pip_edge_progress
            .expect("pip_edge_progress handle in PiP mode");
        let remounts_before = shell.page_remount_count;

        shell.app.playback.duration_secs = 200.0;
        shell.app.playback.position_secs = 50.0;
        assert!(
            shell
                .sync_watch_playback_in_place()
                .expect("in-place PiP edge sync")
        );
        // Hovering and unhovering in PiP must also update in-place without remounting!
        shell
            .apply_action(AppAction::SetWatchStageHovered(true))
            .expect("hover PiP");
        shell
            .apply_action(AppAction::SetWatchStageHovered(false))
            .expect("unhover PiP");
        assert_eq!(shell.page_remount_count, remounts_before);

        let mut width = None;
        shell
            .document
            .context_mut()
            .update_component(fill_entity, |stack, _| {
                width = stack.layout_mut().width;
            })
            .expect("read PiP edge progress Stack");
        assert_eq!(width, Some(LengthSpec::Percent(25.0)));
    }

    #[test]
    fn adaptive_wake_cadence_scales_between_playing_active_and_idle() {
        let mut app = AninekoApp::default();
        app.catalog.downloads.clear();
        let mut shell = AninekoShell::mount(app).expect("mount shell");

        // Idle on Tracking with no downloads / pending queries -> 1500ms.
        assert_eq!(shell.compute_wake_cadence(), WAKE_CADENCE_IDLE);

        // Watch + Playing -> 33ms (~30 FPS).
        let first_sid = shell.app.catalog.subjects[0].id;
        shell
            .apply_action(AppAction::Navigate(Route::Watch(first_sid)))
            .expect("navigate to watch");
        shell.app.playback.state = PlaybackState::Playing;
        assert_eq!(shell.compute_wake_cadence(), WAKE_CADENCE_WATCH_PLAYING);

        // Watch + Paused with no background work -> 1500ms.
        shell.app.playback.state = PlaybackState::Paused;
        assert_eq!(shell.compute_wake_cadence(), WAKE_CADENCE_IDLE);

        // Active background work (e.g. Bangumi sync busy) -> 250ms.
        shell.app.bangumi_sync_busy = true;
        assert_eq!(shell.compute_wake_cadence(), WAKE_CADENCE_ACTIVE_WORK);
    }

    #[test]
    fn visible_subjects_is_viewport_scoped_per_route() {
        let mut app = AninekoApp::default();
        app.settings.bangumi.connected = false;
        app.route = Route::Tracking;
        // When TrackingGrid is disconnected and no items have local/collection status, 0 posters are pulled.
        app.settings.home_sections = vec![anineko_core::HomeSectionConfig::new(
            HomeSectionKind::TrackingGrid,
            true,
        )];
        let saved_cols: Vec<_> = app
            .catalog
            .subjects
            .iter()
            .map(|s| (s.id, s.collection))
            .collect();
        for s in &mut app.catalog.subjects {
            s.collection = None;
        }
        assert!(
            collect_visible_subjects(&app).is_empty(),
            "empty TrackingGrid renders 0 posters"
        );
        for (sid, col) in saved_cols {
            if let Some(s) = app.catalog.subjects.iter_mut().find(|x| x.id == sid) {
                s.collection = col;
            }
        }

        // Even with all home sections enabled, Tracking stays viewport-scoped.
        app.settings.home_sections = anineko_core::default_home_sections();
        assert!(collect_visible_subjects(&app).len() <= 24);

        app.route = Route::Cache;
        assert!(collect_visible_subjects(&app).is_empty());

        app.route = Route::Settings;
        assert!(collect_visible_subjects(&app).is_empty());

        let first_sid = app.catalog.subjects[0].id;
        app.dispatch(AppAction::OpenAnimeDetail(first_sid));
        let detail_vis = collect_visible_subjects(&app);
        assert_eq!(detail_vis.len(), 1);
        assert_eq!(detail_vis[0].id, first_sid);

        app.dispatch(AppAction::Navigate(Route::Watch(first_sid)));
        let watch_vis = collect_visible_subjects(&app);
        assert_eq!(watch_vis.len(), 1);
        assert_eq!(watch_vis[0].id, first_sid);

        app.dispatch(AppAction::Navigate(Route::Discover));
        app.discover_tab = DiscoverTab::Featured;
        let feat_vis = collect_visible_subjects(&app);
        assert!(feat_vis.len() <= 30);
    }

    #[test]
    fn overlay_hit_buttons_do_not_cover_covers_or_active_sidebar_with_opaque_hover() {
        let mut app = AninekoApp::default();
        app.settings.bangumi.connected = true;
        // Expand sidebar first to verify official NanaUI SidebarRow nodes in labeled mode.
        app.settings.sidebar_expanded = true;
        let mut shell = AninekoShell::mount(app).expect("mount shell");

        let is_button_kind = |kind: &nana_ui::runtime::NodeKind| matches!(kind, nana_ui::runtime::NodeKind::Element { tag } if tag == "button");

        // 1. Sidebar uses official NanaUI SidebarRow (no overlay hit button covering active rows).
        {
            let world = shell.document.context().world();
            let nodes = world.extract_document(shell.document.document());
            let mut sidebar_rows = 0usize;
            for node in &nodes {
                if matches!(&*node.kind, nana_ui::runtime::NodeKind::Element { tag } if tag == "sidebar-row")
                {
                    sidebar_rows += 1;
                } else if is_button_kind(&node.kind)
                    && let Some(style) = world.node_style(node.id)
                    && style.layout.position == PositionSpec::Absolute
                    && let Some(pid) = node.parent
                    && matches!(
                        world.node(pid).map(|n| n.kind),
                        Some(nana_ui::runtime::NodeKind::Element { tag }) if tag == "sidebar-row"
                    )
                {
                    panic!("SidebarRow must not mount an absolute overlay hit button");
                }
            }
            assert!(
                sidebar_rows >= 5,
                "expected 5 SidebarRow nodes in left navigation, got {sidebar_rows}"
            );
        }

        // 2. Poster cover & title hit buttons (Tracking when populated, and Discover).
        let check_posters = |shell: &AninekoShell, label: &str| {
            let world = shell.document.context().world();
            let nodes = world.extract_document(shell.document.document());
            let mut poster_hits = 0usize;
            let mut title_hits = 0usize;
            for node in &nodes {
                if !is_button_kind(&node.kind) {
                    continue;
                }
                let Some(style) = world.node_style(node.id) else {
                    continue;
                };
                if style.layout.position != PositionSpec::Absolute {
                    continue;
                }
                match style.radius {
                    Some(RadiusTier::Lg) => {
                        poster_hits += 1;
                        assert!(
                            style.interaction.hovered.background.is_none(),
                            "{label}: poster_hit must not paint solid hovered.background"
                        );
                        assert!(
                            style.interaction.hovered.background_mix.is_none(),
                            "{label}: poster_hit must not paint blue hover mask"
                        );
                        assert!(style.interaction.pressed.background.is_none());
                        assert!(style.interaction.pressed.background_mix.is_none());
                        assert!(style.interaction.focused.background.is_none());
                        assert!(
                            style.interaction.hovered.border_mix.is_some(),
                            "{label}: poster_hit must show Fluent rim border on hover"
                        );
                    }
                    Some(RadiusTier::Sm) => {
                        // Exclude sidebar rows (height 36px on parent)
                        if let Some(pid) = node.parent
                            && let Some(pstyle) = world.node_style(pid)
                            && pstyle.layout.height == Some(LengthSpec::Px(36.0))
                        {
                            continue;
                        }
                        title_hits += 1;
                        assert!(
                            style.interaction.hovered.background.is_none(),
                            "{label}: title_hit must not paint solid hovered.background"
                        );
                        assert!(style.interaction.hovered.background_mix.is_none());
                        assert!(style.interaction.pressed.background.is_none());
                        assert!(style.interaction.pressed.background_mix.is_none());
                        assert!(style.interaction.focused.background.is_none());
                    }
                    _ => {}
                }
            }
            assert!(poster_hits > 0, "{label}: expected at least one poster_hit");
            assert!(title_hits > 0, "{label}: expected at least one title_hit");
        };

        if !collect_visible_subjects(&shell.app).is_empty() {
            check_posters(&shell, "Tracking");
        }
        shell
            .apply_action(AppAction::Navigate(Route::Discover))
            .expect("navigate to discover");
        check_posters(&shell, "Discover");

        // 3. Episode rows in Detail list view and Watch Episodes overlay use NanaUI `ListItem`.
        let first_sid = shell.app.catalog.subjects[0].id;
        shell
            .apply_action(AppAction::OpenAnimeDetail(first_sid))
            .expect("open anime detail");
        shell
            .apply_action(AppAction::SetDetailEpisodeMode(
                anineko_app::DetailEpisodeMode::List,
            ))
            .expect("switch detail episode mode to list");
        let detail_list_items = {
            let world = shell.document.context().world();
            world
                .extract_document(shell.document.document())
                .into_iter()
                .filter(|node| {
                    matches!(&*node.kind, nana_ui::runtime::NodeKind::Element { tag } if tag == "list-item")
                })
                .count()
        };
        assert!(
            detail_list_items > 0,
            "Detail list view: expected NanaUI ListItem episode rows"
        );

        shell
            .apply_action(AppAction::Navigate(Route::Watch(first_sid)))
            .expect("navigate to watch");
        shell
            .apply_action(AppAction::ToggleWatchOverlayPanel(
                WatchOverlayPanel::Episodes,
            ))
            .expect("open Watch Episodes overlay");
        let world = shell.document.context().world();
        let nodes = world.extract_document(shell.document.document());
        let episode_list_items = nodes
            .iter()
            .filter(|node| {
                matches!(&*node.kind, nana_ui::runtime::NodeKind::Element { tag } if tag == "list-item")
            })
            .count();
        assert!(
            episode_list_items > 0,
            "Watch Episodes overlay: expected NanaUI ListItem episode rows"
        );
    }

    #[test]
    fn window_presentation_policy_wires_mica_acrylic_and_solid_materials() {
        assert_eq!(
            AninekoShell::gpu_backend_policy(),
            GpuBackendPolicy::CompositionCapable
        );
        assert_eq!(
            AninekoShell::startup_window_material_mode(),
            MaterialEffect::Mica
        );

        let mut mica_app = AninekoApp::default();
        mica_app.settings.window_material = anineko_core::WindowMaterialPreference::Mica;
        let mica_shell = AninekoShell::mount(mica_app).expect("mount shell with mica pref");
        assert_eq!(mica_shell.window_material_mode(), MaterialEffect::Mica);
        assert_eq!(
            mica_shell.startup_takeover(),
            nana_ui::StartupTakeover::Immediate
        );
        assert!(mica_shell.continuous_presentation(WindowId::PRIMARY));
        assert!(!mica_shell.continuous_presentation(WindowId(2)));

        let mut acrylic_app = AninekoApp::default();
        acrylic_app.settings.window_material = anineko_core::WindowMaterialPreference::Acrylic;
        let mut acrylic_shell =
            AninekoShell::mount(acrylic_app).expect("mount shell with acrylic pref");
        assert_eq!(
            acrylic_shell.window_material_mode(),
            MaterialEffect::Acrylic
        );

        let mut solid_app = AninekoApp::default();
        solid_app.settings.window_material = anineko_core::WindowMaterialPreference::Solid;
        let solid_shell = AninekoShell::mount(solid_app).expect("mount shell with solid pref");
        assert_eq!(solid_shell.window_material_mode(), MaterialEffect::Solid);

        let moved = acrylic_shell.handle_window_event(WindowEvent::Moved {
            id: WindowId::PRIMARY,
            geometry: WindowGeometry::default(),
        });
        assert_eq!(moved, RuntimeProgramUpdate::default());
    }

    #[test]
    fn startup_session_check_renders_placeholder_then_opens_login_dialog_on_missing_session() {
        use anineko_app::{AppServiceHooks, BangumiAsyncEvent, TrackingViewMode};
        use std::sync::Mutex;

        struct StartupRestoreStub {
            events: Mutex<Vec<BangumiAsyncEvent>>,
        }

        impl AppServiceHooks for StartupRestoreStub {
            fn is_live_bangumi_service(&self) -> bool {
                true
            }
            fn request_restore_bangumi_session(&self) -> bool {
                true
            }
            fn poll_bangumi_events(&self) -> Vec<BangumiAsyncEvent> {
                std::mem::take(&mut *self.events.lock().unwrap())
            }
        }

        let stub = Arc::new(StartupRestoreStub {
            events: Mutex::new(Vec::new()),
        });
        let temp_root =
            std::env::temp_dir().join(format!("anineko-shell-restore-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp_root);
        let paths = AppPaths::from_root(temp_root);
        let mut app = AninekoApp::new(paths, stub.clone());
        assert!(app.request_bangumi_session_restore());

        let mut shell = AninekoShell::mount(app).expect("mount shell");
        assert_eq!(shell.compute_wake_cadence(), WAKE_CADENCE_SESSION_CHECK);

        let collect_texts = |shell: &AninekoShell| -> Vec<String> {
            let world = shell.document.context().world();
            world
                .extract_document(shell.document.document())
                .into_iter()
                .filter_map(|node| node.text.as_ref().map(|t| t.value.as_str().to_owned()))
                .collect()
        };

        let texts = collect_texts(&shell);
        assert!(
            texts.iter().any(|t| t == "正在同步 Bangumi 追番列表…"),
            "startup placeholder should render checking status: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "验证凭据…"
                || t == "Bangumi 验证凭据中…"
                || t == "Bangumi · 同步中…"),
            "sidebar account control should assume logged-in sync during startup check: {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t == "前往找番发现新番 →"),
            "must NOT show empty state before startup session check settles"
        );
        assert!(
            !texts
                .iter()
                .any(|t| t == "登录 Bangumi 账号，开启真实追番同步"),
            "permanent top banner must never be mounted"
        );
        assert!(
            !texts.iter().any(|t| t == "登录 Bangumi"),
            "must NOT show disconnected pill during startup check"
        );

        let active_overlay = |shell: &AninekoShell| {
            shell
                .document
                .context()
                .world()
                .overlay_host(shell.overlay_host.stable_id())
                .and_then(|state| state.active)
        };
        assert_eq!(active_overlay(&shell), None);

        // TrackingRows view mode also renders cleanly during startup checking.
        shell
            .apply_action(AppAction::SetTrackingViewMode(
                TrackingViewMode::TrackingRows,
            ))
            .expect("switch to TrackingRows while checking");
        assert!(
            collect_texts(&shell)
                .iter()
                .any(|t| t == "正在同步 Bangumi 追番列表…")
        );

        // Once SessionMissing arrives for a fresh logged-out user, background tick ends checking quietly.
        stub.events
            .lock()
            .unwrap()
            .push(BangumiAsyncEvent::SessionMissing);
        assert!(shell.tick_background_work());
        assert!(!shell.app.bangumi_session_checking);
        assert!(!shell.app.bangumi_dialog_open);
        assert_ne!(
            active_overlay(&shell),
            Some(shell.bangumi_dialog.stable_id())
        );

        let after_texts = collect_texts(&shell);
        assert!(
            !after_texts
                .iter()
                .any(|t| t == "正在同步 Bangumi 追番列表…"),
            "startup placeholder should disappear after SessionMissing"
        );
        assert!(
            !after_texts
                .iter()
                .any(|t| t == "登录 Bangumi 账号，开启真实追番同步"),
            "permanent top banner must stay removed after SessionMissing"
        );
        if shell
            .app
            .subjects_in_collection(shell.app.selected_collection_tab)
            .is_empty()
        {
            assert!(
                after_texts.iter().any(|t| t == "前往找番发现新番 →"),
                "empty state action should appear once SessionMissing ends startup check: {after_texts:?}"
            );
        }
        assert!(
            after_texts.iter().any(|t| t == "登录 Bangumi"),
            "disconnected pill and empty-state login button should appear after SessionMissing"
        );
    }

    #[test]
    fn cache_task_selection_delete_dialog_and_file_dialog_purpose_routing() {
        let root = std::env::temp_dir().join(format!(
            "anineko-shell-cache-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let paths = AppPaths::from_root(root.clone());
        paths.ensure_dirs().expect("ensure dirs");

        let app = AninekoApp::new(paths.clone(), Arc::new(anineko_app::NoopServiceHooks));
        let mut shell = AninekoShell::mount(app).expect("mount shell");
        shell
            .apply_action(AppAction::Navigate(Route::Cache))
            .expect("navigate to Cache");

        let first_id = shell.app.catalog.downloads[0].id.clone();
        let second_id = shell.app.catalog.downloads[1].id.clone();
        shell
            .apply_action(AppAction::SelectDownload(second_id.clone()))
            .expect("select second download");
        assert_eq!(shell.app.selected_download_id.as_ref(), Some(&second_id));

        let active_overlay = |shell: &AninekoShell| {
            shell
                .document
                .context()
                .world()
                .overlay_host(shell.overlay_host.stable_id())
                .and_then(|state| state.active)
        };

        // Open delete confirm dialog -> activates delete_dialog overlay, defaults to keeping files.
        shell
            .apply_action(AppAction::OpenDeleteDownloadDialog(first_id.clone()))
            .expect("open delete dialog");
        assert_eq!(
            active_overlay(&shell),
            Some(shell.delete_dialog.stable_id())
        );
        assert!(!shell.app.delete_confirm_remove_files);

        shell
            .apply_action(AppAction::SetDeleteConfirmRemoveFiles(true))
            .expect("toggle delete local files");
        assert!(shell.app.delete_confirm_remove_files);

        shell
            .apply_action(AppAction::ConfirmDeleteDialog)
            .expect("confirm delete dialog");
        assert!(shell.app.delete_confirm_target.is_none());
        let dialog_open = shell
            .document
            .context()
            .read(shell.delete_dialog, |d| d.open)
            .expect("read delete dialog");
        assert!(!dialog_open);
        assert!(!shell.app.catalog.downloads.iter().any(|t| t.id == first_id));

        // Multi-purpose FileDialogCompleted routing updates cache/library dirs without polluting user_library_dirs.
        let picked_cache = root.join("picked_cache");
        let picked_perm = root.join("picked_perm");
        let _ = shell.handle_ui_msg(UiMsg::PickStreamCacheDir);
        let cache_req_id = shell.file_dialog_req_id;
        let _ = shell.handle_window_event(WindowEvent::FileDialogCompleted {
            id: WindowId::PRIMARY,
            result: nana_ui::FileDialogResult::selected(cache_req_id, vec![picked_cache.clone()]),
        });
        assert_eq!(
            shell.app.settings.download.stream_cache_dir,
            picked_cache.to_string_lossy().as_ref()
        );
        assert!(shell.app.settings.user_library_dirs.is_empty());

        let _ = shell.handle_ui_msg(UiMsg::PickPermanentLibraryDir);
        let perm_req_id = shell.file_dialog_req_id;
        let _ = shell.handle_window_event(WindowEvent::FileDialogCompleted {
            id: WindowId::PRIMARY,
            result: nana_ui::FileDialogResult::selected(perm_req_id, vec![picked_perm.clone()]),
        });
        assert_eq!(
            shell.app.settings.download.permanent_library_dir,
            picked_perm.to_string_lossy().as_ref()
        );
        assert!(shell.app.settings.user_library_dirs.is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pip_stage_is_hittable_and_supports_drag_double_click_and_overlay_timers() {
        use nana_ui::runtime::{LayoutViewport, OVERLAY_IDLE};
        use nana_ui_platform::{
            CanonicalInputEvent, DeviceId, EndpointGeneration, InputDisposition, InputMetadata,
            InputSequence, InputSourceId, InputTimestamp, PointerInput,
        };

        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        let first_sid = shell.app.catalog.subjects[0].id;
        shell
            .apply_action(AppAction::Navigate(Route::Watch(first_sid)))
            .expect("navigate to watch");
        shell
            .apply_action(AppAction::SetWatchViewportMode(WatchViewportMode::Pip))
            .expect("enter PiP");
        if shell.app.playback.state != PlaybackState::Playing {
            shell
                .apply_action(AppAction::TogglePlayback)
                .expect("start playing");
        }

        let handle = shell.watch_playback_handle.expect("PiP watch handle");
        assert!(!shell.watch_overlay_visible());

        // Layout + hit-test the PiP document: stage_node must be hittable even when unhovered.
        let doc_id = shell.document.document();
        let _ = shell
            .document
            .context_mut()
            .layout_document(doc_id, LayoutViewport::new(480.0, 270.0));
        shell.document.context_mut().rebuild_hit_test(doc_id);
        let hit = shell
            .document
            .context()
            .world()
            .hit_test(doc_id, 240.0, 135.0);
        assert_eq!(
            hit,
            Some(handle.stage_node),
            "PiP stage center must hit stage_node so hover & click gestures work"
        );

        let meta = || InputMetadata {
            source: InputSourceId(1),
            device: DeviceId(1),
            generation: EndpointGeneration(1),
            sequence: InputSequence(1),
            timestamp: InputTimestamp(0),
        };
        let make_ptr = |phase: PointerPhase, x: f32, y: f32| {
            let mut ptr = PointerInput::mouse(phase, x, y);
            if phase == PointerPhase::Move {
                ptr.buttons = 1;
            }
            CanonicalInputEvent {
                metadata: meta(),
                payload: InputPayload::Pointer(ptr),
            }
        };
        fn routed_with_hit<'a>(
            ev: &'a CanonicalInputEvent,
            pointer_hit: Option<StableNodeId>,
        ) -> RoutedInput<'a> {
            RoutedInput {
                event: ev,
                pointer_hit,
                disposition: InputDisposition::default(),
            }
        }

        let t0 = Instant::now();

        // 1. Moving pointer reveals overlay and schedules 3s idle hide.
        let mv = make_ptr(PointerPhase::Move, 200.0, 120.0);
        let _ = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                routed_with_hit(&mv, Some(handle.stage_node)),
                t0,
            )
            .expect("move");
        assert!(shell.watch_overlay_visible());
        assert!(handle.overlay_visible.get_untracked());

        // 2. Single click on PiP stage does NOT pause playback or trigger Drag.
        let down1 = make_ptr(PointerPhase::Down, 200.0, 120.0);
        let res_down = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                routed_with_hit(&down1, Some(handle.stage_node)),
                t0 + Duration::from_millis(10),
            )
            .expect("down1");
        assert!(res_down.window_commands.is_empty());

        let up1 = make_ptr(PointerPhase::Up, 201.0, 120.0);
        let _ = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                routed_with_hit(&up1, Some(handle.stage_node)),
                t0 + Duration::from_millis(40),
            )
            .expect("up1");
        assert_eq!(shell.app.playback.state, PlaybackState::Playing);

        // 3. Second click within 400ms & 6px toggles playback (double-click pause).
        let down2 = make_ptr(PointerPhase::Down, 201.0, 121.0);
        let _ = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                routed_with_hit(&down2, Some(handle.stage_node)),
                t0 + Duration::from_millis(120),
            )
            .expect("down2");
        let up2 = make_ptr(PointerPhase::Up, 201.0, 121.0);
        let _ = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                routed_with_hit(&up2, Some(handle.stage_node)),
                t0 + Duration::from_millis(160),
            )
            .expect("up2");
        assert_eq!(shell.app.playback.state, PlaybackState::Paused);
        assert!(shell.watch_overlay_visible());

        // While paused, idle timer does NOT hide the overlay.
        assert!(!shell.tick_watch_overlay_timers(t0 + Duration::from_secs(10)));
        assert!(shell.watch_overlay_visible());

        // Resume playing, move pointer, then verify 3s idle hide works.
        shell
            .apply_action(AppAction::SetPlaybackPlaying(true))
            .expect("resume playing");
        let t_play = t0 + Duration::from_secs(11);
        let mv2 = make_ptr(PointerPhase::Move, 220.0, 140.0);
        let _ = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                routed_with_hit(&mv2, Some(handle.stage_node)),
                t_play,
            )
            .expect("move while playing");
        assert!(shell.watch_overlay_visible());
        assert!(!shell.tick_watch_overlay_timers(t_play + Duration::from_secs(2)));
        assert!(shell.watch_overlay_visible());
        assert!(shell.tick_watch_overlay_timers(t_play + OVERLAY_IDLE));
        assert!(!shell.watch_overlay_visible());
        assert!(!handle.overlay_visible.get_untracked());

        // 4. Holding a non-stage control locks overlay visible across the 3s idle timer until release.
        let t_ctrl = t_play + Duration::from_secs(5);
        let ctrl_down = make_ptr(PointerPhase::Down, 220.0, 240.0);
        let _ = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                routed_with_hit(&ctrl_down, Some(handle.transport.stable_id())),
                t_ctrl,
            )
            .expect("ctrl down");
        assert!(shell.watch_overlay_visible());
        assert!(!shell.tick_watch_overlay_timers(t_ctrl + Duration::from_secs(5)));
        assert!(shell.watch_overlay_visible());
        let ctrl_up = make_ptr(PointerPhase::Up, 220.0, 240.0);
        let _ = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                routed_with_hit(&ctrl_up, Some(handle.transport.stable_id())),
                t_ctrl + Duration::from_secs(6),
            )
            .expect("ctrl up");
        assert!(shell.tick_watch_overlay_timers(t_ctrl + Duration::from_secs(6) + OVERLAY_IDLE));
        assert!(!shell.watch_overlay_visible());

        // 5. Leaving the PiP window immediately conceals the overlay; re-entering reveals it.
        let t_leave = t_ctrl + Duration::from_secs(10);
        let mv3 = make_ptr(PointerPhase::Move, 230.0, 150.0);
        let _ = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                routed_with_hit(&mv3, Some(handle.stage_node)),
                t_leave,
            )
            .expect("re-reveal");
        assert!(shell.watch_overlay_visible());
        let _ = shell.handle_window_event(WindowEvent::PointerPresenceChanged {
            id: WindowId::PRIMARY,
            inside: false,
        });
        assert!(!shell.watch_overlay_visible());
        // Re-enter immediately reveals again.
        let _ = shell.handle_window_event(WindowEvent::PointerPresenceChanged {
            id: WindowId::PRIMARY,
            inside: true,
        });
        assert!(shell.watch_overlay_visible());
        // Leaving again conceals immediately.
        let _ = shell.handle_window_event(WindowEvent::PointerPresenceChanged {
            id: WindowId::PRIMARY,
            inside: false,
        });
        assert!(!shell.watch_overlay_visible());

        // 6. Dragging >= 5px in PiP emits WindowCommand::Drag and does NOT toggle playback.
        let drag_down = make_ptr(PointerPhase::Down, 100.0, 100.0);
        let _ = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                routed_with_hit(&drag_down, Some(handle.stage_node)),
                t_leave + Duration::from_secs(1),
            )
            .expect("drag down");
        let drag_move = make_ptr(PointerPhase::Move, 110.0, 104.0);
        let res_drag = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                routed_with_hit(&drag_move, Some(handle.stage_node)),
                t_leave + Duration::from_secs(1) + Duration::from_millis(20),
            )
            .expect("drag move");
        assert_eq!(
            res_drag.window_commands,
            vec![WindowCommand::Drag(WindowId::PRIMARY)]
        );
        assert_eq!(shell.app.playback.state, PlaybackState::Playing);
    }

    #[test]
    fn normal_watch_single_click_pauses_and_double_click_toggles_fullscreen_preserving_state() {
        use nana_ui_platform::{
            CanonicalInputEvent, DeviceId, EndpointGeneration, InputDisposition, InputMetadata,
            InputSequence, InputSourceId, InputTimestamp, PointerInput,
        };

        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        let first_sid = shell.app.catalog.subjects[0].id;
        shell
            .apply_action(AppAction::Navigate(Route::Watch(first_sid)))
            .expect("navigate to watch");
        if shell.app.playback.state != PlaybackState::Playing {
            shell
                .apply_action(AppAction::TogglePlayback)
                .expect("start playing");
        }
        let handle = shell.watch_playback_handle.expect("Normal watch handle");

        let meta = || InputMetadata {
            source: InputSourceId(1),
            device: DeviceId(1),
            generation: EndpointGeneration(1),
            sequence: InputSequence(1),
            timestamp: InputTimestamp(0),
        };
        let make_ptr = |phase: PointerPhase, x: f32, y: f32| CanonicalInputEvent {
            metadata: meta(),
            payload: InputPayload::Pointer(PointerInput::mouse(phase, x, y)),
        };
        fn stage_routed<'a>(ev: &'a CanonicalInputEvent, stage: StableNodeId) -> RoutedInput<'a> {
            RoutedInput {
                event: ev,
                pointer_hit: Some(stage),
                disposition: InputDisposition::default(),
            }
        }

        let t0 = Instant::now();
        // Single click pauses.
        let d1 = make_ptr(PointerPhase::Down, 300.0, 200.0);
        let u1 = make_ptr(PointerPhase::Up, 300.0, 200.0);
        let _ = shell
            .handle_routed_input(WindowId::PRIMARY, stage_routed(&d1, handle.stage_node), t0)
            .unwrap();
        let _ = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                stage_routed(&u1, handle.stage_node),
                t0 + Duration::from_millis(30),
            )
            .unwrap();
        assert_eq!(shell.app.playback.state, PlaybackState::Paused);

        // Second click completes double-click: enters MonitorFullscreen AND restores Playing state.
        let d2 = make_ptr(PointerPhase::Down, 300.0, 200.0);
        let u2 = make_ptr(PointerPhase::Up, 300.0, 200.0);
        let _ = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                stage_routed(&d2, handle.stage_node),
                t0 + Duration::from_millis(120),
            )
            .unwrap();
        let _ = shell
            .handle_routed_input(
                WindowId::PRIMARY,
                stage_routed(&u2, handle.stage_node),
                t0 + Duration::from_millis(150),
            )
            .unwrap();
        assert_eq!(
            shell.app.watch_viewport_mode,
            WatchViewportMode::MonitorFullscreen
        );
        assert_eq!(shell.app.playback.state, PlaybackState::Playing);
    }

    #[test]
    fn pip_bounds_memory_and_watch_keyboard_shortcuts_work() {
        use nana_ui_platform::{
            CanonicalInputEvent, DeviceId, EndpointGeneration, InputDisposition, InputMetadata,
            InputSequence, InputSourceId, InputTimestamp, KeyInput, LogicalKey, PhysicalKey,
        };

        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        let first_sid = shell.app.catalog.subjects[0].id;
        shell
            .apply_action(AppAction::Navigate(Route::Watch(first_sid)))
            .expect("navigate to watch");

        // Enter PiP -> default bounds.
        shell
            .apply_action(AppAction::SetWatchViewportMode(WatchViewportMode::Pip))
            .expect("enter PiP");
        let _ = shell.take_viewport_window_commands();

        // Simulate user moving & resizing the PiP window.
        let custom_geom = WindowGeometry {
            logical_position: Some((64.0, 96.0)),
            logical_size: (640.0, 360.0),
            ..WindowGeometry::default()
        };
        let _ = shell.handle_window_event(WindowEvent::Moved {
            id: WindowId::PRIMARY,
            geometry: custom_geom,
        });
        let _ = shell.handle_window_event(WindowEvent::Resized {
            id: WindowId::PRIMARY,
            geometry: custom_geom,
        });
        assert_eq!(
            shell.saved_pip_bounds,
            Some(SavedPipBounds {
                position: (64.0, 96.0),
                size: (640.0, 360.0),
            })
        );

        // Exit and re-enter PiP -> restores saved bounds.
        shell
            .apply_action(AppAction::ExitSpecialViewportMode)
            .expect("exit PiP");
        let _ = shell.take_viewport_window_commands();
        shell
            .apply_action(AppAction::SetWatchViewportMode(WatchViewportMode::Pip))
            .expect("re-enter PiP");
        let reenter_cmds = shell.take_viewport_window_commands();
        assert!(reenter_cmds.contains(&WindowCommand::SetBounds {
            id: WindowId::PRIMARY,
            position: (64.0, 96.0),
            size: (640.0, 360.0),
        }));

        // Keyboard shortcuts in PiP: ArrowRight, ArrowLeft, ArrowUp, ArrowDown, M.
        let make_key = |name: &'static str| CanonicalInputEvent {
            metadata: InputMetadata {
                source: InputSourceId(1),
                device: DeviceId(1),
                generation: EndpointGeneration(1),
                sequence: InputSequence(1),
                timestamp: InputTimestamp(0),
            },
            payload: InputPayload::Key(KeyInput {
                logical: LogicalKey(name.into()),
                physical: PhysicalKey(name.into()),
                state: KeyState::Pressed,
                repeat: false,
                modifiers: Default::default(),
            }),
        };
        fn routed_key(ev: &CanonicalInputEvent) -> RoutedInput<'_> {
            RoutedInput {
                event: ev,
                pointer_hit: None,
                disposition: InputDisposition::default(),
            }
        }

        shell
            .apply_action(AppAction::SeekPlayback(20.0))
            .expect("seek 20");
        let k_right = make_key("ArrowRight");
        let _ = shell
            .handle_routed_input(WindowId::PRIMARY, routed_key(&k_right), Instant::now())
            .unwrap();
        assert!((shell.app.playback.position_secs - 25.0).abs() < 1e-6);

        let k_left = make_key("ArrowLeft");
        let _ = shell
            .handle_routed_input(WindowId::PRIMARY, routed_key(&k_left), Instant::now())
            .unwrap();
        assert!((shell.app.playback.position_secs - 20.0).abs() < 1e-6);

        shell
            .apply_action(AppAction::SetVolume(0.5))
            .expect("set volume");
        let k_up = make_key("ArrowUp");
        let _ = shell
            .handle_routed_input(WindowId::PRIMARY, routed_key(&k_up), Instant::now())
            .unwrap();
        assert!((shell.app.playback.volume - 0.55).abs() < 1e-5);

        let k_down = make_key("ArrowDown");
        let _ = shell
            .handle_routed_input(WindowId::PRIMARY, routed_key(&k_down), Instant::now())
            .unwrap();
        assert!((shell.app.playback.volume - 0.50).abs() < 1e-5);

        let k_mute = make_key("m");
        let _ = shell
            .handle_routed_input(WindowId::PRIMARY, routed_key(&k_mute), Instant::now())
            .unwrap();
        assert!(shell.app.playback.muted);
    }

    #[test]
    fn smtc_snapshot_reflects_playback_state_and_episode_navigation() {
        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        shell.app.playback.subject_id = 0;
        shell.app.playback.state = PlaybackState::Idle;
        let inactive = build_smtc_snapshot(&shell.app, &shell.textures);
        assert!(!inactive.active);

        let subject_id = shell
            .app
            .catalog
            .subjects
            .iter()
            .find(|s| s.episodes.len() >= 2)
            .expect("subject with >=2 episodes")
            .id;
        let ep1 = shell.app.subject(subject_id).unwrap().episodes[0].id;
        shell
            .apply_action(AppAction::PlayEpisode {
                subject_id,
                episode_id: Some(ep1),
                source_id: None,
            })
            .expect("play ep1");
        let snap = build_smtc_snapshot(&shell.app, &shell.textures);
        assert!(snap.active);
        assert_eq!(snap.subject_id, subject_id);
        assert!(!snap.can_previous);
        assert!(snap.can_next);
        assert_eq!(snap.status, crate::smtc::SmtcPlaybackStatus::Playing);
    }

    #[test]
    fn watch_normal_stage_maintains_16_by_9_aspect_ratio_across_viewports() {
        use nana_ui::runtime::{ContentFit, LayoutViewport};

        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        let first_sid = shell.app.catalog.subjects[0].id;
        shell
            .apply_action(AppAction::Navigate(Route::Watch(first_sid)))
            .expect("navigate to watch");
        assert_eq!(shell.app.watch_viewport_mode, WatchViewportMode::Normal);

        let handle = shell.watch_playback_handle.expect("normal watch handle");
        let doc_id = shell.document.document();

        let video_child = shell
            .document
            .context()
            .world()
            .node(handle.stage_node)
            .expect("stage node snapshot")
            .children
            .into_iter()
            .find_map(|child_id| {
                shell
                    .document
                    .context()
                    .world()
                    .custom_render(child_id)
                    .map(|cr| (child_id, cr.fit))
            })
            .expect("stage must contain GpuTextureView child");
        assert_eq!(
            video_child.1,
            ContentFit::Contain,
            "video texture must preserve aspect ratio via ContentFit::Contain"
        );

        for (w, h) in [
            (960.0, 640.0),
            (1280.0, 820.0),
            (1440.0, 900.0),
            (1920.0, 1080.0),
        ] {
            let _ = shell
                .document
                .context_mut()
                .layout_document(doc_id, LayoutViewport::new(w, h))
                .expect("layout watch document");
            shell.document.context_mut().rebuild_hit_test(doc_id);

            let stage = shell
                .document
                .context()
                .world()
                .layout_box(handle.stage_node)
                .expect("stage layout box");
            assert!(
                stage.width > 200.0 && stage.height > 100.0,
                "stage bounds must be non-trivial at {w}x{h}: {stage:?}"
            );
            let ratio = stage.width / stage.height;
            assert!(
                (ratio - (16.0 / 9.0)).abs() < 0.02,
                "normal watch stage at {w}x{h} must be 16:9, got {}x{} (ratio {ratio:.4})",
                stage.width,
                stage.height
            );

            let hit = shell.document.context().world().hit_test(
                doc_id,
                stage.x + stage.width * 0.5,
                stage.y + stage.height * 0.5,
            );
            assert_eq!(
                hit,
                Some(handle.stage_node),
                "stage center must hit stage_node at {w}x{h}"
            );
        }
    }

    #[test]
    fn local_bangumi_merge_prompt_opens_modal_dialog_and_dismisses_cleanly() {
        let mut app = AninekoApp::default();
        app.pending_local_bangumi_merge = Some(anineko_app::LocalBangumiMergeSummary {
            collection_count: 3,
            watched_episode_count: 14,
        });
        let mut shell = AninekoShell::mount(app).expect("mount shell with pending merge");
        assert!(
            shell
                .document
                .context()
                .read(shell.merge_dialog, |d| d.open)
                .expect("read merge dialog"),
            "pending_local_bangumi_merge should open the modal merge dialog on mount"
        );
        assert_eq!(
            shell
                .document
                .context()
                .world()
                .overlay_host(shell.overlay_host.stable_id())
                .and_then(|state| state.active),
            Some(shell.merge_dialog.stable_id())
        );

        let before_remounts = shell.page_remount_count;
        shell
            .apply_action(AppAction::DismissLocalBangumiMerge)
            .expect("dismiss merge dialog");
        assert!(shell.app.pending_local_bangumi_merge.is_none());
        assert!(
            !shell
                .document
                .context()
                .read(shell.merge_dialog, |d| d.open)
                .expect("read merge dialog"),
            "dismissing merge prompt must close the modal merge dialog"
        );
        assert_eq!(
            shell.page_remount_count, before_remounts,
            "dismissing merge dialog must not remount the active tracking page"
        );
    }

    #[test]
    fn toggle_sidebar_expanded_resizes_sidebar_slot_between_rail_and_full() {
        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        assert!(shell.app.settings.sidebar_expanded);
        let initial_w = shell
            .document
            .context()
            .read(shell.sidebar_slot, |s| s.node_style().layout.width)
            .expect("read expanded sidebar width");
        assert_eq!(
            initial_w,
            Some(LengthSpec::Px(crate::capsule::SIDEBAR_EXPANDED_WIDTH))
        );

        shell
            .apply_action(AppAction::ToggleSidebarExpanded)
            .expect("collapse sidebar");
        assert!(!shell.app.settings.sidebar_expanded);
        let collapsed_w = shell
            .document
            .context()
            .read(shell.sidebar_slot, |s| s.node_style().layout.width)
            .expect("read collapsed sidebar width");
        assert_eq!(
            collapsed_w,
            Some(LengthSpec::Px(crate::capsule::SIDEBAR_COLLAPSED_WIDTH))
        );

        shell
            .apply_action(AppAction::ToggleSidebarExpanded)
            .expect("expand sidebar again");
        assert!(shell.app.settings.sidebar_expanded);
        let expanded_w = shell
            .document
            .context()
            .read(shell.sidebar_slot, |s| s.node_style().layout.width)
            .expect("read expanded sidebar width again");
        assert_eq!(
            expanded_w,
            Some(LengthSpec::Px(crate::capsule::SIDEBAR_EXPANDED_WIDTH))
        );
    }

    #[test]
    fn home_layout_dialog_opens_toggles_and_dismisses_on_escape_without_page_remount() {
        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        let before_remounts = shell.page_remount_count;

        shell
            .apply_action(AppAction::OpenHomeLayoutDialog)
            .expect("open home layout dialog");
        assert!(shell.app.home_layout_dialog_open);
        assert!(
            shell
                .document
                .context()
                .read(shell.home_layout_dialog, |d| d.open)
                .expect("read dialog open"),
        );
        assert_eq!(
            shell.page_remount_count, before_remounts,
            "opening home layout dialog must not remount active page"
        );

        shell
            .apply_action(AppAction::ToggleHomeSection(
                HomeSectionKind::LocalLibraryQuick,
            ))
            .expect("toggle local library section");
        assert!(
            shell
                .app
                .settings
                .home_sections
                .iter()
                .find(|s| s.kind == HomeSectionKind::LocalLibraryQuick)
                .is_some_and(|s| s.visible)
        );

        shell
            .apply_action(AppAction::CloseHomeLayoutDialog)
            .expect("close home layout dialog");
        assert!(!shell.app.home_layout_dialog_open);
        assert!(
            !shell
                .document
                .context()
                .read(shell.home_layout_dialog, |d| d.open)
                .expect("read dialog closed"),
        );
    }

    #[test]
    fn watch_overlay_panel_episodes_and_sources_keep_stage_overlay_visible() {
        let mut app = AninekoApp::default();
        let sid = app.catalog.subjects[0].id;
        app.dispatch(AppAction::Navigate(Route::Watch(sid)));
        app.playback.state = PlaybackState::Playing;
        app.watch_stage_hovered = false;
        let mut shell = AninekoShell::mount(app).expect("mount shell on watch");

        assert!(!shell.watch_overlay_visible());

        shell
            .apply_action(AppAction::ToggleWatchOverlayPanel(
                WatchOverlayPanel::Episodes,
            ))
            .expect("open episodes popover");
        assert_eq!(shell.app.watch_overlay_panel, WatchOverlayPanel::Episodes);
        assert!(shell.watch_overlay_visible());

        shell
            .apply_action(AppAction::ToggleWatchOverlayPanel(
                WatchOverlayPanel::Sources,
            ))
            .expect("switch to sources popover");
        assert_eq!(shell.app.watch_overlay_panel, WatchOverlayPanel::Sources);
        assert!(shell.watch_overlay_visible());

        shell
            .apply_action(AppAction::CloseWatchOverlayPanel)
            .expect("close watch overlay panel");
        assert_eq!(shell.app.watch_overlay_panel, WatchOverlayPanel::None);
        assert!(!shell.watch_overlay_visible());
    }

    #[test]
    fn switching_between_cached_top_level_routes_reuses_mounted_pages_without_remounting() {
        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        assert_eq!(shell.page_remount_count, 1, "initial Tracking mount");

        // Re-navigating to the already-active top-level route is a complete no-op.
        shell
            .apply_action(AppAction::Navigate(Route::Tracking))
            .expect("noop navigate to Tracking");
        assert_eq!(shell.page_remount_count, 1);

        // First visit to Discover, Schedule, and Settings mounts each slot once.
        shell
            .apply_action(AppAction::Navigate(Route::Discover))
            .expect("visit Discover");
        assert_eq!(shell.page_remount_count, 2);
        shell
            .apply_action(AppAction::Navigate(Route::Schedule))
            .expect("visit Schedule");
        assert_eq!(shell.page_remount_count, 3);
        shell
            .apply_action(AppAction::Navigate(Route::Settings))
            .expect("visit Settings");
        assert_eq!(shell.page_remount_count, 4);

        // Revisiting already-mounted cached routes must reuse them with zero remounts.
        for route in [
            Route::Tracking,
            Route::Discover,
            Route::Schedule,
            Route::Settings,
            Route::Tracking,
        ] {
            shell
                .apply_action(AppAction::Navigate(route))
                .expect("revisit cached route");
            assert_eq!(
                shell.page_remount_count, 4,
                "revisiting {route:?} must not unmount or remount the page"
            );
        }
    }

    #[test]
    fn cached_route_rebuilds_lazily_when_invalidated_by_data_change() {
        let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
        shell
            .apply_action(AppAction::Navigate(Route::Discover))
            .expect("visit Discover");
        let remounts_after_discover = shell.page_remount_count;

        // Mutating Tracking state while on Discover marks Tracking dirty without remounting Discover.
        shell
            .apply_action(AppAction::SetCollectionTab(CollectionStatus::Done))
            .expect("update collection tab");
        assert_eq!(
            shell.page_remount_count, remounts_after_discover,
            "mutating Tracking state must not remount the active Discover page"
        );

        // Switching back to Tracking lazily rebuilds it once, then stays cached on subsequent visits.
        shell
            .apply_action(AppAction::Navigate(Route::Tracking))
            .expect("return to invalidated Tracking");
        assert_eq!(shell.page_remount_count, remounts_after_discover + 1);

        shell
            .apply_action(AppAction::Navigate(Route::Discover))
            .expect("return to clean Discover");
        assert_eq!(
            shell.page_remount_count,
            remounts_after_discover + 1,
            "clean Discover must still be reused without remounting"
        );
    }

    #[test]
    fn visible_texture_plan_limits_schedule_to_day_headers_and_skips_poster_backdrops() {
        let mut app = AninekoApp::default();
        app.settings.bangumi.connected = true;

        // Default Schedule DailyGrid renders selected-day 2:3 posters and skips backdrop synthesis.
        app.route = Route::Schedule;
        app.schedule_view_mode = ScheduleViewMode::DailyGrid;
        let daily_plan = collect_visible_texture_plan(&app);
        assert!(
            daily_plan.backdrops.is_empty(),
            "Schedule DailyGrid should not trigger backdrop synthesis"
        );
        assert!(
            !daily_plan.posters.is_empty(),
            "Schedule DailyGrid should request 2:3 posters for the active weekday"
        );

        // WeeklyCompact renders a theme-adaptive 7-column text board with zero backdrops/posters.
        app.schedule_view_mode = ScheduleViewMode::WeeklyCompact;
        let weekly_plan = collect_visible_texture_plan(&app);
        assert!(weekly_plan.posters.is_empty());
        assert!(weekly_plan.backdrops.is_empty());

        // TrackingGrid posters must populate `posters` only, never triggering backdrop synthesis.
        app.route = Route::Tracking;
        app.settings.home_sections = vec![anineko_core::HomeSectionConfig::new(
            HomeSectionKind::TrackingGrid,
            true,
        )];
        let grid_plan = collect_visible_texture_plan(&app);
        assert!(
            !grid_plan.posters.is_empty(),
            "connected TrackingGrid should request visible posters"
        );
        assert!(
            grid_plan.backdrops.is_empty(),
            "TrackingGrid poster wall must not trigger backdrop synthesis or AniList lookups"
        );
    }

    #[test]
    fn phase4_close_behavior_and_minimized_cli_flags() {
        assert!(!crate::should_start_minimized(&[], false));
        assert!(crate::should_start_minimized(&[], true));
        assert!(crate::should_start_minimized(
            &["anineko-desktop.exe".into(), "--minimized".into()],
            false
        ));

        // AskWhenActive with active playback opens close_confirm_dialog instead of exiting
        let mut active_app = AninekoApp::default();
        active_app.playback.state = PlaybackState::Playing;
        let mut shell = AninekoShell::mount(active_app).expect("mount shell");
        let close_update = shell.handle_window_event(WindowEvent::CloseRequested {
            id: WindowId::PRIMARY,
        });
        assert!(!close_update.exit);
        assert!(shell.app.close_confirm_dialog_open);

        // MinimizeToTray hides and skips taskbar without exiting
        let mut tray_app = AninekoApp::default();
        tray_app.settings.close_behavior = CloseBehavior::MinimizeToTray;
        let mut tray_shell = AninekoShell::mount(tray_app).expect("mount shell");
        let min_update = tray_shell.handle_window_event(WindowEvent::CloseRequested {
            id: WindowId::PRIMARY,
        });
        assert!(!min_update.exit);
        assert!(tray_shell.hidden_to_tray);
        assert_eq!(
            min_update.window_commands,
            vec![
                WindowCommand::SetMinimized {
                    id: WindowId::PRIMARY,
                    minimized: true,
                },
                WindowCommand::SetSkipTaskbar {
                    id: WindowId::PRIMARY,
                    skip_taskbar: true,
                },
            ]
        );
    }
}
