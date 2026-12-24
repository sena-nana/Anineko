//! Settings groups generated from data: bandwidth, danmaku provider and the shortcut reference.

use std::sync::Arc;

use anineko_app::keymap::{SHORTCUTS, ShortcutScope};
use anineko_app::{
    AninekoApp, AppAction, DanmakuAction, DownloadAction, SettingsAction, TrackingAction,
    UpdateState, format_speed_cap,
};
use anineko_core::{DanmakuFilterKind, RssRuleAction, SpeedLimitMode};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{
    self, IntoView, group_row_on_line, select, settings_group, settings_row, signal, switch,
};
use nana_ui::runtime::{
    Activate, ControlSize, IconButton, LengthSpec, SelectChanged, SelectOption, Stack, TextChanged,
    TextInput, TextSubmitted, ToggleChanged,
};
use nana_ui::theme::{SpacingRole, space};

use crate::capsule::{CapsuleTabItem, capsule_tab_bar};
use crate::design::{TRASH_ICON, secondary_button};
use crate::layout::{cluster, split_row};
use crate::views::{PickPurpose, UiMsg, send_action};

/// Preset caps in KiB/s (`0` = uncapped).
const DOWNLOAD_CAPS: [u32; 7] = [0, 1024, 2048, 4096, 8192, 16_384, 32_768];
/// Rule kinds offered in settings; whole danmaku modes have their own switches in the player.
const RULE_KINDS: [(DanmakuFilterKind, &str, &str); 3] = [
    (DanmakuFilterKind::Keyword, "关键词", "包含的文字"),
    (DanmakuFilterKind::Regex, "正则", "例如 ^第?\\d+$"),
    (DanmakuFilterKind::SenderHash, "发送者", "发送者 ID"),
];
const UPLOAD_CAPS: [u32; 7] = [0, 128, 256, 512, 1024, 2048, 4096];

/// Width of every text field and picker in the settings' right column.
pub(super) const CONTROL_WIDTH: f32 = 240.0;
/// Two pickers side by side fill one [`CONTROL_WIDTH`].
const HALF_CONTROL_WIDTH: f32 = (CONTROL_WIDTH - space::role(SpacingRole::Buttons)) / 2.0;

fn control_row() -> view::El<Stack> {
    view::widget(cluster(SpacingRole::Buttons))
}

