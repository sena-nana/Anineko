//! Unified Animeko Watch Page (`Route::Watch(SubjectId)`) — Clear Azure Blue Capsule Identity.
//!
//! Layout:
//! - Left primary column (~68%, scrollable):
//!   - Rounded `Lg` (`15px`) 16:9 cinema viewport (`HostTexture` + subtle title/buffer pill)
//!   - Clean single-progress-bar rounded transport dock (`MediaTransportBar`)
//!   - Clean rounded metadata card (real Bangumi poster, 5-state collection pills, playful
//!     azure-blue/soft-azure action pills `批量缓存未看集` / `转永久保留` / `标记本集已看`, tags & synopsis)
//! - Right column (`376px`):
//!   - Clean, directly readable **full-pill text tabs** (`选集` | `数据源` — clearly labeled
//!     with icon + text and active solid azure blue pill!)
//!   - Clean rounded panel with a top-right capsule mode switcher (`列表` | `格子`) toggling
//!     mutually exclusively between single-line episode rows (with watch/download status icons)
//!     and the 5-state pill episode grid.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, EpisodeDisplayMode, NewDownloadDraft, PLAYBACK_SPEED_PRESETS,
    PlaybackState, Route, SkipSegmentSource, TrackKind, WatchOverlayPanel, WatchSideTab,
    WatchViewportMode, format_bytes, format_episode_compact_label, format_episode_heading,
    format_speed,
};
use anineko_core::{
    Anime4kPreset, CollectionStatus, EpisodeInfo, EpisodeStatus, HdrPreference, SourceProtocol,
    StorageIntent, SuperResolutionPreference,
};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, Signal, callout, empty_state, signal};
use nana_ui::runtime::{
    Activate, AlignSpec, AppContext, Button, ContentFit, ControlSize, Entity, FlexWrap,
    FrameworkError, GpuTextureView, IconButton, JustifySpec, LengthSpec, ListItem,
    MediaTransportBar, MediaTransportDensity, MediaTransportEvent, MediaTransportPlacement,
    MountedView, OverflowSpec, PointerEventsSpec, PointerHoverChanged, PositionSpec, RadiusTier,
    ScrollAxes, ScrollView, SemanticColorRole, StableNodeId, Stack, StatusTone, TextChanged,
    TextInput, Thumbnail, WhiteSpaceSpec,
};
use nana_ui::theme::{
    ElevationRole, SemanticColorMix, SpacingRole, SpacingStep, TextWeight, TypeRole,
};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar, capsule_tab_bar_fill, filter_pill,
    full_pill_radii, status_dot, subtle_row, surface_card, warning_pill_badge,
};
use crate::design::{
    ALERT_TRIANGLE_ICON, CHECK_ICON, CIRCLE_ARROW_DOWN_ICON, CIRCLE_CHECK_ICON, CIRCLE_ICON,
    CLOCK_ICON, CLOSE_ICON, CLOUD_DOWNLOAD_ICON, DOWNLOAD_ICON, FOLDER_OPEN_ICON,
    FULLSCREEN_EXIT_ICON, FULLSCREEN_ICON, HDR_ICON, LAYOUT_GRID_ICON, LIST_ICON,
    PAGE_FULLSCREEN_ICON, PIP_EXIT_ICON, PIP_ICON, PLAY_ICON, PLAYLIST_ICON, REFRESH_ICON,
    SERVER_ICON, VSR_ICON, apply_cinema_canvas_style, apply_media_scrim_style, body_text,
    hairline_divider, meta_text, muted_text, on_media_text, primary_button, quiet_badge,
    secondary_button, styled_text, transport_icons,
};
use crate::textures::{PLAYER_FRAME_SLOT, poster_slot};
use crate::views::{UiMsg, send_action};

/// Mounted playback widget handle enabling zero-remount in-place progress/state and overlay
/// visibility updates without unmounting `GpuTextureView`, episode lists, or pointer hover state.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WatchPlaybackHandle {
    pub transport: Entity<MediaTransportBar>,
    pub pip_edge_progress: Option<Entity<Stack>>,
    pub stage_node: StableNodeId,
    pub overlay_visible: Signal<bool>,
    pub edge_progress_visible: Option<Signal<bool>>,
}

/// Mounts the active Watch page and returns the mounted view together with handles for in-place
/// playback and overlay visibility updates.
pub(crate) fn mount_watch(
    cx: &mut AppContext,
    host: StableNodeId,
    app: &AninekoApp,
    initial_overlay_visible: bool,
) -> Result<(MountedView, WatchPlaybackHandle), FrameworkError> {
    let overlay_visible = signal(initial_overlay_visible);

    if app.watch_viewport_mode == WatchViewportMode::Pip {
        let edge_progress_visible = signal(!initial_overlay_visible);
        let (mounted, (bar_entity, fill_entity, stage_node)) = cx.mount_view(host, || {
            let bar_ref = view::entity_ref::<MediaTransportBar>();
            let fill_ref = view::entity_ref::<Stack>();
            let stage_ref = view::node_ref();
            let root = build_pip_mini_view(
                app,
                overlay_visible,
                edge_progress_visible,
                Some(bar_ref),
                Some(fill_ref),
                Some(stage_ref),
            );
            view::with_refs(root, (bar_ref, fill_ref, stage_ref))
        })?;
        return Ok((
            mounted,
            WatchPlaybackHandle {
                transport: bar_entity,
                pip_edge_progress: Some(fill_entity),
                stage_node,
                overlay_visible,
                edge_progress_visible: Some(edge_progress_visible),
            },
        ));
    }

    let (mounted, (bar_entity, stage_node)) = cx.mount_view(host, || {
        let bar_ref = view::entity_ref::<MediaTransportBar>();
        let stage_ref = view::node_ref();
        let root = match app.watch_viewport_mode {
            WatchViewportMode::Normal => {
                build_normal_watch_view(app, overlay_visible, Some(bar_ref), Some(stage_ref))
            }
            WatchViewportMode::PageFullscreen | WatchViewportMode::MonitorFullscreen => {
                build_fullscreen_cinema_view(app, overlay_visible, Some(bar_ref), Some(stage_ref))
            }
            WatchViewportMode::Pip => unreachable!("handled above"),
        };
        view::with_refs(root, (bar_ref, stage_ref))
    })?;
    Ok((
        mounted,
        WatchPlaybackHandle {
            transport: bar_entity,
            pip_edge_progress: None,
            stage_node,
            overlay_visible,
            edge_progress_visible: None,
        },
    ))
}

#[allow(dead_code)]
pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let initial_visible = app.should_show_watch_overlay();
    let overlay_visible = signal(initial_visible);
    match app.watch_viewport_mode {
        WatchViewportMode::Normal => build_normal_watch_view(app, overlay_visible, None, None),
        WatchViewportMode::PageFullscreen | WatchViewportMode::MonitorFullscreen => {
            build_fullscreen_cinema_view(app, overlay_visible, None, None)
        }
        WatchViewportMode::Pip => {
            let edge_progress_visible = signal(!initial_visible);
            build_pip_mini_view(
                app,
                overlay_visible,
                edge_progress_visible,
                None,
                None,
                None,
            )
        }
    }
}

fn build_normal_watch_view(
    app: &AninekoApp,
    overlay_visible: Signal<bool>,
    bar_ref: Option<view::EntityRef<MediaTransportBar>>,
    stage_ref: Option<view::NodeRef>,
) -> view::AnyView {
    let left_col = build_left_column(app, overlay_visible, bar_ref, stage_ref);
    let right_panel = build_right_panel(app);

    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xl)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .padding_step(SpacingStep::Page, SpacingStep::Lg)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((left_col, right_panel))
    .into_any()
}

