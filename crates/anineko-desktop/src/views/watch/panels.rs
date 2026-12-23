//! Floating panel frame, episode/source/speed panels and shared controls.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, PLAYBACK_SPEED_PRESETS, PlaybackAction, WatchOverlayPanel,
};

use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{Activate, Button, ControlSize, LengthSpec, SemanticColorRole, TextInput};
use nana_ui::theme::{ElevationRole, SpacingRole, SpacingStep, TextWeight, TypeRole};

use crate::capsule::{status_dot, surface_card};
use crate::design::{CHECK_ICON, CLOSE_ICON, muted_text, secondary_button, styled_text};

use crate::layout::{TITLE_GAP, capped_scroll, cluster, column, labelled_row, split_row, wrap_row};
use crate::views::send_action;

use super::*;

/// Fits above the transport bar in the smallest window.
pub(super) const PANEL_BODY_MAX_HEIGHT: f32 = 340.0;
/// Four CJK characters of `Meta` text.
pub(super) const PANEL_LABEL_WIDTH: f32 = 56.0;

/// Input that shares its row with buttons: it takes what they leave.
pub(super) fn row_input(placeholder: &'static str) -> TextInput {
    let mut input = TextInput::new("")
        .placeholder(placeholder)
        .size(ControlSize::Small);
    let l = Arc::make_mut(&mut input.style.layout);
    l.width = Some(LengthSpec::Px(0.0));
    l.min_width = Some(LengthSpec::Px(0.0));
    l.flex_grow = Some(1.0);
    input
}

/// Selectable pill used by the settings panel (`Selected` when active, `Subtle` otherwise).
pub(super) fn choice_pill(
    label: impl Into<String>,
    active: bool,
    action: AppAction,
) -> view::AnyView {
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
pub(super) fn stepper_row(
    label: &'static str,
    value: String,
    is_default: bool,
    [less, reset, more]: [AppAction; 3],
) -> view::AnyView {
    labelled_row(
        label,
        PANEL_LABEL_WIDTH,
        vec![
            choice_pill("−", false, less),
            choice_pill(value, !is_default, reset),
            choice_pill("+", false, more),
        ],
    )
}

pub(super) fn pill_rows(items: Vec<view::AnyView>) -> view::AnyView {
    view::widget(wrap_row(SpacingRole::Cluster))
        .children(items)
        .into_any()
}

pub(crate) fn build_watch_overlay_card(app: &AninekoApp) -> Option<view::AnyView> {
    if app.watch_overlay_panel == WatchOverlayPanel::None {
        return None;
    }

    let (title, body): (&str, view::AnyView) = match app.watch_overlay_panel {
        WatchOverlayPanel::None => return None,
        WatchOverlayPanel::Episodes => (
            "选集切换",
            capped_scroll(
                "悬浮选集列表",
                PANEL_BODY_MAX_HEIGHT,
                build_episodes_tab(app),
            ),
        ),
        WatchOverlayPanel::Sources => (
            "切换数据源",
            capped_scroll(
                "悬浮数据源列表",
                PANEL_BODY_MAX_HEIGHT,
                build_sources_tab(
                    app,
                    app.active_watch_subject().id,
                    app.playback.episode_id,
                    app.playback.episode_number,
                ),
            ),
        ),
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
            let hint = muted_text("快捷键：[ / ] 步进变速，Backspace 恢复 1.0x");
            (
                "播放倍速",
                view::widget(column(SpacingRole::Label))
                    .children((pill_rows(pills), view::widget(hint)))
                    .into_any(),
            )
        }
        WatchOverlayPanel::Danmaku => danmaku_panel(app),
        WatchOverlayPanel::Tracks | WatchOverlayPanel::Enhancement => settings_panel(app),
    };

    let close_btn = transport_icon_button(CLOSE_ICON, "关闭面板", false, |cx| {
        send_action(cx, PlaybackAction::CloseWatchOverlayPanel)
    });
    let title = view::widget(cluster(SpacingRole::Attach)).children((
        status_dot(SemanticColorRole::Accent),
        view::widget(styled_text(
            title,
            TypeRole::CardTitle,
            TextWeight::Semibold,
            None,
            None,
        )),
    ));
    let header = split_row(title, close_btn);

    let mut overlay_card = surface_card(TITLE_GAP.step());
    overlay_card.style = overlay_card
        .style
        .padding_step(SpacingStep::Xxxl, SpacingStep::Xl);
    overlay_card
        .style
        .set_elevation(Some(ElevationRole::Overlay));
    Some(
        view::widget(overlay_card)
            .children((header, body))
            .into_any(),
    )
}
