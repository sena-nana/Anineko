//! View 4: 设置 — Clean rounded `SettingsGroup` sections with lively azure blue toggles & pills.

use std::sync::Arc;

use anineko_app::{
    AccountAction, AninekoApp, AppAction, DownloadAction, PlaybackAction, SettingsAction,
    SettingsSection, ShellAction, SourceAction, SourceDialogTab,
};
use anineko_core::{
    Anime4kPreset, CloseBehavior, HdrPreference, ProxyMode, ProxyProtocol,
    SuperResolutionPreference, ThemePreference, WindowMaterialPreference,
};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{
    self, IntoView, group_row_on_line, select, settings_group, settings_row, signal, switch,
};
use nana_ui::runtime::{
    ActionMenu, ActionMenuItem, Activate, AlignSpec, ControlSize, FlexWrap, JustifySpec,
    LengthSpec, PopoverPlacement, RadiusTier, ScrollAxes, ScrollView, SelectChanged, SelectOption,
    SemanticColorRole, SidebarRow, SidebarRowIcon, SidebarRowState, Stack, TextChanged, TextInput,
    ToggleChanged,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, accent_icon_glyph, accent_pill_badge, capsule_tab_bar, emerald_pill_badge,
    warning_pill_badge,
};
use crate::design::{
    ADJUSTMENTS_ICON, DOTS_ICON, DOWNLOAD_ICON, FOLDER_OPEN_ICON, GPU_ICON, KEYBOARD_ICON,
    LINK_ICON, MOON_ICON, PALETTE_ICON, PLAY_ICON, REFRESH_ICON, SERVER_ICON, SETTINGS_ICON,
    SUN_ICON, TOOL_ICON, TRASH_ICON, USER_ICON, VSR_ICON, primary_button, quiet_badge,
    secondary_button, styled_text,
};
use crate::views::settings_groups::{
    backup_group, bandwidth_group, concurrency_group, danmaku_provider_group, danmaku_rules_group,
    shortcut_groups, update_group,
};
use crate::views::{PickPurpose, UiMsg, page_bottom_padding, send_action, titlebar_clearance};

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    // 1. Appearance & Windows Material Group
    let theme_pills = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: "跟随系统".into(),
            icon: None,
            active: app.settings.theme == ThemePreference::System,
            on_select: Box::new(|cx| {
                send_action(cx, SettingsAction::SetTheme(ThemePreference::System));
            }),
        },
        CapsuleTabItem {
            label: "深色".into(),
            icon: Some(MOON_ICON),
            active: app.settings.theme == ThemePreference::Dark,
            on_select: Box::new(|cx| {
                send_action(cx, SettingsAction::SetTheme(ThemePreference::Dark));
            }),
        },
        CapsuleTabItem {
            label: "浅色".into(),
            icon: Some(SUN_ICON),
            active: app.settings.theme == ThemePreference::Light,
            on_select: Box::new(|cx| {
                send_action(cx, SettingsAction::SetTheme(ThemePreference::Light));
            }),
        },
    ]);

    let mat_val: Arc<str> = match app.settings.window_material {
        WindowMaterialPreference::Mica => "mica".into(),
        WindowMaterialPreference::Acrylic => "acrylic".into(),
        WindowMaterialPreference::Solid => "solid".into(),
    };
    let mat_sig = signal(Some(mat_val));
    let material_select = view::widget(Stack::row(0.0).with_layout(|l| {
        l.max_width = Some(LengthSpec::Px(220.0));
        l.flex_shrink = Some(0.0);
    }))
    .children((select()
        .label("Windows 窗口材质")
        .fit_options(true)
        .options(vec![
            SelectOption::new("mica", "Windows Mica (推荐)"),
            SelectOption::new("acrylic", "Acrylic 半透明磨砂"),
            SelectOption::new("solid", "纯色不透明"),
        ])
        .model(mat_sig)
        .on_cx::<SelectChanged>(|_, ev, cx| {
            let mat = match ev.value.as_ref() {
                "acrylic" => WindowMaterialPreference::Acrylic,
                "solid" => WindowMaterialPreference::Solid,
                _ => WindowMaterialPreference::Mica,
            };
            send_action(cx, SettingsAction::SetWindowMaterial(mat));
        }),));

    let bangumi_row = if app.settings.bangumi.connected {
        let nickname = app
            .settings
            .bangumi
            .nickname
            .as_deref()
            .or(app.settings.bangumi.username.as_deref())
            .unwrap_or("Bangumi 用户");
        let hint_text = match app.settings.bangumi.username.as_deref() {
            Some(username) if !username.is_empty() => {
                format!("已登录 {nickname} (@{username}) · 凭据保存在 Windows 凭据管理器")
            }
            _ => format!("已登录 {nickname} · 凭据保存在 Windows 凭据管理器"),
        };
        let sync_label = if app.account.sync_busy {
            "同步中…"
        } else {
            "立即同步"
        };
        let controls = view::widget(Stack::row(0.0).gap_step(SpacingRole::Buttons).with_layout(
            |l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            },
        ))
        .children((
            view::widget(secondary_button(sync_label, ControlSize::Small).icon(REFRESH_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AccountAction::SyncBangumiCollections);
            }),
            view::widget(secondary_button("账号管理", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| {
                    send_action(cx, AccountAction::OpenBangumiAccountDialog);
                },
            ),
        ));
        group_row_on_line(
            settings_row("Bangumi 账号同步")
                .hint(Some(Arc::from(hint_text)))
                .control(controls),
        )
    } else if app.account.session_checking {
        group_row_on_line(
            settings_row("Bangumi 账号同步")
                .hint(Some(Arc::from(
                    "正在检查 Windows 凭据管理器中的已保存令牌并同步追番状态…",
                )))
                .control(accent_pill_badge("验证凭据中…", false)),
        )
    } else {
        let login_btn = view::widget(secondary_button("登录 Bangumi", ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AccountAction::OpenBangumiAccountDialog);
            });
        group_row_on_line(
            settings_row("Bangumi 账号同步")
                .hint(Some(Arc::from(
                    "未登录 · 支持 Personal Access Token 或 OAuth2，凭据保存在 Windows 凭据管理器",
                )))
                .control(login_btn),
        )
    };

    let sidebar_sig = signal(app.settings.sidebar_expanded);
    let sidebar_toggle = switch("")
        .model(sidebar_sig)
        .on_cx::<ToggleChanged>(|_, ev, cx| {
            let target = ev.checked;
            let _ = target;
            send_action(cx, ShellAction::ToggleSidebarExpanded);
        });
    let home_layout_btn =
        view::widget(secondary_button("自定义布局", ControlSize::Small).icon(ADJUSTMENTS_ICON))
            .on_cx::<Activate>(|_, _, cx| {
            send_action(cx, ShellAction::OpenHomeLayoutDialog);
        });

    let appearance_group = settings_group(
        Some("外观主题与界面布局".into()),
        vec![
            group_row_on_line(
                settings_row("色彩主题")
                    .hint(Some(Arc::from(
                        "切换跟随系统、深色或浅色外观（快捷键 Ctrl+T 循环切换）",
                    )))
                    .control(theme_pills),
            ),
            group_row_on_line(
                settings_row("窗口背景材质")
                    .hint(Some(Arc::from(
                        "支持 Windows 11 原生 Mica / Acrylic 半透明材质或纯色不透明呈现",
                    )))
                    .control(material_select),
            ),
            group_row_on_line(
                settings_row("展开左侧导航栏")
                    .hint(Some(Arc::from(
                        "关闭时收起为极简图标栏，开启后常驻显示文字标签",
                    )))
                    .control(sidebar_toggle),
            ),
            group_row_on_line(
                settings_row("首页模块布局")
                    .hint(Some(Arc::from(
                        "自定义首页的接着看与待看更新、继续观看、追番墙、今日放送与本地库模块的显隐和顺序",
                    )))
                    .control(home_layout_btn),
            ),
            group_row_on_line(
                settings_row("重新显示新手引导卡片")
                    .hint(Some(Arc::from(
                        "在追番首页重新显示「快速上手指南」，检查本地目录与账号配置",
                    )))
                    .control(
                        view::widget(secondary_button("显示引导", ControlSize::Small))
                            .on_cx::<Activate>(|_, _, cx| {
                                send_action(cx, ShellAction::ResetOnboarding)
                            }),
                    ),
            ),
        ],
    );

    let close_behavior_pills = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: CloseBehavior::AskWhenActive.label_zh().into(),
            icon: None,
            active: app.settings.close_behavior == CloseBehavior::AskWhenActive,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    SettingsAction::SetCloseBehavior(CloseBehavior::AskWhenActive),
                );
            }),
        },
        CapsuleTabItem {
            label: CloseBehavior::MinimizeToTray.label_zh().into(),
            icon: None,
            active: app.settings.close_behavior == CloseBehavior::MinimizeToTray,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    SettingsAction::SetCloseBehavior(CloseBehavior::MinimizeToTray),
                );
            }),
        },
        CapsuleTabItem {
            label: CloseBehavior::ExitImmediately.label_zh().into(),
            icon: None,
            active: app.settings.close_behavior == CloseBehavior::ExitImmediately,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    SettingsAction::SetCloseBehavior(CloseBehavior::ExitImmediately),
                );
            }),
        },
    ]);
    let auto_start_sig = signal(app.settings.auto_start);
    let auto_start_toggle = switch("")
        .model(auto_start_sig)
        .on_cx::<ToggleChanged>(|_, ev, cx| {
            send_action(cx, SettingsAction::SetAutoStart(ev.checked));
        });
    let start_min_sig = signal(app.settings.start_minimized);
    let start_min_toggle = switch("")
        .model(start_min_sig)
        .on_cx::<ToggleChanged>(|_, ev, cx| {
            send_action(cx, SettingsAction::SetStartMinimized(ev.checked));
        });

    let startup_tray_group = settings_group(
        Some("启动行为与系统托盘".into()),
        vec![
            group_row_on_line(
                settings_row("关闭主窗口行为")
                    .hint(Some(Arc::from(
                        "有下载或播放任务时可选择最小化到托盘继续后台运行，或直接退出",
                    )))
                    .control(close_behavior_pills),
            ),
            group_row_on_line(
                settings_row("开机自启动")
                    .hint(Some(Arc::from(
                        "写入当前用户 Windows 启动项，登录系统后自动启动 Anineko",
                    )))
                    .control(auto_start_toggle),
            ),
            group_row_on_line(
                settings_row("启动时最小化到托盘")
                    .hint(Some(Arc::from(
                        "静默启动并在系统托盘驻留，方便后台定时 RSS 追新与下载",
                    )))
                    .control(start_min_toggle),
            ),
        ],
    );

    let account_group = settings_group(Some("Bangumi 账号与追番同步".into()), vec![bangumi_row]);

    // 2. Pure-Rust Download Engine & Dual-Zone Storage Group
    let hardlink_sig = signal(app.settings.download.auto_hardlink_on_complete);
    let dht_sig = signal(app.settings.download.enable_dht);

    let perm_dir = app.settings.download.permanent_library_dir.clone();
    let perm_controls = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        view::widget(secondary_button("打开目录", ControlSize::Small).icon(FOLDER_OPEN_ICON))
            .on_cx::<Activate>({
            let dir = perm_dir.clone();
            move |_, _, cx| cx.dispatch_program_all(UiMsg::OpenLocalPath(dir.clone()))
        }),
        view::widget(secondary_button("更改目录", ControlSize::Small)).on_cx::<Activate>(
            |_, _, cx| cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::PermanentLibraryDir)),
        ),
    ));

    let cache_dir = app.settings.download.stream_cache_dir.clone();
    let cache_controls = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        view::widget(secondary_button("打开目录", ControlSize::Small).icon(FOLDER_OPEN_ICON))
            .on_cx::<Activate>({
            let dir = cache_dir.clone();
            move |_, _, cx| cx.dispatch_program_all(UiMsg::OpenLocalPath(dir.clone()))
        }),
        view::widget(secondary_button("更改目录", ControlSize::Small)).on_cx::<Activate>(
            |_, _, cx| cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::StreamCacheDir)),
        ),
    ));

    let quota_gib = app.settings.download.stream_cache_quota_gib;
    let quota_val: Arc<str> = quota_gib.to_string().into();
    let quota_sig = signal(Some(quota_val));
    let mut quota_options = vec![
        SelectOption::new("10", "10 GiB"),
        SelectOption::new("20", "20 GiB (默认)"),
        SelectOption::new("50", "50 GiB"),
        SelectOption::new("100", "100 GiB"),
        SelectOption::new("200", "200 GiB"),
    ];
    if ![10, 20, 50, 100, 200].contains(&quota_gib) {
        quota_options.insert(
            0,
            SelectOption::new(quota_gib.to_string(), format!("{quota_gib} GiB (自定义)")),
        );
    }
    let quota_select = view::widget(Stack::row(0.0).with_layout(|l| {
        l.max_width = Some(LengthSpec::Px(220.0));
        l.flex_shrink = Some(0.0);
    }))
    .children((select()
        .label("临时流缓存配额")
        .fit_options(true)
        .options(quota_options)
        .model(quota_sig)
        .on_cx::<SelectChanged>(|_, ev, cx| {
            if let Ok(gib) = ev.value.as_ref().parse::<u32>() {
                send_action(cx, DownloadAction::SetStreamCacheQuota(gib));
            }
        }),));

    let reset_dirs_btn =
        view::widget(secondary_button("恢复默认", ControlSize::Small).icon(REFRESH_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, DownloadAction::ResetDownloadDirsToDefault);
            });

    let download_group = settings_group(
        Some("双域存储与下载引擎".into()),
        vec![
            group_row_on_line(
                settings_row("永久媒体库根目录")
                    .hint(Some(Arc::from(perm_dir)))
                    .hint_is_path(true)
                    .control(perm_controls),
            ),
            group_row_on_line(
                settings_row("边下边播临时缓存目录")
                    .hint(Some(Arc::from(cache_dir)))
                    .hint_is_path(true)
                    .control(cache_controls),
            ),
            group_row_on_line(
                settings_row("临时缓存容量上限")
                    .hint(Some(Arc::from(
                        "超出上限后自动清理最久未观看的临时缓存，不影响永久媒体库；变更目录立即自动保存",
                    )))
                    .control(quota_select),
            ),
            group_row_on_line(
                settings_row("重置默认存储位置")
                    .hint(Some(Arc::from(format!(
                        "恢复至应用默认目录：{}",
                        app.paths.stream_cache_dir().display()
                    ))))
                    .control(reset_dirs_btn),
            ),
            group_row_on_line(
                settings_row("下载完成自动归档为硬链接")
                    .hint(Some(Arc::from(
                        "在同一磁盘分区直接建立文件硬链接归档至媒体库，零重复空间占用且不影响做种",
                    )))
                    .control(switch("").model(hardlink_sig).on_cx::<ToggleChanged>(
                        |_, ev, cx| send_action(cx, DownloadAction::SetAutoHardlink(ev.checked)),
                    )),
            ),
            group_row_on_line(
                settings_row("启用 BT 分布式节点网络 (DHT / UPnP)")
                    .hint(Some(Arc::from(
                        "开启节点发现以提升冷门番剧种子与磁力链接的下载速度",
                    )))
                    .control(
                        switch("")
                            .model(dht_sig)
                            .on_cx::<ToggleChanged>(|_, ev, cx| {
                                send_action(cx, DownloadAction::SetDhtEnabled(ev.checked))
                            }),
                    ),
            ),
        ],
    );

    // 3. DX12 Player & Video Enhancement Group (VSR + Auto HDR)
    let dx12_sig = signal(app.settings.player.prefer_dx12_zero_copy);
    let enh = &app.playback.enhancement;

    let gpu_badge = if enh.nvidia_gpu_detected {
        accent_pill_badge("NVIDIA RTX 就绪", false)
    } else {
        quiet_badge(
            enh.gpu_name.as_str(),
            SemanticColorRole::Subtle,
            SemanticColorRole::Muted,
        )
    };
    let hdr_display_badge = if enh.display_hdr_supported {
        let label = if enh.display_max_luminance_nits > 0 {
            format!("HDR 显示器 · {} nits", enh.display_max_luminance_nits)
        } else {
            "HDR 显示器就绪".to_owned()
        };
        emerald_pill_badge(label)
    } else {
        quiet_badge(
            "SDR 显示器",
            SemanticColorRole::Subtle,
            SemanticColorRole::Muted,
        )
    };
    let capability_badges =
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
        .with(|row| {
            row.add(gpu_badge);
            row.add(hdr_display_badge);
            if enh.fallback_reason.is_some() {
                row.add(warning_pill_badge("已自动回退"));
            }
        });
    let capability_hint = match &enh.fallback_reason {
        Some(reason) => format!(
            "已检测显卡：{} · 当前增强：{} / {}（{reason}）",
            enh.gpu_name, enh.vsr_effective_label, enh.hdr_effective_label
        ),
        None => format!(
            "已检测显卡：{} · 当前增强：{} / {}",
            enh.gpu_name, enh.vsr_effective_label, enh.hdr_effective_label
        ),
    };

    let current_vsr = app.settings.player.super_resolution;
    let vsr_pills = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: "关闭".into(),
            icon: None,
            active: current_vsr == SuperResolutionPreference::Off,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    PlaybackAction::SetSuperResolution(SuperResolutionPreference::Off),
                );
            }),
        },
        CapsuleTabItem {
            label: "RTX VSR".into(),
            icon: Some(VSR_ICON),
            active: current_vsr == SuperResolutionPreference::NvidiaVsr,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    PlaybackAction::SetSuperResolution(SuperResolutionPreference::NvidiaVsr),
                );
            }),
        },
        CapsuleTabItem {
            label: "高质量缩放".into(),
            icon: Some(GPU_ICON),
            active: current_vsr == SuperResolutionPreference::QualityScaler,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    PlaybackAction::SetSuperResolution(SuperResolutionPreference::QualityScaler),
                );
            }),
        },
        CapsuleTabItem {
            label: "Anime4K GLSL".into(),
            icon: Some(GPU_ICON),
            active: current_vsr == SuperResolutionPreference::Anime4k,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    PlaybackAction::SetSuperResolution(SuperResolutionPreference::Anime4k),
                );
            }),
        },
    ]);

    let current_a4k_preset = app.settings.player.anime4k_preset;
    let auto_skip_sig = signal(app.settings.player.auto_skip_op_ed);
    let current_fixed_skip = app.settings.player.fixed_skip_secs;
    let fixed_skip_pills = capsule_tab_bar(
        [60u32, 85, 90]
            .into_iter()
            .map(|secs| CapsuleTabItem {
                label: format!("{secs}s"),
                icon: None,
                active: current_fixed_skip == secs,
                on_select: Box::new(move |cx| {
                    send_action(cx, PlaybackAction::SetFixedSkipSecs(secs));
                }),
            })
            .collect(),
    );

    let current_vsr_level = app.settings.player.vsr_quality.clamp(1, 4);

    let current_hdr = app.settings.player.hdr_mode;
    let hdr_pills = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: "自动".into(),
            icon: None,
            active: current_hdr == HdrPreference::Auto,
            on_select: Box::new(|cx| {
                send_action(cx, PlaybackAction::SetHdrMode(HdrPreference::Auto));
            }),
        },
        CapsuleTabItem {
            label: "HDR 直通".into(),
            icon: None,
            active: current_hdr == HdrPreference::Passthrough,
            on_select: Box::new(|cx| {
                send_action(cx, PlaybackAction::SetHdrMode(HdrPreference::Passthrough));
            }),
        },
        CapsuleTabItem {
            label: "色调映射".into(),
            icon: None,
            active: current_hdr == HdrPreference::SdrToneMap,
            on_select: Box::new(|cx| {
                send_action(cx, PlaybackAction::SetHdrMode(HdrPreference::SdrToneMap));
            }),
        },
        CapsuleTabItem {
            label: "关闭".into(),
            icon: None,
            active: current_hdr == HdrPreference::Off,
            on_select: Box::new(|cx| {
                send_action(cx, PlaybackAction::SetHdrMode(HdrPreference::Off));
            }),
        },
    ]);

    let default_speed = app.settings.player.default_speed;
    let speed_pills = capsule_tab_bar(
        [0.75_f64, 1.0, 1.25, 1.5, 2.0]
            .into_iter()
            .map(|spd| CapsuleTabItem {
                label: if (spd - 1.0).abs() < 0.01 {
                    "1.0x".into()
                } else if (spd * 10.0).fract().abs() < 0.05 {
                    format!("{spd:.1}x")
                } else {
                    format!("{spd:.2}x")
                },
                icon: None,
                active: (default_speed - spd).abs() < 0.02,
                on_select: Box::new(move |cx| {
                    send_action(cx, PlaybackAction::SetDefaultPlaybackSpeed(spd));
                }),
            })
            .collect(),
    );

    let auto_next_sig = signal(app.settings.player.auto_play_next);
    let auto_mark_sig = signal(app.settings.player.auto_mark_watched);
    let current_threshold = app.settings.player.auto_mark_watched_threshold;

    let runtime_info = &app.player.runtime_info;
    let runtime_hint = if runtime_info.available {
        if let Some(path) = runtime_info.dll_path.as_deref() {
            format!("已就绪（{}）：{path}", runtime_info.backend_label)
        } else {
            format!("已就绪（{}）", runtime_info.backend_label)
        }
    } else if app.player.install_state.is_busy() {
        app.player.install_state.status_label_zh()
    } else {
        app.player
            .unavailable_reason
            .clone()
            .unwrap_or_else(|| "未检测到 libmpv-2.dll，点击一键下载或指定本地路径".to_owned())
    };
    let install_busy = app.player.install_state.is_busy();
    let runtime_available = runtime_info.available;
    let mut install_runtime_btn = if runtime_available && !install_busy {
        secondary_button("重新检测", ControlSize::Small)
    } else {
        primary_button(
            if install_busy {
                "安装中…"
            } else {
                "一键安装"
            },
            ControlSize::Small,
        )
    }
    .icon(REFRESH_ICON);
    install_runtime_btn.disabled = install_busy;
    let runtime_controls = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .children((
        view::widget(install_runtime_btn).on_cx::<Activate>(move |_, _, cx| {
            if runtime_available {
                send_action(cx, PlaybackAction::ReloadPlayerRuntime);
            } else {
                send_action(cx, PlaybackAction::InstallLibmpvRuntime);
            }
        }),
        view::widget(secondary_button("选择 DLL…", ControlSize::Small)).on_cx::<Activate>(
            |_, _, cx| cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::CustomLibmpvDll)),
        ),
        view::widget(secondary_button("打开目录", ControlSize::Small).icon(FOLDER_OPEN_ICON))
            .on_cx::<Activate>(|_, _, cx| cx.dispatch_program_all(UiMsg::OpenLibmpvRuntimeDir)),
    ));

    let mut player_rows = vec![
        group_row_on_line(
            settings_row("播放内核状态")
                .hint(Some(Arc::from(runtime_hint)))
                .control(runtime_controls),
        ),
        group_row_on_line(
            settings_row("DX12 硬件零拷贝渲染")
                .hint(Some(Arc::from(
                    "优先使用 GPU 显存直通渲染降低功耗，遇到显卡兼容性问题时可关闭以切换至软件渲染",
                )))
                .control(
                    switch("")
                        .model(dx12_sig)
                        .on_cx::<ToggleChanged>(|_, ev, cx| {
                            send_action(cx, PlaybackAction::SetDx12ZeroCopy(ev.checked))
                        }),
                ),
        ),
        group_row_on_line(
            settings_row("默认播放倍速")
                .hint(Some(Arc::from(
                    "新开剧集时自动应用默认倍速（播放页支持 0.5x–2.0x 与快捷键即时切换）",
                )))
                .control(speed_pills),
        ),
        group_row_on_line(
            settings_row("播完自动连播下一话")
                .hint(Some(Arc::from(
                    "单集结束时弹出 5 秒倒计时悬浮条，支持取消或立即播放下一话",
                )))
                .control(
                    switch("")
                        .model(auto_next_sig)
                        .on_cx::<ToggleChanged>(|_, ev, cx| {
                            send_action(cx, PlaybackAction::SetAutoPlayNext(ev.checked))
                        }),
                ),
        ),
        group_row_on_line(
            settings_row("达到阈值自动点格子（标为已看）")
                .hint(Some(Arc::from(
                    "播放进度达到设定百分比时自动标记本话为已看（同步云端或本地进度）",
                )))
                .control(
                    switch("")
                        .model(auto_mark_sig)
                        .on_cx::<ToggleChanged>(|_, ev, cx| {
                            send_action(cx, PlaybackAction::SetAutoMarkWatched(ev.checked))
                        }),
                ),
        ),
    ];
    if app.settings.player.auto_mark_watched {
        let threshold_pills = capsule_tab_bar(
            [0.75_f32, 0.85, 0.90, 0.95]
                .into_iter()
                .map(|th| CapsuleTabItem {
                    label: format!("{}%", (th * 100.0).round() as u32),
                    icon: None,
                    active: (current_threshold - th).abs() < 0.02,
                    on_select: Box::new(move |cx| {
                        send_action(cx, PlaybackAction::SetAutoMarkThreshold(th));
                    }),
                })
                .collect(),
        );
        player_rows.push(group_row_on_line(
            settings_row("自动点格子进度阈值")
                .hint(Some(Arc::from("推荐 85%：避开片尾曲与下集预告干扰")))
                .control(threshold_pills),
        ));
    }
    player_rows.push(group_row_on_line(
        settings_row("硬件与显示器能力检测")
            .hint(Some(Arc::from(capability_hint)))
            .control(capability_badges),
    ));
    player_rows.push(group_row_on_line(
        settings_row("超分辨率（NVIDIA RTX VSR / Anime4K / 高质量缩放）")
            .hint(Some(Arc::from(
                "支持 NVIDIA RTX D3D11 VSR、Anime4K GLSL 着色器与高质量缩放，不兼容时自动安全回退",
            )))
            .control(vsr_pills),
    ));
    if current_vsr == SuperResolutionPreference::Anime4k {
        let anime4k_preset_pills = capsule_tab_bar(
            Anime4kPreset::all()
                .into_iter()
                .map(|preset| CapsuleTabItem {
                    label: preset.short_label_zh().into(),
                    icon: None,
                    active: current_a4k_preset == preset,
                    on_select: Box::new(move |cx| {
                        send_action(cx, PlaybackAction::SetAnime4kPreset(preset));
                    }),
                })
                .collect(),
        );
        player_rows.push(group_row_on_line(
            settings_row("Anime4K 着色器预设")
                .hint(Some(Arc::from(
                    "仅在超分辨率选择「Anime4K GLSL」时注入 libmpv GLSL 着色器管线",
                )))
                .control(anime4k_preset_pills),
        ));
    }
    if current_vsr == SuperResolutionPreference::NvidiaVsr {
        let vsr_level_pills = capsule_tab_bar(
            (1..=4u8)
                .map(|level| CapsuleTabItem {
                    label: format!("L{level}"),
                    icon: None,
                    active: current_vsr_level == level,
                    on_select: Box::new(move |cx| {
                        send_action(cx, PlaybackAction::SetVsrQuality(level));
                    }),
                })
                .collect(),
        );
        player_rows.push(group_row_on_line(
            settings_row("VSR 锐化等级 (1–4)")
                .hint(Some(Arc::from(
                    "L1 柔和 · L2 均衡（推荐）· L3 清晰 · L4 极致，实时同步至 libmpv 管线",
                )))
                .control(vsr_level_pills),
        ));
    }
    player_rows.extend([
        group_row_on_line(
            settings_row("自动跳过 OP / ED")
                .hint(Some(Arc::from(
                    "优先使用 MKV 章节与 AniSkip 社区时间轴，检测到 OP/ED 区间后自动跳转（快捷键 K 手动跳过）",
                )))
                .control(switch("").model(auto_skip_sig).on_cx::<ToggleChanged>(
                    |_, ev, cx| send_action(cx, PlaybackAction::SetAutoSkipOpEd(ev.checked)),
                )),
        ),
        group_row_on_line(
            settings_row("无章节/数据时固定跳过时长")
                .hint(Some(Arc::from(
                    "当剧集缺少章节与 AniSkip 数据时按固定秒数提供「跳过片头」能力",
                )))
                .control(fixed_skip_pills),
        ),
        group_row_on_line(
            settings_row("自动 HDR / 色调映射")
                .hint(Some(Arc::from(
                    "自动检测显示 HDR 能力，支持直通或 BT.2446a 色调映射",
                )))
                .control(hdr_pills),
        ),
    ]);

    let player_group = settings_group(
        Some("播放引擎与画质增强 (DX12 · 超分 · HDR)".into()),
        player_rows,
    );

    // Network Proxy Settings Group
    let proxy = &app.settings.proxy;
    let proxy_mode_pills = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: "直连".into(),
            icon: None,
            active: proxy.mode == ProxyMode::Direct,
            on_select: Box::new(|cx| {
                send_action(cx, SettingsAction::SetProxyMode(ProxyMode::Direct))
            }),
        },
        CapsuleTabItem {
            label: "系统代理".into(),
            icon: None,
            active: proxy.mode == ProxyMode::System,
            on_select: Box::new(|cx| {
                send_action(cx, SettingsAction::SetProxyMode(ProxyMode::System))
            }),
        },
        CapsuleTabItem {
            label: "自定义代理".into(),
            icon: None,
            active: proxy.mode == ProxyMode::Custom,
            on_select: Box::new(|cx| {
                send_action(cx, SettingsAction::SetProxyMode(ProxyMode::Custom))
            }),
        },
    ]);

    let bt_socks_sig = signal(proxy.apply_to_bt_socks5);
    let test_btn = view::widget(
        secondary_button(
            if app.system.proxy_test_busy {
                "测试中…"
            } else {
                "测试连通性"
            },
            ControlSize::Small,
        )
        .icon(REFRESH_ICON),
    )
    .on_cx::<Activate>(|_, _, cx| send_action(cx, SettingsAction::TestProxyConnectivity));

    let test_status = if app.system.proxy_test_busy {
        accent_pill_badge("正在探测 Bangumi / AniSkip / RSS 连通性…", false)
    } else if let Some(res) = &app.system.proxy_test_result {
        if res.success {
            let label = match res.latency_ms {
                Some(ms) => format!("可用 · {ms} ms"),
                None => "可用".to_owned(),
            };
            emerald_pill_badge(label)
        } else {
            warning_pill_badge(res.message.clone())
        }
    } else {
        quiet_badge(
            "未测试",
            SemanticColorRole::Subtle,
            SemanticColorRole::Muted,
        )
    };

    let mut proxy_rows = vec![group_row_on_line(
        settings_row("全局网络代理模式")
            .hint(Some(Arc::from(match proxy.mode {
                ProxyMode::Direct => {
                    "所有 HTTP 请求、封面加载与远程播放直连网络；本地回环流始终直连"
                }
                ProxyMode::System => {
                    "自动读取 Windows 系统代理配置（IE/WinHTTP），本地回环流自动绕过"
                }
                ProxyMode::Custom => "使用下方自定义 HTTP / SOCKS5 代理，本地回环流始终绕过",
            })))
            .control(proxy_mode_pills),
    )];

    if proxy.mode == ProxyMode::System {
        let sys_label = app
            .system
            .detected_system_proxy
            .clone()
            .unwrap_or_else(|| "当前系统未启用 HTTP 代理".into());
        proxy_rows.push(group_row_on_line(
            settings_row("检测到的 Windows 系统代理")
                .hint(Some(Arc::from("修改系统设置后可重新点击「系统代理」刷新")))
                .control(quiet_badge(
                    sys_label,
                    SemanticColorRole::Subtle,
                    SemanticColorRole::Muted,
                )),
        ));
    }

    if proxy.mode == ProxyMode::Custom {
        let proto_pills = capsule_tab_bar(vec![
            CapsuleTabItem {
                label: "HTTP".into(),
                icon: None,
                active: proxy.protocol == ProxyProtocol::Http,
                on_select: Box::new(|cx| {
                    send_action(cx, SettingsAction::SetProxyProtocol(ProxyProtocol::Http))
                }),
            },
            CapsuleTabItem {
                label: "SOCKS5".into(),
                icon: None,
                active: proxy.protocol == ProxyProtocol::Socks5,
                on_select: Box::new(|cx| {
                    send_action(cx, SettingsAction::SetProxyProtocol(ProxyProtocol::Socks5))
                }),
            },
        ]);
        proxy_rows.push(group_row_on_line(
            settings_row("代理协议").control(proto_pills),
        ));

        let host_sig = signal(proxy.host.clone());
        let port_sig = signal(proxy.port.to_string());
        let host_input = view::widget(
            TextInput::new("")
                .placeholder("127.0.0.1")
                .size(ControlSize::Small),
        )
        .model(host_sig)
        .on_cx::<TextChanged>(|_, ev, cx| {
            send_action(
                cx,
                SettingsAction::SetProxyHost(ev.value.as_str().to_owned()),
            );
        });
        let port_input = view::widget(
            TextInput::new("")
                .placeholder("7890")
                .size(ControlSize::Small),
        )
        .model(port_sig)
        .on_cx::<TextChanged>(|_, ev, cx| {
            send_action(
                cx,
                SettingsAction::SetProxyPort(ev.value.as_str().to_owned()),
            );
        });
        let host_port_controls =
            view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.width = Some(LengthSpec::Px(260.0));
            }))
            .children((host_input, port_input));
        let host_invalid = proxy.host.trim().is_empty();
        let port_invalid = proxy.port == 0;
        let validation_hint = if host_invalid || port_invalid {
            "请输入有效的代理主机地址和端口 (1–65535)"
        } else {
            "例如 127.0.0.1 与 7890"
        };
        proxy_rows.push(group_row_on_line(
            settings_row("代理服务器地址与端口")
                .hint(Some(Arc::from(validation_hint)))
                .control(host_port_controls),
        ));

        let user_sig = signal(proxy.username.clone());
        let pass_sig = signal(proxy.password.clone());
        let user_input = view::widget(
            TextInput::new("")
                .placeholder("用户名（可选）")
                .size(ControlSize::Small),
        )
        .model(user_sig)
        .on_cx::<TextChanged>(|_, ev, cx| {
            send_action(
                cx,
                SettingsAction::SetProxyUsername(ev.value.as_str().to_owned()),
            );
        });
        let pass_input = view::widget(
            TextInput::new("")
                .secure(true)
                .placeholder("密码（可选）")
                .size(ControlSize::Small),
        )
        .model(pass_sig)
        .on_cx::<TextChanged>(|_, ev, cx| {
            send_action(
                cx,
                SettingsAction::SetProxyPassword(ev.value.as_str().to_owned()),
            );
        });
        let auth_controls =
            view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.width = Some(LengthSpec::Px(260.0));
            }))
            .children((user_input, pass_input));
        proxy_rows.push(group_row_on_line(
            settings_row("代理认证（可选）")
                .hint(Some(Arc::from("仅在代理服务器要求账号密码认证时填写")))
                .control(auth_controls),
        ));
    }

    proxy_rows.push(group_row_on_line(
        settings_row("BT 下载引擎走 SOCKS5 代理")
            .hint(Some(Arc::from(
                "仅当配置为 SOCKS5 代理时向 BT 下载引擎传递出站代理（本地流网关始终直连）",
            )))
            .control(
                switch("")
                    .model(bt_socks_sig)
                    .on_cx::<ToggleChanged>(|_, ev, cx| {
                        send_action(cx, SettingsAction::SetProxyBtSocks5(ev.checked))
                    }),
            ),
    ));
    proxy_rows.push(group_row_on_line(
        settings_row("代理连通性探测")
            .hint(Some(Arc::from(
                "向 Bangumi API 发起轻量探测以验证当前代理设置是否畅通",
            )))
            .control(
                view::widget(
                    Stack::row(0.0)
                        .gap_step(SpacingRole::Cluster)
                        .with_layout(|l| {
                            l.align_items = AlignSpec::Center;
                        }),
                )
                .children((test_status, test_btn)),
            ),
    ));

    let proxy_group = settings_group(Some("网络代理与连接探测".into()), proxy_rows);

    // 4. Streaming & Animeko-Compatible Data Sources Group
    let online_enabled = app.enabled_online_source_count();
    let online_total = app.configured_online_source_count();
    let bt_enabled = app.enabled_bt_source_count();
    let bt_total = app
        .settings
        .streaming_sources
        .iter()
        .filter(|s| !s.kind.is_online_streaming())
        .count();

    let source_toolbar = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingRole::Buttons)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
                l.row_gap = Some(LengthSpec::Px(8.0));
            }),
    )
    .with(|row| {
        if online_enabled == 0 {
            row.add(
                view::widget(
                    primary_button("添加自建库 / 在线源", ControlSize::Small).icon(SERVER_ICON),
                )
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(
                        cx,
                        SourceAction::OpenSourceDialog(SourceDialogTab::CustomServer),
                    );
                }),
            );
        }
        row.add(
            view::widget(secondary_button("添加自建库/API", ControlSize::Small).icon(SERVER_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                send_action(
                    cx,
                    SourceAction::OpenSourceDialog(SourceDialogTab::CustomServer),
                );
            }),
        );
        row.add(
            view::widget(secondary_button("远程订阅", ControlSize::Small).icon(LINK_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(
                        cx,
                        SourceAction::OpenSourceDialog(SourceDialogTab::AnimekoSubscription),
                    );
                }),
        );
        row.add(
            view::widget(secondary_button("导入 JSON API", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| {
                    send_action(
                        cx,
                        SourceAction::OpenSourceDialog(SourceDialogTab::RuleJson),
                    );
                },
            ),
        );
        row.add(
            view::widget(secondary_button("本地 .json", ControlSize::Small).icon(FOLDER_OPEN_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::SourceJsonFile));
                }),
        );
        row.add(
            view::widget(secondary_button("刷新订阅", ControlSize::Small).icon(REFRESH_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, SourceAction::RefreshAllSourceSubscriptions);
            }),
        );
        row.add(
            view::widget(secondary_button("恢复默认", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| {
                    send_action(cx, SourceAction::ResetDefaultStreamingSources);
                },
            ),
        );
    });

    let pref_fansub_sig = signal(app.settings.preferred_fansub_groups.join(", "));
    let pref_sub_sig = signal(app.settings.preferred_subtitle_langs.join(", "));
    let pref_fansub_input = view::widget(Stack::row(0.0).with_layout(|l| {
        l.width = Some(LengthSpec::Px(320.0));
    }))
    .children((view::widget(
        TextInput::new("")
            .placeholder("例如 LoliHouse, ANi, 桜都")
            .size(ControlSize::Small),
    )
    .model(pref_fansub_sig)
    .on_cx::<TextChanged>(|_, ev, cx| {
        send_action(
            cx,
            SourceAction::SetPreferredFansubGroups(ev.value.as_str().to_owned()),
        );
    }),));
    let pref_sub_input = view::widget(Stack::row(0.0).with_layout(|l| {
        l.width = Some(LengthSpec::Px(320.0));
    }))
    .children((view::widget(
        TextInput::new("")
            .placeholder("例如 CHS, CHT, 简繁内嵌")
            .size(ControlSize::Small),
    )
    .model(pref_sub_sig)
    .on_cx::<TextChanged>(|_, ev, cx| {
        send_action(
            cx,
            SourceAction::SetPreferredSubtitleLangs(ev.value.as_str().to_owned()),
        );
    }),));

    let mut source_rows = vec![
        group_row_on_line(
            settings_row("导入与添加数据源")
                .hint(Some(Arc::from(format!(
                    "当前已启用 {online_enabled}/{online_total} 个在线源 · {bt_enabled}/{bt_total} 个 BT/RSS 源 · 支持 Jellyfin/Emby/WebDAV/Alist、JSON API 与自定义 HTTP 接口"
                ))))
                .stacked(true)
                .control(source_toolbar),
        ),
        group_row_on_line(
            settings_row("首选字幕组（逗号分隔）")
                .hint(Some(Arc::from(
                    "命中首选字幕组的数据源会在选集评分排序时获得优先加分",
                )))
                .control(pref_fansub_input),
        ),
        group_row_on_line(
            settings_row("首选字幕语言（逗号分隔）")
                .hint(Some(Arc::from(
                    "例如 CHS / CHT / JP，影响默认自动选源与排名权重",
                )))
                .control(pref_sub_input),
        ),
    ];

    for sub in &app.settings.source_subscriptions {
        let sub_id_toggle = sub.id.clone();
        let sub_id_refresh = sub.id.clone();
        let sub_id_remove = sub.id.clone();
        let sub_sig = signal(sub.enabled);

        let status_badge = if let Some(err) = &sub.last_error {
            warning_pill_badge(format!(
                "异常: {}",
                err.chars().take(18).collect::<String>()
            ))
        } else if sub.last_updated_unix.is_some() {
            emerald_pill_badge(format!("已同步 · {} 源", sub.source_count))
        } else {
            accent_pill_badge("待同步", false)
        };

        let controls = view::widget(Stack::row(0.0).gap_step(SpacingRole::Cluster).with_layout(
            |l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            },
        ))
        .children((
            status_badge,
            view::widget(secondary_button("刷新", ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    send_action(
                        cx,
                        SourceAction::RefreshSourceSubscription(sub_id_refresh.clone()),
                    );
                },
            ),
            view::widget(secondary_button("移除", ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    send_action(
                        cx,
                        DownloadAction::OpenDeleteSourceSubscriptionDialog(sub_id_remove.clone()),
                    );
                },
            ),
            switch("")
                .model(sub_sig)
                .on_cx::<ToggleChanged>(move |_, ev, cx| {
                    send_action(
                        cx,
                        SourceAction::ToggleSourceSubscription {
                            id: sub_id_toggle.clone(),
                            enabled: ev.checked,
                        },
                    );
                }),
        ));

        source_rows.push(group_row_on_line(
            settings_row(format!("订阅 · {}", sub.name))
                .hint(Some(Arc::from(sub.url.as_str())))
                .control(controls),
        ));
    }

    const INITIAL_VISIBLE_SOURCES: usize = 8;
    let mut sorted_sources: Vec<_> = app.settings.streaming_sources.iter().collect();
    sorted_sources.sort_by_key(|s| (!s.kind.is_online_streaming(), s.tier));
    let total_sources = sorted_sources.len();
    let visible_sources = if !app.sources.show_all && total_sources > INITIAL_VISIBLE_SOURCES {
        &sorted_sources[..INITIAL_VISIBLE_SOURCES]
    } else {
        &sorted_sources[..]
    };

    for src in visible_sources.iter().copied() {
        let src_id_toggle = src.id.clone();
        let src_id_edit = src.id.clone();
        let src_id_test = src.id.clone();
        let src_id_remove = src.id.clone();
        let src_sig = signal(src.enabled);
        let is_online = src.kind.is_online_streaming();
        let test_busy = app.sources.test_busy.contains(&src.id);
        let test_result = app.sources.test_results.get(&src.id);
        let kind_badge = if is_online {
            emerald_pill_badge(src.kind.kind_label_zh())
        } else {
            accent_pill_badge(src.kind.kind_label_zh(), false)
        };
        let has_ads_tag = src
            .tags
            .iter()
            .any(|t| t.trim().eq_ignore_ascii_case("hls-ads"));
        let tier_badge = quiet_badge(
            format!("T{}", src.tier),
            SemanticColorRole::Subtle,
            SemanticColorRole::Muted,
        );
        let hint_text = if let Some(res) = test_result {
            res.message.clone()
        } else if src.subscription_url.is_some() {
            format!(
                "{} · 来自远程订阅",
                if is_online {
                    "在线流媒体源"
                } else {
                    "BT/RSS 源"
                }
            )
        } else {
            format!(
                "{} · 本地/自定义配置",
                if is_online {
                    "在线流媒体源"
                } else {
                    "BT/RSS 源"
                }
            )
        };

        let controls = view::widget(Stack::row(0.0).gap_step(SpacingRole::Cluster).with_layout(
            |l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            },
        ))
        .with(|row| {
            if has_ads_tag {
                row.add(warning_pill_badge("含广告"));
            }
            if test_busy {
                row.add(accent_pill_badge("测试中…", false));
            } else if let Some(res) = test_result {
                if res.success {
                    let lbl = res
                        .latency_ms
                        .map_or_else(|| "可用".to_owned(), |ms| format!("{ms}ms"));
                    row.add(emerald_pill_badge(lbl));
                } else {
                    row.add(warning_pill_badge("不可达"));
                }
            }
            row.add(kind_badge);
            row.add(tier_badge);
            let more_menu = view::widget(
                ActionMenu::new()
                    .trigger_icon(DOTS_ICON, "数据源操作")
                    .compact_trigger(true)
                    .trigger_kind(ButtonKind::Ghost)
                    .placement(PopoverPlacement::Bottom),
            )
            .with(|menu| {
                if src.kind.probe_url().is_some() {
                    let test_label = if test_busy {
                        "正在测试…"
                    } else {
                        "测试连通性"
                    };
                    menu.add(
                        view::widget(ActionMenuItem::new(test_label).leading(REFRESH_ICON))
                            .on_cx::<Activate>(move |_, _, cx| {
                                send_action(
                                    cx,
                                    SourceAction::TestStreamingSource(src_id_test.clone()),
                                );
                            }),
                    );
                }
                menu.add(
                    view::widget(ActionMenuItem::new("编辑配置").leading(LINK_ICON))
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(cx, SourceAction::EditStreamingSource(src_id_edit.clone()));
                        }),
                );
                menu.add(
                    view::widget(ActionMenuItem::new("移除数据源").leading(TRASH_ICON))
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(
                                cx,
                                AppAction::Download(
                                    DownloadAction::OpenDeleteStreamingSourceDialog(
                                        src_id_remove.clone(),
                                    ),
                                ),
                            );
                        }),
                );
            });
            row.add(more_menu);
            row.add(
                switch("")
                    .model(src_sig)
                    .on_cx::<ToggleChanged>(move |_, ev, cx| {
                        send_action(
                            cx,
                            SourceAction::ToggleStreamingSource {
                                id: src_id_toggle.clone(),
                                enabled: ev.checked,
                            },
                        );
                    }),
            );
        });

        source_rows.push(group_row_on_line(
            settings_row(src.name.clone())
                .hint(Some(Arc::from(hint_text)))
                .control(controls),
        ));
    }

    if total_sources > INITIAL_VISIBLE_SOURCES {
        let hidden_count = total_sources - INITIAL_VISIBLE_SOURCES;
        let toggle_label = if app.sources.show_all {
            "收起数据源列表".to_owned()
        } else {
            format!("展开其余 {hidden_count} 个数据源")
        };
        let hint = if app.sources.show_all {
            format!("当前已展开全部 {total_sources} 个数据源")
        } else {
            format!(
                "仅显示前 {INITIAL_VISIBLE_SOURCES} 个常用源以保持设置页流畅（共 {total_sources} 个）"
            )
        };
        let toggle_btn = view::widget(secondary_button(toggle_label, ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, ShellAction::ToggleSettingsShowAllSources);
            });
        source_rows.push(group_row_on_line(
            settings_row("更多数据源")
                .hint(Some(Arc::from(hint)))
                .control(toggle_btn),
        ));
    }

    let sources_group = settings_group(
        Some("流媒体数据源管理（自建库 · 网盘 · JSON API · BT/RSS）".into()),
        source_rows,
    );

    let advanced_group = settings_group(
        Some("配置文件与维护".into()),
        vec![
            group_row_on_line(
                settings_row("配置文件位置")
                    .hint(Some(Arc::from(
                        app.paths.settings_file().to_string_lossy().into_owned(),
                    )))
                    .hint_is_path(true)
                    .control(
                        view::widget(
                            secondary_button("打开目录", ControlSize::Small).icon(FOLDER_OPEN_ICON),
                        )
                        .on_cx::<Activate>({
                            let dir = app.paths.config_dir.to_string_lossy().into_owned();
                            move |_, _, cx| {
                                cx.dispatch_program_all(UiMsg::OpenLocalPath(dir.clone()))
                            }
                        }),
                    ),
            ),
            group_row_on_line(
                settings_row("重新载入本地设置")
                    .hint(Some(Arc::from("从硬盘重新读取 settings.json 并立即生效")))
                    .control(
                        view::widget(
                            secondary_button("立即重载", ControlSize::Small).icon(REFRESH_ICON),
                        )
                        .on_cx::<Activate>(|_, _, cx| {
                            send_action(cx, SettingsAction::ReloadSettings)
                        }),
                    ),
            ),
        ],
    );

    let active_groups: Vec<view::AnyView> = match app.system.settings_section {
        SettingsSection::General => {
            vec![appearance_group.into_any(), startup_tray_group.into_any()]
        }
        SettingsSection::Playback => {
            vec![
                player_group.into_any(),
                danmaku_rules_group(app),
                danmaku_provider_group(app),
            ]
        }
        SettingsSection::Download => vec![
            download_group.into_any(),
            concurrency_group(app),
            bandwidth_group(app),
            proxy_group.into_any(),
        ],
        SettingsSection::Sources => vec![sources_group.into_any()],
        SettingsSection::Account => vec![account_group.into_any()],
        SettingsSection::Shortcuts => shortcut_groups(),
        SettingsSection::Advanced => {
            vec![update_group(app), backup_group(), advanced_group.into_any()]
        }
    };

    let header = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::SpaceBetween;
            }),
    )
    .children((
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
            l.align_items = AlignSpec::Center;
        }))
        .children((
            accent_icon_glyph(SETTINGS_ICON, 22.0),
            view::widget(styled_text(
                "应用设置",
                TypeRole::Title,
                TextWeight::Bold,
                None,
                Some(1),
            )),
        )),
        emerald_pill_badge("所有变更自动保存"),
    ));

    let category_rail = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .padding_step(SpacingStep::Sm, SpacingStep::Sm)
            .surface(SemanticColorRole::Surface)
            .radius(RadiusTier::Lg)
            .with_layout(|l| {
                l.width = Some(LengthSpec::Px(196.0));
                l.flex_shrink = Some(0.0);
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .with(|col| {
        for sec in SettingsSection::all() {
            let active = app.system.settings_section == sec;
            let icon = match sec {
                SettingsSection::General => PALETTE_ICON,
                SettingsSection::Playback => PLAY_ICON,
                SettingsSection::Download => DOWNLOAD_ICON,
                SettingsSection::Sources => SERVER_ICON,
                SettingsSection::Account => USER_ICON,
                SettingsSection::Shortcuts => KEYBOARD_ICON,
                SettingsSection::Advanced => TOOL_ICON,
            };
            let row = SidebarRow::new(sec.label_zh())
                .size(ControlSize::Medium)
                .state(if active {
                    SidebarRowState::Active
                } else {
                    SidebarRowState::Idle
                });
            col.add(
                view::widget(row)
                    .leading(view::widget(SidebarRowIcon::new(icon)))
                    .on_cx::<Activate>(move |_, _, cx| {
                        send_action(cx, ShellAction::SetSettingsSection(sec));
                    }),
            );
        }
    });

    let right_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingRole::GroupInPage)
            .with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children(active_groups);

    let two_col = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xl)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Start;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((category_rail, right_col));

    let rail = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingRole::GroupInPage)
            .padding_step(SpacingStep::Page, SpacingStep::Xl)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.max_width = Some(LengthSpec::Px(1060.0));
                l.align_items = AlignSpec::Stretch;
                page_bottom_padding(l);
            }),
    )
    .children((titlebar_clearance(), header, two_col));

    let centered_rail = view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((rail,));

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("应用设置");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }
    view::widget(scroll).children((centered_rail,)).into_any()
}
