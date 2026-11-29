//! Production NanaUI Halo Capsule Shell for Anineko Desktop.
//!
//! Architecture:
//! - Full Halo `ThemeDefinition` installed via `RuntimeProgram::theme` + `set_theme_tokens`
//!   in both Light (pale sky wash `#EAF4FB` + white floating capsules) and Dark (deep graphite
//!   `#13151A` + elevated slate capsules with mist-blue accents).
//! - Airy floating Top Capsules over the continuous Halo background (`AppTitleBar` transparent +
//!   `controls_capsule(true)`):
//!   - Left: Brand capsule (`Anineko`), seamlessly transforming into `[ ← 返回 | 番剧名 ]` in Watch.
//!   - Center: Full-pill `Surface` search capsule (`搜索 Bangumi 番剧… Enter / Ctrl+K`).
//!   - Right: Status & theme-toggle capsule (`● Bangumi · Sena | ☀/☾`) + Window Controls Capsule.
//! - Floating 54px vertical Left Mode Capsule (`我的追番` / `找番` / `缓存` / `设置`) replacing
//!   the traditional wide rectangle sidebar and reclaiming ~140px for 6-column poster walls!
//! - Full-window `OverlayHost` (`CommandPalette` + New Download `Dialog`) and Halo `ToastStack`.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anineko_app::{
    AninekoApp, AppAction, BangumiHydrationPayload, LiveServiceHooks, NewDownloadDraft,
    NoopServiceHooks, PlaybackState, Route, ToastSeverity, fetch_bangumi_hydration,
};
use anineko_core::{AppPaths, StorageIntent, ThemePreference, WindowMaterialPreference};
use nana_ui::runtime::view::{self, IntoView, signal, text_input};
use nana_ui::runtime::{
    Activate, AlignSpec, AppTitleBar, CommandPalette, CommandPaletteEvent, CommandPaletteItem,
    ControlSize, Dialog, DocumentId, Entity, FrameworkError, IconButton, IconGlyph, JustifySpec,
    LayoutBox, LengthSpec, MountedView, OverlayHost, PanelInsets, PointerEventsSpec,
    PopoverAlignment, PositionSpec, RadiusTier, RuntimeDocument, SemanticColorRole, StableNodeId,
    Stack, TextInput, TextSubmitted, Toast, ToastDismissed, ToastStack, ToastTone, WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, SpacingStep, TextWeight, TypeRole};
use nana_ui::{
    ButtonKind, CompiledTheme, DialogSize, GpuContext, HostTextureRegistry, MaterialEffect,
    RoutedInput, RuntimeProgram, RuntimeProgramContext, RuntimeProgramUpdate, ThemeAppearance,
};
use nana_ui_platform::{InputPayload, KeyState, WindowEvent, WindowId};

use crate::capsule::{
    MODE_RAIL_WIDTH, ModeRailSnapshot, build_mode_rail, capsule_v_divider, floating_capsule,
    full_pill_radii, status_dot,
};
use crate::design::{
    BACK_ICON, MOON_ICON, SEARCH_ICON, SPARKLES_ICON, SUN_ICON, ghost_button, meta_text,
    muted_text, primary_button, secondary_button, styled_text,
};
use crate::halo_theme::{
    self, AninekoDomain, compile_halo_theme, domain_tone, paint_color, palette,
};
use crate::textures::TextureStore;
use crate::views::{self, UiMsg, send_action};

const TOP_CAPSULE_HEIGHT: f32 = 34.0;
const LEFT_RAIL_LANE_WIDTH: f32 = MODE_RAIL_WIDTH + 24.0; // 12px left + 54px capsule + 12px gap