/// Full-bleed cinema stage shared by `PageFullscreen` and `MonitorFullscreen`.
fn build_fullscreen_cinema_view(
    app: &AninekoApp,
    overlay_visible: Signal<bool>,
    bar_ref: Option<view::EntityRef<MediaTransportBar>>,
    stage_ref: Option<view::NodeRef>,
) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();
    let is_monitor_fs = app.watch_viewport_mode == WatchViewportMode::MonitorFullscreen;
    let mode_label = app.watch_viewport_mode.label_zh();

    let mut video_tex = GpuTextureView::new(PLAYER_FRAME_SLOT).contain();
    video_tex.corner_radius = 0.0;
    {
        let l = Arc::make_mut(&mut video_tex.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
    }

    let left_badge_stack = Stack::row(0.0)
        .gap_step(SpacingStep::Sm)
        .padding_step(SpacingStep::Md, SpacingStep::Xs)
        .radius(RadiusTier::Full)
        .with_layout(|l| {
            l.align_items = AlignSpec::Center;
            apply_media_scrim_style(l, 0.80, 0.12);
        });
    let left_badge = view::widget(left_badge_stack)
    .children((
        accent_pill_badge(mode_label, true),
        view::widget(on_media_text(
            format!(
                "{} · {}",
                subject.display_title(),
                format_episode_heading(pb.episode_number, &pb.episode_title)
            ),
            TypeRole::Body,
            TextWeight::Semibold,
            Some(1),
        )),
        view::widget(on_media_text(
            if pb.download_id.is_none() && pb.buffer_speed_bps == 0 {
                "本地文件 · 已就绪".to_owned()
            } else {
                format!(
                    "缓冲 +{}s (↓ {})",
                    pb.buffer_ahead_secs(),
                    format_speed(pb.buffer_speed_bps)
                )
            },
            TypeRole::Meta,
            TextWeight::Regular,
            Some(1),
        )),
    ));

    let pip_btn = overlay_action_pill("画中画", PIP_ICON, false, |cx| {
        send_action(cx, AppAction::TogglePip);
    });
    let alt_fs_btn = if is_monitor_fs {
        overlay_action_pill("页面全屏", PAGE_FULLSCREEN_ICON, false, |cx| {
            send_action(cx, AppAction::TogglePageFullscreen);
        })
    } else {
        overlay_action_pill("显示器全屏", FULLSCREEN_ICON, false, |cx| {
            send_action(cx, AppAction::ToggleMonitorFullscreen);
        })
    };
    let exit_btn = overlay_action_pill("退出全屏", FULLSCREEN_EXIT_ICON, true, |cx| {
        send_action(cx, AppAction::ExitSpecialViewportMode);
    });

    let right_controls = view::widget(Stack::row(8.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((pip_btn, alt_fs_btn, exit_btn));

    let top_header = view::widget(Stack::row(12.0).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_top = Some(LengthSpec::Px(14.0));
        l.offset_left = Some(LengthSpec::Px(18.0));
        l.offset_right = Some(LengthSpec::Px(18.0));
        l.align_items = AlignSpec::Center;
        l.justify_content = JustifySpec::SpaceBetween;
        l.z_index = Some(25);
    }))
    .children((left_badge, right_controls));

    let mut bar = MediaTransportBar::new()
        .density(MediaTransportDensity::Stacked)
        .placement(MediaTransportPlacement::Overlay)
        .max_width(980.0)
        .icons(transport_icons())
        .show_play(true)
        .show_fullscreen(true);
    bar.playing = pb.state == PlaybackState::Playing;
    bar.fullscreen = is_monitor_fs;
    bar.position = pb.position_secs;
    bar.duration = pb.duration_secs;
    bar.volume = f64::from(pb.volume) * 100.0;
    bar.muted = pb.muted;
    bar.seekable = true;

    let source_pill = quiet_badge(
        &pb.source_label,
        SemanticColorRole::Subtle,
        SemanticColorRole::Muted,
    );
    let trailing_controls = build_transport_trailing_controls(app, true);

    let mut transport = view::widget(bar)
        .leading(source_pill)
        .trailing(trailing_controls)
        .visible(overlay_visible)
        .on_cx::<MediaTransportEvent>(|_, ev, cx| handle_transport_event(ev, cx));
    if let Some(r) = bar_ref {
        transport = transport.entity_ref(r);
    }

    let mut stage_children = vec![
        view::widget(video_tex).into_any(),
        top_header.visible(overlay_visible).into_any(),
        transport.into_any(),
    ];
    if let Some(overlay_card) = build_watch_overlay_card(app) {
        let wrapped = view::widget(Stack::column(0.0).with_layout(|l| {
            l.position = PositionSpec::Absolute;
            l.offset_right = Some(LengthSpec::Px(24.0));
            l.offset_bottom = Some(LengthSpec::Px(96.0));
            l.width = Some(LengthSpec::Px(420.0));
            l.z_index = Some(28);
        }))
        .children((overlay_card,))
        .visible(overlay_visible);
        stage_children.push(wrapped.into_any());
    }
    if let Some(skip_pill) = build_skip_op_ed_banner(app) {
        stage_children.push(skip_pill);
    }
    if let Some(countdown_pill) = build_auto_next_countdown_banner(app) {
        stage_children.push(countdown_pill);
    }

    let stage_stack = Stack::column(0.0)
        .width(LengthSpec::Fill)
        .height(LengthSpec::Fill)
        .hittable()
        .with_layout(|l| {
            l.position = PositionSpec::Relative;
            l.overflow_x = OverflowSpec::Hidden;
            l.overflow_y = OverflowSpec::Hidden;
            l.pointer_events = Some(PointerEventsSpec::Auto);
            apply_cinema_canvas_style(l);
        });
    let mut stage = view::widget(stage_stack)
    .on_cx::<PointerHoverChanged>(|_, ev, cx| {
        send_action(cx, AppAction::SetWatchStageHovered(ev.hovered))
    })
    .children(stage_children);
    if let Some(r) = stage_ref {
        stage = stage.node_ref(r);
    }
    stage.into_any()
}

/// Compact always-on-top Picture-in-Picture (`480×270`) mini-player view.
fn build_pip_mini_view(
    app: &AninekoApp,
    overlay_visible: Signal<bool>,
    edge_progress_visible: Signal<bool>,
    bar_ref: Option<view::EntityRef<MediaTransportBar>>,
    fill_ref: Option<view::EntityRef<Stack>>,
    stage_ref: Option<view::NodeRef>,
) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();

    let mut video_tex = GpuTextureView::new(PLAYER_FRAME_SLOT).contain();
    video_tex.corner_radius = 0.0;
    {
        let l = Arc::make_mut(&mut video_tex.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
    }

    let mut pip_title = on_media_text(
        format!(
            "{} · 第 {} 话",
            subject.display_title(),
            pb.episode_number.round() as u32
        ),
        TypeRole::Meta,
        TextWeight::Semibold,
        Some(1),
    );
    {
        let l = Arc::make_mut(&mut pip_title.style.layout);
        l.max_width = Some(LengthSpec::Px(260.0));
        l.white_space = WhiteSpaceSpec::Nowrap;
        l.text_overflow_ellipsis = true;
        l.overflow_x = OverflowSpec::Hidden;
    }

    let drag_badge_stack = Stack::row(0.0)
        .gap_step(SpacingStep::Xs)
        .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
        .radius(RadiusTier::Full)
        .with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.pointer_events = Some(PointerEventsSpec::None);
            apply_media_scrim_style(l, 0.78, 0.0);
        });
    let drag_badge = view::widget(drag_badge_stack)
    .children((
        status_dot(SemanticColorRole::Accent),
        view::widget(pip_title),
    ));

    let restore_btn = pip_icon_button(PIP_EXIT_ICON, "还原主窗口 (P / Esc)", |cx| {
        send_action(cx, AppAction::ExitSpecialViewportMode);
    });
    let close_btn = pip_icon_button(CLOSE_ICON, "关闭画中画并暂停", |cx| {
        send_action(cx, AppAction::ClosePipAndPause);
    });

    let top_actions = view::widget(Stack::row(6.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((restore_btn, close_btn));

    let top_strip = view::widget(Stack::row(8.0).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_top = Some(LengthSpec::Px(8.0));
        l.offset_left = Some(LengthSpec::Px(10.0));
        l.offset_right = Some(LengthSpec::Px(10.0));
        l.align_items = AlignSpec::Center;
        l.justify_content = JustifySpec::SpaceBetween;
        l.z_index = Some(25);
    }))
    .children((drag_badge, top_actions))
    .visible(overlay_visible);

    let mut bar = MediaTransportBar::new()
        .density(MediaTransportDensity::Stacked)
        .placement(MediaTransportPlacement::Overlay)
        .max_width(456.0)
        .icons(transport_icons())
        .show_play(true)
        .show_fullscreen(true);
    bar.playing = pb.state == PlaybackState::Playing;
    bar.position = pb.position_secs;
    bar.duration = pb.duration_secs;
    bar.volume = f64::from(pb.volume) * 100.0;
    bar.muted = pb.muted;
    bar.seekable = true;

    let mut transport = view::widget(bar)
        .visible(overlay_visible)
        .on_cx::<MediaTransportEvent>(|_, ev, cx| handle_transport_event(ev, cx));
    if let Some(r) = bar_ref {
        transport = transport.entity_ref(r);
    }

    let progress_pct = if pb.duration_secs > 0.0 {
        ((pb.position_secs / pb.duration_secs) * 100.0).clamp(0.0, 100.0) as f32
    } else {
        0.0
    };
    let mut fill = view::widget(
        Stack::row(0.0)
            .surface(SemanticColorRole::Accent)
            .height(LengthSpec::Percent(100.0))
            .with_layout(move |l| {
                l.width = Some(LengthSpec::Percent(progress_pct));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    );
    if let Some(r) = fill_ref {
        fill = fill.entity_ref(r);
    }
    let edge_track = Stack::row(0.0).height(LengthSpec::Px(3.0)).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_right = Some(LengthSpec::Px(0.0));
        l.offset_bottom = Some(LengthSpec::Px(0.0));
        l.pointer_events = Some(PointerEventsSpec::None);
        l.z_index = Some(20);
        apply_media_scrim_style(l, 0.45, 0.0);
    });
    let edge_progress = view::widget(edge_track)
        .children((fill,))
        .visible(edge_progress_visible);

    let pip_children = vec![
        view::widget(video_tex).into_any(),
        top_strip.into_any(),
        transport.into_any(),
        edge_progress.into_any(),
    ];

    let stage_stack = Stack::column(0.0)
        .width(LengthSpec::Fill)
        .height(LengthSpec::Fill)
        .hittable()
        .with_layout(|l| {
            l.position = PositionSpec::Relative;
            l.overflow_x = OverflowSpec::Hidden;
            l.overflow_y = OverflowSpec::Hidden;
            l.pointer_events = Some(PointerEventsSpec::Auto);
            apply_cinema_canvas_style(l);
        });
    let mut stage = view::widget(stage_stack)
    .on_cx::<PointerHoverChanged>(|_, ev, cx| {
        send_action(cx, AppAction::SetWatchStageHovered(ev.hovered))
    })
    .children(pip_children);
    if let Some(r) = stage_ref {
        stage = stage.node_ref(r);
    }
    stage.into_any()
}

fn handle_transport_event(
    ev: &MediaTransportEvent,
    cx: &mut nana_ui::runtime::ViewContext<'_, MediaTransportBar>,
) {
    match ev {
        MediaTransportEvent::PlayPause => send_action(cx, AppAction::TogglePlayback),
        MediaTransportEvent::Seek(pos) => send_action(cx, AppAction::SeekPlayback(*pos)),
        MediaTransportEvent::Volume(v) => {
            send_action(cx, AppAction::SetVolume((*v as f32) / 100.0));
        }
        MediaTransportEvent::Mute(_) => send_action(cx, AppAction::ToggleMute),
        MediaTransportEvent::Fullscreen => send_action(cx, AppAction::ToggleMonitorFullscreen),
        _ => {}
    }
}

