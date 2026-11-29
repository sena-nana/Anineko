//! Production NanaUI `DesktopShell` host with authentic Animeko 4-entry `SidebarFrame`,
//! clutter-free `AppTitleBar`, ZERO global bottom BT status bar, `CommandPalette`,
//! New Download `Dialog`, `ToastStack`, and background live Bangumi hydration.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anineko_app::{
    AninekoApp, AppAction, BangumiHydrationPayload, LiveServiceHooks, NewDownloadDraft,
    NoopServiceHooks, PlaybackState, Route, ToastSeverity, fetch_bangumi_hydration,
};
use anineko_core::{AppPaths, StorageIntent, ThemePreference, WindowMaterialPreference};
use nana_ui::runtime::view::{self, IntoView, Signal, signal, text_input};
use nana_ui::runtime::{
    Activate, AlignSpec, CommandPalette, CommandPaletteEvent, CommandPaletteItem, ControlSize,
    DesktopShell, Dialog, DisplaySpec, DocumentId, Entity, FrameworkError, IconButton, IconGlyph,
    JustifySpec, LayoutBox, LengthSpec, List, MountedView, NodeStyle, OverlayHost, PanelInsets,
    PopoverAlignment, PositionSpec, RadiusTier, RuntimeDocument, SemanticColorRole, SidebarFooter,
    SidebarFrame, SidebarRow, SidebarRowIcon, SidebarRowState, StableNodeId, Stack, TextSubmitted,
    Toast, ToastDismissed, ToastStack, ToastTone,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};
use nana_ui::{
    DialogSize, GpuContext, HostTextureRegistry, MaterialEffect, RoutedInput, RuntimeProgram,
    RuntimeProgramContext, RuntimeProgramUpdate, ThemeAppearance,
};
use nana_ui_platform::{InputPayload, KeyState, WindowEvent, WindowId};

use crate::design::{
    BACK_ICON, CALENDAR_ICON, DISCOVER_ICON, DOWNLOAD_ICON, MOON_ICON, SETTINGS_ICON,
    SPARKLES_ICON, SUN_ICON, ghost_button, meta_text, muted_text, primary_button, secondary_button,
    spacing, styled_text,
};
use crate::textures::TextureStore;
use crate::views::{self, UiMsg, send_action};

/// Reactive signals driving the minimal Animeko shell chrome (`SidebarFrame`, `AppTitleBar`).
#[derive(Clone, Copy)]
struct ChromeSignals {
    route: Signal<Route>,
    previous_route: Signal<Route>,
    active_dl_count: Signal<usize>,
    bangumi_badge: Signal<String>,
    is_dark: Signal<bool>,
}

impl ChromeSignals {
    fn from_app(app: &AninekoApp) -> Self {
        Self {
            route: signal(app.route),
            previous_route: signal(app.previous_route),
            active_dl_count: signal(app.active_download_count()),
            bangumi_badge: signal(bangumi_badge_label(app)),
            is_dark: signal(app.settings.theme != ThemePreference::Light),
        }
    }

    fn sync(&self, app: &AninekoApp) {
        self.route.set_if_changed(app.route);
        self.previous_route.set_if_changed(app.previous_route);
        self.active_dl_count
            .set_if_changed(app.active_download_count());
        self.bangumi_badge.set_if_changed(bangumi_badge_label(app));
        self.is_dark
            .set_if_changed(app.settings.theme != ThemePreference::Light);
    }
}

fn bangumi_badge_label(app: &AninekoApp) -> String {
    if app.settings.bangumi.connected {
        let name = app
            .settings
            .bangumi
            .nickname
            .as_deref()
            .or(app.settings.bangumi.username.as_deref())
            .unwrap_or("Bangumi");
        format!("● Bangumi · {name}")
    } else {
        "Bangumi 未登录".into()
    }
}

/// Top-level desktop shell & NanaUI `RuntimeProgram`.
pub(crate) struct AninekoShell {
    pub(crate) app: AninekoApp,
    pub(crate) document: RuntimeDocument,
    pub(crate) textures: TextureStore,
    chrome: ChromeSignals,
    shell_entity: Entity<DesktopShell>,
    primary_host: StableNodeId,
    active_page_view: Option<MountedView>,
    palette_entity: Entity<CommandPalette>,
    new_dl_dialog: Entity<Dialog>,
    toast_stack: Entity<ToastStack>,
    last_toast_id: u64,
    viewport_size: (f32, f32),
    live_polling: bool,
    next_service_tick: Instant,
    hydration_rx: Option<mpsc::Receiver<BangumiHydrationPayload>>,
}