/// Top-level desktop shell & NanaUI `RuntimeProgram`.
pub(crate) struct AninekoShell {
    pub(crate) app: AninekoApp,
    pub(crate) document: RuntimeDocument,
    pub(crate) textures: TextureStore,
    compiled_theme: Arc<CompiledTheme>,
    title_leading_host: StableNodeId,
    title_trailing_host: StableNodeId,
    mode_rail_host: StableNodeId,
    primary_host: StableNodeId,
    overlay_host: Entity<OverlayHost>,
    mounted_leading: Option<MountedView>,
    mounted_trailing: Option<MountedView>,
    mounted_rail: Option<MountedView>,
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
        let compiled_theme = compile_halo_theme(appearance);
        document
            .context_mut()
            .set_theme_tokens(Arc::clone(&compiled_theme))?;

        let initial_commands = build_palette_items(&app, "");

        let (
            _,
            (
                leading_host,
                trailing_host,
                rail_host,
                primary_host,
                overlay_entity,
                palette_entity,
                dialog_entity,
                toast_entity,
            ),
        ) = document.context_mut().mount_view_root(doc_id, || {
            let leading_ref = view::node_ref();
            let trailing_ref = view::node_ref();
            let rail_ref = view::node_ref();
            let primary_ref = view::node_ref();
            let overlay_ref = view::entity_ref::<OverlayHost>();
            let palette_ref = view::entity_ref::<CommandPalette>();
            let dialog_ref = view::entity_ref::<Dialog>();
            let toast_ref = view::entity_ref::<ToastStack>();

            let leading_slot = view::widget(Stack::row(0.0).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }))
            .node_ref(leading_ref);

