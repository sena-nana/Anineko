//! Pure Cinema Watch Page (`Route::Watch(SubjectId)`) — Seanime Obsidian Cinema Stage.
//!
//! Layout:
//! - Full-workspace `#06080C` cinema canvas centering a crisp `16:9` `GpuTextureView` stage
//!   (no permanent right sidebar or metadata card — work metadata lives in `Route::Detail`).
//! - Hover/paused auto-revealing top HUD (`← 返回详情`, title, buffer telemetry, PiP / Fullscreen).
//! - Bottom cinema transport bar (`MediaTransportBar`) with clickable floating popover menus:
//!   `选集` (`Episodes`), `数据源` (`Sources`), `倍速` (`Speed`), `音轨/字幕` (`Tracks`),
//!   and `增强` (`Enhancement`).

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, DanmakuAction, DownloadAction, EpisodeDisplayMode, NewDownloadDraft,
    PLAYBACK_SPEED_PRESETS, PlaybackAction, PlaybackState, Route, ShellAction, SkipSegmentKind,
    SkipSegmentSource, SourceAction, SourceDialogTab, TrackKind, TrackingAction, WatchOverlayPanel,
    WatchSourceProtocolFilter, WatchViewportMode, format_bytes, format_episode_compact_label,
    format_episode_heading, format_speed,
};
use anineko_core::{
    Anime4kPreset, AspectRatioMode, EpisodeInfo, EpisodeStatus, HdrPreference, SourceProtocol,
    StorageIntent, SuperResolutionPreference,
};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, Signal, callout, empty_state, signal};
use nana_ui::runtime::{
    Activate, AlignSpec, AppContext, Button, ControlSize, Entity, FlexWrap, FrameworkError,
    GpuTextureView, IconButton, JustifySpec, LengthSpec, ListItem, MediaTransportBar,
    MediaTransportDensity, MediaTransportEvent, MediaTransportPlacement, MountedView, OverflowSpec,
    OverlayVisibilityChanged, PointerEventsSpec, PointerHoverChanged, PositionSpec, RadiusTier,
    RangeMarker, ScrollAxes, ScrollView, SemanticColorRole, StableNodeId, Stack, StatusTone, Text,
    TextChanged, TextInput, TextSubmitted, WhiteSpaceSpec,
};
use nana_ui::theme::{
    ElevationRole, SemanticColorMix, SpacingRole, SpacingStep, TextWeight, TypeRole,
};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar, emerald_pill_badge, filter_pill,
    status_dot, subtle_row, surface_card,
};
use crate::design::{
    ADJUSTMENTS_ICON, ALERT_TRIANGLE_ICON, CHECK_ICON, CIRCLE_ARROW_DOWN_ICON, CIRCLE_CHECK_ICON,
    CIRCLE_ICON, CLOCK_ICON, CLOSE_ICON, CLOUD_DOWNLOAD_ICON, DOWNLOAD_ICON, FILTER_ICON,
    FOLDER_OPEN_ICON, FULLSCREEN_EXIT_ICON, FULLSCREEN_ICON, HDR_ICON, INFO_CIRCLE_ICON,
    LAYOUT_GRID_ICON, LINK_ICON, LIST_ICON, PAGE_FULLSCREEN_ICON, PIP_EXIT_ICON, PIP_ICON,
    PLAY_ICON, PLAYLIST_ICON, REFRESH_ICON, SERVER_ICON, VSR_ICON, apply_cinema_canvas_style,
    apply_media_progress_track_style, apply_media_scrim_style, hairline_divider, legend_dot_item,
    media_secondary_button, muted_text, on_media_text, primary_button, quiet_badge,
    secondary_button, styled_text, transport_icons,
};
use crate::textures::PLAYER_FRAME_SLOT;
use crate::views::{PickPurpose, UiMsg, send_action};

/// Entity handles for the 5 Watch transport trailing popover trigger pills, kept synced
/// in-place whenever `WatchOverlayPanel` changes without remounting the Watch stage.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WatchPanelTriggerRefs {
    pub episodes: Entity<Button>,
    pub sources: Entity<Button>,
    pub speed: Entity<Button>,
    pub danmaku: Entity<Button>,
    pub enhancement: Entity<Button>,
}

struct WatchPanelTriggerEntityRefs {
    episodes: view::EntityRef<Button>,
    sources: view::EntityRef<Button>,
    speed: view::EntityRef<Button>,
    danmaku: view::EntityRef<Button>,
    enhancement: view::EntityRef<Button>,
}

impl WatchPanelTriggerEntityRefs {
    fn new() -> Self {
        Self {
            episodes: view::entity_ref::<Button>(),
            sources: view::entity_ref::<Button>(),
            speed: view::entity_ref::<Button>(),
            danmaku: view::entity_ref::<Button>(),
            enhancement: view::entity_ref::<Button>(),
        }
    }
}

/// Mounted playback widget handle enabling zero-remount in-place progress/state,
/// `OverlayVisibility`, and stage floating overlay card updates without unmounting
/// `GpuTextureView`, episode lists, or pointer hover state.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WatchPlaybackHandle {
    pub transport: Entity<MediaTransportBar>,
    pub pip_edge_progress: Option<Entity<Stack>>,
    pub buffer_fill: Option<Entity<Stack>>,
    pub osd_visible: Option<Signal<bool>>,
    pub osd_label: Option<Entity<Text>>,
    pub stage_node: StableNodeId,
    pub overlay_visible: Signal<bool>,
    pub edge_progress_visible: Option<Signal<bool>>,
    pub panel_content_host: Option<StableNodeId>,
    pub panel_triggers: Option<WatchPanelTriggerRefs>,
}

/// Builds `RangeMarker` annotations on `MediaTransportBar` from active OP/ED skip intervals.
pub(crate) fn build_skip_markers(app: &AninekoApp) -> Arc<[RangeMarker]> {
    let mut markers = Vec::new();
    for seg in &app.playback.skip_segments {
        let (start_label, end_label) = match seg.kind {
            SkipSegmentKind::Op => ("OP", "OP结束"),
            SkipSegmentKind::Ed => ("ED", "ED结束"),
        };
        if seg.start_secs >= 0.0 && seg.end_secs > seg.start_secs {
            markers.push(RangeMarker::new(seg.start_secs, start_label));
            markers.push(RangeMarker::new(seg.end_secs, end_label));
        }
    }
    markers.into()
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
                buffer_fill: None,
                osd_visible: None,
                osd_label: None,
                stage_node,
                overlay_visible,
                edge_progress_visible: Some(edge_progress_visible),
                panel_content_host: None,
                panel_triggers: None,
            },
        ));
    }

    let osd_visible = signal(app.active_watch_osd_text().is_some());
    let initial_osd_text = app.active_watch_osd_text().unwrap_or_default().to_owned();

    let (
        mounted,
        (
            (bar_entity, buffer_entity, osd_label_entity, stage_node, panel_content_host),
            [ep_btn, src_btn, spd_btn, dmk_btn, enh_btn],
        ),
    ) = cx.mount_view(host, || {
        let bar_ref = view::entity_ref::<MediaTransportBar>();
        let buf_ref = view::entity_ref::<Stack>();
        let osd_label_ref = view::entity_ref::<Text>();
        let stage_ref = view::node_ref();
        let panel_content_ref = view::node_ref();
        let trigger_refs = WatchPanelTriggerEntityRefs::new();
        let root = match app.watch_viewport_mode {
            WatchViewportMode::Normal => build_normal_watch_view(
                app,
                overlay_visible,
                osd_visible,
                &initial_osd_text,
                Some(osd_label_ref),
                Some(bar_ref),
                Some(buf_ref),
                Some(stage_ref),
                Some(panel_content_ref),
                Some(&trigger_refs),
            ),
            WatchViewportMode::PageFullscreen | WatchViewportMode::MonitorFullscreen => {
                build_fullscreen_cinema_view(
                    app,
                    overlay_visible,
                    osd_visible,
                    &initial_osd_text,
                    Some(osd_label_ref),
                    Some(bar_ref),
                    Some(buf_ref),
                    Some(stage_ref),
                    Some(panel_content_ref),
                    Some(&trigger_refs),
                )
            }
            WatchViewportMode::Pip => unreachable!("handled above"),
        };
        view::with_refs(
            root,
            (
                (
                    bar_ref,
                    buf_ref,
                    osd_label_ref,
                    stage_ref,
                    panel_content_ref,
                ),
                [
                    trigger_refs.episodes,
                    trigger_refs.sources,
                    trigger_refs.speed,
                    trigger_refs.danmaku,
                    trigger_refs.enhancement,
                ],
            ),
        )
    })?;
    Ok((
        mounted,
        WatchPlaybackHandle {
            transport: bar_entity,
            pip_edge_progress: None,
            buffer_fill: Some(buffer_entity),
            osd_visible: Some(osd_visible),
            osd_label: Some(osd_label_entity),
            stage_node,
            overlay_visible,
            edge_progress_visible: None,
            panel_content_host: Some(panel_content_host),
            panel_triggers: Some(WatchPanelTriggerRefs {
                episodes: ep_btn,
                sources: src_btn,
                speed: spd_btn,
                danmaku: dmk_btn,
                enhancement: enh_btn,
            }),
        },
    ))
}

