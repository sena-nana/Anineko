//! Danmaku display settings, local comments and provider status.

use anineko_app::{AninekoApp, DanmakuAction};

use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, signal};
use nana_ui::runtime::{Activate, Button, ControlSize, FlexWrap, Stack, TextInput};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

use crate::design::{
    CHECK_ICON, CLOSE_ICON, FOLDER_OPEN_ICON, REFRESH_ICON, muted_text, primary_button,
    secondary_button, styled_text,
};

use crate::views::{PickPurpose, UiMsg, send_action};

use super::*;

pub(super) fn danmaku_panel(app: &AninekoApp) -> (&'static str, view::AnyView) {
    let dmk = &app.settings.danmaku;
    let toggle_btn = view::widget(if dmk.enabled {
        primary_button("弹幕：开启 (D)", ControlSize::Small).icon(CHECK_ICON)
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
    let send_input = view::widget(
        TextInput::new("")
            .placeholder("发条本地弹幕试试…")
            .size(ControlSize::Small),
    )
    .model(send_sig);
    let send_btn = view::widget(primary_button("发送", ControlSize::Small)).on_cx::<Activate>(
        move |_, _, cx| {
            let txt = send_sig.get();
            if !txt.trim().is_empty() {
                send_sig.set(String::new());
                send_action(cx, DanmakuAction::SendLocalDanmaku(txt));
            }
        },
    );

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