fn number_select(
    label: &'static str,
    width: f32,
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
        l.width = Some(LengthSpec::Px(width));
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
            .stacked(true)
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
                        HALF_CONTROL_WIDTH,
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
                        HALF_CONTROL_WIDTH,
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
                CONTROL_WIDTH,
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
                CONTROL_WIDTH,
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

/// `弹幕屏蔽`: keyword, regular expression and sender rules.
pub(super) fn danmaku_rules_group(app: &AninekoApp) -> view::AnyView {
    let (kind, pattern) = &app.danmaku.rule_draft;
    let kinds = capsule_tab_bar(
        RULE_KINDS
            .into_iter()
            .map(|(value, label, _)| CapsuleTabItem {
                label: label.into(),
                icon: None,
                active: *kind == value,
                on_select: Box::new(move |cx| {
                    send_action(cx, DanmakuAction::SetDanmakuRuleDraftKind(value));
                }),
            })
            .collect(),
    );
    let placeholder = RULE_KINDS
        .iter()
        .find(|(value, ..)| value == kind)
        .map_or("", |(.., placeholder)| placeholder);
    let input = view::widget(Stack::row(0.0).with_layout(|l| {
        l.width = Some(LengthSpec::Px(CONTROL_WIDTH));
    }))
    .children((view::widget(
        TextInput::new("")
            .placeholder(placeholder)
            .size(ControlSize::Small),
    )
    .model(signal(pattern.clone()))
    .on_cx::<TextChanged>(|_, ev, cx| {
        let pattern = ev.value.as_str().to_owned();
        send_action(cx, DanmakuAction::SetDanmakuRuleDraftPattern(pattern));
    })
    .on_cx::<TextSubmitted>(|_, _, cx| send_action(cx, DanmakuAction::AddDanmakuRule)),));
    let add = view::widget(secondary_button("添加", ControlSize::Small))
        .on_cx::<Activate>(|_, _, cx| send_action(cx, DanmakuAction::AddDanmakuRule));
    let hint = app
        .danmaku
        .rule_error
        .clone()
        .unwrap_or_else(|| "命中规则的弹幕不会显示，不区分大小写".to_owned());
    let mut rows = vec![group_row_on_line(
        settings_row("新增规则")
            .hint(Some(Arc::from(hint)))
            .stacked(true)
            .control(split_row(kinds, control_row().children((input, add)))),
    )];
    for rule in &app.settings.danmaku.filter_rules {
        let label = RULE_KINDS
            .iter()
            .find(|(value, ..)| *value == rule.kind)
            .map_or("弹幕类型", |(_, label, _)| label);
        let (toggle_id, remove_id) = (rule.id.clone(), rule.id.clone());
        let mut remove = IconButton::new(TRASH_ICON, format!("删除规则 {}", rule.pattern))
            .kind(ButtonKind::Ghost)
            .size(ControlSize::Small)
            .with_tooltip("删除");
        remove.icon_size = Some(15.0);
        let controls = control_row().children((
            view::widget(remove).on_cx::<Activate>(move |_, _, cx| {
                send_action(cx, DanmakuAction::RemoveDanmakuRule(remove_id.clone()));
            }),
            switch("")
                .model(signal(rule.enabled))
                .on_cx::<ToggleChanged>(move |_, ev, cx| {
                    send_action(
                        cx,
                        DanmakuAction::SetDanmakuRuleEnabled {
                            id: toggle_id.clone(),
                            enabled: ev.checked,
                        },
                    );
                }),
        ));
        rows.push(group_row_on_line(
            settings_row(rule.pattern.clone())
                .hint(Some(Arc::from(label)))
                .control(controls),
        ));
    }
    settings_group(Some("弹幕屏蔽".into()), rows).into_any()
}

/// `任务数量`: how many downloads run side by side.
pub(super) fn concurrency_group(app: &AninekoApp) -> view::AnyView {
    let picker = number_select(
        "同时下载任务数",
        CONTROL_WIDTH,
        app.settings.download.max_active_downloads,
        [0, 1, 2, 3, 4, 6, 8],
        |count| match count {
            0 => "不限制".to_owned(),
            count => format!("{count} 个"),
        },
        |count| DownloadAction::SetMaxActiveDownloads(count).into(),
    );
    settings_group(
        Some("任务数量".into()),
        vec![group_row_on_line(
            settings_row("同时下载任务数")
                .hint(Some(Arc::from(
                    "超出的任务排队等待；边下边播不占名额，调低时不会中断进行中的任务",
                )))
                .control(picker),
        )],
    )
    .into_any()
}

/// `备份与恢复`: one JSON file with preferences and watch records.
pub(super) fn backup_group() -> view::AnyView {
    let pick = |label: &str, purpose: PickPurpose| {
        view::widget(secondary_button(label, ControlSize::Small))
            .on_cx::<Activate>(move |_, _, cx| cx.dispatch_program_all(UiMsg::PickFile(purpose)))
    };
    settings_group(
        Some("备份与恢复".into()),
        vec![
            group_row_on_line(
                settings_row("导出备份")
                    .hint(Some(Arc::from(
                        "包含设置、观看记录、本地追番与自动追新规则，不含登录凭据和密钥，地址中的令牌会替换为 ***",
                    )))
                    .control(pick("导出…", PickPurpose::ExportBackup)),
            ),
            group_row_on_line(
                settings_row("从备份恢复")
                    .hint(Some(Arc::from(
                        "设置以备份为准，本机目录与账号不变；观看与追番记录合并，不会丢失现有内容",
                    )))
                    .control(pick("选择文件…", PickPurpose::ImportBackup)),
            ),
        ],
    )
    .into_any()
}

/// `软件更新`: check, download and install a newer release.
pub(super) fn update_group(app: &AninekoApp) -> view::AnyView {
    let state = &app.system.update_state;
    let (label, action) = match state {
        UpdateState::Available(_) => ("下载更新", SettingsAction::DownloadUpdate),
        UpdateState::Ready { .. } => ("重启并安装", SettingsAction::InstallUpdate),
        _ => ("检查更新", SettingsAction::CheckForUpdates),
    };
    let mut button = secondary_button(label, ControlSize::Small);
    button.disabled = state.is_busy();
    settings_group(
        Some("软件更新".into()),
        vec![
            group_row_on_line(
                settings_row("Anineko")
                    .hint(Some(Arc::from(state.status_label_zh())))
                    .control(
                        view::widget(button)
                            .on_cx::<Activate>(move |_, _, cx| send_action(cx, action.clone())),
                    ),
            ),
            group_row_on_line(
                settings_row("启动时检查更新")
                    .hint(Some(Arc::from("只提示新版本，不会自动下载或安装")))
                    .control(
                        switch("")
                            .model(signal(app.settings.check_updates_on_start))
                            .on_cx::<ToggleChanged>(|_, ev, cx| {
                                send_action(cx, SettingsAction::SetCheckUpdatesOnStart(ev.checked));
                            }),
                    ),
            ),
        ],
    )
    .into_any()
}

/// `弹幕服务`: DandanPlay-compatible endpoint and credentials.
pub(super) fn danmaku_provider_group(app: &AninekoApp) -> view::AnyView {
    let danmaku = &app.settings.danmaku;
    let field =
        |value: String, placeholder: &str, secure: bool, action: fn(String) -> AppAction| {
            view::widget(Stack::row(0.0).with_layout(|l| {
                l.width = Some(LengthSpec::Px(CONTROL_WIDTH));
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
            group_row_on_line(
                settings_row("AppId")
                    .hint(Some(Arc::from(
                        "弹弹play 官方接口需要在其开放平台申请，AppId 与 AppSecret 缺一不可",
                    )))
                    .control(field(
                        danmaku.app_id.clone().unwrap_or_default(),
                        "自建接口可留空",
                        false,
                        |value| AppAction::Danmaku(DanmakuAction::SetDanmakuAppId(value)),
                    )),
            ),
            group_row_on_line(
                settings_row("AppSecret")
                    .hint(Some(Arc::from("保存在 Windows 凭据管理器中")))
                    .control(field(
                        danmaku.app_secret.clone().unwrap_or_default(),
                        "自建接口可留空",
                        true,
                        |value| AppAction::Danmaku(DanmakuAction::SetDanmakuAppSecret(value)),
                    )),
            ),
        ],
    )
    .into_any()
}

/// `追番`: what happens by default when a followed show has a new episode.
pub(super) fn follow_group(app: &AninekoApp) -> view::AnyView {
    let modes = capsule_tab_bar(
        [
            ("自动下载", RssRuleAction::AutoDownload),
            ("仅提醒", RssRuleAction::NotifyOnly),
        ]
        .into_iter()
        .map(|(label, mode)| CapsuleTabItem {
            label: label.into(),
            icon: None,
            active: app.settings.follow_mode == Some(mode),
            on_select: Box::new(move |cx| {
                send_action(cx, TrackingAction::SetFollowMode(mode));
            }),
        })
        .collect(),
    );
    settings_group(
        Some("追番".into()),
        vec![group_row_on_line(
            settings_row("有新一话时")
                .hint(Some(Arc::from(if app.settings.follow_mode.is_none() {
                    "还没选过，第一次点「追这部」时会问一次"
                } else {
                    "对之后追的番生效；已经在追的，可以在详情页单独改"
                })))
                .control(modes),
        )],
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
