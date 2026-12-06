//! View 4: 设置 — Clean rounded `SettingsGroup` sections with lively azure blue toggles & pills.

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, SourceDialogTab};
use anineko_core::{
    Anime4kPreset, HdrPreference, ProxyMode, ProxyProtocol, SuperResolutionPreference,
    ThemePreference, WindowMaterialPreference,
};
use nana_ui::runtime::view::{
    self, IntoView, group_row_on_line, select, settings_group, settings_row, signal, switch,
};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, FlexWrap, LengthSpec, ScrollAxes, ScrollView, SelectChanged,
    SelectOption, SemanticColorRole, Stack, TextChanged, TextInput, ToggleChanged,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, accent_icon_glyph, accent_pill_badge, capsule_tab_bar, emerald_pill_badge,
    warning_pill_badge,
};
use crate::design::{
    ADJUSTMENTS_ICON, FOLDER_OPEN_ICON, GPU_ICON, LINK_ICON, MOON_ICON, REFRESH_ICON, SERVER_ICON,
    SETTINGS_ICON, SUN_ICON, VSR_ICON, muted_text, primary_button, quiet_badge, secondary_button,
    styled_text,
};
use crate::views::{UiMsg, page_bottom_padding, send_action, titlebar_clearance};

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    // 1. Appearance & Windows Material Group
    let theme_pills = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: "深色".into(),
            icon: Some(MOON_ICON),
            active: app.settings.theme == ThemePreference::Dark
                || app.settings.theme == ThemePreference::System,
            on_select: Box::new(|cx| {
                send_action(cx, AppAction::SetTheme(ThemePreference::Dark));
            }),
        },
        CapsuleTabItem {
            label: "浅色".into(),
            icon: Some(SUN_ICON),
            active: app.settings.theme == ThemePreference::Light,
            on_select: Box::new(|cx| {
                send_action(cx, AppAction::SetTheme(ThemePreference::Light));
            }),
        },
    ]);

    let mat_val: Arc<str> = match app.settings.window_material {
        WindowMaterialPreference::Mica => "mica".into(),
        WindowMaterialPreference::Acrylic => "acrylic".into(),
        WindowMaterialPreference::Solid => "solid".into(),
    };
    let mat_sig = signal(Some(mat_val));
    let material_select = select()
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
            send_action(cx, AppAction::SetWindowMaterial(mat));
        });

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
        let sync_label = if app.bangumi_sync_busy {
            "同步中…"
        } else {
            "立即同步"
        };
        let controls = view::widget(
            Stack::row(0.0)
                .gap_step(SpacingRole::Buttons)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.flex_shrink = Some(0.0);
                }),
        )
        .children((
            view::widget(secondary_button(sync_label, ControlSize::Small).icon(REFRESH_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::SyncBangumiCollections);
                }),
            view::widget(secondary_button("账号管理", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| {
                    send_action(cx, AppAction::OpenBangumiAccountDialog);
                },
            ),
        ));
        group_row_on_line(
            settings_row("Bangumi 账号同步")
                .hint(Some(Arc::from(hint_text)))
                .control(controls),
        )
    } else if app.bangumi_session_checking {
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
                send_action(cx, AppAction::OpenBangumiAccountDialog);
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
            send_action(cx, AppAction::ToggleSidebarExpanded);
        });
    let home_layout_btn =
        view::widget(secondary_button("自定义布局", ControlSize::Small).icon(ADJUSTMENTS_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::OpenHomeLayoutDialog);
            });

    let appearance_group = settings_group(
        Some("外观主题与界面布局".into()),
        vec![
            group_row_on_line(
                settings_row("色彩主题")
                    .hint(Some(Arc::from(
                        "切换 Anineko NanaDesign（Obsidian × Halo）浅色 / 深色外观，所有控件与海报即时适配",
                    )))
                    .control(theme_pills),
            ),
            group_row_on_line(
                settings_row("窗口背景材质")
                    .hint(Some(Arc::from(
                        "支持 Windows 11 原生 Mica / Acrylic 壳层半透明材质，或切换纯色不透明以获得零透明开销呈现",
                    )))
                    .control(material_select),
            ),
            group_row_on_line(
                settings_row("展开左侧导航栏")
                    .hint(Some(Arc::from(
                        "关闭时使用 Seanime 60px 极简图标栏，开启后常驻 180px 文字导航栏",
                    )))
                    .control(sidebar_toggle),
            ),
            group_row_on_line(
                settings_row("首页仪表盘模块")
                    .hint(Some(Arc::from(
                        "自定义首页 Hero 轮播、继续观看、追番墙、今日放送与本地库模块的显隐和顺序",
                    )))
                    .control(home_layout_btn),
            ),
            bangumi_row,
        ],
    );

    // 2. Pure-Rust Download Engine & Dual-Zone Storage Group
    let hardlink_sig = signal(app.settings.download.auto_hardlink_on_complete);
    let dht_sig = signal(app.settings.download.enable_dht);

    let perm_dir = app.settings.download.permanent_library_dir.clone();
    let perm_controls = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        view::widget(secondary_button("打开目录", ControlSize::Small).icon(FOLDER_OPEN_ICON))
            .on_cx::<Activate>({
            let dir = perm_dir.clone();
            move |_, _, cx| cx.dispatch_program_all(UiMsg::OpenLocalPath(dir.clone()))
        }),
        view::widget(secondary_button("更改目录", ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| cx.dispatch_program_all(UiMsg::PickPermanentLibraryDir)),
    ));

    let cache_dir = app.settings.download.stream_cache_dir.clone();
    let cache_controls = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        view::widget(secondary_button("打开目录", ControlSize::Small).icon(FOLDER_OPEN_ICON))
            .on_cx::<Activate>({
            let dir = cache_dir.clone();
            move |_, _, cx| cx.dispatch_program_all(UiMsg::OpenLocalPath(dir.clone()))
        }),
        view::widget(secondary_button("更改目录", ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| cx.dispatch_program_all(UiMsg::PickStreamCacheDir)),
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
    let quota_select = select()
        .label("临时流缓存配额")
        .fit_options(true)
        .options(quota_options)
        .model(quota_sig)
        .on_cx::<SelectChanged>(|_, ev, cx| {
            if let Ok(gib) = ev.value.as_ref().parse::<u32>() {
                send_action(cx, AppAction::SetStreamCacheQuota(gib));
            }
        });

    let reset_dirs_btn =
        view::widget(secondary_button("恢复默认", ControlSize::Small).icon(REFRESH_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::ResetDownloadDirsToDefault);
            });

    let download_group = settings_group(
        Some("纯 Rust 下载引擎 (librqbit) 与双域存储".into()),
        vec![
            group_row_on_line(
                settings_row("永久媒体库根目录")
                    .hint(Some(Arc::from(perm_dir)))
                    .hint_is_path(true)
                    .control(perm_controls),
            ),
            group_row_on_line(
                settings_row("边下边播临时流缓存目录")
                    .hint(Some(Arc::from(cache_dir)))
                    .hint_is_path(true)
                    .control(cache_controls),
            ),
            group_row_on_line(
                settings_row("临时流缓存配额 (LRU)")
                    .hint(Some(Arc::from(
                        "超出配额时按 LRU 自动淘汰未保护的临时流缓存，不影响永久媒体库；更改目录立即生效并自动保存（已有任务保留原路径）",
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
                settings_row("下载完成自动创建 NTFS 硬链接")
                    .hint(Some(Arc::from(
                        "同卷调用 CreateHardLinkW 归档，原始做种文件零移动、零双倍占用",
                    )))
                    .control(switch("").model(hardlink_sig).on_cx::<ToggleChanged>(
                        |_, ev, cx| send_action(cx, AppAction::SetAutoHardlink(ev.checked)),
                    )),
            ),
            group_row_on_line(
                settings_row("启用 DHT 与 UPnP 节点发现")
                    .hint(Some(Arc::from(
                        "纯 Rust librqbit 分布式节点网络，提升冷门番剧连接速度",
                    )))
                    .control(
                        switch("")
                            .model(dht_sig)
                            .on_cx::<ToggleChanged>(|_, ev, cx| {
                                send_action(cx, AppAction::SetDhtEnabled(ev.checked))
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
    let capability_badges = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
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
                    AppAction::SetSuperResolution(SuperResolutionPreference::Off),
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
                    AppAction::SetSuperResolution(SuperResolutionPreference::NvidiaVsr),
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
                    AppAction::SetSuperResolution(SuperResolutionPreference::QualityScaler),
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
                    AppAction::SetSuperResolution(SuperResolutionPreference::Anime4k),
                );
            }),
        },
    ]);

    let current_a4k_preset = app.settings.player.anime4k_preset;
    let anime4k_preset_pills = capsule_tab_bar(
        Anime4kPreset::all()
            .into_iter()
            .map(|preset| CapsuleTabItem {
                label: preset.short_label_zh().into(),
                icon: None,
                active: current_a4k_preset == preset,
                on_select: Box::new(move |cx| {
                    send_action(cx, AppAction::SetAnime4kPreset(preset));
                }),
            })
            .collect(),
    );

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
                    send_action(cx, AppAction::SetFixedSkipSecs(secs));
                }),
            })
            .collect(),
    );

    let current_vsr_level = app.settings.player.vsr_quality.clamp(1, 4);
    let vsr_level_pills = capsule_tab_bar(
        (1..=4u8)
            .map(|level| CapsuleTabItem {
                label: format!("L{level}"),
                icon: None,
                active: current_vsr_level == level,
                on_select: Box::new(move |cx| {
                    send_action(cx, AppAction::SetVsrQuality(level));
                }),
            })
            .collect(),
    );

    let current_hdr = app.settings.player.hdr_mode;
    let hdr_pills = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: "自动".into(),
            icon: None,
            active: current_hdr == HdrPreference::Auto,
            on_select: Box::new(|cx| {
                send_action(cx, AppAction::SetHdrMode(HdrPreference::Auto));
            }),
        },
        CapsuleTabItem {
            label: "HDR 直通".into(),
            icon: None,
            active: current_hdr == HdrPreference::Passthrough,
            on_select: Box::new(|cx| {
                send_action(cx, AppAction::SetHdrMode(HdrPreference::Passthrough));
            }),
        },
        CapsuleTabItem {
            label: "色调映射".into(),
            icon: None,
            active: current_hdr == HdrPreference::SdrToneMap,
            on_select: Box::new(|cx| {
                send_action(cx, AppAction::SetHdrMode(HdrPreference::SdrToneMap));
            }),
        },
        CapsuleTabItem {
            label: "关闭".into(),
            icon: None,
            active: current_hdr == HdrPreference::Off,
            on_select: Box::new(|cx| {
                send_action(cx, AppAction::SetHdrMode(HdrPreference::Off));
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
                    send_action(cx, AppAction::SetDefaultPlaybackSpeed(spd));
                }),
            })
            .collect(),
    );

    let auto_next_sig = signal(app.settings.player.auto_play_next);
    let auto_mark_sig = signal(app.settings.player.auto_mark_watched);
    let current_threshold = app.settings.player.auto_mark_watched_threshold;
    let threshold_pills = capsule_tab_bar(
        [0.75_f32, 0.85, 0.90, 0.95]
            .into_iter()
            .map(|th| CapsuleTabItem {
                label: format!("{}%", (th * 100.0).round() as u32),
                icon: None,
                active: (current_threshold - th).abs() < 0.02,
                on_select: Box::new(move |cx| {
                    send_action(cx, AppAction::SetAutoMarkThreshold(th));
                }),
            })
            .collect(),
    );

    let player_group = settings_group(
        Some("Windows DX12 播放器管线 (libmpv · RTX VSR · Auto HDR)".into()),
        vec![
            group_row_on_line(
                settings_row("DX12 / ANGLE 零拷贝视频呈现")
                    .hint(Some(Arc::from(
                        "将 libmpv 渲染帧直通 HostTexture，不支持时自动回退 CPU 上传",
                    )))
                    .control(
                        switch("")
                            .model(dx12_sig)
                            .on_cx::<ToggleChanged>(|_, ev, cx| {
                                send_action(cx, AppAction::SetDx12ZeroCopy(ev.checked))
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
                    .control(switch("").model(auto_next_sig).on_cx::<ToggleChanged>(
                        |_, ev, cx| send_action(cx, AppAction::SetAutoPlayNext(ev.checked)),
                    )),
            ),
            group_row_on_line(
                settings_row("达到阈值自动点格子（标为已看）")
                    .hint(Some(Arc::from(
                        "播放进度达到设定百分比时自动标记本话为已看（同步云端或本地进度）",
                    )))
                    .control(switch("").model(auto_mark_sig).on_cx::<ToggleChanged>(
                        |_, ev, cx| send_action(cx, AppAction::SetAutoMarkWatched(ev.checked)),
                    )),
            ),
            group_row_on_line(
                settings_row("自动点格子进度阈值")
                    .hint(Some(Arc::from("推荐 85%：避开片尾曲与下集预告干扰")))
                    .control(threshold_pills),
            ),
            group_row_on_line(
                settings_row("硬件与显示器能力检测")
                    .hint(Some(Arc::from(capability_hint)))
                    .control(capability_badges),
            ),
            group_row_on_line(
                settings_row("超分辨率（NVIDIA RTX VSR / Anime4K / 高质量缩放）")
                    .hint(Some(Arc::from(
                        "支持 NVIDIA RTX D3D11 VSR、Anime4K GLSL 着色器与高质量缩放，不兼容时自动安全回退",
                    )))
                    .control(vsr_pills),
            ),
            group_row_on_line(
                settings_row("Anime4K 着色器预设")
                    .hint(Some(Arc::from(
                        "仅在超分辨率选择「Anime4K GLSL」时注入 libmpv GLSL 着色器管线",
                    )))
                    .control(anime4k_preset_pills),
            ),
            group_row_on_line(
                settings_row("自动跳过 OP / ED")
                    .hint(Some(Arc::from(
                        "优先使用 MKV 章节与 AniSkip 社区时间轴，检测到 OP/ED 区间后自动跳转（快捷键 K 手动跳过）",
                    )))
                    .control(switch("").model(auto_skip_sig).on_cx::<ToggleChanged>(
                        |_, ev, cx| send_action(cx, AppAction::SetAutoSkipOpEd(ev.checked)),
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
                settings_row("VSR 锐化等级 (1–4)")
                    .hint(Some(Arc::from(
                        "L1 柔和 · L2 均衡（推荐）· L3 清晰 · L4 极致，实时同步至 libmpv 管线",
                    )))
                    .control(vsr_level_pills),
            ),
            group_row_on_line(
                settings_row("自动 HDR / 色调映射")
                    .hint(Some(Arc::from(
                        "自动检测显示 HDR 能力，支持直通或 BT.2446a 色调映射",
                    )))
                    .control(hdr_pills),
            ),
        ],
    );

    // Network Proxy Settings Group
    let proxy = &app.settings.proxy;
    let proxy_mode_pills = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: "直连".into(),
            icon: None,
            active: proxy.mode == ProxyMode::Direct,
            on_select: Box::new(|cx| send_action(cx, AppAction::SetProxyMode(ProxyMode::Direct))),
        },
        CapsuleTabItem {
            label: "系统代理".into(),
            icon: None,
            active: proxy.mode == ProxyMode::System,
            on_select: Box::new(|cx| send_action(cx, AppAction::SetProxyMode(ProxyMode::System))),
        },
        CapsuleTabItem {
            label: "自定义代理".into(),
            icon: None,
            active: proxy.mode == ProxyMode::Custom,
            on_select: Box::new(|cx| send_action(cx, AppAction::SetProxyMode(ProxyMode::Custom))),
        },
    ]);

    let bt_socks_sig = signal(proxy.apply_to_bt_socks5);
    let test_btn = view::widget(
        secondary_button(
            if app.proxy_test_busy {
                "测试中…"
            } else {
                "测试连通性"
            },
            ControlSize::Small,
        )
        .icon(REFRESH_ICON),
    )
    .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::TestProxyConnectivity));

    let test_status = if app.proxy_test_busy {
        accent_pill_badge("正在探测 Bangumi / AniSkip / RSS 连通性…", false)
    } else if let Some(res) = &app.proxy_test_result {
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
                    send_action(cx, AppAction::SetProxyProtocol(ProxyProtocol::Http))
                }),
            },
            CapsuleTabItem {
                label: "SOCKS5".into(),
                icon: None,
                active: proxy.protocol == ProxyProtocol::Socks5,
                on_select: Box::new(|cx| {
                    send_action(cx, AppAction::SetProxyProtocol(ProxyProtocol::Socks5))
                }),
            },
        ]);
        proxy_rows.push(group_row_on_line(settings_row("代理协议").control(proto_pills)));

        let host_sig = signal(proxy.host.clone());
        let port_sig = signal(proxy.port.to_string());
        let host_input = view::widget(
            TextInput::new("")
                .placeholder("127.0.0.1")
                .size(ControlSize::Small),
        )
        .model(host_sig)
        .on_cx::<TextChanged>(|_, ev, cx| {
            send_action(cx, AppAction::SetProxyHost(ev.value.as_str().to_owned()));
        });
        let port_input = view::widget(
            TextInput::new("")
                .placeholder("7890")
                .size(ControlSize::Small),
        )
        .model(port_sig)
        .on_cx::<TextChanged>(|_, ev, cx| {
            send_action(cx, AppAction::SetProxyPort(ev.value.as_str().to_owned()));
        });
        let host_port_controls = view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Sm)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.width = Some(LengthSpec::Px(260.0));
                }),
        )
        .children((host_input, port_input));
        proxy_rows.push(group_row_on_line(
            settings_row("代理服务器地址与端口")
                .hint(Some(Arc::from("例如 127.0.0.1 与 7890")))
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
                AppAction::SetProxyUsername(ev.value.as_str().to_owned()),
            );
        });
        let pass_input = view::widget(
            TextInput::new("")
                .placeholder("密码（可选）")
                .size(ControlSize::Small),
        )
        .model(pass_sig)
        .on_cx::<TextChanged>(|_, ev, cx| {
            send_action(
                cx,
                AppAction::SetProxyPassword(ev.value.as_str().to_owned()),
            );
        });
        let auth_controls = view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Sm)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.width = Some(LengthSpec::Px(260.0));
                }),
        )
        .children((user_input, pass_input));
        proxy_rows.push(group_row_on_line(
            settings_row("代理认证（可选）").control(auth_controls),
        ));
    }

    proxy_rows.push(group_row_on_line(
        settings_row("BT 下载引擎走 SOCKS5 代理")
            .hint(Some(Arc::from(
                "仅当配置为 SOCKS5 代理时向 librqbit 传递出站代理（本地流网关始终直连）",
            )))
            .control(
                switch("")
                    .model(bt_socks_sig)
                    .on_cx::<ToggleChanged>(|_, ev, cx| {
                        send_action(cx, AppAction::SetProxyBtSocks5(ev.checked))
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
                view::widget(primary_button("一键导入在线源", ControlSize::Small).icon(LINK_ICON))
                    .on_cx::<Activate>(|_, _, cx| {
                        send_action(
                            cx,
                            AppAction::OpenSourceDialog(SourceDialogTab::AnimekoSubscription),
                        );
                    }),
            );
        }
        row.add(
            view::widget(secondary_button("导入 Animeko 订阅", ControlSize::Small).icon(LINK_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(
                        cx,
                        AppAction::OpenSourceDialog(SourceDialogTab::AnimekoSubscription),
                    );
                }),
        );
        row.add(
            view::widget(secondary_button("导入规则 JSON", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| {
                    send_action(cx, AppAction::OpenSourceDialog(SourceDialogTab::RuleJson));
                },
            ),
        );
        row.add(
            view::widget(
                secondary_button("本地 .json", ControlSize::Small).icon(FOLDER_OPEN_ICON),
            )
            .on_cx::<Activate>(|_, _, cx| {
                cx.dispatch_program_all(UiMsg::PickSourceJsonFile);
            }),
        );
        row.add(
            view::widget(secondary_button("添加自建库/API", ControlSize::Small).icon(SERVER_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(
                        cx,
                        AppAction::OpenSourceDialog(SourceDialogTab::CustomServer),
                    );
                }),
        );
        row.add(
            view::widget(secondary_button("刷新订阅", ControlSize::Small).icon(REFRESH_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::RefreshAllSourceSubscriptions);
                }),
        );
        row.add(
            view::widget(secondary_button("恢复默认", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| {
                    send_action(cx, AppAction::ResetDefaultStreamingSources);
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
            AppAction::SetPreferredFansubGroups(ev.value.as_str().to_owned()),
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
            AppAction::SetPreferredSubtitleLangs(ev.value.as_str().to_owned()),
        );
    }),));

    let mut source_rows = vec![
        group_row_on_line(
            settings_row("导入与添加数据源")
                .hint(Some(Arc::from(format!(
                    "当前已启用 {online_enabled}/{online_total} 个在线源 · {bt_enabled}/{bt_total} 个 BT/RSS 源 · 兼容 Animeko 订阅、Kazumi 规则、Jellyfin/Emby/WebDAV/Alist 与 HTTP API"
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

        let controls = view::widget(
            Stack::row(0.0)
                .gap_step(SpacingRole::Cluster)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.flex_shrink = Some(0.0);
                }),
        )
        .children((
            status_badge,
            view::widget(secondary_button("刷新", ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    send_action(
                        cx,
                        AppAction::RefreshSourceSubscription(sub_id_refresh.clone()),
                    );
                },
            ),
            view::widget(secondary_button("移除", ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    send_action(
                        cx,
                        AppAction::RemoveSourceSubscription(sub_id_remove.clone()),
                    );
                },
            ),
            switch("")
                .model(sub_sig)
                .on_cx::<ToggleChanged>(move |_, ev, cx| {
                    send_action(
                        cx,
                        AppAction::ToggleSourceSubscription {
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
    let visible_sources = if !app.settings_show_all_sources && total_sources > INITIAL_VISIBLE_SOURCES {
        &sorted_sources[..INITIAL_VISIBLE_SOURCES]
    } else {
        &sorted_sources[..]
    };

    for src in visible_sources.iter().copied() {
        let src_id_toggle = src.id.clone();
        let src_id_remove = src.id.clone();
        let src_sig = signal(src.enabled);
        let is_online = src.kind.is_online_streaming();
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
        let hint_text = if src.subscription_url.is_some() {
            format!(
                "{} · 来自远程订阅 · ID: {}",
                if is_online { "在线流媒体源" } else { "BT/RSS 源" },
                src.id
            )
        } else {
            format!(
                "{} · 本地/自定义配置 · ID: {}",
                if is_online { "在线流媒体源" } else { "BT/RSS 源" },
                src.id
            )
        };

        let controls = view::widget(
            Stack::row(0.0)
                .gap_step(SpacingRole::Cluster)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.flex_shrink = Some(0.0);
                }),
        )
        .with(|row| {
            if has_ads_tag {
                row.add(warning_pill_badge("含广告"));
            }
            row.add(kind_badge);
            row.add(tier_badge);
            row.add(
                view::widget(secondary_button("移除", ControlSize::Small)).on_cx::<Activate>(
                    move |_, _, cx| {
                        send_action(cx, AppAction::RemoveStreamingSource(src_id_remove.clone()));
                    },
                ),
            );
            row.add(
                switch("")
                    .model(src_sig)
                    .on_cx::<ToggleChanged>(move |_, ev, cx| {
                        send_action(
                            cx,
                            AppAction::ToggleStreamingSource {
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
        let toggle_label = if app.settings_show_all_sources {
            "收起数据源列表".to_owned()
        } else {
            format!("展开其余 {hidden_count} 个数据源")
        };
        let hint = if app.settings_show_all_sources {
            format!("当前已展开全部 {total_sources} 个数据源")
        } else {
            format!("仅显示前 {INITIAL_VISIBLE_SOURCES} 个常用源以保持设置页流畅（共 {total_sources} 个）")
        };
        let toggle_btn = view::widget(secondary_button(toggle_label, ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::ToggleSettingsShowAllSources);
            });
        source_rows.push(group_row_on_line(
            settings_row("更多数据源")
                .hint(Some(Arc::from(hint)))
                .control(toggle_btn),
        ));
    }

    let sources_group = settings_group(
        Some("流媒体数据源管理（Animeko 协议 · Kazumi · 自建库 · RSS）".into()),
        source_rows,
    );

    let save_bar = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
            }),
    )
    .children((
        view::widget(primary_button("原子保存设置到磁盘", ControlSize::Medium))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::SaveSettings)),
        view::widget(muted_text(format!(
            "配置文件：{}",
            app.paths.settings_file().display()
        ))),
    ));

    let header = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
            }),
    )
    .children((
        accent_icon_glyph(SETTINGS_ICON, 22.0),
        view::widget(styled_text(
            "应用设置",
            TypeRole::Title,
            TextWeight::Bold,
            None,
            Some(1),
        )),
    ));

    let rail = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingRole::GroupInPage)
            .padding_step(SpacingStep::Page, SpacingStep::Xl)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.max_width = Some(LengthSpec::Px(900.0));
                l.align_items = AlignSpec::Stretch;
                page_bottom_padding(l);
            }),
    )
    .children((
        titlebar_clearance(),
        header,
        appearance_group,
        proxy_group,
        sources_group,
        download_group,
        player_group,
        save_bar,
    ));

    let centered_rail = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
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
