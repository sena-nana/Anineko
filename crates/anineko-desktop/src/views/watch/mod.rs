//! Pure Cinema Watch Page (`Route::Watch(SubjectId)`) — Seanime Obsidian Cinema Stage.
//!
//! Layout:
//! - Full-workspace `#06080C` cinema canvas centering a crisp `16:9` `GpuTextureView` stage
//!   (no permanent right sidebar or metadata card — work metadata lives in `Route::Detail`).
//! - Hover/paused auto-revealing top HUD (`← 返回详情`, title, buffer telemetry, PiP / Fullscreen).
//! - Bottom cinema transport bar (`MediaTransportBar`) with clickable floating popover menus:
//!   `选集` (`Episodes`), `数据源` (`Sources`), `倍速` (`Speed`), `音轨/字幕` (`Tracks`),
//!   and `增强` (`Enhancement`).

mod banners;
mod current_source;
mod danmaku_panel;
mod episodes;
mod panels;
mod settings_panel;
mod sources;
mod transport;

use std::sync::Arc;

use anineko_app::{
    AninekoApp, PlaybackAction, PlaybackState, SkipSegmentKind, WatchViewportMode,
    format_episode_heading, format_speed,
};

use nana_ui::runtime::view::{self, IntoView, Signal, signal};
use nana_ui::runtime::{
    AlignSpec, AppContext, Button, Entity, FrameworkError, GpuTextureView, JustifySpec, LengthSpec,
    MediaTransportBar, MediaTransportDensity, MediaTransportEvent, MediaTransportPlacement,
    MountedView, OverflowSpec, OverlayVisibilityChanged, PointerEventsSpec, PointerHoverChanged,
    PositionSpec, RadiusTier, RangeMarker, SemanticColorRole, StableNodeId, Stack, Text,
    WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, SpacingStep, TextWeight, TypeRole, space};

use crate::capsule::{accent_pill_badge, status_dot};
use crate::design::{
    CLOSE_ICON, FULLSCREEN_EXIT_ICON, FULLSCREEN_ICON, PAGE_FULLSCREEN_ICON, PIP_EXIT_ICON,
    PIP_ICON, apply_cinema_canvas_style, apply_media_progress_track_style, apply_media_scrim_style,
    on_media_text, quiet_badge, transport_icons,
};
use crate::layout::{FLOATING_TITLEBAR_CLEARANCE, buttons};
use crate::textures::PLAYER_FRAME_SLOT;
use crate::views::send_action;

use banners::*;
use danmaku_panel::danmaku_panel;
use panels::*;
use settings_panel::settings_panel;
use transport::*;

use current_source::build_current_source_panel;
pub(crate) use episodes::*;
pub(crate) use panels::build_watch_overlay_card;
pub(crate) use sources::build_sources_tab;
pub(crate) use transport::sync_transport_panel_triggers;

/// Every overlay keeps this distance from the edges of the stage.
const STAGE_INSET: f32 = space::XL;
/// Height of the stacked transport bar plus one [`STAGE_INSET`]: where overlays above it end.
const TRANSPORT_CLEARANCE: f32 = 94.0;
const PANEL_WIDTH: f32 = 480.0;
const STAGE_RADIUS: f32 = 12.0;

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

    if app.watch.viewport_mode == WatchViewportMode::Pip {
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
        let root = match app.watch.viewport_mode {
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
    match app.watch.viewport_mode {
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
            .padding_step(SpacingStep::Lg, SpacingStep::Xs)
            .radius(RadiusTier::Full)
            .with_layout(|l| {
                l.position = PositionSpec::Absolute;
                l.offset_top = Some(LengthSpec::Px(STAGE_INSET));
                l.offset_right = Some(LengthSpec::Px(STAGE_INSET));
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
        l.offset_right = Some(LengthSpec::Px(STAGE_INSET));
        l.offset_bottom = Some(LengthSpec::Px(TRANSPORT_CLEARANCE));
        l.width = Some(LengthSpec::Px(PANEL_WIDTH));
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
    video_tex.corner_radius = STAGE_RADIUS;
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
            .padding_step(SpacingStep::Lg, SpacingStep::Xs)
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
        l.offset_top = Some(LengthSpec::Px(STAGE_INSET));
        l.offset_left = Some(LengthSpec::Px(STAGE_INSET));
        l.offset_right = Some(LengthSpec::Px(STAGE_INSET));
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
    // Once the episode has ended there is nothing left to skip; both notices share one corner.
    stage_children
        .extend(build_auto_next_countdown_banner(app).or_else(|| build_skip_op_ed_banner(app)));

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
                l.padding_left = Some(LengthSpec::Px(space::PAGE));
                l.padding_right = Some(LengthSpec::Px(space::PAGE));
                l.padding_top = Some(LengthSpec::Px(FLOATING_TITLEBAR_CLEARANCE + space::SM));
                l.padding_bottom = Some(LengthSpec::Px(space::PAGE));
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
    let is_monitor_fs = app.watch.viewport_mode == WatchViewportMode::MonitorFullscreen;
    let mode_label = app.watch.viewport_mode.label_zh();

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
        .padding_step(SpacingStep::Lg, SpacingStep::Xs)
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

    let right_controls = view::widget(buttons()).children((pip_btn, alt_fs_btn, exit_btn));

    let top_header = view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_top = Some(LengthSpec::Px(STAGE_INSET));
        l.offset_left = Some(LengthSpec::Px(STAGE_INSET));
        l.offset_right = Some(LengthSpec::Px(STAGE_INSET));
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
    // Once the episode has ended there is nothing left to skip; both notices share one corner.
    stage_children
        .extend(build_auto_next_countdown_banner(app).or_else(|| build_skip_op_ed_banner(app)));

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
        .padding_step(SpacingStep::Md, SpacingStep::Xxs)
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
        l.offset_top = Some(LengthSpec::Px(STAGE_INSET));
        l.offset_left = Some(LengthSpec::Px(STAGE_INSET));
        l.offset_right = Some(LengthSpec::Px(STAGE_INSET));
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