            let trailing_slot = view::widget(Stack::row(0.0).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }))
            .node_ref(trailing_ref);

            // Center floating full-pill Surface search capsule
            let search_sig = signal(String::new());
            let mut search_field = TextInput::new("")
                .placeholder("搜索 Bangumi 番剧… Enter / Ctrl+K")
                .size(ControlSize::Small);
            search_field.style.radius = Some(RadiusTier::Full);
            search_field.style.background = Some(SemanticColorRole::Surface);
            search_field.style.border = Some(SemanticColorRole::BorderSoft);
            search_field
                .style
                .set_elevation(Some(ElevationRole::Surface));
            search_field.style.control_padding_x = None;
            {
                let l = Arc::make_mut(&mut search_field.style.layout);
                l.width = Some(LengthSpec::Fill);
                l.height = Some(LengthSpec::Px(TOP_CAPSULE_HEIGHT));
                l.min_height = Some(LengthSpec::Px(TOP_CAPSULE_HEIGHT));
                l.padding_left = Some(LengthSpec::Px(34.0));
                l.padding_right = Some(LengthSpec::Px(14.0));
                l.border_width = Some(1.0);
            }
            let search_icon = view::widget(Stack::row(0.0).with_layout(|l| {
                l.position = PositionSpec::Absolute;
                l.offset_left = Some(LengthSpec::Px(12.0));
                l.offset_top = Some(LengthSpec::Px(9.0));
                l.pointer_events = Some(PointerEventsSpec::None);
                l.align_items = AlignSpec::Center;
            }))
            .children((view::widget(IconGlyph::new(SEARCH_ICON).size(15.0).style(
                nana_ui::runtime::NodeStyle {
                    foreground: Some(SemanticColorRole::Muted),
                    ..nana_ui::runtime::NodeStyle::default()
                },
            )),));

            let title_center = view::widget(
                Stack::row(0.0)
                    .width(LengthSpec::Px(376.0))
                    .height(LengthSpec::Px(TOP_CAPSULE_HEIGHT))
                    .with_layout(|l| {
                        l.position = PositionSpec::Relative;
                        l.align_items = AlignSpec::Center;
                    }),
            )
            .children((
                view::widget(search_field)
                    .model(search_sig)
                    .on_cx::<TextSubmitted>(|_, ev, cx| {
                        let q = ev.value.trim().to_owned();
                        if !q.is_empty() {
                            send_action(cx, AppAction::SearchBangumi(q));
                        }
                    }),
                search_icon,
            ));

            // Floating transparent AppTitleBar with NanaLive's Window Controls Capsule!
            let title_bar = view::widget(
                AppTitleBar::new("")
                    .transparent(true)
                    .controls_capsule(true)
                    .edge_inset(SpacingStep::Md)
                    .center_width(396.0),
            )
            .leading(leading_slot)
            .center(title_center)
            .trailing(trailing_slot);

            let top_chrome_band =
                view::widget(Stack::row(0.0).width(LengthSpec::Fill).with_layout(|l| {
                    l.padding_top = Some(LengthSpec::Px(10.0));
                    l.padding_bottom = Some(LengthSpec::Px(4.0));
                    l.flex_shrink = Some(0.0);
                    l.align_items = AlignSpec::Center;
                }))
                .children((title_bar,));

            // Left floating 54px Mode Capsule lane (vertically centered, Halo canvas breathes around it)
            let rail_lane = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Px(LEFT_RAIL_LANE_WIDTH))
                    .height(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                        l.justify_content = JustifySpec::Center;
                        l.padding_left = Some(LengthSpec::Px(12.0));
                        l.padding_right = Some(LengthSpec::Px(12.0));
                        l.flex_shrink = Some(0.0);
                    }),
            )
            .node_ref(rail_ref);

            // Right primary page workspace (reclaims ~140px over the old 200px sidebar!)
            let primary_body = view::widget(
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
            .node_ref(primary_ref);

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
            .children((rail_lane, primary_body));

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

            let mut overlay_host = OverlayHost::new();
            {
                let l = Arc::make_mut(&mut overlay_host.style.layout);
                l.set_absolute_fill();
                l.z_index = Some(900);
            }
            let overlay_view = view::widget(overlay_host)
                .entity_ref(overlay_ref)
                .children((palette_view, new_dl_view));

            // Floating Halo Toasts
            let mut toast_corner = ToastStack::new().max_visible(3).label("Anineko 通知");
            toast_corner.style.layout_mut().position = PositionSpec::Absolute;
            toast_corner.style.layout_mut().z_index = Some(1200);
            let toast_view = view::widget(toast_corner).entity_ref(toast_ref);

            let root = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .height(LengthSpec::Fill)
                    .surface(SemanticColorRole::Background)
                    .with_layout(|l| {
                        l.position = PositionSpec::Relative;
                        l.align_items = AlignSpec::Stretch;
                    }),
            )
            .children((top_chrome_band, main_row, overlay_view, toast_view));

            view::with_refs(
                root,
                (
                    leading_ref,
                    trailing_ref,
                    rail_ref,
                    primary_ref,
                    overlay_ref,
                    palette_ref,
                    dialog_ref,
                    toast_ref,
                ),
            )
        })?;

        let mut shell = Self {
            app,
            document,
            textures: TextureStore::new(),
            compiled_theme,
            title_leading_host: leading_host,
            title_trailing_host: trailing_host,
            mode_rail_host: rail_host,
            primary_host,
            overlay_host: overlay_entity,
            mounted_leading: None,
            mounted_trailing: None,
            mounted_rail: None,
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
        shell.remount_chrome()?;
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

    /// Reinstalls the compiled Halo `ThemeDefinition` for the current appearance.
    pub(crate) fn install_halo_theme(&mut self) -> Result<(), FrameworkError> {
        let appearance = resolve_theme(self.app.settings.theme);
        let compiled = compile_halo_theme(appearance);
        self.document
            .context_mut()
            .set_theme_tokens(Arc::clone(&compiled))?;
        self.compiled_theme = compiled;
        Ok(())
    }

    /// Applies an [`AppAction`], refreshes floating capsules, remounts the active page view,
    /// synchronizes overlays & toasts, and installs Halo theme updates immediately.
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

        if self.app.settings.theme != prev_theme {
            self.install_halo_theme()?;
        }

        if needs_page_remount {
            self.remount_chrome()?;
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

    fn remount_chrome(&mut self) -> Result<(), FrameworkError> {
        let appearance = resolve_theme(self.app.settings.theme);
        let colorful = self.app.settings.colorful_domains;
        let rail_snap = ModeRailSnapshot {
            route: self.app.route,
            previous_route: self.app.previous_route,
            active_dl_count: self.app.active_download_count(),
            appearance,
            colorful_domains: colorful,
        };

        let leading_view = build_top_leading_capsule(&self.app, appearance, colorful);
        let trailing_view = build_top_trailing_capsule(&self.app, appearance);

        let cx = self.document.context_mut();
        if let Some(prev) = self.mounted_leading.take() {
            prev.unmount(cx)?;
        }
        if let Some(prev) = self.mounted_trailing.take() {
            prev.unmount(cx)?;
        }
        if let Some(prev) = self.mounted_rail.take() {
            prev.unmount(cx)?;
        }

        self.mounted_leading = Some(cx.mount_view(self.title_leading_host, || leading_view)?);
        self.mounted_trailing = Some(cx.mount_view(self.title_trailing_host, || trailing_view)?);
        self.mounted_rail =
            Some(cx.mount_view(self.mode_rail_host, || build_mode_rail(rail_snap))?);
        Ok(())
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

    fn sync_overlay(
        &mut self,
        overlay_node: StableNodeId,
        open: bool,
    ) -> Result<(), FrameworkError> {
        let host = self.overlay_host;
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
                let _ = self.remount_chrome();
                let _ = self.remount_active_page();
                let _ = self.document.context_mut().flush_reactive();
                needs_redraw = true;
            }
        }

        // 2. Poll live DownloadManager & MediaPlayer snapshots.
        if self.app.tick_live_services() {
            let _ = self.remount_chrome();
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

    fn theme(&self) -> Arc<CompiledTheme> {
        Arc::clone(&self.compiled_theme)
    }

    fn theme_mode(&self) -> ThemeAppearance {
        resolve_theme(self.app.settings.theme)
    }

    fn window_background(&self) -> Option<nana_ui::SemanticColor> {
        Some(halo_theme::palette(self.theme_mode()).background)
    }

    fn window_material_mode(&self) -> MaterialEffect {
        match self.app.settings.window_material {
            WindowMaterialPreference::Mica => MaterialEffect::Mica,
            WindowMaterialPreference::Acrylic => MaterialEffect::Acrylic,
            WindowMaterialPreference::Solid => MaterialEffect::Solid,
        }
    }
}

/// Top-left floating Halo capsule:
/// - Default: `[ ✨ Anineko ]` brand pill
/// - Watch page: `[ ← 返回 | 番剧名 ]` with an internal vertical hairline!
fn build_top_leading_capsule(
    app: &AninekoApp,
    appearance: ThemeAppearance,
    colorful: bool,
) -> view::AnyView {
    if matches!(app.route, Route::Watch(_)) {
        let title = app.active_watch_subject().display_title().to_owned();
        let mut back_btn = ghost_button("返回", ControlSize::Small).icon(BACK_ICON);
        back_btn.style.radius = Some(RadiusTier::Full);
        {
            let l = Arc::make_mut(&mut back_btn.style.layout);
            l.height = Some(LengthSpec::Px(26.0));
            l.min_height = Some(LengthSpec::Px(26.0));
            l.padding_left = Some(LengthSpec::Px(8.0));
            l.padding_right = Some(LengthSpec::Px(10.0));
            l.flex_shrink = Some(0.0);
        }

        let mut title_text =
            styled_text(title, TypeRole::Body, TextWeight::Semibold, None, Some(1));
        {
            let l = Arc::make_mut(&mut title_text.style.layout);
            l.max_width = Some(LengthSpec::Px(240.0));
            l.white_space = WhiteSpaceSpec::Nowrap;
        }

        let plate = floating_capsule(6.0).with_layout(|l| {
            l.height = Some(LengthSpec::Px(TOP_CAPSULE_HEIGHT));
            l.padding_left = Some(LengthSpec::Px(4.0));
            l.padding_right = Some(LengthSpec::Px(14.0));
        });

        return view::widget(plate)
            .children((
                view::widget(back_btn).on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::GoBack);
                }),
                capsule_v_divider(16.0),
                view::widget(title_text),
            ))
            .into_any();
    }

    let active_domain = match app.route {
        Route::Tracking | Route::Watch(_) => AninekoDomain::Tracking,
        Route::Discover => AninekoDomain::Discover,
        Route::Cache => AninekoDomain::Cache,
        Route::Settings => AninekoDomain::Settings,
    };
    let tone = domain_tone(active_domain, appearance, colorful);
    let pal = palette(appearance);

    let mut emblem_glyph = IconGlyph::new(SPARKLES_ICON).size(13.0);
    Arc::make_mut(&mut emblem_glyph.style.layout)
        .paint_colors
        .color = Some(paint_color(pal.accent_text));

    let emblem = view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(24.0))
            .height(LengthSpec::Px(24.0))
            .radius(RadiusTier::Full)
            .with_layout(move |l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::Center;
                l.flex_shrink = Some(0.0);
                l.paint_colors.background = Some(paint_color(tone.solid));
            }),
    )
    .children((view::widget(emblem_glyph),));

    let mut wordmark = styled_text("Anineko", TypeRole::Body, TextWeight::Bold, None, Some(1));
    Arc::make_mut(&mut wordmark.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    let plate = floating_capsule(8.0).with_layout(|l| {
        l.height = Some(LengthSpec::Px(TOP_CAPSULE_HEIGHT));
        l.padding_left = Some(LengthSpec::Px(5.0));
        l.padding_right = Some(LengthSpec::Px(14.0));
    });

    view::widget(plate)
        .children((emblem, view::widget(wordmark)))
        .into_any()
}

