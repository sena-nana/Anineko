//! View 4: 设置 — Halo Floating `Surface` `Lg` Group Cards + `Subtle` Capsule Rows.
//!
//! Includes live toggles for:
//! - Halo Appearance (`深色` / `浅色` / `跟随系统`)
//! - Domain Hue Mode (`多彩功能色` / `纯色`)
//! - Windows Native Material (`Mica` / `Acrylic` / `Solid`)
//! - Pure-Rust `librqbit` Download Engine, NTFS Hardlink & DX12 Player settings.

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction};
use anineko_core::{ThemePreference, WindowMaterialPreference};
use nana_ui::runtime::view::{self, IntoView, select, signal, switch};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, JustifySpec, LengthSpec, ScrollAxes, ScrollView,
    SelectChanged, SelectOption, SemanticColorRole, Stack, ToggleChanged,
};
use nana_ui::theme::{TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, capsule_tab_bar, domain_icon_glyph, floating_card, subtle_capsule_row,
};
use crate::design::{
    DOWNLOAD_ICON, MOON_ICON, PALETTE_ICON, PLAY_ICON, SETTINGS_ICON, SUN_ICON, muted_text,
    primary_button, quiet_badge, styled_text,
};
use crate::halo_theme::AninekoDomain;
use crate::shell::resolve_theme;
use crate::views::send_action;

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let appearance = resolve_theme(app.settings.theme);
    let colorful = app.settings.colorful_domains;

    // 1. Appearance & Halo Design System Group
    let theme_pills = capsule_tab_bar(
        vec![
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
        ],
        AninekoDomain::Tracking,
        appearance,
        colorful,
    );

    let domain_hue_pills = capsule_tab_bar(
        vec![
            CapsuleTabItem {
                label: "多彩功能色".into(),
                icon: Some(PALETTE_ICON),
                active: colorful,
                on_select: Box::new(|cx| {
                    send_action(cx, AppAction::SetColorfulDomains(true));
                }),
            },
            CapsuleTabItem {
                label: "纯色".into(),
                icon: None,
                active: !colorful,
                on_select: Box::new(|cx| {
                    send_action(cx, AppAction::SetColorfulDomains(false));
                }),
            },
        ],
        AninekoDomain::Tracking,
        appearance,
        colorful,
    );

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

    let appearance_card = settings_group_card(
        "光环 Halo 外观与原生材质",
        domain_icon_glyph(
            PALETTE_ICON,
            18.0,
            AninekoDomain::Tracking,
            appearance,
            colorful,
        ),
        vec![
            settings_capsule_row(
                "色彩主题",
                "切换 Halo 深色石墨 / 浅色晴空外观，所有浮动胶囊与海报即时适配",
                theme_pills,
            ),
            settings_capsule_row(
                "界面功能色",
                "多彩功能色为追番(天空蓝)、找番(薰衣草紫)、缓存(碧青绿)赋予独立色域；纯色统一回落至品牌主色",
                domain_hue_pills,
            ),
            settings_capsule_row(
                "窗口背景材质",
                "通过 nana-ui-platform 启用 Windows 11 Mica / Acrylic 原生合成",
                material_select.into_any(),
            ),
            settings_capsule_row(
                "Bangumi OAuth2 同步",
                "已绑定账号 Sena · 凭据保存在 Windows OS Keyring",
                quiet_badge(
                    "已连接",
                    SemanticColorRole::Surface,
                    SemanticColorRole::Success,
                ),
            ),
        ],
    );

    // 2. Pure-Rust Download Engine & Dual-Zone Storage Group
    let hardlink_sig = signal(app.settings.download.auto_hardlink_on_complete);
    let dht_sig = signal(app.settings.download.enable_dht);

    let download_card = settings_group_card(
        "纯 Rust 下载引擎 (librqbit) 与双域存储",
        domain_icon_glyph(
            DOWNLOAD_ICON,
            18.0,
            AninekoDomain::Cache,
            appearance,
            colorful,
        ),
        vec![
            settings_capsule_row(
                "永久媒体库根目录",
                app.settings.download.permanent_library_dir.as_str(),
                quiet_badge(
                    "Jellyfin 规范",
                    SemanticColorRole::Surface,
                    SemanticColorRole::Muted,
                ),
            ),
            settings_capsule_row(
                "边下边播临时缓存配额",
                app.settings.download.stream_cache_dir.as_str(),
                view::widget(styled_text(
                    format!("{} GiB (LRU)", app.settings.download.stream_cache_quota_gib),
                    TypeRole::Body,
                    TextWeight::Semibold,
                    None,
                    Some(1),
                ))
                .into_any(),
            ),
            settings_capsule_row(
                "下载完成自动创建 NTFS 硬链接",
                "同卷调用 CreateHardLinkW 归档，原始做种文件零移动、零双倍占用",
                switch("")
                    .model(hardlink_sig)
                    .on_cx::<ToggleChanged>(|_, ev, cx| {
                        send_action(cx, AppAction::SetAutoHardlink(ev.checked))
                    })
                    .into_any(),
            ),
            settings_capsule_row(
                "启用 DHT 与 UPnP 节点发现",
                "纯 Rust librqbit 分布式节点网络，提升冷门番剧连接速度",
                switch("")
                    .model(dht_sig)
                    .on_cx::<ToggleChanged>(|_, ev, cx| {
                        send_action(cx, AppAction::SetDhtEnabled(ev.checked))
                    })
                    .into_any(),
            ),
        ],
    );

    // 3. DX12 Player & Danmaku Group
    let dx12_sig = signal(app.settings.player.prefer_dx12_zero_copy);
    let dmk_sig = signal(app.settings.player.danmaku_enabled);

    let player_card = settings_group_card(
        "Windows DX12 播放器管线 (libmpv) 与弹幕",
        domain_icon_glyph(
            PLAY_ICON,
            18.0,
            AninekoDomain::Discover,
            appearance,
            colorful,
        ),
        vec![
            settings_capsule_row(
                "DX12 / ANGLE 零拷贝视频呈现",
                "将 libmpv 渲染帧直通 HostTexture，不支持时自动回退 CPU 上传",
                switch("")
                    .model(dx12_sig)
                    .on_cx::<ToggleChanged>(|_, ev, cx| {
                        send_action(cx, AppAction::SetDx12ZeroCopy(ev.checked))
                    })
                    .into_any(),
            ),
            settings_capsule_row(
                "默认开启多源弹幕",
                "自动计算 16 MiB MD5 匹配弹弹play 与社区弹幕池",
                switch("")
                    .model(dmk_sig)
                    .on_cx::<ToggleChanged>(|_, _, cx| send_action(cx, AppAction::ToggleDanmaku))
                    .into_any(),
            ),
        ],
    );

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
        domain_icon_glyph(
            SETTINGS_ICON,
            22.0,
            AninekoDomain::Settings,
            appearance,
            colorful,
        ),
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
                l.padding_left = Some(LengthSpec::Px(10.0));
                l.padding_right = Some(LengthSpec::Px(24.0));
                l.padding_top = Some(LengthSpec::Px(12.0));
                l.padding_bottom = Some(LengthSpec::Px(40.0));
            }),
    )
    .children((
        header,
        appearance_card,
        download_card,
        player_card,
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

fn settings_group_card(
    title: &str,
    icon: view::AnyView,
    rows: Vec<view::AnyView>,
) -> view::AnyView {
    let heading = view::widget(Stack::row(8.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.padding_left = Some(LengthSpec::Px(4.0));
        l.padding_bottom = Some(LengthSpec::Px(4.0));
    }))
    .children((
        icon,
        view::widget(styled_text(
            title,
            TypeRole::Section,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
    ));

    let rows_col = view::widget(
        Stack::column(4.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for r in rows {
            col.add(r);
        }
    });

    view::widget(floating_card(8.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(14.0));
        l.padding_right = Some(LengthSpec::Px(14.0));
        l.padding_top = Some(LengthSpec::Px(14.0));
        l.padding_bottom = Some(LengthSpec::Px(14.0));
    }))
    .children((heading, rows_col))
    .into_any()
}

fn settings_capsule_row(label: &str, hint: &str, control: view::AnyView) -> view::AnyView {
    let copy = view::widget(Stack::column(2.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Stretch;
    }))
    .children((
        view::widget(styled_text(
            label,
            TypeRole::Body,
            TextWeight::Medium,
            None,
            Some(1),
        )),
        view::widget(muted_text(hint)),
    ));

    view::widget(subtle_capsule_row(16.0, 14.0, 11.0).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
    }))
    .children((copy, control))
    .into_any()
}