fn overlay_action_pill(
    label: &'static str,
    icon: nana_ui::Icon,
    primary: bool,
    on_click: impl Fn(&mut nana_ui::runtime::ViewContext<'_, Button>) + Send + 'static,
) -> view::AnyView {
    let mut btn = Button::new(label)
        .kind(if primary {
            ButtonKind::Primary
        } else {
            ButtonKind::Ghost
        })
        .size(ControlSize::Small)
        .icon(icon)
        .icon_size(14.0);
    btn.style.radius = Some(RadiusTier::Full);
    if primary {
        btn.style.background = Some(SemanticColorRole::Accent);
        btn.style.foreground = Some(SemanticColorRole::AccentText);
    } else {
        btn = btn.colors_from_style();
        btn.style.foreground = Some(SemanticColorRole::OnMedia);
    }
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.height = Some(LengthSpec::Px(30.0));
        l.min_height = Some(LengthSpec::Px(30.0));
        l.padding_left = Some(LengthSpec::Px(11.0));
        l.padding_right = Some(LengthSpec::Px(12.0));
        l.flex_shrink = Some(0.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
        if !primary {
            apply_media_scrim_style(l, 0.80, 0.14);
        }
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

fn pip_icon_button(
    icon: nana_ui::Icon,
    tooltip: &'static str,
    on_click: impl Fn(&mut nana_ui::runtime::ViewContext<'_, IconButton>) + Send + 'static,
) -> view::AnyView {
    let mut btn = IconButton::new(icon, tooltip)
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small)
        .icon_size(14.0)
        .with_tooltip(tooltip)
        .colors_from_style();
    btn.style.radius = Some(RadiusTier::Full);
    btn.style.foreground = Some(SemanticColorRole::OnMedia);
    btn.style.interaction.hovered.background = Some(SemanticColorRole::Accent);
    btn.style.interaction.hovered.foreground = Some(SemanticColorRole::AccentText);
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.width = Some(LengthSpec::Px(26.0));
        l.min_width = Some(LengthSpec::Px(26.0));
        l.height = Some(LengthSpec::Px(26.0));
        l.min_height = Some(LengthSpec::Px(26.0));
        l.flex_shrink = Some(0.0);
        l.paint.border_radii = Some(full_pill_radii());
        apply_media_scrim_style(l, 0.80, 0.16);
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

fn transport_icon_button(
    icon: nana_ui::Icon,
    tooltip: &'static str,
    active: bool,
    on_click: impl Fn(&mut nana_ui::runtime::ViewContext<'_, IconButton>) + Send + 'static,
) -> view::AnyView {
    let mut btn = IconButton::new(icon, tooltip)
        .kind(if active {
            ButtonKind::Subtle
        } else {
            ButtonKind::Ghost
        })
        .size(ControlSize::Small)
        .icon_size(15.0)
        .with_tooltip(tooltip)
        .colors_from_style();
    btn.style.radius = Some(RadiusTier::Full);
    if active {
        btn.style.background = Some(SemanticColorRole::Selected);
        btn.style.foreground = Some(SemanticColorRole::AccentOnSoft);
    } else {
        btn.style.foreground = Some(SemanticColorRole::Muted);
    }
    btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
    btn.style.interaction.pressed.background = Some(SemanticColorRole::Active);
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.width = Some(LengthSpec::Px(28.0));
        l.min_width = Some(LengthSpec::Px(28.0));
        l.height = Some(LengthSpec::Px(28.0));
        l.min_height = Some(LengthSpec::Px(28.0));
        l.flex_shrink = Some(0.0);
        l.paint.border_radii = Some(full_pill_radii());
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

fn transport_status_pill(
    label: String,
    icon: nana_ui::Icon,
    active: bool,
    warning: bool,
    on_click: impl Fn(&mut nana_ui::runtime::ViewContext<'_, Button>) + Send + 'static,
) -> view::AnyView {
    let mut btn = Button::new(label)
        .kind(if warning || active {
            ButtonKind::Subtle
        } else {
            ButtonKind::Ghost
        })
        .size(ControlSize::Small)
        .icon(icon)
        .icon_size(13.0)
        .colors_from_style();
    btn.style.radius = Some(RadiusTier::Full);
    if warning {
        btn.style.background = Some(SemanticColorRole::WarningSoft);
        btn.style.foreground = Some(SemanticColorRole::Warning);
    } else if active {
        btn.style.background = Some(SemanticColorRole::Selected);
        btn.style.foreground = Some(SemanticColorRole::AccentOnSoft);
    } else {
        btn.style.background = Some(SemanticColorRole::Subtle);
        btn.style.foreground = Some(SemanticColorRole::Muted);
    }
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.height = Some(LengthSpec::Px(24.0));
        l.min_height = Some(LengthSpec::Px(24.0));
        l.padding_left = Some(LengthSpec::Px(8.0));
        l.padding_right = Some(LengthSpec::Px(9.0));
        l.flex_shrink = Some(0.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

fn format_speed_pill_label(speed: f64) -> String {
    if (speed - 1.0).abs() < 0.01 {
        "1.0x".to_owned()
    } else if (speed * 10.0).fract().abs() < 0.05 {
        format!("{speed:.1}x")
    } else {
        format!("{speed:.2}x")
    }
}

fn build_transport_trailing_controls(app: &AninekoApp, in_fullscreen: bool) -> view::AnyView {
    let enh = &app.playback.enhancement;
    let vsr_pref = app.settings.player.super_resolution;
    let hdr_pref = app.settings.player.hdr_mode;

    let speed_active = (app.playback.speed - 1.0).abs() >= 0.01
        || app.watch_overlay_panel == WatchOverlayPanel::Speed;
    let speed_pill = transport_status_pill(
        format_speed_pill_label(app.playback.speed),
        CLOCK_ICON,
        speed_active,
        false,
        |cx| {
            send_action(
                cx,
                AppAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Speed),
            )
        },
    );

    let sub_count = app
        .playback
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Subtitle)
        .count();
    let tracks_label = if sub_count > 0 {
        format!("音轨/字幕 ({sub_count})")
    } else {
        "音轨/字幕".to_owned()
    };
    let tracks_active = app.watch_overlay_panel == WatchOverlayPanel::Tracks;
    let tracks_pill = transport_status_pill(tracks_label, LIST_ICON, tracks_active, false, |cx| {
        send_action(
            cx,
            AppAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Tracks),
        )
    });

    let enh_warning = (vsr_pref == SuperResolutionPreference::NvidiaVsr
        && enh.fallback_reason.is_some())
        || (hdr_pref == HdrPreference::Passthrough && !enh.display_hdr_supported);
    let enh_active = vsr_pref != SuperResolutionPreference::Off
        || hdr_pref != HdrPreference::Off
        || app.watch_overlay_panel == WatchOverlayPanel::Enhancement;
    let enh_label = if vsr_pref != SuperResolutionPreference::Off {
        format!("增强 · {}", enh.vsr_effective_label)
    } else {
        "增强".to_owned()
    };
    let enh_pill = transport_status_pill(enh_label, VSR_ICON, enh_active, enh_warning, |cx| {
        send_action(
            cx,
            AppAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Enhancement),
        )
    });

    let pip_active = app.watch_viewport_mode == WatchViewportMode::Pip;
    let pip_btn = transport_icon_button(
        if pip_active { PIP_EXIT_ICON } else { PIP_ICON },
        "画中画 (P)",
        pip_active,
        |cx| send_action(cx, AppAction::TogglePip),
    );

    let page_fs_active = app.watch_viewport_mode == WatchViewportMode::PageFullscreen;
    let page_fs_btn = transport_icon_button(
        PAGE_FULLSCREEN_ICON,
        if in_fullscreen && page_fs_active {
            "退出页面全屏 (T / W)"
        } else {
            "页面全屏 (T / W)"
        },
        page_fs_active,
        |cx| send_action(cx, AppAction::TogglePageFullscreen),
    );

    view::widget(Stack::row(5.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((speed_pill, tracks_pill, enh_pill, pip_btn, page_fs_btn))
    .into_any()
}

fn build_auto_next_countdown_banner(app: &AninekoApp) -> Option<view::AnyView> {
    let remaining = app.playback.auto_next_countdown_secs?;
    let secs = remaining.ceil().max(1.0) as u32;
    let msg = on_media_text(
        format!("本集已播完，将在 {secs} 秒后自动播放下一话"),
        TypeRole::Meta,
        TextWeight::Semibold,
        Some(1),
    );
    let play_now_btn = overlay_action_pill("立即播放", PLAY_ICON, true, |cx| {
        send_action(cx, AppAction::TriggerAutoNextNow);
    });
    let cancel_btn = overlay_action_pill("取消", CLOSE_ICON, false, |cx| {
        send_action(cx, AppAction::CancelAutoNext);
    });

    let countdown_stack = Stack::row(0.0)
        .gap_step(SpacingStep::Sm)
        .radius(RadiusTier::Full)
        .with_layout(|l| {
            l.position = PositionSpec::Absolute;
            l.offset_right = Some(LengthSpec::Px(16.0));
            l.offset_bottom = Some(LengthSpec::Px(16.0));
            l.padding_left = Some(LengthSpec::Px(14.0));
            l.padding_right = Some(LengthSpec::Px(10.0));
            l.padding_top = Some(LengthSpec::Px(7.0));
            l.padding_bottom = Some(LengthSpec::Px(7.0));
            l.align_items = AlignSpec::Center;
            l.z_index = Some(27);
            apply_media_scrim_style(l, 0.90, 0.16);
        });
    Some(
        view::widget(countdown_stack)
            .children((view::widget(msg), play_now_btn, cancel_btn))
            .into_any(),
    )
}

fn build_skip_op_ed_banner(app: &AninekoApp) -> Option<view::AnyView> {
    let seg = app.playback.active_skip_segment.as_ref()?;
    let source_tag = match seg.source {
        SkipSegmentSource::Chapter => "章节".to_owned(),
        SkipSegmentSource::AniSkip => "AniSkip".to_owned(),
        SkipSegmentSource::FixedFallback => format!("+{}s", app.settings.player.fixed_skip_secs),
    };
    let source_label = on_media_text(
        format!("{} · {source_tag}", seg.kind.label_zh()),
        TypeRole::Meta,
        TextWeight::Regular,
        Some(1),
    );
    let skip_btn = overlay_action_pill(seg.kind.skip_button_label_zh(), PLAY_ICON, true, |cx| {
        send_action(cx, AppAction::SkipOpEd)
    });

    let skip_stack = Stack::row(0.0)
        .gap_step(SpacingStep::Sm)
        .radius(RadiusTier::Full)
        .with_layout(|l| {
            l.position = PositionSpec::Absolute;
            l.offset_right = Some(LengthSpec::Px(16.0));
            l.offset_bottom = Some(LengthSpec::Px(64.0));
            l.padding_left = Some(LengthSpec::Px(14.0));
            l.padding_right = Some(LengthSpec::Px(10.0));
            l.padding_top = Some(LengthSpec::Px(7.0));
            l.padding_bottom = Some(LengthSpec::Px(7.0));
            l.align_items = AlignSpec::Center;
            l.z_index = Some(26);
            apply_media_scrim_style(l, 0.90, 0.16);
        });
    Some(
        view::widget(skip_stack)
            .children((view::widget(source_label), skip_btn))
            .into_any(),
    )
}

fn pill_rows(items: Vec<view::AnyView>) -> view::AnyView {
    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
    .children(items)
    .into_any()
}

fn build_watch_overlay_card(app: &AninekoApp) -> Option<view::AnyView> {
    if app.watch_overlay_panel == WatchOverlayPanel::None {
        return None;
    }

    let (title, body): (&str, view::AnyView) = match app.watch_overlay_panel {
        WatchOverlayPanel::None => return None,
        WatchOverlayPanel::Speed => {
            let mut pills = Vec::new();
            for &preset in &PLAYBACK_SPEED_PRESETS {
                let active = (app.playback.speed - preset).abs() < 0.02;
                let label = format_speed_pill_label(preset);
                let btn = if active {
                    primary_button(label, ControlSize::Small).icon(CHECK_ICON)
                } else {
                    secondary_button(label, ControlSize::Small)
                };
                pills.push(
                    view::widget(btn)
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(cx, AppAction::SetPlaybackSpeed(preset))
                        })
                        .into_any(),
                );
            }
            let row = view::widget(Stack::row(8.0).with_layout(|l| {
                l.align_items = AlignSpec::Center;
            }))
            .children(pills);
            let hint = muted_text("快捷键：[ / ] 步进变速，Backspace 恢复 1.0x");
            (
                "播放倍速",
                view::widget(Stack::column(8.0))
                    .children((row, view::widget(hint)))
                    .into_any(),
            )
        }
        WatchOverlayPanel::Tracks => {
            let audio_tracks: Vec<_> = app
                .playback
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Audio)
                .cloned()
                .collect();
            let sub_tracks: Vec<_> = app
                .playback
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Subtitle)
                .cloned()
                .collect();

            let mut audio_btns = Vec::new();
            if audio_tracks.is_empty() {
                audio_btns.push(view::widget(muted_text("暂无可选音轨")).into_any());
            } else {
                for t in audio_tracks {
                    let active = app.playback.active_audio_track == Some(t.id) || t.selected;
                    let mut label = t
                        .title
                        .clone()
                        .or_else(|| t.lang.clone())
                        .unwrap_or_else(|| format!("音轨 #{}", t.id));
                    if let Some(lang) = &t.lang
                        && !label.contains(lang)
                    {
                        label = format!("{label} ({lang})");
                    }
                    let id = t.id;
                    let btn = if active {
                        primary_button(label, ControlSize::Small).icon(CHECK_ICON)
                    } else {
                        secondary_button(label, ControlSize::Small)
                    };
                    audio_btns.push(
                        view::widget(btn)
                            .on_cx::<Activate>(move |_, _, cx| {
                                send_action(cx, AppAction::SelectAudioTrack(Some(id)))
                            })
                            .into_any(),
                    );
                }
            }

            let mut sub_btns = Vec::new();
            let off_active = app.playback.active_subtitle_track.is_none();
            let off_btn = if off_active {
                primary_button("关闭字幕", ControlSize::Small).icon(CLOSE_ICON)
            } else {
                secondary_button("关闭字幕", ControlSize::Small)
            };
            sub_btns.push(
                view::widget(off_btn)
                    .on_cx::<Activate>(|_, _, cx| {
                        send_action(cx, AppAction::SelectSubtitleTrack(None))
                    })
                    .into_any(),
            );
            for t in sub_tracks {
                let active = app.playback.active_subtitle_track == Some(t.id) || t.selected;
                let mut label = t
                    .title
                    .clone()
                    .or_else(|| t.lang.clone())
                    .unwrap_or_else(|| format!("字幕 #{}", t.id));
                if t.external {
                    label = format!("[外挂] {label}");
                }
                let id = t.id;
                let btn = if active {
                    primary_button(label, ControlSize::Small).icon(CHECK_ICON)
                } else {
                    secondary_button(label, ControlSize::Small)
                };
                sub_btns.push(
                    view::widget(btn)
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(cx, AppAction::SelectSubtitleTrack(Some(id)))
                        })
                        .into_any(),
                );
            }
            let ext_btn = view::widget(
                secondary_button("加载外挂字幕...", ControlSize::Small).icon(FOLDER_OPEN_ICON),
            )
            .on_cx::<Activate>(|_, _, cx| {
                cx.dispatch_program_all(UiMsg::PickExternalSubtitle);
            })
            .into_any();
            sub_btns.push(ext_btn);

            (
                "音轨与字幕切换",
                view::widget(Stack::column(0.0).gap_step(SpacingStep::Sm))
                    .children((
                        view::widget(styled_text(
                            "音轨 (快捷键 A)",
                            TypeRole::Meta,
                            TextWeight::Semibold,
                            None,
                            None,
                        )),
                        pill_rows(audio_btns),
                        view::widget(styled_text(
                            "字幕 (快捷键 S)",
                            TypeRole::Meta,
                            TextWeight::Semibold,
                            None,
                            None,
                        )),
                        pill_rows(sub_btns),
                    ))
                    .into_any(),
            )
        }
        WatchOverlayPanel::Enhancement => {
            let enh = &app.playback.enhancement;
            let vsr_pref = app.settings.player.super_resolution;
            let hdr_pref = app.settings.player.hdr_mode;

            let vsr_btn = view::widget(
                secondary_button(
                    format!("超分策略：{}", vsr_pref.label_zh()),
                    ControlSize::Small,
                )
                .icon(VSR_ICON),
            )
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::CycleSuperResolution));
            let hdr_btn = view::widget(
                secondary_button(
                    format!("HDR 模式：{}", hdr_pref.label_zh()),
                    ControlSize::Small,
                )
                .icon(HDR_ICON),
            )
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::CycleHdrMode));
            let detail_pills = if vsr_pref == SuperResolutionPreference::Anime4k {
                let mut preset_pills = Vec::new();
                for preset in Anime4kPreset::all() {
                    let active = app.settings.player.anime4k_preset == preset;
                    let btn = if active {
                        primary_button(preset.short_label_zh(), ControlSize::Small)
                    } else {
                        secondary_button(preset.short_label_zh(), ControlSize::Small)
                    };
                    preset_pills.push(
                        view::widget(btn)
                            .on_cx::<Activate>(move |_, _, cx| {
                                send_action(cx, AppAction::SetAnime4kPreset(preset))
                            })
                            .into_any(),
                    );
                }
                pill_rows(preset_pills)
            } else {
                let mut quality_pills = Vec::new();
                for q in 1..=4 {
                    let active = app.settings.player.vsr_quality == q;
                    let label = format!("VSR L{q}");
                    let btn = if active {
                        primary_button(label, ControlSize::Small)
                    } else {
                        secondary_button(label, ControlSize::Small)
                    };
                    quality_pills.push(
                        view::widget(btn)
                            .on_cx::<Activate>(move |_, _, cx| {
                                send_action(cx, AppAction::SetVsrQuality(q))
                            })
                            .into_any(),
                    );
                }
                pill_rows(quality_pills)
            };
            let status_note = if let Some(reason) = &enh.fallback_reason {
                muted_text(reason.clone())
            } else {
                muted_text(format!(
                    "当前生效：{} · {} · GPU：{}",
                    enh.vsr_effective_label, enh.hdr_effective_label, enh.gpu_name
                ))
            };
            (
                "画质增强",
                view::widget(Stack::column(0.0).gap_step(SpacingStep::Sm))
                    .children((
                        view::widget(
                            Stack::row(0.0)
                                .gap_step(SpacingRole::Buttons)
                                .with_layout(|l| l.flex_wrap = FlexWrap::Wrap),
                        )
                        .children((vsr_btn, hdr_btn)),
                        detail_pills,
                        view::widget(status_note),
                    ))
                    .into_any(),
            )
        }
    };

    let close_btn = transport_icon_button(CLOSE_ICON, "关闭面板", false, |cx| {
        send_action(cx, AppAction::CloseWatchOverlayPanel)
    });
    let header = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
            }),
    )
    .children((
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Xs)
                .with_layout(|l| l.align_items = AlignSpec::Center),
        )
        .children((
            status_dot(SemanticColorRole::Accent),
            view::widget(styled_text(
                title,
                TypeRole::CardTitle,
                TextWeight::Semibold,
                None,
                None,
            )),
        )),
        close_btn,
    ));

    let mut overlay_card = surface_card(SpacingStep::Sm);
    overlay_card.style = overlay_card
        .style
        .padding_step(SpacingStep::Md, SpacingStep::Sm);
    Some(
        view::widget(overlay_card)
            .children((header, hairline_divider(), body))
            .into_any(),
    )
}

