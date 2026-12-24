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

mod effects;
mod file_dialogs;
mod modals;
mod platform;
mod visible_textures;
mod window;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anineko_app::{
    AninekoApp, AppAction, BangumiHydrationPayload, LiveServiceHooks, NoopServiceHooks,
    PlaybackAction, PlaybackState, Route, SettingsAction, ShellAction, ToastSeverity, UpdateState,
    WatchOverlayPanel, WatchViewportMode, fetch_bangumi_hydration,
};
use anineko_core::{AppPaths, WindowMaterialPreference};
use nana_ui::runtime::view::{self, IntoView, Signal, signal};
use nana_ui::runtime::{
    Activate, AlignSpec, AppTitleBar, CommandPalette, CommandPaletteEvent, CommandPaletteItem,
    ControlSize, DocumentId, Entity, FrameworkError, IconButton, LanguageTag, LayoutBox,
    LengthSpec, MountedView, OverflowSpec, OverlayHost, PanelInsets, PopoverAlignment,
    PositionSpec, RuntimeDocument, SemanticColorRole, StableNodeId, Stack, Toast, ToastDismissed,
    ToastStack, ToastTone, WhiteSpaceSpec,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};
use nana_ui::{
    ButtonKind, CompiledTheme, GpuBackendPolicy, GpuContext, HostTextureRegistry, MaterialEffect,
    RoutedInput, RuntimeProgram, RuntimeProgramContext, RuntimeProgramUpdate, ThemeAppearance,
};
use nana_ui_platform::{WindowEvent, WindowGeometry, WindowId};

use crate::capsule::{
    NavSidebarSnapshot, SidebarRouteHandles, mount_nav_sidebar, sidebar_width_for,
    sync_nav_sidebar_active_route,
};
use crate::design::{
    BACK_ICON, FORWARD_ICON, HAIRLINE, apply_media_scrim_style, media_secondary_button,
    on_media_text,
};
use crate::notify::ToastRequest;
use crate::smtc::{SmtcController, SmtcSnapshot, build_smtc_snapshot, should_push_smtc_update};
use crate::textures::TextureStore;
use crate::theme::{self, compile_anineko_theme, resolve_theme};
use crate::tray::SystemTrayHandle;
use crate::views::watch::WatchPlaybackHandle;
use crate::views::{self, UiMsg, send_action};

use effects::{ActionEffects, Refresh, WatchUpdate};
use file_dialogs::FileDialogs;
use modals::ModalHost;
use visible_textures::collect_visible_texture_plan;
use window::{SavedPipBounds, SavedWindowBounds};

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