/// Top-right status & quick theme-toggle floating capsule: `[ ● Bangumi · Sena | ☀/☾ ]`.
fn build_top_trailing_capsule(app: &AninekoApp, appearance: ThemeAppearance) -> view::AnyView {
    let is_dark = appearance == ThemeAppearance::Dark;
    let connected = app.settings.bangumi.connected;
    let badge_text = if connected {
        let name = app
            .settings
            .bangumi
            .nickname
            .as_deref()
            .or(app.settings.bangumi.username.as_deref())
            .unwrap_or("Bangumi");
        format!("Bangumi · {name}")
    } else {
        "Bangumi 未登录".into()
    };

    let mut status_label = meta_text(
        badge_text,
        if connected {
            SemanticColorRole::Text
        } else {
            SemanticColorRole::Muted
        },
    );
    Arc::make_mut(&mut status_label.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    let mut theme_btn =
        IconButton::new(if is_dark { SUN_ICON } else { MOON_ICON }, "切换深浅色主题")
            .kind(ButtonKind::Ghost)
            .size(ControlSize::Small)
            .with_tooltip(if is_dark {
                "切换至 Halo 浅色模式"
            } else {
                "切换至 Halo 深色模式"
            });
    theme_btn.icon_size = Some(15.0);
    theme_btn.style.radius = Some(RadiusTier::Full);
    {
        let l = Arc::make_mut(&mut theme_btn.style.layout);
        l.width = Some(LengthSpec::Px(26.0));
        l.min_width = Some(LengthSpec::Px(26.0));
        l.height = Some(LengthSpec::Px(26.0));
        l.min_height = Some(LengthSpec::Px(26.0));
        l.paint.border_radii = Some(full_pill_radii());
    }

    let plate = floating_capsule(8.0).with_layout(|l| {
        l.height = Some(LengthSpec::Px(TOP_CAPSULE_HEIGHT));
        l.padding_left = Some(LengthSpec::Px(12.0));
        l.padding_right = Some(LengthSpec::Px(4.0));
    });

    view::widget(plate)
        .children((
            status_dot(if connected {
                SemanticColorRole::Success
            } else {
                SemanticColorRole::Muted
            }),
            view::widget(status_label),
            capsule_v_divider(16.0),
            view::widget(theme_btn).on_cx::<Activate>(|_, _, cx| {
                cx.dispatch_program_all(UiMsg::ToggleThemeQuick);
            }),
        ))
        .into_any()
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