fn build_left_column(
    app: &AninekoApp,
    overlay_visible: Signal<bool>,
    bar_ref: Option<view::EntityRef<MediaTransportBar>>,
    stage_ref: Option<view::NodeRef>,
) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();
    let subject_id = subject.id;

    // 1. Rounded Lg (15px) 16:9 Cinema Video Viewport
    let mut video_tex = GpuTextureView::new(PLAYER_FRAME_SLOT).contain();
    video_tex.corner_radius = 15.0;
    {
        let l = Arc::make_mut(&mut video_tex.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
    }

    let title_display = if subject.display_title().trim().is_empty() {
        "未选择番剧".to_owned()
    } else {
        format!(
            "{} · {}",
            subject.display_title(),
            format_episode_heading(pb.episode_number, &pb.episode_title)
        )
    };
    let status_display = match pb.state {
        PlaybackState::Idle => "待机 · 未加载视频".to_owned(),
        PlaybackState::Buffering => {
            if app.has_pending_sources_queries() {
                "正在自动检索数据源…".to_owned()
            } else {
                "正在连接数据源并缓冲…".to_owned()
            }
        }
        _ if pb.download_id.is_none() && pb.buffer_speed_bps == 0 => "本地文件 · 已就绪".to_owned(),
        _ => format!(
            "缓冲 +{}s (↓ {})",
            pb.buffer_ahead_secs(),
            format_speed(pb.buffer_speed_bps)
        ),
    };

    let playing_overlay_stack = Stack::row(0.0)
        .gap_step(SpacingStep::Sm)
        .padding_step(SpacingStep::Md, SpacingStep::Xxs)
        .radius(RadiusTier::Full)
        .with_layout(|l| {
            l.position = PositionSpec::Absolute;
            l.offset_top = Some(LengthSpec::Px(12.0));
            l.offset_left = Some(LengthSpec::Px(14.0));
            l.align_items = AlignSpec::Center;
            l.pointer_events = Some(PointerEventsSpec::None);
            apply_media_scrim_style(l, 0.80, 0.0);
        });
    let playing_overlay = view::widget(playing_overlay_stack).children((
        view::widget(on_media_text(
            title_display,
            TypeRole::Meta,
            TextWeight::Semibold,
            Some(1),
        )),
        view::widget(on_media_text(
            status_display,
            TypeRole::Meta,
            TextWeight::Regular,
            Some(1),
        )),
    ));

    let mut stage_children = vec![view::widget(video_tex).into_any()];
    if let Some(_reason) = &app.player_unavailable_reason
        && pb.state != PlaybackState::Idle
    {
        stage_children.push(stage_center_notice(
            "未检测到 libmpv 解码引擎，请将 libmpv-2.dll 放入 %LOCALAPPDATA%\\Anineko\\runtime\\ 或设置 LIBMPV_PATH"
                .to_owned(),
        ));
    } else if pb.state == PlaybackState::Buffering {
        let buffering_msg = if app.has_pending_sources_queries() {
            "正在自动检索最佳数据源并准备播放…"
        } else {
            "正在连接数据源并缓冲视频，请稍候…"
        };
        stage_children.push(stage_center_notice(buffering_msg.to_owned()));
    } else if pb.state == PlaybackState::Idle {
        let idle_msg = if app.has_pending_sources_queries() {
            "正在自动检索最佳数据源并准备播放…"
        } else {
            "暂未找到可用播放源，请在右侧「数据源」重试或选择，或在「本地库」打开本地视频"
        };
        stage_children.push(stage_center_notice(idle_msg.to_owned()));
    }
    stage_children.push(playing_overlay.visible(overlay_visible).into_any());
    if let Some(skip_pill) = build_skip_op_ed_banner(app) {
        stage_children.push(skip_pill);
    }
    if let Some(countdown_pill) = build_auto_next_countdown_banner(app) {
        stage_children.push(countdown_pill);
    }

    let video_stage_stack = Stack::column(0.0)
        .width(LengthSpec::Fill)
        .radius(RadiusTier::Lg)
        .elevation(ElevationRole::Surface)
        .hittable()
        .with_layout(|l| {
            l.position = PositionSpec::Relative;
            l.aspect_ratio = Some(16.0 / 9.0);
            l.overflow_x = OverflowSpec::Hidden;
            l.overflow_y = OverflowSpec::Hidden;
            l.flex_shrink = Some(0.0);
            l.pointer_events = Some(PointerEventsSpec::Auto);
            apply_cinema_canvas_style(l);
        });
    let mut video_stage = view::widget(video_stage_stack)
    .on_cx::<PointerHoverChanged>(|_, ev, cx| {
        send_action(cx, AppAction::SetWatchStageHovered(ev.hovered))
    })
    .children(stage_children);
    if let Some(r) = stage_ref {
        video_stage = video_stage.node_ref(r);
    }

    // 2. Clean Single-Track Transport Bar inside Rounded Surface Dock
    let mut bar = MediaTransportBar::new()
        .density(MediaTransportDensity::Stacked)
        .placement(MediaTransportPlacement::Inline)
        .icons(transport_icons())
        .show_play(true)
        .show_fullscreen(true);
    bar.playing = pb.state == PlaybackState::Playing;
    bar.position = pb.position_secs;
    bar.duration = pb.duration_secs;
    bar.volume = f64::from(pb.volume) * 100.0;
    bar.muted = pb.muted;
    bar.seekable = true;

    let source_pill = quiet_badge(
        &pb.source_label,
        SemanticColorRole::Subtle,
        SemanticColorRole::Muted,
    );
    let trailing_controls = build_transport_trailing_controls(app, false);

    let mut transport = view::widget(bar)
        .leading(source_pill)
        .trailing(trailing_controls)
        .on_cx::<MediaTransportEvent>(|_, ev, cx| handle_transport_event(ev, cx));
    if let Some(r) = bar_ref {
        transport = transport.entity_ref(r);
    }

    let mut transport_dock = surface_card(None);
    transport_dock.style = transport_dock
        .style
        .padding_step(SpacingStep::Xs, SpacingStep::Xxs);
    {
        let l = Arc::make_mut(&mut transport_dock.style.layout);
        l.flex_shrink = Some(0.0);
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
    }
    let transport_card = view::widget(transport_dock).children((transport,));

    // 3. Clean Rounded Metadata Card below player
    let metadata_card = build_below_player_info(app, subject_id);

    let mut flow_children = vec![video_stage.into_any(), transport_card.into_any()];
    if let Some(overlay_card) = build_watch_overlay_card(app) {
        flow_children.push(overlay_card);
    }
    flow_children.push(metadata_card);

    let flow = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_bottom = Some(LengthSpec::Px(24.0));
            }),
    )
    .children(flow_children);

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("播放与番剧信息");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.height = Some(LengthSpec::Fill);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }
    view::widget(scroll).children((flow,)).into_any()
}