impl AninekoShell {
    /// Creates a mounted `AninekoShell` suitable for both live windowed execution and
    /// `--visual-capture` offscreen rendering.
    pub(crate) fn mount(app: AninekoApp) -> Result<Self, FrameworkError> {
        let doc_id = DocumentId::new(1).expect("non-zero document id");
        let mut document = RuntimeDocument::new(doc_id);
        let appearance = resolve_theme(app.settings.theme);
        document.context_mut().set_preset_theme(appearance)?;

        let chrome_slot = std::cell::Cell::new(None);
        let initial_commands = build_palette_items(&app, "");

        let (_, (shell_entity, primary_host_ref, palette_entity, dialog_entity, toast_entity)) =
            document.context_mut().mount_view_root(doc_id, || {
                let chrome = ChromeSignals::from_app(&app);
                chrome_slot.set(Some(chrome));

                let shell_ref = view::entity_ref::<DesktopShell>();
                let primary_ref = view::node_ref();
                let palette_ref = view::entity_ref::<CommandPalette>();
                let dialog_ref = view::entity_ref::<Dialog>();
                let toast_ref = view::entity_ref::<ToastStack>();

                // Optional `← 返回` button — ONLY visible when inside the unified Watch page!
                let back_wrap = view::widget(Stack::row(0.0).with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.display = Some(DisplaySpec::None);
                }))
                .bind(move |s| {
                    let show = matches!(chrome.route.get(), Route::Watch(_));
                    s.layout_mut().display = Some(if show {
                        DisplaySpec::Flex
                    } else {
                        DisplaySpec::None
                    });
                })
                .children((view::widget(
                    ghost_button("返回", ControlSize::Small).icon(BACK_ICON),
                )
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::GoBack);
                }),));

                let brand = view::widget(Stack::row(8.0).with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                }))
                .children((
                    view::widget(
                        Stack::row(0.0)
                            .width(LengthSpec::Px(22.0))
                            .height(LengthSpec::Px(22.0))
                            .radius(RadiusTier::Sm)
                            .surface(SemanticColorRole::Accent)
                            .with_layout(|l| {
                                l.align_items = AlignSpec::Center;
                                l.justify_content = JustifySpec::Center;
                            }),
                    )
                    .children((view::widget(IconGlyph::new(SPARKLES_ICON).size(13.0)),)),
                    view::widget(styled_text(
                        "Anineko",
                        TypeRole::Body,
                        TextWeight::Bold,
                        None,
                        Some(1),
                    )),
                ));

                let title_leading = view::widget(Stack::row(10.0).with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                }))
                .children((back_wrap, brand));

                // Clean top search input: typing & pressing Enter jumps to `找番` and queries Bangumi!
                let search_sig = signal(String::new());
                let title_center = view::widget(
                    Stack::row(6.0)
                        .width(LengthSpec::Px(360.0))
                        .with_layout(|l| {
                            l.align_items = AlignSpec::Center;
                        }),
                )
                .children((view::widget(Stack::row(0.0).with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                }))
                .children((text_input()
                    .placeholder("搜索 Bangumi 番剧… (Enter 搜索 / Ctrl+K)")
                    .model(search_sig)
                    .on_cx::<TextSubmitted>(|_, ev, cx| {
                        let q = ev.value.trim().to_owned();
                        if !q.is_empty() {
                            send_action(cx, AppAction::SearchBangumi(q));
                        }
                    }),)),));

                let theme_toggle = view::widget(
                    IconButton::new(SUN_ICON, "切换深浅色主题")
                        .size(ControlSize::Small)
                        .with_tooltip("切换深色 / 浅色主题"),
                )
                .bind(move |btn| {
                    btn.icon = if chrome.is_dark.get() {
                        SUN_ICON
                    } else {
                        MOON_ICON
                    };
                })
                .on_cx::<Activate>(|_, _, cx| {
                    cx.dispatch_program_all(UiMsg::ToggleThemeQuick);
                });

                let bangumi_pill = view::widget(
                    Stack::row(4.0)
                        .radius(RadiusTier::Sm)
                        .surface(SemanticColorRole::Subtle)
                        .with_layout(|l| {
                            l.align_items = AlignSpec::Center;
                            l.padding_left = Some(LengthSpec::Px(8.0));
                            l.padding_right = Some(LengthSpec::Px(8.0));
                            l.padding_top = Some(LengthSpec::Px(3.0));
                            l.padding_bottom = Some(LengthSpec::Px(3.0));
                        }),
                )
                .children((view::widget(meta_text(
                    "",
                    SemanticColorRole::Success,
                ))
                .bind(move |t| {
                    t.value = chrome.bangumi_badge.get();
                }),));

                // Clean trailing chrome: Bangumi account badge + dark/light toggle ONLY (no global BT speed readout).
                let title_trailing = view::widget(
                    Stack::row(10.0).with_layout(|l| l.align_items = AlignSpec::Center),
                )
                .children((bangumi_pill, theme_toggle));

                let sidebar = build_sidebar(chrome);

                // Clean full-height primary workspace with ZERO global bottom StatusBar!
                let primary_body = view::widget(
                    Stack::column(0.0)
                        .width(LengthSpec::Fill)
                        .height(LengthSpec::Fill)
                        .surface(SemanticColorRole::Background)
                        .with_layout(|l| {
                            l.flex_grow = Some(1.0);
                            l.min_width = Some(LengthSpec::Px(0.0));
                            l.min_height = Some(LengthSpec::Px(0.0));
                            l.align_items = AlignSpec::Stretch;
                        }),
                )
                .node_ref(primary_ref);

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

                let shell_view = view::widget(
                    DesktopShell::new()
                        .title("Anineko")
                        .title_center_width(380.0)
                        .workspace_corners(false),
                )
                .entity_ref(shell_ref)
                .title_leading(title_leading)
                .title_center(title_center)
                .title_trailing(title_trailing)
                .navigation(sidebar)
                .primary(primary_body)
                .overlay(palette_view)
                .overlay(new_dl_view);

                let mut toast_corner = ToastStack::new().max_visible(3).label("Anineko 通知");
                toast_corner.style.layout_mut().position = PositionSpec::Absolute;
                toast_corner.style.layout_mut().z_index = Some(1200);
                let toast_view = view::widget(toast_corner).entity_ref(toast_ref);

                let root = view::widget(
                    Stack::column(0.0)
                        .width(LengthSpec::Fill)
                        .height(LengthSpec::Fill)
                        .with_layout(|l| l.position = PositionSpec::Relative),
                )
                .children((shell_view, toast_view));

                view::with_refs(
                    root,
                    (shell_ref, primary_ref, palette_ref, dialog_ref, toast_ref),
                )
            })?;

        let chrome = chrome_slot.take().expect("chrome signals initialized");
        let primary_host = primary_host_ref;

        let mut shell = Self {
            app,
            document,
            textures: TextureStore::new(),
            chrome,
            shell_entity,
            primary_host,
            active_page_view: None,
            palette_entity,
            new_dl_dialog: dialog_entity,
            toast_stack: toast_entity,
            last_toast_id: 0,
            viewport_size: (1440.0, 900.0),
            live_polling: false,
            next_service_tick: Instant::now() + Duration::from_millis(250),
            hydration_rx: None,
        };
        shell.remount_active_page()?;
        shell.place_toast_stack();
        Ok(shell)
    }

    /// Enables throttled background polling (`DownloadManager`, `MediaPlayer`, async cover uploads)
    /// and starts asynchronous live Bangumi calendar/trending hydration off the UI thread.
    pub(crate) fn enable_live_polling(&mut self) {
        self.live_polling = true;
        self.next_service_tick = Instant::now() + Duration::from_millis(200);

        let services = self.app.services();
        let (tx, rx) = mpsc::channel();
        self.hydration_rx = Some(rx);
        let _ = std::thread::Builder::new()
            .name("anineko-bangumi-hydrate".into())
            .spawn(move || {
                let payload = fetch_bangumi_hydration(
                    services.as_ref(),
                    &[400_602, 464_376, 467_461, 328_609, 431_767],
                );
                let _ = tx.send(payload);
            });
    }

    /// Applies an [`AppAction`], refreshes chrome signals, remounts the active page view,
    /// synchronizes overlays & toasts, and applies theme changes immediately.
    pub(crate) fn apply_action(&mut self, action: AppAction) -> Result<(), FrameworkError> {
        let prev_theme = self.app.settings.theme;
        let prev_palette = self.app.command_palette_open;
        let prev_dialog = self.app.new_download_dialog_open;

        let needs_page_remount = !matches!(
            action,
            AppAction::ToggleCommandPalette
                | AppAction::CloseCommandPalette
                | AppAction::SetCommandQuery(_)
                | AppAction::OpenNewDownloadDialog(_)
                | AppAction::CloseNewDownloadDialog
                | AppAction::DismissToast(_)
        );

        self.app.dispatch(action);
        self.chrome.sync(&self.app);

        if self.app.settings.theme != prev_theme {
            self.document
                .context_mut()
                .set_preset_theme(resolve_theme(self.app.settings.theme))?;
        }

        if needs_page_remount {
            self.remount_active_page()?;
        }

        if self.app.command_palette_open != prev_palette {
            self.sync_overlay(
                self.palette_entity.stable_id(),
                self.app.command_palette_open,
            )?;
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
            self.sync_overlay(
                self.new_dl_dialog.stable_id(),
                self.app.new_download_dialog_open,
            )?;
        }

        self.sync_toasts()?;
        self.document.context_mut().flush_reactive()?;
        Ok(())
    }

    /// Uploads Bangumi cover textures (placeholder + newly decoded real covers),
    /// active BT Piece Map, and live media frames onto `gpu`.
    pub(crate) fn sync_textures(&mut self, gpu: &GpuContext) {
        self.textures
            .ensure_catalog_textures(gpu, &self.app.catalog.subjects);
        if let Some(task) = self.app.selected_download() {
            self.textures.sync_piece_map(gpu, &task.piece_states);
        }
        if let Some(slot) = self.app.video_frame_slot() {
            self.textures.sync_video_frame(gpu, &slot);
        }
    }

    fn remount_active_page(&mut self) -> Result<(), FrameworkError> {
        let cx = self.document.context_mut();
        if let Some(prev) = self.active_page_view.take() {
            prev.unmount(cx)?;
        }
        let app_ref = &self.app;
        let mounted = cx.mount_view(self.primary_host, || views::build_page(app_ref))?;
        self.active_page_view = Some(mounted);
        Ok(())
    }

    fn overlay_host(&self) -> Option<Entity<OverlayHost>> {
        self.document
            .context()
            .read(self.shell_entity, |shell| {
                shell.overlay.map(Entity::from_stable_id)
            })
            .ok()
            .flatten()
    }

    fn sync_overlay(
        &mut self,
        overlay_node: StableNodeId,
        open: bool,
    ) -> Result<(), FrameworkError> {
        let Some(host) = self.overlay_host() else {
            return Ok(());
        };
        let cx = self.document.context_mut();
        if open {
            cx.activate_overlay(host, Entity::<Stack>::from_stable_id(overlay_node))?;
        } else {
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
            top: 48.0,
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
}

impl RuntimeProgram for AninekoShell {
    type Message = UiMsg;
    type Error = FrameworkError;

    fn initialize(
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<(Self, Vec<Self::Message>), Self::Error> {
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
        let app = AninekoApp::load_or_default(paths, services).unwrap_or_default();
        let mut shell = Self::mount(app)?;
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
                if let Err(err) = self.apply_action(action) {
                    eprintln!("Anineko UI update error: {err}");
                }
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
        }
        RuntimeProgramUpdate::redraw_all()
    }

    fn input_event(
        &mut self,
        id: WindowId,
        input: RoutedInput<'_>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        if id == WindowId::PRIMARY
            && let InputPayload::Key(key) = &input.event.payload
            && key.state == KeyState::Pressed
        {
            if key.modifiers.control && key.logical.0.eq_ignore_ascii_case("k") {
                self.apply_action(AppAction::ToggleCommandPalette)?;
                return Ok(RuntimeProgramUpdate::redraw_all());
            }
            if key.logical.0.eq_ignore_ascii_case("escape") {
                if self.app.command_palette_open {
                    self.apply_action(AppAction::CloseCommandPalette)?;
                    return Ok(RuntimeProgramUpdate::redraw_all());
                }
                if self.app.new_download_dialog_open {
                    self.apply_action(AppAction::CloseNewDownloadDialog)?;
                    return Ok(RuntimeProgramUpdate::redraw_all());
                }
            }
        }
        Ok(RuntimeProgramUpdate::default())
    }

    fn window_event(
        &mut self,
        event: WindowEvent,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        if let WindowEvent::Resized {
            id: WindowId::PRIMARY,
            geometry,
        } = event
        {
            self.viewport_size = (geometry.logical_size.0, geometry.logical_size.1);
            self.place_toast_stack();
            return RuntimeProgramUpdate::redraw_all();
        }
        RuntimeProgramUpdate::default()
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
        }
    }

    fn rebuild_gpu(&mut self, _context: &RuntimeProgramContext<Self::Message>) {
        self.textures.reset_for_device_loss();
    }

    fn next_wakeup(&self) -> Option<Instant> {
        self.live_polling.then_some(self.next_service_tick)
    }

    fn wake(
        &mut self,
        now: Instant,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        if !self.live_polling {
            return RuntimeProgramUpdate::default();
        }
        let cadence = if matches!(self.app.route, Route::Watch(_))
            && self.app.playback.state == PlaybackState::Playing
        {
            Duration::from_millis(66)
        } else {
            Duration::from_millis(250)
        };
        self.next_service_tick = now + cadence;

        let mut needs_redraw = false;

        // 1. Check if background live Bangumi hydration completed.
        if let Some(rx) = &self.hydration_rx
            && let Ok(payload) = rx.try_recv()
        {
            self.hydration_rx = None;
            if self.app.apply_bangumi_hydration(payload) {
                self.chrome.sync(&self.app);
                let _ = self.remount_active_page();
                let _ = self.document.context_mut().flush_reactive();
                needs_redraw = true;
            }
        }

        // 2. Poll live DownloadManager & MediaPlayer snapshots.
        if self.app.tick_live_services() {
            self.chrome.sync(&self.app);
            if matches!(self.app.route, Route::Cache | Route::Watch(_)) {
                let _ = self.remount_active_page();
            }
            let _ = self.document.context_mut().flush_reactive();
            needs_redraw = true;
        }

        // 3. Keep redrawing while real Bangumi cover textures finish decoding.
        if self.textures.has_pending_covers() {
            needs_redraw = true;
        }

        if needs_redraw {
            RuntimeProgramUpdate::redraw_all()
        } else {
            RuntimeProgramUpdate::default()
        }
    }

    fn theme_mode(&self) -> ThemeAppearance {
        resolve_theme(self.app.settings.theme)
    }

    fn window_material_mode(&self) -> MaterialEffect {
        match self.app.settings.window_material {
            WindowMaterialPreference::Mica => MaterialEffect::Mica,
            WindowMaterialPreference::Acrylic => MaterialEffect::Acrylic,
            WindowMaterialPreference::Solid => MaterialEffect::Solid,
        }
    }
}

