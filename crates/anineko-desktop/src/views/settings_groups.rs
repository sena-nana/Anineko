//! Settings groups generated from data: bandwidth, danmaku provider and the shortcut reference.

use std::sync::Arc;

use anineko_app::keymap::{SHORTCUTS, ShortcutScope};
use anineko_app::{AninekoApp, AppAction, DanmakuAction, DownloadAction, format_speed_cap};
use anineko_core::SpeedLimitMode;
use nana_ui::runtime::view::{
    self, IntoView, group_row_on_line, select, settings_group, settings_row, signal,
};
use nana_ui::runtime::{
    AlignSpec, ControlSize, LengthSpec, SelectChanged, SelectOption, Stack, TextChanged, TextInput,
};
use nana_ui::theme::SpacingStep;

use crate::capsule::{CapsuleTabItem, capsule_tab_bar};
use crate::views::send_action;

/// Preset caps in KiB/s (`0` = uncapped).
const DOWNLOAD_CAPS: [u32; 7] = [0, 1024, 2048, 4096, 8192, 16_384, 32_768];
const UPLOAD_CAPS: [u32; 7] = [0, 128, 256, 512, 1024, 2048, 4096];

fn control_row() -> view::El<Stack> {
    view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
}

fn number_select(
    label: &'static str,
    current: u32,
    options: impl IntoIterator<Item = u32>,
    format: impl Fn(u32) -> String,
    action: impl Fn(u32) -> AppAction + Send + 'static,
) -> view::AnyView {
    let mut values: Vec<u32> = options.into_iter().collect();
    // A hand-edited settings file can hold a value outside the presets; keep it selectable.
    if !values.contains(&current) {
        values.push(current);
        values.sort_unstable();
    }
    let picker = select()
        .label(label)
        .fit_options(true)
        .options(
            values
                .into_iter()
                .map(|v| SelectOption::new(v.to_string(), format(v)))
                .collect::<Vec<_>>(),
        )
        .model(signal(Some(Arc::<str>::from(current.to_string()))))
        .on_cx::<SelectChanged>(move |_, ev, cx| {
            if let Ok(value) = ev.value.as_ref().parse() {
                send_action(cx, action(value));
            }
        });
    view::widget(Stack::row(0.0).with_layout(|l| {
        l.width = Some(LengthSpec::Px(132.0));
        l.flex_shrink = Some(0.0);
    }))
    .children((picker,))
    .into_any()
}

/// `限速`: mode, caps of the active mode, and the window of the scheduled mode.
pub(super) fn bandwidth_group(app: &AninekoApp) -> view::AnyView {
    let download = &app.settings.download;
    let mode = download.speed_limit_mode;
    let modes = capsule_tab_bar(
        [
            (SpeedLimitMode::Unlimited, "不限速"),
            (SpeedLimitMode::Manual, "始终限速"),
            (SpeedLimitMode::Scheduled, "按时段限速"),
        ]
        .into_iter()
        .map(|(value, label)| CapsuleTabItem {
            label: label.into(),
            icon: None,
            active: mode == value,
            on_select: Box::new(move |cx| {
                send_action(cx, DownloadAction::SetSpeedLimitMode(value))
            }),
        })
        .collect(),
    );
    let mut rows = vec![group_row_on_line(
        settings_row("限速方式")
            .hint(Some(Arc::from("限速只影响下载任务，不影响在线播放")))
            .control(modes),
    )];

    let (down, up) = match mode {
        SpeedLimitMode::Scheduled => (
            download.schedule.max_download_kib_s,
            download.schedule.max_upload_kib_s,
        ),
        _ => (
            download.manual_max_download_kib_s,
            download.manual_max_upload_kib_s,
        ),
    };
    if mode == SpeedLimitMode::Scheduled {
        let (start, end) = (download.schedule.start_hour, download.schedule.end_hour);
        let hour = |h: u32| format!("{h:02}:00");
        rows.push(group_row_on_line(
            settings_row("限速时段")
                .hint(Some(Arc::from(if start == end {
                    "开始与结束相同，当前时段不会生效".to_owned()
                } else if start > end {
                    format!("本地时间 {start:02}:00 至次日 {end:02}:00 限速，其余时间全速")
                } else {
                    format!("本地时间 {start:02}:00 至 {end:02}:00 限速，其余时间全速")
                })))
                .control(control_row().children((
                    number_select(
                        "限速开始时间",
                        u32::from(start),
                        0..24,
                        hour,
                        move |h| {
                            AppAction::Download(DownloadAction::SetSpeedScheduleHours {
                                start_hour: h as u8,
                                end_hour: end,
                            })
                        },
                    ),
                    number_select(
                        "限速结束时间",
                        u32::from(end),
                        0..24,
                        hour,
                        move |h| {
                            AppAction::Download(DownloadAction::SetSpeedScheduleHours {
                                start_hour: start,
                                end_hour: h as u8,
                            })
                        },
                    ),
                ))),
        ));
    }
    if mode != SpeedLimitMode::Unlimited {
        rows.push(group_row_on_line(settings_row("下载上限").control(
            number_select(
                "下载上限",
                down,
                DOWNLOAD_CAPS,
                format_speed_cap,
                move |v| {
                    AppAction::Download(DownloadAction::SetSpeedCaps {
                        download_kib_s: v,
                        upload_kib_s: up,
                    })
                },
            ),
        )));
        rows.push(group_row_on_line(settings_row("上传上限").control(
            number_select(
                "上传上限",
                up,
                UPLOAD_CAPS,
                format_speed_cap,
                move |v| {
                    AppAction::Download(DownloadAction::SetSpeedCaps {
                        download_kib_s: down,
                        upload_kib_s: v,
                    })
                },
            ),
        )));
    }
    settings_group(Some("限速".into()), rows).into_any()
}