fn stage_center_notice(message: String) -> view::AnyView {
    let badge_stack = Stack::row(0.0)
        .gap_step(SpacingStep::Sm)
        .padding_step(SpacingStep::Lg, SpacingStep::Sm)
        .radius(RadiusTier::Full)
        .with_layout(|l| {
            l.align_items = AlignSpec::Center;
            apply_media_scrim_style(l, 0.86, 0.14);
        });
    let badge = view::widget(badge_stack).children((view::widget(on_media_text(
        message,
        TypeRole::Meta,
        TextWeight::Medium,
        Some(2),
    )),));

    view::widget(Stack::column(0.0).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(24.0));
        l.offset_right = Some(LengthSpec::Px(24.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.offset_bottom = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Center;
        l.justify_content = JustifySpec::Center;
        l.pointer_events = Some(PointerEventsSpec::None);
    }))
    .children((badge,))
    .into_any()
}

fn build_below_player_info(app: &AninekoApp, subject_id: u64) -> view::AnyView {
    let Some(subject) = app.active_watch_subject_opt() else {
        return view::widget(surface_card(None))
            .children((empty_state("尚未选择播放番剧")
                .message("前往「找番」或「本地库」选择番剧即可开始观看")
                .icon(PLAY_ICON)
                .action(
                    view::widget(secondary_button("返回上一页", ControlSize::Small))
                        .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::GoBack)),
                ),))
            .into_any();
    };
    let unwatched = subject.unwatched_aired_count();

    let linked_is_stream_cache = app
        .playback
        .download_id
        .as_ref()
        .and_then(|id| app.catalog.downloads.iter().find(|d| &d.id == id))
        .is_some_and(|t| t.intent == StorageIntent::StreamCache);

    let mut poster = Thumbnail::new(poster_slot(subject.id))
        .fit(ContentFit::Cover)
        .label(subject.display_title());
    {
        let l = Arc::make_mut(&mut poster.style.layout);
        l.width = Some(LengthSpec::Px(96.0));
        l.height = Some(LengthSpec::Px(142.0));
        l.flex_shrink = Some(0.0);
        poster.style.radius = Some(RadiusTier::Md);
    }

    let rank_part = subject
        .rank
        .map_or_else(String::new, |r| format!("Bangumi #{r} · "));
    let studio_part = subject
        .studio
        .as_deref()
        .map_or_else(String::new, |st| format!("{st} · "));
    let date_part = if subject.air_date.is_empty() {
        String::new()
    } else {
        format!("{} · ", subject.air_date)
    };
    let meta_details = format!(
        "{rank_part}{studio_part}{date_part}进度 {}/{} 话",
        subject.watched_episodes, subject.total_episodes
    );
    let meta_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Baseline;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
    .children((
        view::widget(meta_text(
            format!("★ {:.1}", subject.score),
            SemanticColorRole::Warning,
        )),
        view::widget(muted_text(meta_details)),
    ));

    // 5-state Bangumi collection pill switcher
    let current_collection = subject.collection;
    let collection_pills = capsule_tab_bar(
        [
            CollectionStatus::Wish,
            CollectionStatus::Watching,
            CollectionStatus::Done,
            CollectionStatus::OnHold,
            CollectionStatus::Dropped,
        ]
        .into_iter()
        .map(|status| CapsuleTabItem {
            label: status.label_zh().to_owned(),
            icon: None,
            active: current_collection == Some(status),
            on_select: Box::new(move |cx| {
                send_action(cx, AppAction::SetSubjectCollection { subject_id, status });
            }),
        })
        .collect(),
    );

    // Playful two-step azure blue action pills (`Primary` solid + `Subtle` soft azure)
    let action_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingRole::Buttons)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
    .with(|row| {
        if linked_is_stream_cache {
            row.add(
                view::widget(primary_button("转永久保留", ControlSize::Small)).on_cx::<Activate>(
                    |_, _, cx| {
                        send_action(cx, AppAction::PromoteActiveStreamToPermanent);
                    },
                ),
            );
            row.add(
                view::widget(
                    secondary_button(format!("批量缓存未看集 ({unwatched})"), ControlSize::Small)
                        .icon(DOWNLOAD_ICON),
                )
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, AppAction::BatchCacheUnwatched(subject_id));
                }),
            );
        } else {
            row.add(
                view::widget(
                    primary_button(format!("批量缓存未看集 ({unwatched})"), ControlSize::Small)
                        .icon(DOWNLOAD_ICON),
                )
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, AppAction::BatchCacheUnwatched(subject_id));
                }),
            );
        }
        row.add(
            view::widget(secondary_button("标记本集已看", ControlSize::Small).icon(CHECK_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::MarkCurrentEpisodeWatched);
            }),
        );
        let already_rss = app.has_rss_rule_for_subject(subject_id);
        let rss_btn = if already_rss {
            secondary_button("已开启追新", ControlSize::Small).icon(CHECK_ICON)
        } else {
            secondary_button("自动追新", ControlSize::Small).icon(REFRESH_ICON)
        };
        row.add(view::widget(rss_btn).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AppAction::QuickFollowCurrentAnimeRss);
        }));
    });

    let tags_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
    .with(|r| {
        for tag in subject.tags.iter().take(7) {
            r.add(quiet_badge(
                tag,
                SemanticColorRole::Subtle,
                SemanticColorRole::Muted,
            ));
        }
    });

    let info_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Start;
            }),
    )
    .children((
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Sm)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Baseline;
                    l.flex_wrap = FlexWrap::Wrap;
                    l.min_width = Some(LengthSpec::Px(0.0));
                }),
        )
        .children((
            view::widget(styled_text(
                subject.display_title(),
                TypeRole::Heading,
                TextWeight::Bold,
                None,
                Some(1),
            )),
            view::widget(muted_text(&subject.name)),
        )),
        meta_row,
        collection_pills,
        action_row,
        tags_row,
    ));

    let header_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Lg)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Start;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((view::widget(poster), info_col));

    let synopsis = if subject.summary.trim().is_empty() {
        "暂无 Bangumi 剧情简介。".to_owned()
    } else {
        subject.summary.clone()
    };

    let mut info_card = surface_card(SpacingStep::Md);
    info_card.style = info_card
        .style
        .padding_step(SpacingStep::Lg, SpacingStep::Lg);
    view::widget(info_card)
        .children((
            header_row,
            hairline_divider(),
            view::widget(styled_text(
                "作品简介",
                TypeRole::Meta,
                TextWeight::Semibold,
                Some(SemanticColorRole::Muted),
                Some(1),
            )),
            view::widget(body_text(synopsis)),
        ))
        .into_any()
}

