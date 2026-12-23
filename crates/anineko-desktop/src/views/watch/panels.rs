//! Floating panel frame, episode/source/speed panels and shared controls.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, PLAYBACK_SPEED_PRESETS, PlaybackAction, WatchOverlayPanel,
};

use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ControlSize, FlexWrap, JustifySpec, LengthSpec, ScrollAxes,
    ScrollView, SemanticColorRole, Stack,
};
use nana_ui::theme::{ElevationRole, SpacingStep, TextWeight, TypeRole};

use crate::capsule::{status_dot, surface_card};
use crate::design::{
    CHECK_ICON, CLOSE_ICON, hairline_divider, muted_text, secondary_button, styled_text,
};

use crate::views::send_action;

use super::*;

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

pub(super) fn pill_rows(items: Vec<view::AnyView>) -> view::AnyView {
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
    if app.watch.overlay_panel == WatchOverlayPanel::None {
        return None;
    }

    let (title, body): (&str, view::AnyView) = match app.watch.overlay_panel {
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
        WatchOverlayPanel::Danmaku => danmaku_panel(app),
        WatchOverlayPanel::Tracks | WatchOverlayPanel::Enhancement => settings_panel(app),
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
