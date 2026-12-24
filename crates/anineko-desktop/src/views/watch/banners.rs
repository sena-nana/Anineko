//! Notices drawn over the stage: next episode, skip OP/ED, buffering and errors.

use anineko_app::{
    AninekoApp, PlaybackAction, PlaybackState, Route, ShellAction, SkipSegmentSource,
    WatchOverlayPanel,
};

use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, JustifySpec, LengthSpec, PointerEventsSpec, PositionSpec,
    RadiusTier, Stack,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, TypeRole, space};

use crate::design::{
    ADJUSTMENTS_ICON, CLOSE_ICON, DOWNLOAD_ICON, FOLDER_OPEN_ICON, PLAY_ICON, REFRESH_ICON,
    SERVER_ICON, apply_media_scrim_style, media_secondary_button, on_media_text, primary_button,
};

use crate::layout::{cluster, column, wrap_row};
use crate::views::{PickPurpose, UiMsg, send_action};

use super::*;

const CARD_MAX_WIDTH: f32 = 540.0;
const PIP_CARD_MAX_WIDTH: f32 = 380.0;

pub(super) fn build_auto_next_countdown_banner(app: &AninekoApp) -> Option<view::AnyView> {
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

    Some(corner_notice(
        27,
        vec![view::widget(msg).into_any(), play_now_btn, cancel_btn],
    ))
}

/// Pill in the lower right corner of the stage, above the transport bar.
fn corner_notice(z_index: i32, content: Vec<view::AnyView>) -> view::AnyView {
    view::widget(
        cluster(SpacingRole::Label)
            .padding_step(SpacingStep::Xl, SpacingStep::Sm)
            .radius(RadiusTier::Full)
            .with_layout(move |l| {
                l.position = PositionSpec::Absolute;
                l.offset_right = Some(LengthSpec::Px(STAGE_INSET));
                l.offset_bottom = Some(LengthSpec::Px(TRANSPORT_CLEARANCE));
                l.z_index = Some(z_index);
                apply_media_scrim_style(l, 0.90, 0.16);
            }),
    )
    .children(content)
    .into_any()
}

/// Centred card over the stage: what is wrong, and the actions that fix it.
fn center_card(
    compact_pip: bool,
    title: &'static str,
    detail: String,
    actions: Vec<view::AnyView>,
) -> view::AnyView {
    let copy = view::widget(column(SpacingRole::Cluster).with_layout(|l| {
        l.align_items = AlignSpec::Center;
    }))
    .children((
        view::widget(on_media_text(
            title,
            TypeRole::Body,
            TextWeight::Semibold,
            Some(1),
        )),
        view::widget(on_media_text(
            detail,
            TypeRole::Meta,
            TextWeight::Regular,
            Some(3),
        )),
    ));
    let actions = view::widget(
        wrap_row(SpacingRole::Buttons).with_layout(|l| l.justify_content = JustifySpec::Center),
    )
    .children(actions);
    let card = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingRole::GroupInCard)
            .padding_step(SpacingStep::Xxxl, SpacingStep::Xxxl)
            .radius(RadiusTier::Lg)
            .with_layout(move |l| {
                l.max_width = Some(LengthSpec::Px(if compact_pip {
                    PIP_CARD_MAX_WIDTH
                } else {
                    CARD_MAX_WIDTH
                }));
                l.align_items = AlignSpec::Center;
                l.pointer_events = Some(PointerEventsSpec::Auto);
                apply_media_scrim_style(l, 0.90, 0.16);
            }),
    )
    .children((copy, actions));
    center_overlay_wrapper(card.into_any())
}

pub(super) fn build_skip_op_ed_banner(app: &AninekoApp) -> Option<view::AnyView> {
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

    Some(corner_notice(
        26,
        vec![view::widget(source_label).into_any(), skip_btn],
    ))
}

pub(super) fn build_stage_center_overlay(
    app: &AninekoApp,
    compact_pip: bool,
) -> Option<view::AnyView> {
    let pb = &app.playback;
    if app.player.unavailable_reason.is_some() {
        let install_busy = app.player.install_state.is_busy();
        let install_label = if install_busy {
            app.player.install_state.status_label_zh()
        } else {
            "一键下载并安装播放内核".to_owned()
        };
        let mut install_btn = primary_button(install_label, ControlSize::Small).icon(DOWNLOAD_ICON);
        install_btn.disabled = install_busy;
        let install_widget = view::widget(install_btn).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, PlaybackAction::InstallLibmpvRuntime);
        });

        let mut actions = vec![install_widget.into_any()];
        if compact_pip {
            actions.push(restore_window_button());
        } else {
            actions.push(
                view::widget(media_secondary_button("选择本地 DLL…", ControlSize::Small))
                    .on_cx::<Activate>(|_, _, cx| {
                        cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::CustomLibmpvDll));
                    })
                    .into_any(),
            );
            actions.push(
                view::widget(
                    media_secondary_button("打开运行目录", ControlSize::Small)
                        .icon(FOLDER_OPEN_ICON),
                )
                .on_cx::<Activate>(|_, _, cx| {
                    cx.dispatch_program_all(UiMsg::OpenLibmpvRuntimeDir);
                })
                .into_any(),
            );
        }
        let detail = if install_busy {
            app.player.install_state.status_label_zh()
        } else if let anineko_app::LibmpvInstallState::Failed(err) = &app.player.install_state {
            format!("安装失败：{err}（可在「设置 -> 网络代理」检查代理后重试）")
        } else {
            "未检测到 libmpv 解码引擎，点击下方即可自动下载安装并热加载（无需重启）".to_owned()
        };
        return Some(center_card(compact_pip, "播放引擎未就绪", detail, actions));
    }

    if let Some(err) = &pb.last_playback_error {
        let retry_btn =
            view::widget(primary_button("重试当前线路", ControlSize::Small).icon(REFRESH_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, PlaybackAction::RetryCurrentPlaybackSource)
            });
        let mut actions = vec![retry_btn.into_any()];
        if compact_pip {
            actions.push(restore_window_button());
        } else {
            actions.push(
                view::widget(
                    media_secondary_button("换一个片源", ControlSize::Small).icon(SERVER_ICON),
                )
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(
                        cx,
                        PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Sources),
                    );
                })
                .into_any(),
            );
            actions.push(
                view::widget(
                    media_secondary_button("播放设置", ControlSize::Small).icon(ADJUSTMENTS_ICON),
                )
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, ShellAction::Navigate(Route::Settings));
                })
                .into_any(),
            );
        }
        return Some(center_card(
            compact_pip,
            "当前视频未能正常加载",
            err.clone(),
            actions,
        ));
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

fn restore_window_button() -> view::AnyView {
    view::widget(media_secondary_button("恢复主窗口", ControlSize::Small))
        .on_cx::<Activate>(|_, _, cx| {
            send_action(cx, PlaybackAction::ExitSpecialViewportMode);
        })
        .into_any()
}

pub(super) fn center_overlay_wrapper(child: view::AnyView) -> view::AnyView {
    view::widget(Stack::column(0.0).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(space::PAGE));
        l.offset_right = Some(LengthSpec::Px(space::PAGE));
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

pub(super) fn stage_center_notice(message: String) -> view::AnyView {
    let badge_stack = Stack::row(0.0)
        .gap_step(SpacingStep::Sm)
        .padding_step(SpacingStep::Xl, SpacingStep::Sm)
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