/// Right side panel with directly readable **full-pill text tabs** (`选集` | `数据源`),
/// clearly labeled with icon + text and active solid azure blue pill.
fn build_right_panel(app: &AninekoApp) -> view::AnyView {
    let tab_bar = capsule_tab_bar_fill(vec![
        CapsuleTabItem {
            label: "选集".into(),
            icon: Some(PLAYLIST_ICON),
            active: app.watch_side_tab == WatchSideTab::Episodes,
            on_select: Box::new(|cx| {
                send_action(cx, AppAction::SelectWatchSideTab(WatchSideTab::Episodes));
            }),
        },
        CapsuleTabItem {
            label: "数据源".into(),
            icon: Some(SERVER_ICON),
            active: app.watch_side_tab == WatchSideTab::Sources,
            on_select: Box::new(|cx| {
                send_action(cx, AppAction::SelectWatchSideTab(WatchSideTab::Sources));
            }),
        },
    ]);

    let body_content: view::AnyView = match app.watch_side_tab {
        WatchSideTab::Episodes => build_episodes_tab(app),
        WatchSideTab::Sources => build_sources_tab(app),
    };

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("观看侧栏内容");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.flex_grow = Some(0.0);
        l.flex_shrink = Some(1.0);
        l.min_height = Some(LengthSpec::Px(0.0));
    }

    let padded = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .padding_step(SpacingStep::Md, SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((body_content,));

    let mut side_card = surface_card(None).padding(0.0);
    {
        let l = Arc::make_mut(&mut side_card.style.layout);
        l.flex_grow = Some(0.0);
        l.flex_shrink = Some(1.0);
        l.min_height = Some(LengthSpec::Px(0.0));
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
    }
    let side_panel =
        view::widget(side_card).children((view::widget(scroll).children((padded,)),));

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Px(376.0))
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.flex_shrink = Some(0.0);
                l.align_items = AlignSpec::Stretch;
                l.justify_content = JustifySpec::Start;
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((tab_bar, side_panel))
    .into_any()
}

fn build_episodes_tab(app: &AninekoApp) -> view::AnyView {
    let subject = app.active_watch_subject();
    let subject_id = subject.id;

    let total_count = subject.episodes.len();
    let watched_count = subject
        .episodes
        .iter()
        .filter(|e| e.status == EpisodeStatus::Watched)
        .count();

    let mut summary = muted_text(format!("共 {total_count} 话 · 已看 {watched_count}"));
    Arc::make_mut(&mut summary.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    let header_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::SpaceBetween;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        view::widget(summary),
        episode_mode_switcher(app.episode_display_mode),
    ));

    // Strictly mutually exclusive: NEVER show grid and list simultaneously.
    let mode_body: view::AnyView = if subject.episodes.is_empty() {
        empty_state("正在加载剧集列表")
            .message("正在从 Bangumi 获取本作品真实分集信息…")
            .icon(PLAYLIST_ICON)
            .into_any()
    } else {
        match app.episode_display_mode {
            EpisodeDisplayMode::List => build_episodes_list_view(app, subject_id),
            EpisodeDisplayMode::Grid => build_episodes_grid_view(app, subject_id),
        }
    };

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((header_row, mode_body))
    .into_any()
}

/// Compact top-right Nana segmented switcher toggling between single-line `列表` and 5-state `格子`.
fn episode_mode_switcher(mode: EpisodeDisplayMode) -> view::AnyView {
    capsule_tab_bar(vec![
        CapsuleTabItem {
            label: EpisodeDisplayMode::List.label_zh().to_owned(),
            icon: Some(LIST_ICON),
            active: mode == EpisodeDisplayMode::List,
            on_select: Box::new(|cx| {
                send_action(cx, AppAction::SetEpisodeDisplayMode(EpisodeDisplayMode::List));
            }),
        },
        CapsuleTabItem {
            label: EpisodeDisplayMode::Grid.label_zh().to_owned(),
            icon: Some(LAYOUT_GRID_ICON),
            active: mode == EpisodeDisplayMode::Grid,
            on_select: Box::new(|cx| {
                send_action(cx, AppAction::SetEpisodeDisplayMode(EpisodeDisplayMode::Grid));
            }),
        },
    ])
}

/// Grid mode (`EpisodeDisplayMode::Grid`): compact 5-state legend + pill episode grid ONLY.
fn build_episodes_grid_view(app: &AninekoApp, subject_id: u64) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();

    let legend = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
    .children((
        quiet_badge(
            "已看",
            SemanticColorRole::Subtle,
            SemanticColorRole::Success,
        ),
        accent_pill_badge("已缓存", false),
        warning_pill_badge("下载中"),
        quiet_badge("未看", SemanticColorRole::Subtle, SemanticColorRole::Text),
        quiet_badge("未播", SemanticColorRole::Subtle, SemanticColorRole::Faint),
    ));

    let point_grid = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
    .with(|grid| {
        for ep in &subject.episodes {
            grid.add(episode_grid_chip(
                subject_id,
                ep,
                subject_id == pb.subject_id
                    && (ep.id == pb.episode_id
                        || (ep.number - pb.episode_number).abs() < 0.05),
            ));
        }
    });

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((legend, point_grid))
    .into_any()
}