/// Routes whose artwork runs underneath the title bar.
const fn is_over_media_route(route: Route) -> bool {
    matches!(route, Route::Detail(_) | Route::Watch(_))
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
            route: app.nav.route,
            previous_route: app.nav.previous_route,
            detail_return_route: app.nav.detail_return_route,
            active_dl_count: app.active_download_count(),
            failed_dl_count: app.failed_download_count(),
            today_schedule_count: app.today_schedule_count(),
            expanded: app.settings.sidebar_expanded,
            appearance,
            bangumi_connected: app.settings.bangumi.connected,
            bangumi_assumed_logged_in: app.is_bangumi_assumed_logged_in(),
            bangumi_sync_busy: app.account.sync_busy,
            bangumi_session_checking: app.account.session_checking,
            bangumi_display_name,
        };
        let leading_title = match app.nav.route {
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
            over_media: is_over_media_route(app.nav.route),
            can_go_back: app.can_go_back(),
            can_go_forward: app.can_go_forward(),
        }
    }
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
    palette_shown: bool,
    modals: ModalHost,
    toast_stack: Entity<ToastStack>,
    last_toast_id: u64,
    file_dialogs: FileDialogs,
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
        let (
            _,
            (
                (leading_host, sidebar_host, primary_host),
                (overlay_entity, palette_entity, toast_entity),
                (
                    root_shell_entity,
                    primary_workspace_entity,
                    sidebar_slot_entity,
                    title_bar_entity,
                ),
            ),
        ) = document.context_mut().mount_view_root(doc_id, || {
            let leading_ref = view::node_ref();
            let sidebar_ref = view::node_ref();
            let primary_ref = view::node_ref();
            let overlay_ref = view::entity_ref::<OverlayHost>();
            let palette_ref = view::entity_ref::<CommandPalette>();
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
            let initial_over_media = is_over_media_route(app.nav.route);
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
                    send_action(
                        cx,
                        ShellAction::ExecuteCommand(action_id.as_str().to_owned()),
                    );
                }
                CommandPaletteEvent::Dismiss => {
                    send_action(cx, ShellAction::CloseCommandPalette);
                }
                CommandPaletteEvent::Search(q) => {
                    send_action(cx, ShellAction::SetCommandQuery(q.clone()));
                }
                CommandPaletteEvent::Navigate(_) => {}
            });

            let mut overlay_host = OverlayHost::new();
            {
                let l = Arc::make_mut(&mut overlay_host.style.layout);
                l.set_absolute_fill();
                l.z_index = Some(900);
            }
            let overlay_view = view::widget(overlay_host)
                .entity_ref(overlay_ref)
                .children((palette_view,));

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
                    (leading_ref, sidebar_ref, primary_ref),
                    (overlay_ref, palette_ref, toast_ref),
                    (
                        root_shell_ref,
                        primary_workspace_ref,
                        sidebar_slot_ref,
                        title_bar_ref,
                    ),
                ),
            )
        })?;

        let modals = ModalHost::mount(document.context_mut(), overlay_entity)?;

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
            palette_shown: false,
            modals,
            toast_stack: toast_entity,
            last_chrome_snapshot: None,
            last_grid_bucket: (0, 0),
            visible_textures_dirty: true,
            last_toast_id: 0,
            file_dialogs: FileDialogs::default(),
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
            .set_watch_surface_active(matches!(shell.app.nav.route, Route::Watch(_)));
        shell.remount_chrome()?;
        shell.activate_route_page()?;
        shell.sync_overlays()?;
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
            .set_watch_surface_active(matches!(self.app.nav.route, Route::Watch(_)));
        let started_restore = self.app.request_bangumi_session_restore();
        if started_restore {
            self.mark_all_cached_pages_dirty();
            self.visible_textures_dirty = true;
            let _ = self.remount_chrome();
            let _ = self.activate_route_page();
            let _ = self.sync_overlays();
            let _ = self.document.context_mut().flush_reactive();
        }
        if matches!(self.app.nav.route, Route::Discover) {
            self.ensure_bangumi_hydration_started();
        }
    }

    fn ensure_bangumi_hydration_started(&mut self) {
        if self.hydration_started || self.hydration_rx.is_some() {
            return;
        }
        self.hydration_started = true;
        if !self.app.hydration.done {
            self.app.hydration.busy = true;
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
    pub(crate) fn apply_action(
        &mut self,
        action: impl Into<AppAction>,
    ) -> Result<(), FrameworkError> {
        let action = action.into();
        let prev_route = self.app.nav.route;
        if matches!(&action, AppAction::Shell(ShellAction::Navigate(target)) if *target == prev_route && CachedPageKey::from_route(*target).is_some())
        {
            return Ok(());
        }
        let prev_viewport_mode = self.app.watch.viewport_mode;
        let prev_special_viewport =
            matches!(prev_route, Route::Watch(_)) && prev_viewport_mode.is_special();
        let prev_playback_state = self.app.playback.state;
        let prev_theme = self.app.settings.theme;
        let prev_material = self.app.settings.window_material;
        let prev_sidebar_expanded = self.app.settings.sidebar_expanded;
        let prev_proxy = self.app.settings.proxy.clone();
        let prev_auto_next = self.app.playback.auto_next_countdown_secs;

        let effects = ActionEffects::classify(
            &action,
            self.app.nav.route,
            self.watch_playback_handle.is_some(),
        );
        self.mark_stale_pages(&action);
        self.app.dispatch(action);

        if effects.retries_failed_covers {
            self.textures.clear_failed_cover_cooldowns();
        }
        if effects.clears_bangumi_secrets {
            self.modals.clear_bangumi_secrets();
        }
        let proxy_changed = self.app.settings.proxy != prev_proxy;
        if proxy_changed {
            self.textures.set_cover_proxy(
                self.app
                    .settings
                    .proxy
                    .effective_http_proxy_url()
                    .as_deref(),
            );
        }
        if self.live_polling && matches!(self.app.nav.route, Route::Discover) {
            self.ensure_bangumi_hydration_started();
        }
        if self.app.nav.route != prev_route {
            self.app
                .set_watch_surface_active(matches!(self.app.nav.route, Route::Watch(_)));
        }
        if self.app.nav.route != prev_route || self.app.watch.viewport_mode != prev_viewport_mode {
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

        // The stage swaps between video, buffering and idle notices only on a full page mount.
        let shows_notice = |state| matches!(state, PlaybackState::Idle | PlaybackState::Buffering);
        let notice_changed = prev_playback_state != self.app.playback.state
            && (shows_notice(prev_playback_state) || shows_notice(self.app.playback.state));
        let auto_next_changed = prev_auto_next != self.app.playback.auto_next_countdown_secs;
        let remount_page = match effects.refresh {
            Refresh::Page => true,
            Refresh::OverlayOnly | Refresh::TextField => false,
            Refresh::WatchInPlace(update) => {
                notice_changed
                    || auto_next_changed
                    || (update == WatchUpdate::Transport && shows_notice(prev_playback_state))
            }
        };

        let theme_changed = self.app.settings.theme != prev_theme;
        if remount_page || theme_changed || proxy_changed {
            self.visible_textures_dirty = true;
        }
        if theme_changed || self.app.settings.window_material != prev_material {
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

        if remount_page {
            self.remount_chrome()?;
            self.activate_route_page()?;
        } else if let Refresh::WatchInPlace(update) = effects.refresh {
            match update {
                WatchUpdate::Hover(true) => {
                    self.reveal_watch_overlay(Instant::now());
                }
                WatchUpdate::Hover(false) => {
                    if !self.watch_control_pointer_down {
                        self.conceal_watch_overlay();
                    }
                }
                WatchUpdate::Panel => {
                    self.sync_watch_overlay_panel()?;
                    self.sync_watch_playback_in_place()?;
                }
                WatchUpdate::Transport => {
                    self.sync_watch_playback_in_place()?;
                }
            }
        }

        self.honor_retry_requests();
        self.refresh_palette_items()?;
        self.sync_overlays()?;

        if effects.syncs_autostart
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
        if matches!(self.app.nav.route, Route::Cache)
            && let Some(task) = self.app.selected_download()
        {
            self.textures.sync_piece_map(gpu, &task.piece_states);
        }
        if matches!(self.app.nav.route, Route::Watch(_)) {
            self.textures.ensure_player_frame(gpu);
            if let Some(slot) = self.app.video_frame_slot() {
                self.textures.sync_video_frame(gpu, &slot);
            }
            self.sync_smtc(false);
        }
    }

    fn watch_overlay_may_hide(&self) -> bool {
        if !matches!(self.app.nav.route, Route::Watch(_))
            || self.app.watch.overlay_panel != WatchOverlayPanel::None
            || self.app.playback.state != PlaybackState::Playing
            || self.watch_control_pointer_down
        {
            return false;
        }
        if !self.app.is_special_watch_viewport() && self.app.watch.stage_hovered {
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
        if matches!(self.app.nav.route, Route::Watch(_))
            && self.app.watch.overlay_panel != WatchOverlayPanel::None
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
        self.app.watch.stage_hovered = true;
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
        self.app.watch.stage_hovered = false;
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
        if matches!(self.app.nav.route, Route::Watch(_))
            && self.app.playback.state == PlaybackState::Playing
        {
            return WAKE_CADENCE_WATCH_PLAYING;
        }
        if self.app.account.session_checking {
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
        self.app.dispatch(PlaybackAction::SetWatchViewportSize {
            width: target_w,
            height: target_h,
        });
        let cw = self.workspace_content_width();
        let next_bucket = (
            views::poster_cols_for_width(cw),
            views::home_focus::update_cols(cw),
        );
        if next_bucket != self.last_grid_bucket {
            self.last_grid_bucket = next_bucket;
            if CachedPageKey::from_route(self.app.nav.route)
                .is_some_and(CachedPageKey::is_responsive_grid)
                || matches!(self.app.nav.route, Route::Detail(_))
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

    fn mark_stale_pages(&mut self, action: &AppAction) {
        for &key in effects::stale_pages(action) {
            self.mark_cached_page_dirty(key);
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
            views::home_focus::update_cols(content_width),
        );
        self.last_grid_bucket = current_grid_bucket;

        let target_key = CachedPageKey::from_route(self.app.nav.route);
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
        if matches!(app_ref.nav.route, Route::Watch(_)) {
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

    fn drain_pending_system_notifications(&mut self) {
        let pending = self.app.take_pending_system_notifications();
        if !self.live_polling {
            return;
        }
        for item in pending {
            let play = item.subject_id.zip(item.play_episode);
            let launch_args = match item.target_route {
                _ if play.is_some() => {
                    play.map(|(sid, ep)| format!("action=play&subject_id={sid}&episode_id={ep}"))
                }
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
            if let Err(err) = platform::open_external_https_url(&url) {
                self.app
                    .push_toast("无法打开系统浏览器", Some(err), ToastSeverity::Error);
            }
        }
    }

    /// Brings dialogs and the command palette in line with application state.
    fn sync_overlays(&mut self) -> Result<bool, FrameworkError> {
        let cx = self.document.context_mut();
        let palette_open = self.app.palette.open;
        if self.palette_shown != palette_open {
            self.palette_shown = palette_open;
            modals::set_overlay_open(cx, self.overlay_host, self.palette_entity, palette_open)?;
        }
        self.modals.sync(cx, &self.app)
    }

    fn refresh_palette_items(&mut self) -> Result<(), FrameworkError> {
        if self.app.palette.open {
            let items = build_palette_items(&self.app, &self.app.palette.query);
            self.document
                .context_mut()
                .update_component(self.palette_entity, |pal, _| pal.items = items)?;
        }
        Ok(())
    }

    /// Serves retries requested by the application layer since the last call.
    fn honor_retry_requests(&mut self) {
        if std::mem::take(&mut self.app.hydration.cover_retry_requested) {
            self.textures.clear_failed_cover_cooldowns();
            self.visible_textures_dirty = true;
        }
        if std::mem::take(&mut self.app.hydration.retry_requested) {
            self.hydration_started = false;
            self.ensure_bangumi_hydration_started();
        }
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

    pub(crate) fn tick_background_work(&mut self) -> bool {
        let mut needs_redraw = false;

        // 1. Check if background live Bangumi hydration completed.
        if let Some(rx) = &self.hydration_rx {
            match rx.try_recv() {
                Ok(payload) => {
                    self.hydration_rx = None;
                    self.app.hydration.busy = false;
                    let empty_payload = payload.trending_subjects.is_empty()
                        && payload.top_ranked_subjects.is_empty()
                        && payload.calendar_subjects.is_empty();
                    let _ = self.app.apply_bangumi_hydration(payload);
                    if !empty_payload {
                        self.app.hydration.error = None;
                    } else if self.app.services().is_live_runtime()
                        && self.app.catalog.subjects.is_empty()
                    {
                        self.app.hydration.error =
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
                    self.app.hydration.busy = false;
                    self.app.hydration.error =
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
        let changes = self.app.tick_live_services_detailed();
        if changes.any() {
            if changes.bangumi_changed {
                self.mark_cached_page_dirty(CachedPageKey::Tracking);
                self.mark_cached_page_dirty(CachedPageKey::Schedule);
                self.mark_cached_page_dirty(CachedPageKey::Discover);
                self.mark_cached_page_dirty(CachedPageKey::Library);
                self.mark_cached_page_dirty(CachedPageKey::Settings);
                self.visible_textures_dirty = true;
            }
            if changes.episode_states_changed {
                self.mark_cached_page_dirty(CachedPageKey::Schedule);
                self.mark_cached_page_dirty(CachedPageKey::Library);
            }
            if changes.player_runtime_changed || changes.episode_states_changed {
                self.mark_cached_page_dirty(CachedPageKey::Tracking);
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
            self.honor_retry_requests();
            if changes.discover_changed {
                let _ = self.refresh_palette_items();
            }
            let overlays_changed = self.sync_overlays().unwrap_or(false);
            needs_redraw |= overlays_changed;

            if changes.needs_chrome_remount() || overlays_changed {
                let _ = self.remount_chrome();
                needs_redraw = true;
            }

            if changes.needs_page_remount(self.app.nav.route) {
                let _ = self.activate_route_page();
                needs_redraw = true;
            } else if changes.playback_time_only
                && matches!(self.app.nav.route, Route::Watch(_))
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
        if matches!(self.app.nav.route, Route::Watch(_))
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
                let _ = self.apply_action(ShellAction::DismissToast(id));
                return RuntimeProgramUpdate::redraw_all();
            }
            UiMsg::Action(AppAction::Settings(SettingsAction::InstallUpdate)) => {
                let UpdateState::Ready { installer, .. } = &self.app.system.update_state else {
                    return RuntimeProgramUpdate::default();
                };
                // Silent mode waits for this process to exit, then starts the new version.
                match std::process::Command::new(installer).arg("/S").spawn() {
                    Ok(_) => {
                        self.persist_window_bounds_into_settings();
                        return RuntimeProgramUpdate::exit();
                    }
                    Err(err) => {
                        self.app.push_toast(
                            "无法启动安装程序",
                            Some(err.to_string()),
                            ToastSeverity::Error,
                        );
                        let _ = self.sync_toasts();
                        let _ = self.document.context_mut().flush_reactive();
                    }
                }
            }
            UiMsg::Action(action) => {
                if let AppAction::Playback(PlaybackAction::SetWatchStageHovered(hovered)) = action {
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
                    if self.app.watch.stage_hovered == hovered {
                        return RuntimeProgramUpdate::default();
                    }
                }
                let is_min_to_tray = matches!(
                    action,
                    AppAction::Shell(ShellAction::ConfirmMinimizeToTray { .. })
                );
                let is_confirm_exit =
                    matches!(action, AppAction::Shell(ShellAction::ConfirmExitApp { .. }));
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
            UiMsg::PickFile(purpose) => {
                return self.open_file_dialog(purpose);
            }
            UiMsg::OpenLibmpvRuntimeDir => {
                let dir = anineko_app::managed_runtime_dir()
                    .unwrap_or_else(|| self.app.paths.data_dir.join("runtime"));
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.to_string_lossy().into_owned();
                let result = platform::open_local_path_in_explorer(&path);
                self.report_failure("无法打开播放内核目录", result);
            }
            UiMsg::OpenLocalPath(path) => {
                let result = platform::open_local_path_in_explorer(&path);
                self.report_failure("无法打开本地目录", result);
            }
            UiMsg::OpenExternalUrl(url) => {
                let result = platform::open_external_https_url(&url);
                self.report_failure("无法打开外部链接", result);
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

    /// Shows an error toast when an operating system hand-off failed.
    fn report_failure(&mut self, title: &str, result: Result<(), String>) {
        if let Err(err) = result {
            self.app.push_toast(title, Some(err), ToastSeverity::Error);
            let _ = self.sync_toasts();
            let _ = self.document.context_mut().flush_reactive();
        }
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
    let over_media = is_over_media_route(app.nav.route);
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
            view::widget(back_btn)
                .on_cx::<Activate>(|_, _, cx| send_action(cx, ShellAction::GoBack)),
            view::widget(fwd_btn)
                .on_cx::<Activate>(|_, _, cx| send_action(cx, ShellAction::GoForward)),
        ));

    if matches!(app.nav.route, Route::Watch(_) | Route::Detail(_)) {
        let subject = if matches!(app.nav.route, Route::Watch(_)) {
            app.active_watch_subject_opt()
        } else {
            Some(app.active_detail_subject())
        };
        let fallback = if matches!(app.nav.route, Route::Watch(_)) {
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
                send_action(cx, ShellAction::GoBack);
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
