//! Danmaku display settings, local comments and provider status.

use anineko_app::{AninekoApp, DanmakuAction};

use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, signal};
use nana_ui::runtime::{Activate, AlignSpec, Button, ControlSize, LengthSpec, Stack};
use nana_ui::theme::SpacingRole;

use crate::design::{
    CHECK_ICON, CLOSE_ICON, FOLDER_OPEN_ICON, REFRESH_ICON, primary_button, prose_text,
    secondary_button,
};

use crate::layout::{capped_scroll, column, labelled_row, wrap_row};
use crate::views::{PickPurpose, UiMsg, send_action};

use super::*;

pub(super) fn danmaku_panel(app: &AninekoApp) -> (&'static str, view::AnyView) {
    let dmk = &app.settings.danmaku;
    let toggle_btn = view::widget(if dmk.enabled {
        Button::new("弹幕：开启 (D)")
            .kind(ButtonKind::Selected)
            .size(ControlSize::Small)
            .icon(CHECK_ICON)
    } else {
        secondary_button("弹幕：关闭 (D)", ControlSize::Small).icon(CLOSE_ICON)
    })
    .on_cx::<Activate>(|_, _, cx| send_action(cx, DanmakuAction::ToggleDanmaku));

    let reload_btn = view::widget(
        secondary_button(
            if app.danmaku.loading {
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

    let status_text = if app.danmaku.loading {
        "正在向弹幕源检索匹配剧集…".to_owned()
    } else if let Some(err) = &app.danmaku.error {
        format!("弹幕加载提示：{err}")
    } else if app.danmaku.comments.is_empty() {
        "暂无弹幕，可点击「重新匹配」或导入本地 XML / JSON 文件".to_owned()
    } else {
        let src = if app.danmaku.source_label.is_empty() {
            "已就绪"
        } else {
            app.danmaku.source_label.as_str()
        };
        format!("{src} · 共 {} 条弹幕", app.danmaku.comments.len())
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
    let send_input = view::widget(row_input("发条弹幕（仅自己可见，不会上传）")).model(send_sig);
    let send_btn = view::widget(primary_button("发送", ControlSize::Small)).on_cx::<Activate>(
        move |_, _, cx| {
            let txt = send_sig.get();
            if !txt.trim().is_empty() {
                send_sig.set(String::new());
                send_action(cx, DanmakuAction::SendLocalDanmaku(txt));
            }
        },
    );

    let send_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingRole::Buttons)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .children((send_input, send_btn));
    let row = |label, pills| labelled_row(label, PANEL_LABEL_WIDTH, pills);
    let content = view::widget(column(SpacingRole::GroupInPane)).children((
        view::widget(column(SpacingRole::Label)).children((
            view::widget(wrap_row(SpacingRole::Buttons))
                .children((toggle_btn, reload_btn, import_btn)),
            view::widget(prose_text(status_text)),
        )),
        view::widget(column(SpacingRole::Attach)).children((
            row("透明度", opacity_pills),
            row("密度", density_pills),
            row("字号", size_pills),
            row("位置", mode_pills),
        )),
        send_row,
    ));
    (
        "弹幕设置",
        capped_scroll("弹幕设置", PANEL_BODY_MAX_HEIGHT, content),
    )
}