/// List mode (`EpisodeDisplayMode::List`): NanaUI [`ListItem`] episode rows with semantic
/// leading status icons, single-line title, and compact trailing check-in/cache actions.
fn build_episodes_list_view(app: &AninekoApp, subject_id: u64) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xxs)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for ep in &subject.episodes {
            let active = subject_id == pb.subject_id
                && (ep.id == pb.episode_id || (ep.number - pb.episode_number).abs() < 0.05);
            col.add(episode_single_line_row(subject_id, ep, active));
        }
    })
    .into_any()
}

fn episode_single_line_row(subject_id: u64, ep: &EpisodeInfo, active: bool) -> view::AnyView {
    let ep_id = ep.id;
    let is_watched = ep.status == EpisodeStatus::Watched;
    let is_unaired = ep.status == EpisodeStatus::Unaired;
    let toggle_status = if is_watched {
        EpisodeStatus::Unwatched
    } else {
        EpisodeStatus::Watched
    };

    let (status_icon, status_role, status_tip) = match ep.status {
        EpisodeStatus::Watched => (CIRCLE_CHECK_ICON, SemanticColorRole::Success, "状态：已看"),
        EpisodeStatus::Cached => (
            CIRCLE_ARROW_DOWN_ICON,
            SemanticColorRole::AccentOnSoft,
            "状态：已缓存（本地离线可播）",
        ),
        EpisodeStatus::Downloading => (
            CLOUD_DOWNLOAD_ICON,
            SemanticColorRole::Warning,
            "状态：正在下载缓存",
        ),
        EpisodeStatus::Unwatched => (CIRCLE_ICON, SemanticColorRole::Muted, "状态：未看"),
        EpisodeStatus::Unaired => (CLOCK_ICON, SemanticColorRole::Faint, "状态：尚未放送"),
    };

    let mut status_indicator = IconButton::new(status_icon, status_tip)
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small)
        .icon_size(15.0)
        .with_tooltip(status_tip)
        .disabled(is_unaired)
        .colors_from_style();
    status_indicator.style.foreground = Some(status_role);
    status_indicator.style.background = None;
    status_indicator.style.interaction.hovered.background = None;
    status_indicator.style.interaction.pressed.background = None;
    status_indicator.style.radius = Some(RadiusTier::Full);
    {
        let l = Arc::make_mut(&mut status_indicator.style.layout);
        l.width = Some(LengthSpec::Px(22.0));
        l.min_width = Some(LengthSpec::Px(22.0));
        l.height = Some(LengthSpec::Px(22.0));
        l.min_height = Some(LengthSpec::Px(22.0));
        l.flex_shrink = Some(0.0);
        l.pointer_events = Some(PointerEventsSpec::None);
        l.paint.border_radii = Some(full_pill_radii());
    }
    let leading_icon = view::widget(status_indicator);

    let label_str = format!(
        "{}{}",
        if active { "▶ " } else { "" },
        format_episode_compact_label(ep.number, ep.display_title())
    );

    // Trailing compact icon buttons: check-in + cache/download
    let checkin_tip = if is_unaired {
        "尚未放送"
    } else if is_watched {
        "已看（点击取消已看）"
    } else {
        "标记已看"
    };
    let checkin_fg = if is_watched {
        SemanticColorRole::Success
    } else if is_unaired {
        SemanticColorRole::Faint
    } else {
        SemanticColorRole::Muted
    };
    let checkin_btn = view::widget(compact_episode_icon_btn(
        CHECK_ICON,
        checkin_tip,
        checkin_fg,
        is_unaired,
    ))
    .on_cx::<Activate>(move |_, _, cx| {
        send_action(
            cx,
            AppAction::SetEpisodeStatus {
                subject_id,
                episode_id: ep_id,
                status: toggle_status,
            },
        );
    });

    let ep_status = ep.status;
    let (cache_icon, cache_fg, cache_tip) = match ep_status {
        EpisodeStatus::Cached => (
            DOWNLOAD_ICON,
            SemanticColorRole::AccentOnSoft,
            "已缓存至本地 · 查看缓存",
        ),
        EpisodeStatus::Downloading => (
            CLOUD_DOWNLOAD_ICON,
            SemanticColorRole::Warning,
            "正在下载缓存 · 查看进度",
        ),
        EpisodeStatus::Unaired => (DOWNLOAD_ICON, SemanticColorRole::Faint, "尚未放送"),
        EpisodeStatus::Watched | EpisodeStatus::Unwatched => {
            (DOWNLOAD_ICON, SemanticColorRole::Muted, "缓存本集")
        }
    };
    let cache_btn = view::widget(compact_episode_icon_btn(
        cache_icon, cache_tip, cache_fg, is_unaired,
    ))
    .on_cx::<Activate>(move |_, _, cx| match ep_status {
        EpisodeStatus::Cached | EpisodeStatus::Downloading => {
            send_action(cx, AppAction::Navigate(Route::Cache));
        }
        EpisodeStatus::Watched | EpisodeStatus::Unwatched => {
            send_action(
                cx,
                AppAction::CacheSingleEpisode {
                    subject_id,
                    episode_id: ep_id,
                },
            );
        }
        EpisodeStatus::Unaired => {}
    });

    let trailing_actions = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xxs)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((checkin_btn, cache_btn));

    let item = ListItem::new(label_str)
        .selected(active)
        .disabled(is_unaired)
        .size(ControlSize::Small);
    view::widget(item)
        .leading(leading_icon)
        .trailing(trailing_actions)
        .on_cx::<Activate>(move |_, _, cx| {
            if !is_unaired {
                send_action(
                    cx,
                    AppAction::PlayEpisode {
                        subject_id,
                        episode_id: Some(ep_id),
                        source_id: None,
                    },
                );
            }
        })
        .into_any()
}

fn compact_episode_icon_btn(
    icon: nana_ui::Icon,
    tooltip: &'static str,
    foreground: SemanticColorRole,
    disabled: bool,
) -> IconButton {
    let mut btn = IconButton::new(icon, tooltip)
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small)
        .icon_size(14.0)
        .with_tooltip(tooltip)
        .disabled(disabled)
        .colors_from_style();
    btn.style.radius = Some(RadiusTier::Full);
    btn.style.foreground = Some(foreground);
    btn.style.background = None;
    btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
    btn.style.interaction.pressed.background = Some(SemanticColorRole::Active);
    btn.style.interaction.disabled.foreground = Some(SemanticColorRole::Faint);
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.width = Some(LengthSpec::Px(26.0));
        l.min_width = Some(LengthSpec::Px(26.0));
        l.height = Some(LengthSpec::Px(26.0));
        l.min_height = Some(LengthSpec::Px(26.0));
        l.flex_shrink = Some(0.0);
        l.paint.border_radii = Some(full_pill_radii());
    }
    btn
}

fn episode_grid_chip(subject_id: u64, ep: &EpisodeInfo, active: bool) -> view::AnyView {
    let ep_id = ep.id;
    let label = format!("{:02}", ep.number.round() as u32);

    let mut btn = Button::new(label)
        .kind(if active {
            ButtonKind::Primary
        } else {
            ButtonKind::Ghost
        })
        .size(ControlSize::Small)
        .disabled(ep.status == EpisodeStatus::Unaired);
    if !active {
        btn = btn.colors_from_style();
    }
    btn.style.radius = Some(RadiusTier::Full);
    {
        let layout = Arc::make_mut(&mut btn.style.layout);
        layout.width = Some(LengthSpec::Px(51.0));
        layout.height = Some(LengthSpec::Px(28.0));
        layout.min_height = Some(LengthSpec::Px(28.0));
        layout.flex_shrink = Some(0.0);
        layout.white_space = WhiteSpaceSpec::Nowrap;
        if !active {
            layout.border_width = Some(crate::design::HAIRLINE);
        }
    }
    if !active {
        match ep.status {
            EpisodeStatus::Watched => {
                btn.style.foreground = Some(SemanticColorRole::Success);
                btn.style.border = Some(SemanticColorRole::Success);
                btn.style.interaction.base.background_mix =
                    Some(SemanticColorMix::alpha(SemanticColorRole::Success, 0.10));
                btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
                btn.style.interaction.pressed.background = Some(SemanticColorRole::Active);
            }
            EpisodeStatus::Cached => {
                btn.style.background = Some(SemanticColorRole::Selected);
                btn.style.foreground = Some(SemanticColorRole::AccentOnSoft);
                btn.style.border = Some(SemanticColorRole::Accent);
                btn.style.interaction.hovered.background = Some(SemanticColorRole::SelectedHover);
                btn.style.interaction.pressed.background = Some(SemanticColorRole::SelectedPressed);
            }
            EpisodeStatus::Downloading => {
                btn.style.background = Some(SemanticColorRole::WarningSoft);
                btn.style.foreground = Some(SemanticColorRole::Warning);
                btn.style.border = Some(SemanticColorRole::Warning);
                btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
                btn.style.interaction.pressed.background = Some(SemanticColorRole::Active);
            }
            EpisodeStatus::Unwatched => {
                btn.style.background = Some(SemanticColorRole::Subtle);
                btn.style.foreground = Some(SemanticColorRole::Text);
                btn.style.border = Some(SemanticColorRole::BorderSoft);
                btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
                btn.style.interaction.pressed.background = Some(SemanticColorRole::Active);
            }
            EpisodeStatus::Unaired => {
                btn.style.background = Some(SemanticColorRole::Background);
                btn.style.foreground = Some(SemanticColorRole::Faint);
                btn.style.border = Some(SemanticColorRole::BorderSoft);
            }
        }
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| {
            send_action(
                cx,
                AppAction::PlayEpisode {
                    subject_id,
                    episode_id: Some(ep_id),
                    source_id: None,
                },
            );
        })
        .into_any()
}