#[allow(dead_code)]
pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let initial_visible = app.should_show_watch_overlay();
    let overlay_visible = signal(initial_visible);
    let osd_visible = signal(app.active_watch_osd_text().is_some());
    let initial_osd_text = app.active_watch_osd_text().unwrap_or_default().to_owned();
    match app.watch_viewport_mode {
        WatchViewportMode::Normal => build_normal_watch_view(
            app,
            overlay_visible,
            osd_visible,
            &initial_osd_text,
            None,
            None,
            None,
            None,
            None,
            None,
        ),
        WatchViewportMode::PageFullscreen | WatchViewportMode::MonitorFullscreen => {
            build_fullscreen_cinema_view(
                app,
                overlay_visible,
                osd_visible,
                &initial_osd_text,
                None,
                None,
                None,
                None,
                None,
                None,
            )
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

fn build_stage_buffer_strip(
    app: &AninekoApp,
    buf_ref: Option<view::EntityRef<Stack>>,
) -> view::AnyView {
    let pb = &app.playback;
    let buf_pct = if pb.duration_secs > 0.0 && pb.buffered_until_secs > 0.0 {
        ((pb.buffered_until_secs / pb.duration_secs) * 100.0).clamp(0.0, 100.0) as f32
    } else {
        0.0
    };
    let mut fill = view::widget(
        Stack::row(0.0)
            .height(LengthSpec::Percent(100.0))
            .with_layout(move |l| {
                l.width = Some(LengthSpec::Percent(buf_pct));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.pointer_events = Some(PointerEventsSpec::None);
                apply_media_progress_track_style(l);
            }),
    );
    if let Some(r) = buf_ref {
        fill = fill.entity_ref(r);
    }
    view::widget(
        Stack::row(0.0)
            .height(LengthSpec::Px(2.0))
            .with_layout(|l| {
                l.position = PositionSpec::Absolute;
                l.offset_left = Some(LengthSpec::Px(0.0));
                l.offset_right = Some(LengthSpec::Px(0.0));
                l.offset_bottom = Some(LengthSpec::Px(0.0));
                l.pointer_events = Some(PointerEventsSpec::None);
                l.z_index = Some(18);
            }),
    )
    .children((fill,))
    .into_any()
}

fn build_watch_osd_pill(
    osd_visible: Signal<bool>,
    initial_osd_text: &str,
    osd_label_ref: Option<view::EntityRef<Text>>,
) -> view::AnyView {
    let mut label = view::widget(on_media_text(
        initial_osd_text,
        TypeRole::Body,
        TextWeight::Semibold,
        Some(1),
    ));
    if let Some(r) = osd_label_ref {
        label = label.entity_ref(r);
    }
    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .padding_step(SpacingStep::Md, SpacingStep::Xs)
            .radius(RadiusTier::Full)
            .with_layout(|l| {
                l.position = PositionSpec::Absolute;
                l.offset_top = Some(LengthSpec::Px(14.0));
                l.offset_right = Some(LengthSpec::Px(16.0));
                l.pointer_events = Some(PointerEventsSpec::None);
                l.z_index = Some(30);
                apply_media_scrim_style(l, 0.78, 0.14);
            }),
    )
    .children((label,))
    .visible(osd_visible)
    .into_any()
}

fn build_watch_panel_host(
    overlay_visible: Signal<bool>,
    panel_content_ref: Option<view::NodeRef>,
) -> view::AnyView {
    let mut slot = view::widget(Stack::column(0.0).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_right = Some(LengthSpec::Px(12.0));
        l.offset_bottom = Some(LengthSpec::Px(94.0));
        l.width = Some(LengthSpec::Px(480.0));
        l.z_index = Some(28);
    }))
    .visible(overlay_visible);
    if let Some(r) = panel_content_ref {
        slot = slot.node_ref(r);
    }
    slot.into_any()
}

#[allow(clippy::too_many_arguments)]
fn build_normal_watch_view(
    app: &AninekoApp,
    overlay_visible: Signal<bool>,
    osd_visible: Signal<bool>,
    initial_osd_text: &str,
    osd_label_ref: Option<view::EntityRef<Text>>,
    bar_ref: Option<view::EntityRef<MediaTransportBar>>,
    buf_ref: Option<view::EntityRef<Stack>>,
    stage_ref: Option<view::NodeRef>,
    panel_content_ref: Option<view::NodeRef>,
    trigger_refs: Option<&WatchPanelTriggerEntityRefs>,
) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();

    let mut video_tex = GpuTextureView::new(PLAYER_FRAME_SLOT).contain();
    video_tex.corner_radius = 12.0;
    {
        let l = Arc::make_mut(&mut video_tex.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
    }

    let title_str = if subject.display_title().trim().is_empty() {
        "未选择番剧".to_owned()
    } else {
        format_episode_heading(pb.episode_number, &pb.episode_title)
    };
    let status_str = match pb.state {
        PlaybackState::Idle => "待机 · 未加载视频".to_owned(),
        PlaybackState::Buffering => {
            if app.has_pending_sources_queries() {
                "正在检索最佳数据源…".to_owned()
            } else {
                "正在连接并缓冲…".to_owned()
            }
        }
        _ if pb.download_id.is_none() && pb.buffer_speed_bps == 0 => "本地直播".to_owned(),
        _ => format!(
            "缓冲 +{}s (↓ {})",
            pb.buffer_ahead_secs(),
            format_speed(pb.buffer_speed_bps)
        ),
    };

    let left_badge = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .padding_step(SpacingStep::Md, SpacingStep::Xs)
            .radius(RadiusTier::Full)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                apply_media_scrim_style(l, 0.80, 0.12);
            }),
    )
    .children((
        view::widget(on_media_text(
            title_str,
            TypeRole::Body,
            TextWeight::Semibold,
            Some(1),
        )),
        view::widget(on_media_text(
            status_str,
            TypeRole::Meta,
            TextWeight::Regular,
            Some(1),
        )),
    ));

    let left_header = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((left_badge,));

    let top_header = view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_top = Some(LengthSpec::Px(12.0));
        l.offset_left = Some(LengthSpec::Px(12.0));
        l.offset_right = Some(LengthSpec::Px(12.0));
        l.align_items = AlignSpec::Center;
        l.justify_content = JustifySpec::Start;
        l.z_index = Some(25);
    }))
    .children((left_header,))
    .visible(overlay_visible);

    let mut bar = MediaTransportBar::new()
        .density(MediaTransportDensity::Stacked)
        .placement(MediaTransportPlacement::Overlay)
        .max_width(4096.0)
        .icons(transport_icons())
        .auto_hide(true)
        .show_play(true)
        .show_fullscreen(true);
    bar.playing = pb.state == PlaybackState::Playing;
    bar.fullscreen = false;
    bar.position = pb.position_secs;
    bar.duration = pb.duration_secs;
    bar.markers = build_skip_markers(app);
    bar.volume = f64::from(pb.volume) * 100.0;
    bar.muted = pb.muted;
    bar.seekable = true;

    let source_pill = quiet_badge(
        &pb.source_label,
        SemanticColorRole::Subtle,
        SemanticColorRole::Muted,
    );
    let trailing_controls = build_transport_trailing_controls(app, false, trigger_refs);

    let mut transport = view::widget(bar)
        .leading(source_pill)
        .trailing(trailing_controls)
        .on_cx::<MediaTransportEvent>(|_, ev, cx| handle_transport_event(ev, cx))
        .on_cx::<OverlayVisibilityChanged>(move |_, ev, _| {
            overlay_visible.set_if_changed(ev.visible);
        });
    if let Some(r) = bar_ref {
        transport = transport.entity_ref(r);
    }

    let mut stage_children = vec![
        view::widget(video_tex).into_any(),
        build_stage_buffer_strip(app, buf_ref),
    ];
    if let Some(overlay) = build_stage_center_overlay(app, false) {
        stage_children.push(overlay);
    }
    stage_children.push(top_header.into_any());
    stage_children.push(build_watch_osd_pill(
        osd_visible,
        initial_osd_text,
        osd_label_ref,
    ));
    stage_children.push(transport.into_any());
    stage_children.push(build_watch_panel_host(overlay_visible, panel_content_ref));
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
            send_action(cx, PlaybackAction::SetWatchStageHovered(ev.hovered))
        })
        .children(stage_children);
    if let Some(r) = stage_ref {
        video_stage = video_stage.node_ref(r);
    }

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.padding_left = Some(LengthSpec::Px(20.0));
                l.padding_right = Some(LengthSpec::Px(20.0));
                l.padding_top = Some(LengthSpec::Px(42.0));
                l.padding_bottom = Some(LengthSpec::Px(16.0));
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::Center;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.min_height = Some(LengthSpec::Px(0.0));
                apply_cinema_canvas_style(l);
            }),
    )
    .children((video_stage,))
    .into_any()
}

