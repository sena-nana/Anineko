//! View 4: 设置 — Clean rounded `SettingsGroup` sections with lively azure blue toggles & pills.

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, SourceDialogTab};
use anineko_core::{
    HdrPreference, SuperResolutionPreference, ThemePreference, WindowMaterialPreference,
};
use nana_ui::runtime::view::{
    self, IntoView, group_row, select, settings_group, settings_row, signal, switch,
};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, LengthSpec, ScrollAxes, ScrollView, SelectChanged,
    SelectOption, SemanticColorRole, Stack, ToggleChanged,
};
use nana_ui::theme::{TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, accent_icon_glyph, accent_pill_badge, capsule_tab_bar, emerald_pill_badge,
    warning_pill_badge,
};
use crate::design::{
    FOLDER_OPEN_ICON, GPU_ICON, LINK_ICON, MOON_ICON, REFRESH_ICON, SERVER_ICON, SETTINGS_ICON,
    SUN_ICON, VSR_ICON, muted_text, primary_button, quiet_badge, secondary_button, styled_text,
};
use crate::views::{UiMsg, send_action};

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
        let controls = view::widget(Stack::row(8.0).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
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
        group_row(
            settings_row("Bangumi 账号同步")
                .hint(Some(Arc::from(hint_text)))
                .control(controls),
        )
    } else if app.bangumi_session_checking {
        group_row(
            settings_row("Bangumi 账号同步")
                .hint(Some(Arc::from(
                    "正在检查 Windows 凭据管理器中的已保存令牌并同步追番状态…",
                )))
                .control(accent_pill_badge("验证凭据中…", false)),
        )
    } else {
        let login_btn = view::widget(primary_button("登录 Bangumi", ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::OpenBangumiAccountDialog);
            });
        group_row(
            settings_row("Bangumi 账号同步")
                .hint(Some(Arc::from(
                    "未登录 · 支持 Personal Access Token 或 OAuth2，凭据保存在 Windows 凭据管理器",
                )))
                .control(login_btn),
        )
    };

    let appearance_group = settings_group(
        Some("外观主题与 Windows 原生材质".into()),
        vec![
            group_row(
                settings_row("色彩主题")
                    .hint(Some(Arc::from(
                        "切换 Anineko 晴空蓝浅色 / 深石板深色外观，所有胶囊与海报即时适配",
                    )))
                    .control(theme_pills),
            ),
            group_row(
                settings_row("窗口背景材质")
                    .hint(Some(Arc::from(
                        "Windows 窗口当前使用 DX12 原生不透明呈现，确保拖动窗口与视频播放顺滑不卡顿",
                    )))
                    .control(material_select),
            ),
            bangumi_row,
        ],
    )
    .inset();

    // 2. Pure-Rust Download Engine & Dual-Zone Storage Group
    let hardlink_sig = signal(app.settings.download.auto_hardlink_on_complete);
    let dht_sig = signal(app.settings.download.enable_dht);

    let perm_dir = app.settings.download.permanent_library_dir.clone();
    let perm_controls = view::widget(Stack::row(8.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        view::widget(secondary_button("打开目录", ControlSize::Small).icon(FOLDER_OPEN_ICON))
            .on_cx::<Activate>({
            let dir = perm_dir.clone();
            move |_, _, cx| cx.dispatch_program_all(UiMsg::OpenLocalPath(dir.clone()))
        }),
        view::widget(primary_button("更改目录", ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| cx.dispatch_program_all(UiMsg::PickPermanentLibraryDir)),
    ));

    let cache_dir = app.settings.download.stream_cache_dir.clone();
    let cache_controls = view::widget(Stack::row(8.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        view::widget(secondary_button("打开目录", ControlSize::Small).icon(FOLDER_OPEN_ICON))
            .on_cx::<Activate>({
            let dir = cache_dir.clone();
            move |_, _, cx| cx.dispatch_program_all(UiMsg::OpenLocalPath(dir.clone()))
        }),
        view::widget(primary_button("更改目录", ControlSize::Small))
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
            group_row(
                settings_row("永久媒体库根目录")
                    .hint(Some(Arc::from(perm_dir)))
                    .control(perm_controls),
            ),
            group_row(
                settings_row("边下边播临时流缓存目录")
                    .hint(Some(Arc::from(cache_dir)))
                    .control(cache_controls),
            ),
            group_row(
                settings_row("临时流缓存配额 (LRU)")
                    .hint(Some(Arc::from(
                        "超出配额时按 LRU 自动淘汰未保护的临时流缓存，不影响永久媒体库；更改目录立即生效并自动保存（已有任务保留原路径）",
                    )))
                    .control(quota_select),
            ),
            group_row(
                settings_row("重置默认存储位置")
                    .hint(Some(Arc::from(format!(
                        "恢复至应用默认目录：{}",
                        app.paths.stream_cache_dir().display()
                    ))))
                    .control(reset_dirs_btn),
            ),
            group_row(
                settings_row("下载完成自动创建 NTFS 硬链接")
                    .hint(Some(Arc::from(
                        "同卷调用 CreateHardLinkW 归档，原始做种文件零移动、零双倍占用",
                    )))
                    .control(switch("").model(hardlink_sig).on_cx::<ToggleChanged>(
                        |_, ev, cx| send_action(cx, AppAction::SetAutoHardlink(ev.checked)),
                    )),
            ),
            group_row(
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
    )
    .inset();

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
    let capability_badges = view::widget(Stack::row(6.0).with_layout(|l| {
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
    ]);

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

    let player_group = settings_group(
        Some("Windows DX12 播放器管线 (libmpv · RTX VSR · Auto HDR)".into()),
        vec![
            group_row(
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
            group_row(
                settings_row("硬件与显示器能力检测")
                    .hint(Some(Arc::from(capability_hint)))
                    .control(capability_badges),
            ),
            group_row(
                settings_row("超分辨率（NVIDIA RTX VSR / 高质量缩放）")
                    .hint(Some(Arc::from(
                        "NVIDIA RTX 显卡启用 D3D11 VSR 硬件超分，非 RTX 环境自动安全回退高质量缩放",
                    )))
                    .control(vsr_pills),
            ),
            group_row(
                settings_row("VSR 锐化等级 (1–4)")
                    .hint(Some(Arc::from(
                        "L1 柔和 · L2 均衡（推荐）· L3 清晰 · L4 极致，实时同步至 libmpv 管线",
                    )))
                    .control(vsr_level_pills),
            ),
            group_row(
                settings_row("自动 HDR / 色调映射")
                    .hint(Some(Arc::from(
                        "自动检测显示 HDR 能力，支持直通或 BT.2446a 色调映射",
                    )))
                    .control(hdr_pills),
            ),
        ],
    )
    .inset();

    // 4. Streaming & Animeko-Compatible Data Sources Group
    let source_toolbar = view::widget(Stack::row(6.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        view::widget(primary_button("导入 Animeko 订阅", ControlSize::Small).icon(LINK_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(
                    cx,
                    AppAction::OpenSourceDialog(SourceDialogTab::AnimekoSubscription),
                );
            }),
        view::widget(secondary_button("导入规则 JSON", ControlSize::Small)).on_cx::<Activate>(
            |_, _, cx| {
                send_action(cx, AppAction::OpenSourceDialog(SourceDialogTab::RuleJson));
            },
        ),
        view::widget(secondary_button("本地 .json", ControlSize::Small).icon(FOLDER_OPEN_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                cx.dispatch_program_all(UiMsg::PickSourceJsonFile);
            }),
        view::widget(secondary_button("添加自建库/API", ControlSize::Small).icon(SERVER_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::OpenSourceDialog(SourceDialogTab::CustomServer));
            }),
        view::widget(secondary_button("刷新订阅", ControlSize::Small).icon(REFRESH_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::RefreshAllSourceSubscriptions);
            }),
        view::widget(secondary_button("恢复默认", ControlSize::Small)).on_cx::<Activate>(
            |_, _, cx| {
                send_action(cx, AppAction::ResetDefaultStreamingSources);
            },
        ),
    ));

    let mut source_rows = vec![group_row(
        settings_row("导入与添加数据源")
            .hint(Some(Arc::from(
                "兼容 Animeko 订阅（web-selector / json-api / rss）、Kazumi 规则、Jellyfin/Emby/WebDAV/Alist、HTTP API 与 Mikan/DMHY",
            )))
            .control(source_toolbar),
    )];

    for sub in &app.settings.source_subscriptions {
        let sub_id_toggle = sub.id.clone();
        let sub_id_refresh = sub.id.clone();
        let sub_id_remove = sub.id.clone();
        let sub_sig = signal(sub.enabled);

        let status_badge = if let Some(err) = &sub.last_error {
            warning_pill_badge(format!("异常: {}", err.chars().take(18).collect::<String>()))
        } else if sub.last_updated_unix.is_some() {
            emerald_pill_badge(format!("已同步 · {} 源", sub.source_count))
        } else {
            accent_pill_badge("待同步", false)
        };

        let controls = view::widget(Stack::row(6.0).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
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
            switch("").model(sub_sig).on_cx::<ToggleChanged>(move |_, ev, cx| {
                send_action(
                    cx,
                    AppAction::ToggleSourceSubscription {
                        id: sub_id_toggle.clone(),
                        enabled: ev.checked,
                    },
                );
            }),
        ));

        source_rows.push(group_row(
            settings_row(format!("订阅 · {}", sub.name))
                .hint(Some(Arc::from(sub.url.as_str())))
                .control(controls),
        ));
    }

    for src in &app.settings.streaming_sources {
        let src_id_toggle = src.id.clone();
        let src_id_remove = src.id.clone();
        let src_sig = signal(src.enabled);
        let kind_badge = accent_pill_badge(src.kind.kind_label_zh(), false);
        let tier_badge = quiet_badge(
            format!("T{}", src.tier),
            SemanticColorRole::Subtle,
            SemanticColorRole::Muted,
        );
        let hint_text = if src.subscription_url.is_some() {
            format!("来自 Animeko 订阅 · ID: {}", src.id)
        } else {
            format!("本地/自定义配置 · ID: {}", src.id)
        };

        let controls = view::widget(Stack::row(6.0).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
        .children((
            kind_badge,
            tier_badge,
            view::widget(secondary_button("移除", ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    send_action(cx, AppAction::RemoveStreamingSource(src_id_remove.clone()));
                },
            ),
            switch("").model(src_sig).on_cx::<ToggleChanged>(move |_, ev, cx| {
                send_action(
                    cx,
                    AppAction::ToggleStreamingSource {
                        id: src_id_toggle.clone(),
                        enabled: ev.checked,
                    },
                );
            }),
        ));

        source_rows.push(group_row(
            settings_row(src.name.clone())
                .hint(Some(Arc::from(hint_text)))
                .control(controls),
        ));
    }

    let sources_group = settings_group(
        Some("流媒体数据源管理（Animeko 协议 · Kazumi · 自建库 · RSS）".into()),
        source_rows,
    )
    .inset();

    let save_bar = view::widget(Stack::row(12.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.padding_top = Some(LengthSpec::Px(4.0));
    }))
    .children((
        view::widget(primary_button("原子保存设置到磁盘", ControlSize::Medium))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::SaveSettings)),
        view::widget(muted_text(format!(
            "配置文件：{}",
            app.paths.settings_file().display()
        ))),
    ));

    let header = view::widget(Stack::row(10.0).with_layout(|l| {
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
    ));

    let rail = view::widget(
        Stack::column(18.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.max_width = Some(LengthSpec::Px(880.0));
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(24.0));
                l.padding_right = Some(LengthSpec::Px(24.0));
                l.padding_top = Some(LengthSpec::Px(18.0));
                l.padding_bottom = Some(LengthSpec::Px(40.0));
            }),
    )
    .children((
        header,
        appearance_group,
        sources_group,
        download_group,
        player_group,
        save_bar,
    ));

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("应用设置");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }
    view::widget(scroll).children((rail,)).into_any()
}