fn build_sources_tab(app: &AninekoApp) -> view::AnyView {
    let pb = &app.playback;
    let subject_id = app.active_watch_subject().id;
    let ep_id = pb.episode_id;
    let ep_num = pb.episode_number;
    let all_sources = app.sources_for_episode(subject_id, Some(ep_num));
    let sources = app.filtered_sources_for_episode(subject_id, Some(ep_num));

    let refresh_btn =
        view::widget(secondary_button("重新检索", ControlSize::Small).icon(REFRESH_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::SelectWatchSideTab(WatchSideTab::Sources));
            });

    let header_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::SpaceBetween;
            }),
    )
    .children((
        view::widget(muted_text("多源流媒体实时检索与评分排序")),
        refresh_btn,
    ));

    let query_sig = signal(app.watch_source_search_query.clone());
    let search_input = view::widget(Stack::row(0.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((view::widget(
        TextInput::new("")
            .placeholder("自定义关键词 / 别名重搜…")
            .size(ControlSize::Small),
    )
    .model(query_sig)
    .on_cx::<TextChanged>(|_, ev, cx| {
        send_action(
            cx,
            AppAction::SetWatchSourceSearchQuery(ev.value.as_str().to_owned()),
        );
    }),));
    let search_btn = view::widget(primary_button("搜索", ControlSize::Small))
        .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::TriggerWatchSourceCustomSearch));
    let alias_btn = view::widget(secondary_button("存为别名", ControlSize::Small))
        .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::SaveWatchSourceAlias));
    let search_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .children((search_input, search_btn, alias_btn));

    let make_chip = |label: String, active: bool, action: AppAction| -> view::AnyView {
        filter_pill(label, active, move |cx| send_action(cx, action.clone()))
    };

    let proto_pills = vec![
        make_chip(
            "全部".into(),
            app.watch_source_protocol_filter.is_none(),
            AppAction::SetWatchSourceProtocolFilter(None),
        ),
        make_chip(
            "BT".into(),
            app.watch_source_protocol_filter == Some(SourceProtocol::BitTorrent),
            AppAction::SetWatchSourceProtocolFilter(Some(SourceProtocol::BitTorrent)),
        ),
        make_chip(
            "HTTP".into(),
            app.watch_source_protocol_filter == Some(SourceProtocol::Http),
            AppAction::SetWatchSourceProtocolFilter(Some(SourceProtocol::Http)),
        ),
        make_chip(
            "HLS".into(),
            app.watch_source_protocol_filter == Some(SourceProtocol::Hls),
            AppAction::SetWatchSourceProtocolFilter(Some(SourceProtocol::Hls)),
        ),
    ];

    let res_pills = vec![
        make_chip(
            "全清晰度".into(),
            app.watch_source_resolution_filter.is_none(),
            AppAction::SetWatchSourceResolutionFilter(None),
        ),
        make_chip(
            "1080p".into(),
            app.watch_source_resolution_filter.as_deref() == Some("1080p"),
            AppAction::SetWatchSourceResolutionFilter(Some("1080p".into())),
        ),
        make_chip(
            "2160p".into(),
            app.watch_source_resolution_filter.as_deref() == Some("2160p"),
            AppAction::SetWatchSourceResolutionFilter(Some("2160p".into())),
        ),
    ];

    let sub_pills = vec![
        make_chip(
            "全字幕".into(),
            app.watch_source_subtitle_filter.is_none(),
            AppAction::SetWatchSourceSubtitleFilter(None),
        ),
        make_chip(
            "CHS".into(),
            app.watch_source_subtitle_filter.as_deref() == Some("CHS"),
            AppAction::SetWatchSourceSubtitleFilter(Some("CHS".into())),
        ),
        make_chip(
            "CHT".into(),
            app.watch_source_subtitle_filter.as_deref() == Some("CHT"),
            AppAction::SetWatchSourceSubtitleFilter(Some("CHT".into())),
        ),
    ];

    let mut fansub_names: Vec<String> = Vec::new();
    for s in &all_sources {
        if let Some(fg) = s
            .fansub_group
            .as_deref()
            .map(str::trim)
            .filter(|g| !g.is_empty())
            && !fansub_names.iter().any(|x| x.eq_ignore_ascii_case(fg))
        {
            fansub_names.push(fg.to_owned());
            if fansub_names.len() >= 5 {
                break;
            }
        }
    }
    let mut fansub_pills = Vec::new();
    for fg in fansub_names {
        let active = app
            .watch_source_fansub_filter
            .as_deref()
            .is_some_and(|cur| cur.eq_ignore_ascii_case(&fg));
        let action = if active {
            AppAction::SetWatchSourceFansubFilter(None)
        } else {
            AppAction::SetWatchSourceFansubFilter(Some(fg.clone()))
        };
        fansub_pills.push(make_chip(fg, active, action));
    }

    let has_active_filter = app.watch_source_protocol_filter.is_some()
        || app.watch_source_resolution_filter.is_some()
        || app.watch_source_subtitle_filter.is_some()
        || app.watch_source_fansub_filter.is_some();

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        col.add(header_row);
        col.add(search_row);
        col.add(pill_rows(proto_pills));
        col.add(pill_rows(res_pills));
        col.add(pill_rows(sub_pills));
        if !fansub_pills.is_empty() {
            col.add(pill_rows(fansub_pills));
        }
        if has_active_filter {
            col.add(
                view::widget(secondary_button("重置过滤", ControlSize::Small)).on_cx::<Activate>(
                    |_, _, cx| {
                        send_action(cx, AppAction::ClearWatchSourceFilters);
                    },
                ),
            );
        }
        if !app.last_source_failures.is_empty() {
            let summary = app
                .last_source_failures
                .iter()
                .take(3)
                .map(|(pid, err)| {
                    let short_err: String = err.chars().take(36).collect();
                    format!("{pid}: {short_err}")
                })
                .collect::<Vec<_>>()
                .join(" · ");
            col.add(
                callout(
                    ALERT_TRIANGLE_ICON,
                    StatusTone::Warning,
                    format!("部分源异常：{summary}"),
                )
                .into_any(),
            );
        }
        if sources.is_empty() {
            let (title, empty_msg) = if app.has_pending_sources_queries() {
                (
                    "正在检索数据源",
                    "正在从已配置流媒体源与 RSS 检索可用资源…",
                )
            } else if !all_sources.is_empty() {
                (
                    "当前过滤条件下无匹配数据源",
                    "可点击「重置过滤」查看全部候选",
                )
            } else {
                (
                    "暂未找到本话可用资源",
                    "可尝试自定义关键词搜索或在「设置」添加数据源",
                )
            };
            col.add(
                empty_state(title)
                    .message(empty_msg)
                    .icon(SERVER_ICON)
                    .into_any(),
            );
            return;
        }
        for src in sources {
            let sid = src.id.clone();
            let src_uri = src.uri.clone();
            let src_title = src.title.clone();
            let proto = match src.protocol {
                SourceProtocol::BitTorrent => "BT",
                SourceProtocol::Http => "HTTP",
                SourceProtocol::Hls => "HLS",
            };
            let seeds_str = src
                .seeders
                .map_or_else(|| "直连秒播".into(), |s| format!("S:{s}"));
            let size_str = src
                .file_size_bytes
                .map_or_else(|| "流媒体".into(), format_bytes);
            let tier_badge = src.tier.filter(|&t| t <= 1).map(|t| {
                quiet_badge(
                    format!("T{t}"),
                    SemanticColorRole::Selected,
                    SemanticColorRole::AccentOnSoft,
                )
            });

            let row = view::widget(subtle_row(
                SpacingStep::Sm,
                SpacingStep::Md,
                SpacingStep::Sm,
            ))
            .children((
                view::widget(
                    Stack::column(0.0)
                        .gap_step(SpacingStep::Xxs)
                        .with_layout(|l| {
                            l.flex_grow = Some(1.0);
                            l.min_width = Some(LengthSpec::Px(0.0));
                            l.align_items = AlignSpec::Stretch;
                        }),
                )
                .children((
                    view::widget(
                        Stack::row(0.0)
                            .gap_step(SpacingStep::Xs)
                            .with_layout(|l| l.align_items = AlignSpec::Center),
                    )
                    .with(|badge_row| {
                        badge_row.add(accent_pill_badge(
                            format!("{} 分", src.quality_score),
                            false,
                        ));
                        if let Some(tb) = tier_badge {
                            badge_row.add(tb);
                        }
                        badge_row.add(view::widget(styled_text(
                            format!(
                                "{} · {}",
                                src.fansub_group.as_deref().unwrap_or(&src.provider),
                                src.resolution.as_deref().unwrap_or("1080p")
                            ),
                            TypeRole::Meta,
                            TextWeight::Semibold,
                            None,
                            Some(1),
                        )));
                    }),
                    view::widget(muted_text(format!(
                        "{} ({proto}) · {} · {size_str} · {seeds_str}",
                        src.provider,
                        src.video_codec.as_deref().unwrap_or("HEVC")
                    ))),
                )),
                view::widget(primary_button("播放", ControlSize::Small)).on_cx::<Activate>(
                    move |_, _, cx| {
                        send_action(
                            cx,
                            AppAction::PlayEpisode {
                                subject_id,
                                episode_id: Some(ep_id),
                                source_id: Some(sid.clone()),
                            },
                        );
                    },
                ),
                view::widget(secondary_button("缓存", ControlSize::Small)).on_cx::<Activate>(
                    move |_, _, cx| {
                        send_action(
                            cx,
                            AppAction::EnqueueDownload(NewDownloadDraft {
                                uri: src_uri.clone(),
                                title_hint: src_title.clone(),
                                subject_id: Some(subject_id),
                                episode_number: Some(ep_num.round() as u32),
                                intent: StorageIntent::PermanentLibrary,
                                start_paused: false,
                            }),
                        );
                    },
                ),
            ));
            col.add(row);
        }
    })
    .into_any()
}