/// Full-bleed cinema stage shared by `PageFullscreen` and `MonitorFullscreen`.
#[allow(clippy::too_many_arguments)]
fn build_fullscreen_cinema_view(
    app: &AninekoApp,
    overlay_visible: Signal<bool>,
    osd_visible: Signal<bool>,
    initial_osd_text: &str,
    osd_label_ref: Option<view::EntityRef<Text>>,
    bar_ref: Option<view::EntityRef<MediaTransportBar>>,
    buf_ref: Option<view::EntityRef<Stack>>,
    stage_ref: Option<view::NodeRef>,
    panel_content_ref: Option<view::NodeRef>,
    trigger_refs: Option<&WatchPanelTriggerEntityRefs>,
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
    let left_badge = view::widget(left_badge_stack).children((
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
        send_action(cx, PlaybackAction::TogglePip);
    });
    let alt_fs_btn = if is_monitor_fs {
        overlay_action_pill("页面全屏", PAGE_FULLSCREEN_ICON, false, |cx| {
            send_action(cx, PlaybackAction::TogglePageFullscreen);
        })
    } else {
        overlay_action_pill("显示器全屏", FULLSCREEN_ICON, false, |cx| {
            send_action(cx, PlaybackAction::ToggleMonitorFullscreen);
        })
    };
    let exit_btn = overlay_action_pill("退出全屏", FULLSCREEN_EXIT_ICON, true, |cx| {
        send_action(cx, PlaybackAction::ExitSpecialViewportMode);
    });

    let right_controls = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((pip_btn, alt_fs_btn, exit_btn));

    let top_header = view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_top = Some(LengthSpec::Px(12.0));
        l.offset_left = Some(LengthSpec::Px(12.0));
        l.offset_right = Some(LengthSpec::Px(12.0));
        l.align_items = AlignSpec::Center;
        l.justify_content = JustifySpec::SpaceBetween;
        l.z_index = Some(25);
    }))
    .children((left_badge, right_controls));

    let mut bar = MediaTransportBar::new()
        .density(MediaTransportDensity::Stacked)
        .placement(MediaTransportPlacement::Overlay)
        .max_width(4096.0)
        .icons(transport_icons())
        .auto_hide(true)
        .show_play(true)
        .show_fullscreen(true);
    bar.playing = pb.state == PlaybackState::Playing;
    bar.fullscreen = is_monitor_fs;
    bar.position = pb.position_secs;
    bar.duration = pb.duration_secs;
    bar.markers = build_skip_markers(app);
    bar.volume = f64::from(pb.volume) * 100.0;
    bar.muted = pb.muted;
    bar.seekable = true;

    let source_pill = quiet_badge(
        &pb.source_label,
        SemanticColorRole::Subtle,
        SemanticColorRole::Muted,
    );
    let trailing_controls = build_transport_trailing_controls(app, true, trigger_refs);

    let mut transport = view::widget(bar)
        .leading(source_pill)
        .trailing(trailing_controls)
        .on_cx::<MediaTransportEvent>(|_, ev, cx| handle_transport_event(ev, cx))
        .on_cx::<OverlayVisibilityChanged>(move |_, ev, _| {
            overlay_visible.set_if_changed(ev.visible);
        });
    if let Some(r) = bar_ref {
        transport = transport.entity_ref(r);
    }

    let mut stage_children = vec![
        view::widget(video_tex).into_any(),
        build_stage_buffer_strip(app, buf_ref),
    ];
    if let Some(overlay) = build_stage_center_overlay(app, false) {
        stage_children.push(overlay);
    }
    stage_children.extend([
        top_header.visible(overlay_visible).into_any(),
        build_watch_osd_pill(osd_visible, initial_osd_text, osd_label_ref),
        transport.into_any(),
        build_watch_panel_host(overlay_visible, panel_content_ref),
    ]);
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
            send_action(cx, PlaybackAction::SetWatchStageHovered(ev.hovered))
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
    let drag_badge = view::widget(drag_badge_stack).children((
        status_dot(SemanticColorRole::Accent),
        view::widget(pip_title),
    ));

    let restore_btn = pip_icon_button(PIP_EXIT_ICON, "还原主窗口 (P / Esc)", |cx| {
        send_action(cx, PlaybackAction::ExitSpecialViewportMode);
    });
    let close_btn = pip_icon_button(CLOSE_ICON, "关闭画中画并暂停", |cx| {
        send_action(cx, PlaybackAction::ClosePipAndPause);
    });

    let top_actions = view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((restore_btn, close_btn));

    let top_strip = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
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
        .on_cx::<MediaTransportEvent>(|_, ev, cx| handle_transport_event(ev, cx))
        .on_cx::<OverlayVisibilityChanged>(move |_, ev, _| {
            overlay_visible.set_if_changed(ev.visible);
            edge_progress_visible.set_if_changed(!ev.visible);
        });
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
    let edge_track = Stack::row(0.0)
        .height(LengthSpec::Px(3.0))
        .with_layout(|l| {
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

    let mut pip_children = vec![view::widget(video_tex).into_any()];
    if let Some(overlay) = build_stage_center_overlay(app, true) {
        pip_children.push(overlay);
    }
    pip_children.extend([
        top_strip.into_any(),
        transport.into_any(),
        edge_progress.into_any(),
    ]);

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
            send_action(cx, PlaybackAction::SetWatchStageHovered(ev.hovered))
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
        MediaTransportEvent::PlayPause => send_action(cx, PlaybackAction::TogglePlayback),
        MediaTransportEvent::Seek(pos) => send_action(cx, PlaybackAction::SeekPlayback(*pos)),
        MediaTransportEvent::Volume(v) => {
            send_action(cx, PlaybackAction::SetVolume((*v as f32) / 100.0));
        }
        MediaTransportEvent::Mute(_) => send_action(cx, PlaybackAction::ToggleMute),
        MediaTransportEvent::Fullscreen => send_action(cx, PlaybackAction::ToggleMonitorFullscreen),
        MediaTransportEvent::MenuOpened | MediaTransportEvent::MenuClosed => {
            cx.dispatch_program_all(UiMsg::SyncWatchOverlay);
        }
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
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

fn apply_transport_status_pill_style(btn: &mut Button, active: bool, warning: bool) {
    *btn = btn
        .clone()
        .kind(if warning || active {
            ButtonKind::Subtle
        } else {
            ButtonKind::Ghost
        })
        .colors_from_style();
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
}

fn transport_status_pill(
    label: String,
    icon: nana_ui::Icon,
    active: bool,
    warning: bool,
    entity_ref: Option<view::EntityRef<Button>>,
    on_click: impl Fn(&mut nana_ui::runtime::ViewContext<'_, Button>) + Send + 'static,
) -> view::AnyView {
    let mut btn = Button::new(label)
        .size(ControlSize::Small)
        .icon(icon)
        .icon_size(13.0);
    apply_transport_status_pill_style(&mut btn, active, warning);
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.height = Some(LengthSpec::Px(24.0));
        l.min_height = Some(LengthSpec::Px(24.0));
        l.padding_left = Some(LengthSpec::Px(8.0));
        l.padding_right = Some(LengthSpec::Px(9.0));
        l.flex_shrink = Some(0.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
    }
    let mut el = view::widget(btn).on_cx::<Activate>(move |_, _, cx| on_click(cx));
    if let Some(r) = entity_ref {
        el = el.entity_ref(r);
    }
    el.into_any()
}

pub(crate) fn sync_transport_panel_triggers(
    cx: &mut AppContext,
    triggers: WatchPanelTriggerRefs,
    app: &AninekoApp,
) -> Result<(), FrameworkError> {
    let enh = &app.playback.enhancement;
    let vsr_pref = app.settings.player.super_resolution;
    let hdr_pref = app.settings.player.hdr_mode;
    let speed_active = (app.playback.speed - 1.0).abs() >= 0.01
        || app.watch_overlay_panel == WatchOverlayPanel::Speed;
    let enh_warning = (vsr_pref == SuperResolutionPreference::NvidiaVsr
        && enh.fallback_reason.is_some())
        || (hdr_pref == HdrPreference::Passthrough && !enh.display_hdr_supported);

    cx.update_component(triggers.episodes, |btn, _| {
        apply_transport_status_pill_style(
            btn,
            app.watch_overlay_panel == WatchOverlayPanel::Episodes,
            false,
        );
    })?;
    cx.update_component(triggers.sources, |btn, _| {
        apply_transport_status_pill_style(
            btn,
            app.watch_overlay_panel == WatchOverlayPanel::Sources,
            false,
        );
    })?;
    cx.update_component(triggers.speed, |btn, _| {
        apply_transport_status_pill_style(btn, speed_active, false);
    })?;
    cx.update_component(triggers.danmaku, |btn, _| {
        apply_transport_status_pill_style(
            btn,
            app.watch_overlay_panel == WatchOverlayPanel::Danmaku || app.settings.danmaku.enabled,
            app.danmaku_error.is_some(),
        );
    })?;
    cx.update_component(triggers.enhancement, |btn, _| {
        apply_transport_status_pill_style(
            btn,
            matches!(
                app.watch_overlay_panel,
                WatchOverlayPanel::Tracks | WatchOverlayPanel::Enhancement
            ),
            enh_warning,
        );
    })?;
    Ok(())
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

fn build_transport_trailing_controls(
    app: &AninekoApp,
    in_fullscreen: bool,
    trigger_refs: Option<&WatchPanelTriggerEntityRefs>,
) -> view::AnyView {
    let enh = &app.playback.enhancement;
    let vsr_pref = app.settings.player.super_resolution;
    let hdr_pref = app.settings.player.hdr_mode;
    let subject = app.active_watch_subject();

    let ep_total = subject.episodes.len();
    let ep_cur = app.playback.episode_number.round() as u32;
    let ep_label = if ep_total > 0 && ep_cur > 0 {
        format!("选集 {ep_cur}/{ep_total}")
    } else {
        "选集".to_owned()
    };
    let ep_pill = transport_status_pill(
        ep_label,
        PLAYLIST_ICON,
        app.watch_overlay_panel == WatchOverlayPanel::Episodes,
        false,
        trigger_refs.map(|r| r.episodes),
        |cx| {
            send_action(
                cx,
                PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Episodes),
            )
        },
    );

    let sources_pill = transport_status_pill(
        "数据源".to_owned(),
        SERVER_ICON,
        app.watch_overlay_panel == WatchOverlayPanel::Sources,
        false,
        trigger_refs.map(|r| r.sources),
        |cx| {
            send_action(
                cx,
                PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Sources),
            )
        },
    );

    let speed_active = (app.playback.speed - 1.0).abs() >= 0.01
        || app.watch_overlay_panel == WatchOverlayPanel::Speed;
    let speed_pill = transport_status_pill(
        format_speed_pill_label(app.playback.speed),
        CLOCK_ICON,
        speed_active,
        false,
        trigger_refs.map(|r| r.speed),
        |cx| {
            send_action(
                cx,
                PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Speed),
            )
        },
    );

    let danmaku_active =
        app.watch_overlay_panel == WatchOverlayPanel::Danmaku || app.settings.danmaku.enabled;
    let danmaku_label = if !app.danmaku_comments.is_empty() && app.settings.danmaku.enabled {
        format!("弹幕 ({})", app.danmaku_comments.len())
    } else if app.settings.danmaku.enabled {
        "弹幕".to_owned()
    } else {
        "弹幕 关".to_owned()
    };
    let danmaku_pill = transport_status_pill(
        danmaku_label,
        LIST_ICON,
        danmaku_active,
        app.danmaku_error.is_some(),
        trigger_refs.map(|r| r.danmaku),
        |cx| {
            send_action(
                cx,
                PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Danmaku),
            )
        },
    );

    let enh_warning = (vsr_pref == SuperResolutionPreference::NvidiaVsr
        && enh.fallback_reason.is_some())
        || (hdr_pref == HdrPreference::Passthrough && !enh.display_hdr_supported);
    let enh_active = matches!(
        app.watch_overlay_panel,
        WatchOverlayPanel::Tracks | WatchOverlayPanel::Enhancement
    );
    let enh_label = if vsr_pref != SuperResolutionPreference::Off {
        format!("设置 · {}", enh.vsr_effective_label)
    } else {
        "播放设置".to_owned()
    };
    let enh_pill = transport_status_pill(
        enh_label,
        ADJUSTMENTS_ICON,
        enh_active,
        enh_warning,
        trigger_refs.map(|r| r.enhancement),
        |cx| {
            send_action(
                cx,
                PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Enhancement),
            )
        },
    );

    let pip_active = app.watch_viewport_mode == WatchViewportMode::Pip;
    let pip_btn = transport_icon_button(
        if pip_active { PIP_EXIT_ICON } else { PIP_ICON },
        "画中画 (P)",
        pip_active,
        |cx| send_action(cx, PlaybackAction::TogglePip),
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
        |cx| send_action(cx, PlaybackAction::TogglePageFullscreen),
    );

    view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        ep_pill,
        sources_pill,
        speed_pill,
        danmaku_pill,
        enh_pill,
        pip_btn,
        page_fs_btn,
    ))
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
        send_action(cx, PlaybackAction::TriggerAutoNextNow);
    });
    let cancel_btn = overlay_action_pill("取消", CLOSE_ICON, false, |cx| {
        send_action(cx, PlaybackAction::CancelAutoNext);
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
        send_action(cx, PlaybackAction::SkipOpEd)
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

/// Selectable pill used by the settings panel (`Selected` when active, `Subtle` otherwise).
fn choice_pill(label: impl Into<String>, active: bool, action: AppAction) -> view::AnyView {
    let label = label.into();
    let button = if active {
        Button::new(label)
            .kind(ButtonKind::Selected)
            .size(ControlSize::Small)
    } else {
        secondary_button(label, ControlSize::Small)
    };
    view::widget(button)
        .on_cx::<Activate>(move |_, _, cx| send_action(cx, action.clone()))
        .into_any()
}

/// `label  [−] value [+]`, where pressing the value restores the default.
fn stepper_row(
    label: &'static str,
    value: String,
    is_default: bool,
    [less, reset, more]: [AppAction; 3],
) -> view::AnyView {
    let mut caption = muted_text(label);
    {
        let l = Arc::make_mut(&mut caption.style.layout);
        l.width = Some(LengthSpec::Px(72.0));
        l.flex_shrink = Some(0.0);
    }
    pill_rows(vec![
        view::widget(caption).into_any(),
        choice_pill("−", false, less),
        choice_pill(value, !is_default, reset),
        choice_pill("+", false, more),
    ])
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

pub(crate) fn build_watch_overlay_card(app: &AninekoApp) -> Option<view::AnyView> {
    if app.watch_overlay_panel == WatchOverlayPanel::None {
        return None;
    }

    let (title, body): (&str, view::AnyView) = match app.watch_overlay_panel {
        WatchOverlayPanel::None => return None,
        WatchOverlayPanel::Episodes => {
            let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("悬浮选集列表");
            {
                let l = Arc::make_mut(&mut scroll.style.layout);
                l.width = Some(LengthSpec::Fill);
                l.max_height = Some(LengthSpec::Px(340.0));
            }
            (
                "选集切换",
                view::widget(scroll)
                    .children((build_episodes_tab(app),))
                    .into_any(),
            )
        }
        WatchOverlayPanel::Sources => {
            let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("悬浮数据源列表");
            {
                let l = Arc::make_mut(&mut scroll.style.layout);
                l.width = Some(LengthSpec::Fill);
                l.max_height = Some(LengthSpec::Px(430.0));
            }
            (
                "切换数据源",
                view::widget(scroll)
                    .children((build_sources_tab(
                        app,
                        app.active_watch_subject().id,
                        app.playback.episode_id,
                        app.playback.episode_number,
                    ),))
                    .into_any(),
            )
        }
        WatchOverlayPanel::Speed => {
            let mut pills = Vec::new();
            for &preset in &PLAYBACK_SPEED_PRESETS {
                let active = (app.playback.speed - preset).abs() < 0.02;
                let label = format_speed_pill_label(preset);
                let btn = if active {
                    Button::new(label)
                        .kind(ButtonKind::Selected)
                        .size(ControlSize::Small)
                        .icon(CHECK_ICON)
                } else {
                    secondary_button(label, ControlSize::Small)
                };
                pills.push(
                    view::widget(btn)
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(cx, PlaybackAction::SetPlaybackSpeed(preset))
                        })
                        .into_any(),
                );
            }
            let row = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
                l.align_items = AlignSpec::Center;
            }))
            .children(pills);
            let hint = muted_text("快捷键：[ / ] 步进变速，Backspace 恢复 1.0x");
            (
                "播放倍速",
                view::widget(Stack::column(0.0).gap_step(SpacingStep::Sm))
                    .children((row, view::widget(hint)))
                    .into_any(),
            )
        }
        WatchOverlayPanel::Danmaku => {
            let dmk = &app.settings.danmaku;
            let toggle_btn = view::widget(if dmk.enabled {
                primary_button("弹幕：开启 (D)", ControlSize::Small).icon(CHECK_ICON)
            } else {
                secondary_button("弹幕：关闭 (D)", ControlSize::Small).icon(CLOSE_ICON)
            })
            .on_cx::<Activate>(|_, _, cx| send_action(cx, DanmakuAction::ToggleDanmaku));

            let reload_btn = view::widget(
                secondary_button(
                    if app.danmaku_loading {
                        "匹配中…"
                    } else {
                        "重新匹配弹幕"
                    },
                    ControlSize::Small,
                )
                .icon(REFRESH_ICON),
            )
            .on_cx::<Activate>(|_, _, cx| send_action(cx, DanmakuAction::ReloadDanmaku));

            let import_btn = view::widget(
                secondary_button("导入本地 XML / JSON", ControlSize::Small).icon(FOLDER_OPEN_ICON),
            )
            .on_cx::<Activate>(|_, _, cx| {
                cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::LocalDanmakuFile))
            });

            let status_text = if app.danmaku_loading {
                "正在向弹幕源检索匹配剧集…".to_owned()
            } else if let Some(err) = &app.danmaku_error {
                format!("弹幕加载提示：{err}")
            } else if app.danmaku_comments.is_empty() {
                "暂无弹幕，可点击「重新匹配」或导入本地 XML / JSON 文件".to_owned()
            } else {
                let src = if app.danmaku_source_label.is_empty() {
                    "已就绪"
                } else {
                    app.danmaku_source_label.as_str()
                };
                format!("{src} · 共 {} 条弹幕", app.danmaku_comments.len())
            };

            let mut opacity_pills = Vec::new();
            for (label, val) in [
                ("30%", 0.30_f32),
                ("60%", 0.60),
                ("85%", 0.85),
                ("100%", 1.0),
            ] {
                let active = (dmk.opacity - val).abs() < 0.08;
                let btn = if active {
                    Button::new(label)
                        .kind(ButtonKind::Selected)
                        .size(ControlSize::Small)
                } else {
                    secondary_button(label, ControlSize::Small)
                };
                opacity_pills.push(
                    view::widget(btn)
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(cx, DanmakuAction::SetDanmakuOpacity(val))
                        })
                        .into_any(),
                );
            }

            let mut density_pills = Vec::new();
            for (label, val) in [("精简", 0.35_f32), ("适中", 0.70), ("密集", 1.0)] {
                let active = (dmk.density - val).abs() < 0.12;
                let btn = if active {
                    Button::new(label)
                        .kind(ButtonKind::Selected)
                        .size(ControlSize::Small)
                } else {
                    secondary_button(label, ControlSize::Small)
                };
                density_pills.push(
                    view::widget(btn)
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(cx, DanmakuAction::SetDanmakuDensity(val))
                        })
                        .into_any(),
                );
            }

            let mut size_pills = Vec::new();
            for (label, val) in [("小 (20)", 20_u16), ("中 (26)", 26), ("大 (32)", 32)] {
                let active = dmk.font_size == val;
                let btn = if active {
                    Button::new(label)
                        .kind(ButtonKind::Selected)
                        .size(ControlSize::Small)
                } else {
                    secondary_button(label, ControlSize::Small)
                };
                size_pills.push(
                    view::widget(btn)
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(cx, DanmakuAction::SetDanmakuFontSize(val))
                        })
                        .into_any(),
                );
            }

            let show_scroll = dmk.show_scroll;
            let show_top = dmk.show_top;
            let show_bottom = dmk.show_bottom;
            let mode_pills = vec![
                view::widget(if show_scroll {
                    Button::new("滚动弹幕")
                        .kind(ButtonKind::Selected)
                        .size(ControlSize::Small)
                        .icon(CHECK_ICON)
                } else {
                    secondary_button("滚动弹幕", ControlSize::Small)
                })
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(
                        cx,
                        DanmakuAction::SetDanmakuModeFilter {
                            scroll: Some(!show_scroll),
                            top: None,
                            bottom: None,
                        },
                    )
                })
                .into_any(),
                view::widget(if show_top {
                    Button::new("顶部固定")
                        .kind(ButtonKind::Selected)
                        .size(ControlSize::Small)
                        .icon(CHECK_ICON)
                } else {
                    secondary_button("顶部固定", ControlSize::Small)
                })
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(
                        cx,
                        DanmakuAction::SetDanmakuModeFilter {
                            scroll: None,
                            top: Some(!show_top),
                            bottom: None,
                        },
                    )
                })
                .into_any(),
                view::widget(if show_bottom {
                    Button::new("底部固定")
                        .kind(ButtonKind::Selected)
                        .size(ControlSize::Small)
                        .icon(CHECK_ICON)
                } else {
                    secondary_button("底部固定", ControlSize::Small)
                })
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(
                        cx,
                        DanmakuAction::SetDanmakuModeFilter {
                            scroll: None,
                            top: None,
                            bottom: Some(!show_bottom),
                        },
                    )
                })
                .into_any(),
            ];

            let send_sig = signal(String::new());
            let send_input = view::widget(
                TextInput::new("")
                    .placeholder("发条本地弹幕试试…")
                    .size(ControlSize::Small),
            )
            .model(send_sig);
            let send_btn = view::widget(primary_button("发送", ControlSize::Small))
                .on_cx::<Activate>(move |_, _, cx| {
                    let txt = send_sig.get();
                    if !txt.trim().is_empty() {
                        send_sig.set(String::new());
                        send_action(cx, DanmakuAction::SendLocalDanmaku(txt));
                    }
                });

            (
                "弹幕设置",
                view::widget(Stack::column(0.0).gap_step(SpacingStep::Sm))
                    .children((
                        view::widget(
                            Stack::row(0.0)
                                .gap_step(SpacingStep::Xs)
                                .with_layout(|l| l.flex_wrap = FlexWrap::Wrap),
                        )
                        .children((toggle_btn, reload_btn, import_btn)),
                        view::widget(muted_text(status_text)),
                        view::widget(styled_text(
                            "透明度与密度",
                            TypeRole::Meta,
                            TextWeight::Semibold,
                            None,
                            None,
                        )),
                        pill_rows(opacity_pills),
                        pill_rows(density_pills),
                        view::widget(styled_text(
                            "字号与位置过滤",
                            TypeRole::Meta,
                            TextWeight::Semibold,
                            None,
                            None,
                        )),
                        pill_rows(size_pills),
                        pill_rows(mode_pills),
                        view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs))
                            .children((send_input, send_btn)),
                    ))
                    .into_any(),
            )
        }
        WatchOverlayPanel::Tracks | WatchOverlayPanel::Enhancement => {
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
                        Button::new(label)
                            .kind(ButtonKind::Selected)
                            .size(ControlSize::Small)
                            .icon(CHECK_ICON)
                    } else {
                        secondary_button(label, ControlSize::Small)
                    };
                    audio_btns.push(
                        view::widget(btn)
                            .on_cx::<Activate>(move |_, _, cx| {
                                send_action(cx, PlaybackAction::SelectAudioTrack(Some(id)))
                            })
                            .into_any(),
                    );
                }
            }

            let mut sub_btns = Vec::new();
            let off_active = app.playback.active_subtitle_track.is_none();
            let off_btn = if off_active {
                Button::new("关闭字幕")
                    .kind(ButtonKind::Selected)
                    .size(ControlSize::Small)
                    .icon(CLOSE_ICON)
            } else {
                secondary_button("关闭字幕", ControlSize::Small)
            };
            sub_btns.push(
                view::widget(off_btn)
                    .on_cx::<Activate>(|_, _, cx| {
                        send_action(cx, PlaybackAction::SelectSubtitleTrack(None))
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
                    Button::new(label)
                        .kind(ButtonKind::Selected)
                        .size(ControlSize::Small)
                        .icon(CHECK_ICON)
                } else {
                    secondary_button(label, ControlSize::Small)
                };
                sub_btns.push(
                    view::widget(btn)
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(cx, PlaybackAction::SelectSubtitleTrack(Some(id)))
                        })
                        .into_any(),
                );
            }
            sub_btns.push(
                view::widget(
                    secondary_button("加载外挂字幕...", ControlSize::Small).icon(FOLDER_OPEN_ICON),
                )
                .on_cx::<Activate>(|_, _, cx| {
                    cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::ExternalSubtitle));
                })
                .into_any(),
            );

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
            .on_cx::<Activate>(|_, _, cx| send_action(cx, PlaybackAction::CycleSuperResolution));
            let hdr_btn = view::widget(
                secondary_button(
                    format!("HDR 模式：{}", hdr_pref.label_zh()),
                    ControlSize::Small,
                )
                .icon(HDR_ICON),
            )
            .on_cx::<Activate>(|_, _, cx| send_action(cx, PlaybackAction::CycleHdrMode));
            let detail_pills = match vsr_pref {
                SuperResolutionPreference::Anime4k => {
                    let mut preset_pills = Vec::new();
                    for preset in Anime4kPreset::all() {
                        let active = app.settings.player.anime4k_preset == preset;
                        let btn = if active {
                            Button::new(preset.short_label_zh())
                                .kind(ButtonKind::Selected)
                                .size(ControlSize::Small)
                        } else {
                            secondary_button(preset.short_label_zh(), ControlSize::Small)
                        };
                        preset_pills.push(
                            view::widget(btn)
                                .on_cx::<Activate>(move |_, _, cx| {
                                    send_action(cx, PlaybackAction::SetAnime4kPreset(preset))
                                })
                                .into_any(),
                        );
                    }
                    Some(pill_rows(preset_pills))
                }
                SuperResolutionPreference::NvidiaVsr => {
                    let mut quality_pills = Vec::new();
                    for q in 1..=4 {
                        let active = app.settings.player.vsr_quality == q;
                        let label = format!("VSR L{q}");
                        let btn = if active {
                            Button::new(label)
                                .kind(ButtonKind::Selected)
                                .size(ControlSize::Small)
                        } else {
                            secondary_button(label, ControlSize::Small)
                        };
                        quality_pills.push(
                            view::widget(btn)
                                .on_cx::<Activate>(move |_, _, cx| {
                                    send_action(cx, PlaybackAction::SetVsrQuality(q))
                                })
                                .into_any(),
                        );
                    }
                    Some(pill_rows(quality_pills))
                }
                SuperResolutionPreference::Off | SuperResolutionPreference::QualityScaler => None,
            };
            let status_note = if let Some(reason) = &enh.fallback_reason {
                muted_text(reason.clone())
            } else {
                muted_text(format!(
                    "当前生效：{} · {} · GPU：{}",
                    enh.vsr_effective_label, enh.hdr_effective_label, enh.gpu_name
                ))
            };
            let content = view::widget(Stack::column(0.0).gap_step(SpacingStep::Sm)).with(|col| {
                col.add(view::widget(styled_text(
                    "音轨 (快捷键 A)",
                    TypeRole::Meta,
                    TextWeight::Semibold,
                    None,
                    None,
                )));
                col.add(pill_rows(audio_btns));
                col.add(view::widget(styled_text(
                    "字幕 (快捷键 S)",
                    TypeRole::Meta,
                    TextWeight::Semibold,
                    None,
                    None,
                )));
                col.add(pill_rows(sub_btns));
                if app.playback.active_subtitle_track.is_some() {
                    let delay = app.playback.subtitle_delay_secs;
                    let scale = app.playback.subtitle_scale;
                    col.add(stepper_row(
                        "字幕延迟",
                        format!("{delay:+.1} 秒"),
                        delay.abs() < 0.05,
                        [
                            AppAction::Playback(PlaybackAction::SetSubtitleDelay(delay - 0.5)),
                            AppAction::Playback(PlaybackAction::SetSubtitleDelay(0.0)),
                            AppAction::Playback(PlaybackAction::SetSubtitleDelay(delay + 0.5)),
                        ],
                    ));
                    col.add(stepper_row(
                        "字幕大小",
                        format!("{:.0}%", scale * 100.0),
                        (scale - 1.0).abs() < 0.01,
                        [
                            AppAction::Playback(PlaybackAction::SetSubtitleScale(scale - 0.1)),
                            AppAction::Playback(PlaybackAction::SetSubtitleScale(1.0)),
                            AppAction::Playback(PlaybackAction::SetSubtitleScale(scale + 0.1)),
                        ],
                    ));
                }
                col.add(hairline_divider());
                col.add(view::widget(styled_text(
                    "画面比例",
                    TypeRole::Meta,
                    TextWeight::Semibold,
                    None,
                    None,
                )));
                col.add(pill_rows(
                    AspectRatioMode::all()
                        .into_iter()
                        .map(|mode| {
                            choice_pill(
                                mode.short_label_zh(),
                                app.playback.aspect_ratio == mode,
                                AppAction::Playback(PlaybackAction::SetAspectRatio(mode)),
                            )
                        })
                        .collect(),
                ));
                col.add(hairline_divider());
                col.add(view::widget(styled_text(
                    "画质增强",
                    TypeRole::Meta,
                    TextWeight::Semibold,
                    None,
                    None,
                )));
                col.add(
                    view::widget(
                        Stack::row(0.0)
                            .gap_step(SpacingRole::Buttons)
                            .with_layout(|l| l.flex_wrap = FlexWrap::Wrap),
                    )
                    .children((vsr_btn, hdr_btn)),
                );
                if let Some(pills) = detail_pills {
                    col.add(pills);
                }
                col.add(view::widget(status_note));
            });
            let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("播放设置");
            {
                let l = Arc::make_mut(&mut scroll.style.layout);
                l.width = Some(LengthSpec::Fill);
                l.max_height = Some(LengthSpec::Px(400.0));
            }
            (
                "播放设置",
                view::widget(scroll).children((content,)).into_any(),
            )
        }
    };

    let close_btn = transport_icon_button(CLOSE_ICON, "关闭面板", false, |cx| {
        send_action(cx, PlaybackAction::CloseWatchOverlayPanel)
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
    overlay_card
        .style
        .set_elevation(Some(ElevationRole::Overlay));
    Some(
        view::widget(overlay_card)
            .children((header, hairline_divider(), body))
            .into_any(),
    )
}

fn build_stage_center_overlay(app: &AninekoApp, compact_pip: bool) -> Option<view::AnyView> {
    let pb = &app.playback;
    if app.player_unavailable_reason.is_some() {
        let install_busy = app.libmpv_install_state.is_busy();
        let install_label = if install_busy {
            app.libmpv_install_state.status_label_zh()
        } else {
            "一键下载并安装播放内核".to_owned()
        };
        let mut install_btn = primary_button(install_label, ControlSize::Small).icon(DOWNLOAD_ICON);
        install_btn.disabled = install_busy;
        let install_widget = view::widget(install_btn).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, PlaybackAction::InstallLibmpvRuntime);
        });

        let actions_row = Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.justify_content = JustifySpec::Center;
            l.flex_wrap = FlexWrap::Wrap;
        });
        let actions: view::AnyView = if compact_pip {
            view::widget(actions_row)
                .children((
                    install_widget,
                    view::widget(secondary_button("恢复主窗口", ControlSize::Small))
                        .on_cx::<Activate>(|_, _, cx| {
                            send_action(cx, PlaybackAction::ExitSpecialViewportMode);
                        }),
                ))
                .into_any()
        } else {
            view::widget(actions_row)
                .children((
                    install_widget,
                    view::widget(secondary_button("选择本地 DLL…", ControlSize::Small))
                        .on_cx::<Activate>(|_, _, cx| {
                            cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::CustomLibmpvDll));
                        }),
                    view::widget(
                        media_secondary_button("打开运行目录", ControlSize::Small)
                            .icon(FOLDER_OPEN_ICON),
                    )
                    .on_cx::<Activate>(|_, _, cx| {
                        cx.dispatch_program_all(UiMsg::OpenLibmpvRuntimeDir);
                    }),
                ))
                .into_any()
        };

        let card_stack = Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .padding_step(SpacingStep::Lg, SpacingStep::Md)
            .radius(RadiusTier::Lg)
            .with_layout(|l| {
                l.max_width = Some(LengthSpec::Px(if compact_pip { 380.0 } else { 540.0 }));
                l.align_items = AlignSpec::Center;
                l.pointer_events = Some(PointerEventsSpec::Auto);
                apply_media_scrim_style(l, 0.90, 0.16);
            });
        let detail_text = if install_busy {
            app.libmpv_install_state.status_label_zh()
        } else if let anineko_app::LibmpvInstallState::Failed(err) = &app.libmpv_install_state {
            format!("安装失败：{err}（可在「设置 -> 网络代理」检查代理后重试）")
        } else {
            "未检测到 libmpv 解码引擎，点击下方即可自动下载安装并热加载（无需重启）".to_owned()
        };
        let card = view::widget(card_stack).children((
            view::widget(on_media_text(
                "播放引擎未就绪",
                TypeRole::Body,
                TextWeight::Semibold,
                Some(1),
            )),
            view::widget(on_media_text(
                detail_text,
                TypeRole::Meta,
                TextWeight::Regular,
                Some(3),
            )),
            actions,
        ));
        return Some(center_overlay_wrapper(card.into_any()));
    }

    if let Some(err) = &pb.last_playback_error {
        let retry_btn =
            view::widget(primary_button("重试当前线路", ControlSize::Small).icon(REFRESH_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, PlaybackAction::RetryCurrentPlaybackSource)
            });
        let actions_row = Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.justify_content = JustifySpec::Center;
            l.flex_wrap = FlexWrap::Wrap;
        });
        let actions: view::AnyView = if compact_pip {
            view::widget(actions_row)
                .children((
                    retry_btn,
                    view::widget(media_secondary_button("恢复主窗口", ControlSize::Small))
                        .on_cx::<Activate>(|_, _, cx| {
                            send_action(cx, PlaybackAction::ExitSpecialViewportMode);
                        }),
                ))
                .into_any()
        } else {
            view::widget(actions_row)
                .children((
                    retry_btn,
                    view::widget(
                        secondary_button("切换数据源", ControlSize::Small).icon(SERVER_ICON),
                    )
                    .on_cx::<Activate>(|_, _, cx| {
                        send_action(
                            cx,
                            PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Sources),
                        );
                    }),
                    view::widget(
                        media_secondary_button("播放设置", ControlSize::Small)
                            .icon(ADJUSTMENTS_ICON),
                    )
                    .on_cx::<Activate>(|_, _, cx| {
                        send_action(cx, ShellAction::Navigate(Route::Settings));
                    }),
                ))
                .into_any()
        };
        let card_stack = Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .padding_step(SpacingStep::Lg, SpacingStep::Md)
            .radius(RadiusTier::Lg)
            .with_layout(|l| {
                l.max_width = Some(LengthSpec::Px(if compact_pip { 380.0 } else { 520.0 }));
                l.align_items = AlignSpec::Center;
                l.pointer_events = Some(PointerEventsSpec::Auto);
                apply_media_scrim_style(l, 0.90, 0.16);
            });
        let card = view::widget(card_stack).children((
            view::widget(on_media_text(
                "当前视频未能正常加载",
                TypeRole::Body,
                TextWeight::Semibold,
                Some(1),
            )),
            view::widget(on_media_text(
                err.clone(),
                TypeRole::Meta,
                TextWeight::Regular,
                Some(3),
            )),
            actions,
        ));
        return Some(center_overlay_wrapper(card.into_any()));
    }

    if pb.state == PlaybackState::Buffering {
        let buffering_msg = if app.has_pending_sources_queries() {
            "正在自动检索最佳数据源并准备播放…"
        } else {
            "正在连接数据源并缓冲视频，请稍候…"
        };
        return Some(stage_center_notice(buffering_msg.to_owned()));
    }

    if !compact_pip && pb.state == PlaybackState::Idle {
        let idle_msg = if app.has_pending_sources_queries() {
            "正在自动检索最佳数据源并准备播放…"
        } else {
            "暂未找到可用播放源，点击底部控制栏「数据源」选择片源，或在「本地库」打开本地文件"
        };
        return Some(stage_center_notice(idle_msg.to_owned()));
    }
    None
}

