//! Transport bar controls and the pills that open the floating panels.

use std::sync::Arc;

use anineko_app::{AninekoApp, PlaybackAction, WatchOverlayPanel, WatchViewportMode};
use anineko_core::{HdrPreference, SuperResolutionPreference};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AppContext, Button, ControlSize, FrameworkError, IconButton, LengthSpec,
    MediaTransportBar, MediaTransportEvent, SemanticColorRole, WhiteSpaceSpec,
};
use nana_ui::theme::{SpacingRole, space};

use crate::design::{
    ADJUSTMENTS_ICON, CLOCK_ICON, LIST_ICON, PAGE_FULLSCREEN_ICON, PIP_EXIT_ICON, PIP_ICON,
    PLAYLIST_ICON, SERVER_ICON, apply_media_scrim_style,
};
use crate::layout::cluster;
use crate::views::{UiMsg, send_action};

use super::*;

/// Text button floating over the picture.
const MEDIA_PILL_HEIGHT: f32 = 30.0;
/// Panel trigger inside the transport bar.
const STATUS_PILL_HEIGHT: f32 = 24.0;
const ICON_BUTTON_SIZE: f32 = 28.0;
const PIP_BUTTON_SIZE: f32 = 26.0;

pub(super) fn handle_transport_event(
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

pub(super) fn overlay_action_pill(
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
        l.height = Some(LengthSpec::Px(MEDIA_PILL_HEIGHT));
        l.min_height = Some(LengthSpec::Px(MEDIA_PILL_HEIGHT));
        l.padding_left = Some(LengthSpec::Px(space::XL));
        l.padding_right = Some(LengthSpec::Px(space::XL));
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

pub(super) fn pip_icon_button(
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
        l.width = Some(LengthSpec::Px(PIP_BUTTON_SIZE));
        l.min_width = Some(LengthSpec::Px(PIP_BUTTON_SIZE));
        l.height = Some(LengthSpec::Px(PIP_BUTTON_SIZE));
        l.min_height = Some(LengthSpec::Px(PIP_BUTTON_SIZE));
        l.flex_shrink = Some(0.0);
        apply_media_scrim_style(l, 0.80, 0.16);
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

pub(super) fn transport_icon_button(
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
        l.width = Some(LengthSpec::Px(ICON_BUTTON_SIZE));
        l.min_width = Some(LengthSpec::Px(ICON_BUTTON_SIZE));
        l.height = Some(LengthSpec::Px(ICON_BUTTON_SIZE));
        l.min_height = Some(LengthSpec::Px(ICON_BUTTON_SIZE));
        l.flex_shrink = Some(0.0);
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

pub(super) fn apply_transport_status_pill_style(btn: &mut Button, active: bool, warning: bool) {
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

pub(super) fn transport_status_pill(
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
        l.height = Some(LengthSpec::Px(STATUS_PILL_HEIGHT));
        l.min_height = Some(LengthSpec::Px(STATUS_PILL_HEIGHT));
        l.padding_left = Some(LengthSpec::Px(space::MD));
        l.padding_right = Some(LengthSpec::Px(space::MD));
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

pub(super) fn format_speed_pill_label(speed: f64) -> String {
    if (speed - 1.0).abs() < 0.01 {
        "1.0x".to_owned()
    } else if (speed * 10.0).fract().abs() < 0.05 {
        format!("{speed:.1}x")
    } else {
        format!("{speed:.2}x")
    }
}

pub(super) fn build_transport_trailing_controls(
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

    view::widget(cluster(SpacingRole::Cluster))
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
