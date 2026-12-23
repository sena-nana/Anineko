use anineko_app::{AninekoApp, ShellAction};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, Signal, switch};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ControlSize, JustifySpec, LengthSpec, RadiusTier,
    SemanticColorRole, Stack, ToggleChanged,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, TypeRole};

use crate::design::{muted_text, primary_button, secondary_button, styled_text};
use crate::views::send_action;

pub(crate) fn build_close_confirm_dialog_body(
    app: &AninekoApp,
    remember_sig: Signal<bool>,
) -> view::AnyView {
    let dl_active = app.active_download_count();
    let playing = app.playback.state == anineko_app::PlaybackState::Playing;
    let status_summary = match (dl_active > 0, playing) {
        (true, true) => format!("当前仍有 {dl_active} 个进行中的缓存任务，且视频正在播放中。"),
        (true, false) => format!("当前仍有 {dl_active} 个进行中的下载或队列任务。"),
        (false, true) => "当前正在播放视频，建议最小化到系统托盘保留播放进度。".to_owned(),
        (false, false) => "你可以选择最小化到系统托盘以保持后台 RSS 追新与快速唤醒。".to_owned(),
    };

    let info_card = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .padding_step(SpacingStep::Md, SpacingStep::Md)
            .width(LengthSpec::Fill)
            .surface(SemanticColorRole::Subtle)
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((
        view::widget(styled_text(
            "选择关闭主窗口后的行为",
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        view::widget(muted_text(status_summary)),
    ));

    let remember_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .padding_step(SpacingStep::Md, SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .surface(SemanticColorRole::Surface)
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::SpaceBetween;
            }),
    )
    .children((
        view::widget(muted_text("记住我的选择（可在「设置 → 常规」中随时修改）")),
        switch("")
            .model(remember_sig)
            .on_cx::<ToggleChanged>(move |_, ev, _| {
                remember_sig.set(ev.checked);
            }),
    ));

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((info_card, remember_row))
    .into_any()
}

pub(crate) fn build_close_confirm_dialog_footer(remember_sig: Signal<bool>) -> view::AnyView {
    let cancel_btn = view::widget(secondary_button("取消", ControlSize::Medium)).on_cx::<Activate>(
        |_, _, cx| {
            send_action(cx, ShellAction::CloseCloseConfirmDialog);
        },
    );
    let exit_btn = view::widget(
        Button::new("直接退出")
            .kind(ButtonKind::Danger)
            .size(ControlSize::Medium),
    )
    .on_cx::<Activate>(move |_, _, cx| {
        let remember = remember_sig.get();
        send_action(cx, ShellAction::ConfirmExitApp { remember });
    });
    let tray_btn = view::widget(primary_button("最小化到托盘", ControlSize::Medium))
        .on_cx::<Activate>(move |_, _, cx| {
            let remember = remember_sig.get();
            send_action(cx, ShellAction::ConfirmMinimizeToTray { remember });
        });

    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingRole::Buttons)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::End;
            }),
    )
    .children((cancel_btn, exit_btn, tray_btn))
    .into_any()
}
