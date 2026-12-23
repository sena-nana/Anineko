use anineko_app::{AninekoApp, ShellAction};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, Signal, switch};
use nana_ui::runtime::{Activate, Button, ControlSize, ToggleChanged};

use crate::design::{body_text, primary_button, secondary_button};
use crate::layout::{dialog_body, dialog_footer, info_block, split_row};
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

    view::widget(dialog_body())
        .children((
            info_block("选择关闭主窗口后的行为", status_summary),
            split_row(
                view::widget(body_text("记住我的选择（可在「设置 → 常规」中随时修改）")),
                switch("")
                    .model(remember_sig)
                    .on_cx::<ToggleChanged>(move |_, ev, _| {
                        remember_sig.set(ev.checked);
                    }),
            ),
        ))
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

    dialog_footer(
        None,
        vec![
            cancel_btn.into_any(),
            exit_btn.into_any(),
            tray_btn.into_any(),
        ],
    )
}