fn center_overlay_wrapper(child: view::AnyView) -> view::AnyView {
    view::widget(Stack::column(0.0).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(24.0));
        l.offset_right = Some(LengthSpec::Px(24.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.offset_bottom = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Center;
        l.justify_content = JustifySpec::Center;
        l.pointer_events = Some(PointerEventsSpec::None);
        l.z_index = Some(22);
    }))
    .children((child,))
    .into_any()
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

    center_overlay_wrapper(badge.into_any())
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
                send_action(
                    cx,
                    PlaybackAction::SetEpisodeDisplayMode(EpisodeDisplayMode::List),
                );
            }),
        },
        CapsuleTabItem {
            label: EpisodeDisplayMode::Grid.label_zh().to_owned(),
            icon: Some(LAYOUT_GRID_ICON),
            active: mode == EpisodeDisplayMode::Grid,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    PlaybackAction::SetEpisodeDisplayMode(EpisodeDisplayMode::Grid),
                );
            }),
        },
    ])
}

/// Grid mode (`EpisodeDisplayMode::Grid`): compact 5-state legend + pill episode grid ONLY.
pub(crate) fn build_episodes_grid_view(app: &AninekoApp, subject_id: u64) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();

    let legend = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
    .children((
        legend_dot_item(SemanticColorRole::Success, "已看"),
        legend_dot_item(SemanticColorRole::Accent, "已缓存"),
        legend_dot_item(SemanticColorRole::Warning, "下载中"),
        legend_dot_item(SemanticColorRole::Text, "未看"),
        legend_dot_item(SemanticColorRole::Faint, "未播"),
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
                    && (ep.id == pb.episode_id || (ep.number - pb.episode_number).abs() < 0.05),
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
pub(crate) fn build_episodes_list_view(app: &AninekoApp, subject_id: u64) -> view::AnyView {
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
    {
        let l = Arc::make_mut(&mut status_indicator.style.layout);
        l.width = Some(LengthSpec::Px(22.0));
        l.min_width = Some(LengthSpec::Px(22.0));
        l.height = Some(LengthSpec::Px(22.0));
        l.min_height = Some(LengthSpec::Px(22.0));
        l.flex_shrink = Some(0.0);
        l.pointer_events = Some(PointerEventsSpec::None);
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
            TrackingAction::SetEpisodeStatus {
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
            send_action(cx, ShellAction::Navigate(Route::Cache));
        }
        EpisodeStatus::Watched | EpisodeStatus::Unwatched => {
            send_action(
                cx,
                DownloadAction::CacheSingleEpisode {
                    subject_id,
                    episode_id: ep_id,
                },
            );
        }
        EpisodeStatus::Unaired => {}
    });

    let trailing_actions =
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Xxs).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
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
                    PlaybackAction::PlayEpisode {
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
                PlaybackAction::PlayEpisode {
                    subject_id,
                    episode_id: Some(ep_id),
                    source_id: None,
                },
            );
        })
        .into_any()
}

