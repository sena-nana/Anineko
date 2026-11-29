//! View 8: 设置 (`SettingsGroup` & `SettingsRow`).

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction};
use anineko_core::{ThemePreference, WindowMaterialPreference};
use nana_ui::runtime::view::{
    self, IntoView, group_row, select, settings_group, settings_row, signal, switch,
};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, LengthSpec, ScrollAxes, ScrollView, SelectChanged,
    SelectOption, SemanticColorRole, Stack, ToggleChanged,
};
use nana_ui::theme::{TextWeight, TypeRole};

use crate::design::{muted_text, primary_button, quiet_badge, styled_text};
use crate::views::send_action;

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let theme_val: Arc<str> = match app.settings.theme {
        ThemePreference::System => "system".into(),
        ThemePreference::Dark => "dark".into(),
        ThemePreference::Light => "light".into(),
    };
    let theme_sig = signal(Some(theme_val));
    let theme_select = select()
        .label("界面主题")
        .fit_options(true)
        .options(vec![
            SelectOption::new("dark", "深色主题 (Dark)"),
            SelectOption::new("light", "浅色主题 (Light)"),
            SelectOption::new("system", "跟随系统 (System)"),
        ])
        .model(theme_sig)
        .on_cx::<SelectChanged>(|_, ev, cx| {
            let pref = match ev.value.as_ref() {
                "light" => ThemePreference::Light,
                "system" => ThemePreference::System,
                _ => ThemePreference::Dark,
            };
            send_action(cx, AppAction::SetTheme(pref));
        });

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

    let appearance_group = settings_group(
        Some("外观与 Windows 原生材质".into()),
        vec![
            group_row(
                settings_row("色彩主题")
                    .hint(Some(Arc::from(
                        "切换深色 / 浅色外观，所有海报与语义色即时适配",
                    )))
                    .control(theme_select),
            ),
            group_row(
                settings_row("窗口背景材质")
                    .hint(Some(Arc::from(
                        "通过 nana-ui-platform 启用 Windows 11 Mica / Acrylic 原生合成",
                    )))
                    .control(material_select),
            ),
            group_row(
                settings_row("Bangumi OAuth2 同步")
                    .hint(Some(Arc::from(
                        "已绑定账号 Sena · 凭据保存在 Windows OS Keyring",
                    )))
                    .control(quiet_badge(
                        "已连接",
                        SemanticColorRole::Subtle,
                        SemanticColorRole::Success,
                    )),
            ),
        ],
    )
    .inset();

    let hardlink_sig = signal(app.settings.download.auto_hardlink_on_complete);
    let dht_sig = signal(app.settings.download.enable_dht);

    let download_group =
        settings_group(
            Some("纯 Rust 下载引擎 (librqbit) 与双域存储".into()),
            vec![
                group_row(
                    settings_row("永久媒体库根目录")
                        .hint(Some(Arc::from(
                            app.settings.download.permanent_library_dir.as_str(),
                        )))
                        .control(quiet_badge(
                            "Jellyfin 规范",
                            SemanticColorRole::Subtle,
                            SemanticColorRole::Muted,
                        )),
                ),
                group_row(
                    settings_row("边下边播临时缓存配额")
                        .hint(Some(Arc::from(
                            app.settings.download.stream_cache_dir.as_str(),
                        )))
                        .control(view::widget(styled_text(
                            format!("{} GiB (LRU)", app.settings.download.stream_cache_quota_gib),
                            TypeRole::Body,
                            TextWeight::Semibold,
                            None,
                            Some(1),
                        ))),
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

    let dx12_sig = signal(app.settings.player.prefer_dx12_zero_copy);
    let dmk_sig = signal(app.settings.player.danmaku_enabled);

    let player_group = settings_group(
        Some("Windows DX12 播放器管线 (libmpv) 与弹幕".into()),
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
                settings_row("默认开启多源弹幕")
                    .hint(Some(Arc::from(
                        "自动计算 16 MiB MD5 匹配弹弹play 与社区弹幕池",
                    )))
                    .control(
                        switch("")
                            .model(dmk_sig)
                            .on_cx::<ToggleChanged>(|_, _, cx| {
                                send_action(cx, AppAction::ToggleDanmaku)
                            }),
                    ),
            ),
        ],
    )
    .inset();

    let save_bar = view::widget(Stack::row(12.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
    }))
    .children((
        view::widget(primary_button("原子保存设置到磁盘", ControlSize::Medium))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::SaveSettings)),
        view::widget(muted_text(format!(
            "配置文件：{}",
            app.paths.settings_file().display()
        ))),
    ));

    let rail = view::widget(
        Stack::column(24.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.max_width = Some(LengthSpec::Px(820.0));
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(32.0));
                l.padding_right = Some(LengthSpec::Px(32.0));
                l.padding_top = Some(LengthSpec::Px(24.0));
                l.padding_bottom = Some(LengthSpec::Px(40.0));
            }),
    )
    .children((
        view::widget(styled_text(
            "应用设置",
            TypeRole::Title,
            TextWeight::Bold,
            None,
            Some(1),
        )),
        appearance_group,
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