/// Authentic Animeko 4-entry desktop sidebar:
/// 1. 我的追番 (default)
/// 2. 找番
/// 3. 缓存 (with subtle active-count indicator when tasks are active)
/// 4. Footer: 设置
fn build_sidebar(chrome: ChromeSignals) -> view::AnyView {
    let active_badge = view::widget(
        Stack::row(0.0)
            .radius(RadiusTier::Sm)
            .surface(SemanticColorRole::AccentSoft)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(6.0));
                l.padding_right = Some(LengthSpec::Px(6.0));
                l.padding_top = Some(LengthSpec::Px(1.0));
                l.padding_bottom = Some(LengthSpec::Px(1.0));
            }),
    )
    .bind(move |s| {
        let count = chrome.active_dl_count.get();
        s.layout_mut().display = Some(if count > 0 {
            DisplaySpec::Flex
        } else {
            DisplaySpec::None
        });
    })
    .children((
        view::widget(meta_text("", SemanticColorRole::Accent)).bind(move |t| {
            t.value = chrome.active_dl_count.get().to_string();
        }),
    ));

    let cache_row = view::widget(SidebarRow::new("缓存").size(ControlSize::Medium))
        .key("cache")
        .leading(view::widget(SidebarRowIcon::new(DOWNLOAD_ICON)))
        .trailing(active_badge)
        .bind(move |row| {
            let current = chrome.route.get();
            let prev = chrome.previous_route.get();
            let is_active = current == Route::Cache
                || (matches!(current, Route::Watch(_)) && prev == Route::Cache);
            row.state = if is_active {
                SidebarRowState::Active
            } else {
                SidebarRowState::Idle
            };
        })
        .on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AppAction::Navigate(Route::Cache));
        });

    let footer = view::widget(SidebarFooter::new())
        .key("footer")
        .children((sidebar_row(
            chrome,
            "settings",
            "设置",
            SETTINGS_ICON,
            Route::Settings,
        ),));

    let mut list_style = NodeStyle::default();
    {
        let l = Arc::make_mut(&mut list_style.layout);
        l.width = Some(LengthSpec::Fill);
        l.align_items = AlignSpec::Stretch;
        l.padding_top = Some(LengthSpec::Px(8.0));
        l.theme.gap = Some(spacing(SpacingStep::Xs));
    }

    view::widget(SidebarFrame::new())
        .key("sidebar")
        .body(
            view::widget(List::new().style(list_style))
                .key("nav")
                .children((
                    sidebar_row(
                        chrome,
                        "tracking",
                        "我的追番",
                        CALENDAR_ICON,
                        Route::Tracking,
                    ),
                    sidebar_row(chrome, "discover", "找番", DISCOVER_ICON, Route::Discover),
                    cache_row,
                )),
        )
        .footer(footer)
        .into_any()
}