pub(crate) fn build_sources_tab(
    app: &AninekoApp,
    target_subject_id: anineko_app::SubjectId,
    target_ep_id: u64,
    target_ep_num: f32,
) -> view::AnyView {
    let pb = &app.playback;
    let subject_id = target_subject_id;
    let ep_id = target_ep_id;
    let ep_num = target_ep_num;
    let all_sources = app.sources_for_episode(subject_id, (ep_num > 0.0).then_some(ep_num));
    let sources = app.filtered_sources_for_episode(subject_id, (ep_num > 0.0).then_some(ep_num));
    let online_item_count = all_sources
        .iter()
        .filter(|s| matches!(s.protocol, SourceProtocol::Http | SourceProtocol::Hls))
        .count();
    let bt_item_count = all_sources
        .iter()
        .filter(|s| s.protocol == SourceProtocol::BitTorrent)
        .count();
    let enabled_online_count = app.enabled_online_source_count();

    let add_online_btn =
        view::widget(secondary_button("添加在线源", ControlSize::Small).icon(LINK_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(
                    cx,
                    SourceAction::OpenSourceDialog(SourceDialogTab::CustomServer),
                );
            });
    let refresh_btn =
        view::widget(secondary_button("重新检索", ControlSize::Small).icon(REFRESH_ICON))
            .on_cx::<Activate>(move |_, _, cx| {
                send_action(
                    cx,
                    SourceAction::RefreshEpisodeSources {
                        subject_id,
                        episode_number: (ep_num > 0.0).then_some(ep_num),
                    },
                );
            });

    let header_actions = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .children((add_online_btn, refresh_btn));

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
        header_actions,
    ));

    let active_filter_count = usize::from(app.watch_source_protocol_filter.is_some())
        + usize::from(app.watch_source_resolution_filter.is_some())
        + usize::from(app.watch_source_subtitle_filter.is_some())
        + usize::from(app.watch_source_fansub_filter.is_some());
    let has_active_filter = active_filter_count > 0;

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
            SourceAction::SetWatchSourceSearchQuery(ev.value.as_str().to_owned()),
        );
    })
    .on_cx::<TextSubmitted>(|_, _, cx| {
        send_action(cx, SourceAction::TriggerWatchSourceCustomSearch);
    }),));
    let search_btn =
        view::widget(secondary_button("搜索", ControlSize::Small)).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, SourceAction::TriggerWatchSourceCustomSearch)
        });
    let filter_label = if active_filter_count > 0 {
        format!("筛选 ({active_filter_count})")
    } else {
        "筛选".to_owned()
    };
    let filter_toggle_btn = view::widget(
        Button::new(filter_label)
            .kind(if app.watch_sources_filters_open || has_active_filter {
                ButtonKind::Selected
            } else {
                ButtonKind::Subtle
            })
            .size(ControlSize::Small)
            .icon(FILTER_ICON),
    )
    .on_cx::<Activate>(|_, _, cx| send_action(cx, SourceAction::ToggleWatchSourceFilters));
    let alias_btn = view::widget(secondary_button("存为别名", ControlSize::Small))
        .on_cx::<Activate>(|_, _, cx| send_action(cx, SourceAction::SaveWatchSourceAlias));
    let search_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
    .with(|row| {
        row.add(search_input);
        row.add(search_btn);
        row.add(filter_toggle_btn);
        if !app.watch_sources_filters_open && has_active_filter {
            row.add(
                view::widget(secondary_button("清除筛选", ControlSize::Small)).on_cx::<Activate>(
                    |_, _, cx| {
                        send_action(cx, SourceAction::ClearWatchSourceFilters);
                    },
                ),
            );
        }
        row.add(alias_btn);
    });

    let make_chip = |label: String, active: bool, action: AppAction| -> view::AnyView {
        filter_pill(label, active, move |cx| send_action(cx, action.clone()))
    };

    let online_label = if online_item_count > 0 {
        format!("在线源 ({online_item_count})")
    } else {
        "在线源".into()
    };
    let bt_label = if bt_item_count > 0 {
        format!("BT ({bt_item_count})")
    } else {
        "BT".into()
    };

    let proto_pills = vec![
        make_chip(
            "全部".into(),
            app.watch_source_protocol_filter.is_none(),
            AppAction::Source(SourceAction::SetWatchSourceProtocolFilter(None)),
        ),
        make_chip(
            online_label,
            app.watch_source_protocol_filter == Some(WatchSourceProtocolFilter::Online),
            AppAction::Source(SourceAction::SetWatchSourceProtocolFilter(Some(
                WatchSourceProtocolFilter::Online,
            ))),
        ),
        make_chip(
            bt_label,
            app.watch_source_protocol_filter == Some(WatchSourceProtocolFilter::BitTorrent),
            AppAction::Source(SourceAction::SetWatchSourceProtocolFilter(Some(
                WatchSourceProtocolFilter::BitTorrent,
            ))),
        ),
        make_chip(
            "HLS".into(),
            app.watch_source_protocol_filter == Some(WatchSourceProtocolFilter::Hls),
            AppAction::Source(SourceAction::SetWatchSourceProtocolFilter(Some(
                WatchSourceProtocolFilter::Hls,
            ))),
        ),
        make_chip(
            "HTTP".into(),
            app.watch_source_protocol_filter == Some(WatchSourceProtocolFilter::Http),
            AppAction::Source(SourceAction::SetWatchSourceProtocolFilter(Some(
                WatchSourceProtocolFilter::Http,
            ))),
        ),
    ];

    let res_pills = vec![
        make_chip(
            "全清晰度".into(),
            app.watch_source_resolution_filter.is_none(),
            AppAction::Source(SourceAction::SetWatchSourceResolutionFilter(None)),
        ),
        make_chip(
            "1080p".into(),
            app.watch_source_resolution_filter.as_deref() == Some("1080p"),
            AppAction::Source(SourceAction::SetWatchSourceResolutionFilter(Some(
                "1080p".into(),
            ))),
        ),
        make_chip(
            "2160p".into(),
            app.watch_source_resolution_filter.as_deref() == Some("2160p"),
            AppAction::Source(SourceAction::SetWatchSourceResolutionFilter(Some(
                "2160p".into(),
            ))),
        ),
    ];

    let sub_pills = vec![
        make_chip(
            "全字幕".into(),
            app.watch_source_subtitle_filter.is_none(),
            AppAction::Source(SourceAction::SetWatchSourceSubtitleFilter(None)),
        ),
        make_chip(
            "CHS".into(),
            app.watch_source_subtitle_filter.as_deref() == Some("CHS"),
            AppAction::Source(SourceAction::SetWatchSourceSubtitleFilter(Some(
                "CHS".into(),
            ))),
        ),
        make_chip(
            "CHT".into(),
            app.watch_source_subtitle_filter.as_deref() == Some("CHT"),
            AppAction::Source(SourceAction::SetWatchSourceSubtitleFilter(Some(
                "CHT".into(),
            ))),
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
            AppAction::Source(SourceAction::SetWatchSourceFansubFilter(None))
        } else {
            AppAction::Source(SourceAction::SetWatchSourceFansubFilter(Some(fg.clone())))
        };
        fansub_pills.push(make_chip(fg, active, action));
    }

    let mut primary_filters = proto_pills;
    primary_filters.extend(res_pills);

    let mut secondary_filters = sub_pills;
    secondary_filters.extend(fansub_pills);

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_bottom = Some(LengthSpec::Px(8.0));
            }),
    )
    .with(|col| {
        col.add(header_row);
        col.add(search_row);
        if app.watch_sources_filters_open {
            col.add(pill_rows(primary_filters));
            col.add(pill_rows(secondary_filters));
            if has_active_filter {
                col.add(
                    view::widget(secondary_button("重置过滤", ControlSize::Small))
                        .on_cx::<Activate>(|_, _, cx| {
                            send_action(cx, SourceAction::ClearWatchSourceFilters);
                        }),
                );
            }
        }
        if enabled_online_count == 0 && !app.has_pending_sources_queries() {
            col.add(
                callout(
                    INFO_CIRCLE_ICON,
                    StatusTone::Info,
                    "当前仅启用 BT/RSS 源，可点击右上角「添加在线源」接入 Jellyfin/Emby/Alist/WebDAV 或 JSON API。",
                )
                .into_any(),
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
            let filtering_online = matches!(
                app.watch_source_protocol_filter,
                Some(
                    WatchSourceProtocolFilter::Online
                        | WatchSourceProtocolFilter::Http
                        | WatchSourceProtocolFilter::Hls
                )
            );
            if filtering_online && enabled_online_count == 0 && !app.has_pending_sources_queries() {
                col.add(
                    empty_state("尚未配置在线直连源")
                        .message("当前仅启用了 BT/RSS 源，可添加 Jellyfin / Emby / Alist / WebDAV 或 JSON API 实现在线直连播放")
                        .icon(LINK_ICON)
                        .action(
                            view::widget(primary_button("添加自建库 / API", ControlSize::Small))
                                .on_cx::<Activate>(|_, _, cx| {
                                    send_action(
                                        cx,
                                        SourceAction::OpenSourceDialog(
                                            SourceDialogTab::CustomServer,
                                        ),
                                    );
                                })
                                .into_any(),
                        )
                        .into_any(),
                );
                return;
            }
            let (title, empty_msg) = if app.has_pending_sources_queries() {
                ("正在检索数据源", "正在从已配置流媒体源与 RSS 检索可用资源…")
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
                        match src.protocol {
                            SourceProtocol::Hls => {
                                badge_row.add(emerald_pill_badge("在线 · HLS"));
                            }
                            SourceProtocol::Http => {
                                badge_row.add(emerald_pill_badge("在线 · HTTP"));
                            }
                            SourceProtocol::BitTorrent => {
                                badge_row.add(quiet_badge(
                                    "BT",
                                    SemanticColorRole::Subtle,
                                    SemanticColorRole::Muted,
                                ));
                            }
                        }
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
                {
                    let is_active = pb.source_label == src.title || pb.source_label == sid;
                    view::widget(
                        Button::new(if is_active { "播放中" } else { "播放" })
                            .kind(if is_active {
                                ButtonKind::Selected
                            } else {
                                ButtonKind::Subtle
                            })
                            .size(ControlSize::Small),
                    )
                    .on_cx::<Activate>(move |_, _, cx| {
                        send_action(
                            cx,
                            PlaybackAction::PlayEpisode {
                                subject_id,
                                episode_id: Some(ep_id),
                                source_id: Some(sid.clone()),
                            },
                        );
                    })
                },
                view::widget(secondary_button("缓存", ControlSize::Small)).on_cx::<Activate>(
                    move |_, _, cx| {
                        send_action(
                            cx,
                            DownloadAction::EnqueueDownload(NewDownloadDraft {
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
