//! Notices drawn over the stage: next episode, skip OP/ED, buffering and errors.

use anineko_app::{
    AninekoApp, PlaybackAction, PlaybackState, Route, ShellAction, SkipSegmentSource,
    WatchOverlayPanel,
};

use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, FlexWrap, JustifySpec, LengthSpec, PointerEventsSpec,
    PositionSpec, RadiusTier, Stack,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

use crate::design::{
    ADJUSTMENTS_ICON, CLOSE_ICON, DOWNLOAD_ICON, FOLDER_OPEN_ICON, PLAY_ICON, REFRESH_ICON,
    SERVER_ICON, apply_media_scrim_style, media_secondary_button, on_media_text, primary_button,
    secondary_button,
};

use crate::views::{PickPurpose, UiMsg, send_action};

use super::*;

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

pub(super) fn build_stage_center_overlay(
    app: &AninekoApp,
    compact_pip: bool,
) -> Option<view::AnyView> {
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

pub(super) fn center_overlay_wrapper(child: view::AnyView) -> view::AnyView {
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

pub(super) fn stage_center_notice(message: String) -> view::AnyView {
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