fn sidebar_row(
    chrome: ChromeSignals,
    key: &'static str,
    label: &'static str,
    icon: nana_ui::Icon,
    target: Route,
) -> impl IntoView {
    view::widget(SidebarRow::new(label).size(ControlSize::Medium))
        .key(key)
        .leading(view::widget(SidebarRowIcon::new(icon)))
        .bind(move |row| {
            let current = chrome.route.get();
            let prev = chrome.previous_route.get();
            let is_active =
                current == target || (matches!(current, Route::Watch(_)) && prev == target);
            row.state = if is_active {
                SidebarRowState::Active
            } else {
                SidebarRowState::Idle
            };
        })
        .on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::Navigate(target));
        })
}

fn build_new_download_dialog(dialog_ref: view::EntityRef<Dialog>) -> view::AnyView {
    let uri_sig = signal(String::new());
    let title_sig = signal(String::new());

    let body = view::widget(
        Stack::column(12.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((
        view::widget(muted_text(
            "粘贴磁力链接 (magnet:?xt=...)、HTTP(S) 或 HLS (.m3u8) 地址：",
        )),
        text_input()
            .placeholder("magnet:?xt=urn:btih:...")
            .model(uri_sig),
        view::widget(muted_text("任务显示名称（留空自动按番剧标题解析）：")),
        text_input()
            .placeholder("[LoliHouse] 葬送的芙莉莲 - 10 [1080p HEVC]")
            .model(title_sig),
        view::widget(muted_text(
            "存储策略：永久媒体库（下载完成后自动在同卷创建 Windows NTFS 硬链接保做种）",
        )),
    ));

    let footer = view::widget(Stack::row(8.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::End;
        l.align_items = AlignSpec::Center;
    }))
    .children((
        view::widget(ghost_button("填入示例磁链", ControlSize::Small)).on_cx::<Activate>(
            move |_, _, _| {
                uri_sig.set("magnet:?xt=urn:btih:778899aabbccddeeff00112233445566778899aa".into());
                title_sig.set("[LoliHouse] 葬送的芙莉莲 - 10 [1080p HEVC-10bit]".into());
            },
        ),
        view::widget(secondary_button("取消", ControlSize::Small)).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AppAction::CloseNewDownloadDialog);
        }),
        view::widget(primary_button("开始缓存", ControlSize::Small)).on_cx::<Activate>(
            move |_, _, cx| {
                let uri = uri_sig.get_untracked();
                let title_hint = title_sig.get_untracked();
                uri_sig.set(String::new());
                title_sig.set(String::new());
                send_action(
                    cx,
                    AppAction::EnqueueDownload(NewDownloadDraft {
                        uri,
                        title_hint,
                        subject_id: Some(400_602),
                        episode_number: Some(10),
                        intent: StorageIntent::PermanentLibrary,
                        start_paused: false,
                    }),
                );
            },
        ),
    ));

    view::widget(Dialog::new("新建纯 Rust 缓存任务").size(DialogSize::Medium))
        .entity_ref(dialog_ref)
        .body(body)
        .footer(footer)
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

pub(crate) fn resolve_theme(pref: ThemePreference) -> ThemeAppearance {
    match pref {
        ThemePreference::Light => ThemeAppearance::Light,
        ThemePreference::Dark | ThemePreference::System => ThemeAppearance::Dark,
    }
}