/// `弹幕服务`: DandanPlay-compatible endpoint and credentials.
pub(super) fn danmaku_provider_group(app: &AninekoApp) -> view::AnyView {
    let danmaku = &app.settings.danmaku;
    let field =
        |value: String, placeholder: &str, secure: bool, action: fn(String) -> AppAction| {
            view::widget(Stack::row(0.0).with_layout(|l| {
                l.width = Some(LengthSpec::Px(260.0));
                l.flex_shrink = Some(0.0);
            }))
            .children((view::widget(
                TextInput::new("")
                    .secure(secure)
                    .placeholder(placeholder)
                    .size(ControlSize::Small),
            )
            .model(signal(value))
            .on_cx::<TextChanged>(move |_, ev, cx| {
                send_action(cx, action(ev.value.as_str().to_owned()));
            }),))
        };
    settings_group(
        Some("弹幕服务".into()),
        vec![
            group_row_on_line(
                settings_row("接口地址")
                    .hint(Some(Arc::from("兼容弹弹play 开放接口的服务地址")))
                    .control(field(
                        danmaku.api_base_url.clone(),
                        "https://api.dandanplay.net",
                        false,
                        |value| AppAction::Danmaku(DanmakuAction::SetDanmakuApiBaseUrl(value)),
                    )),
            ),
            group_row_on_line(settings_row("AppId").control(field(
                danmaku.app_id.clone().unwrap_or_default(),
                "可选",
                false,
                |value| AppAction::Danmaku(DanmakuAction::SetDanmakuAppId(value)),
            ))),
            group_row_on_line(
                settings_row("AppSecret")
                    .hint(Some(Arc::from("以明文保存在本机 settings.json 中")))
                    .control(field(
                        danmaku.app_secret.clone().unwrap_or_default(),
                        "可选",
                        true,
                        |value| AppAction::Danmaku(DanmakuAction::SetDanmakuAppSecret(value)),
                    )),
            ),
        ],
    )
    .into_any()
}

/// `快捷键`: one group per scope, rendered from the table the shell resolves keys with.
pub(super) fn shortcut_groups() -> Vec<view::AnyView> {
    ShortcutScope::ALL
        .into_iter()
        .map(|scope| {
            let rows: Vec<_> = SHORTCUTS
                .iter()
                .filter(|row| row.scope == scope)
                .map(|row| {
                    group_row_on_line(settings_row(row.description).control(view::chord(row.label)))
                })
                .collect();
            settings_group(Some(scope.label_zh().into()), rows).into_any()
        })
        .collect()
}
