//! View 3: 缓存 (Pro PC Download Center, Local Media Library & View-Local Bottom Status Bar).
//!
//! All pure-Rust `librqbit` + HTTP/HLS transfer controls, Piece Map, Speed Chart,
//! NTFS Hardlink archiving, LRU stream cache quota management, and the view-local bottom
//! transfer status bar live cleanly inside this view — never cluttering `我的追番`, `找番`, or `Watch`.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, DownloadFilter, DownloadInspectorTab, backend_short_label,
    compact_display_path, file_priority_label, format_bytes, format_ep, format_eta, format_speed,
    resolve_task_local_video_path,
};
use anineko_core::{
    DownloadState, DownloadTaskSnapshot, RssRuleKind, SpeedLimitMode, StorageIntent,
};
use nana_ui::ButtonKind;
use nana_ui::runtime::chart::{Animation, Axis, ChartColor, ChartOption, Legend, LineSeries};
use nana_ui::runtime::view::{self, IntoView, callout, empty_state, progress, signal, switch};
use nana_ui::runtime::{
    Activate, AlignSpec, Chart, ControlSize, DisplaySpec, Divider, FlexDirection, GpuTextureView,
    IconButton, JustifySpec, LengthSpec, NodeStyle, OverflowSpec, PointerEventsSpec, PositionSpec,
    PropertyGrid, PropertyRow, PropertySection, RadiusTier, ScrollAxes, ScrollView, Select,
    SelectChanged, SelectOption, SemanticColorRole, Stack, StatusBar, StatusTone, Table, TableCell,
    TableRow, TextChanged, TextInput, ToggleChanged, Toolbar, WhiteSpaceSpec,
};
use nana_ui::theme::{
    BorderWidth, SpacingRole, SpacingStep, TextWeight, ThemeExpr, ThemeToken, TypeRole,
};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar, framed_surface_card, status_dot,
    subtle_row, surface_card, warning_pill_badge,
};
use crate::design::{
    ALERT_CIRCLE_ICON, ARCHIVE_ICON, CHART_LINE_ICON, FILES_ICON, FOLDER_OPEN_ICON, HAIRLINE,
    LINK_ICON, PAUSE_ICON, PLAY_ICON, PLUS_ICON, REFRESH_ICON, TRASH_ICON, USERS_ICON, body_text,
    ghost_button, hairline_divider, meta_text, muted_text, overlay_hit_button, primary_button,
    quiet_badge, secondary_button, section_header, styled_text,
};
use crate::textures::PIECE_MAP_SLOT;
use crate::views::{UiMsg, send_action, titlebar_clearance};

/// Fixed compact height for the bottom inspector panel so the speed chart,
/// BT Piece Map, and PropertyGrid sit snugly without empty void while the
/// task table above dynamically absorbs all remaining vertical height.
const INSPECTOR_HEIGHT: f32 = 286.0;

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let toolbar = build_toolbar(app);
    let filter_bar = build_filter_tabs(app);

    let main_area: view::AnyView = if app.download_filter == DownloadFilter::ArchivedLibrary {
        build_archived_library_body(app)
    } else if app.download_filter == DownloadFilter::RssSubscriptions {
        build_rss_subscriptions_body(app)
    } else if app.cache_inspector_open {
        let table_pane = build_task_table(app);
        let inspector_pane = build_inspector(app);
        view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Md)
                .width(LengthSpec::Fill)
                .height(LengthSpec::Fill)
                .with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.flex_shrink = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                    l.min_height = Some(LengthSpec::Px(0.0));
                    l.align_items = AlignSpec::Stretch;
                }),
        )
        .children((table_pane, inspector_pane))
        .into_any()
    } else {
        build_task_table(app)
    };

    let status_bar = build_view_local_status_bar(app);
    let is_rss = app.download_filter == DownloadFilter::RssSubscriptions;

    let root = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .padding_step(SpacingStep::Page, SpacingStep::Md)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    );
    if is_rss {
        root.children((titlebar_clearance(), filter_bar, main_area, status_bar))
            .into_any()
    } else {
        root.children((
            titlebar_clearance(),
            toolbar,
            filter_bar,
            main_area,
            status_bar,
        ))
        .into_any()
    }
}

fn build_toolbar(app: &AninekoApp) -> view::AnyView {
    let (_, cache_bytes) = app.library_storage_usage();
    let quota_gib = app.settings.download.stream_cache_quota_gib;

    let speed_value: Arc<str> = match app.settings.download.speed_limit_mode {
        SpeedLimitMode::Unlimited => "unlimited".into(),
        SpeedLimitMode::Manual => "manual".into(),
        SpeedLimitMode::Scheduled => "scheduled".into(),
    };
    let speed_sig = signal(Some(speed_value));
    let mut speed_widget = Select::new(None::<Arc<str>>)
        .label("限速模式")
        .size(ControlSize::Small)
        .fit_options(true)
        .options(vec![
            SelectOption::new("unlimited", "限速: 全速"),
            SelectOption::new("manual", "限速: 4 MB/s"),
            SelectOption::new("scheduled", "限速: 定时计划"),
        ]);
    {
        let l = Arc::make_mut(&mut speed_widget.style.layout);
        l.width = Some(LengthSpec::Shrink);
        l.flex_shrink = Some(0.0);
    }
    let speed_select = view::widget(speed_widget)
        .model(speed_sig)
        .on_cx::<SelectChanged>(|_, ev, cx| {
            let mode = match ev.value.as_ref() {
                "manual" => SpeedLimitMode::Manual,
                "scheduled" => SpeedLimitMode::Scheduled,
                _ => SpeedLimitMode::Unlimited,
            };
            send_action(cx, AppAction::SetSpeedLimitMode(mode));
        });

    let search_sig = signal(app.download_search.clone());
    let mut search_input = TextInput::new("")
        .placeholder("过滤任务名 / 字幕组…")
        .size(ControlSize::Small);
    search_input.style.radius = Some(RadiusTier::Full);
    search_input.style.background = Some(SemanticColorRole::Subtle);
    search_input.style.border = Some(SemanticColorRole::BorderSoft);

    let search_box = view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(196.0))
            .with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .children((view::widget(search_input)
        .model(search_sig)
        .on_cx::<TextChanged>(|_, ev, cx| {
            send_action(
                cx,
                AppAction::SetDownloadSearch(ev.value.as_str().to_owned()),
            );
        }),));

    let mut bar = Toolbar::new().label("缓存工具栏");
    bar.style.radius = Some(RadiusTier::Lg);

    view::widget(bar)
        .children((
            view::widget(primary_button("新建任务", ControlSize::Small).icon(PLUS_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::OpenNewDownloadDialog(None));
                }),
            view::widget(secondary_button("全部开始", ControlSize::Small).icon(PLAY_ICON))
                .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::ResumeAllDownloads)),
            view::widget(secondary_button("全部暂停", ControlSize::Small).icon(PAUSE_ICON))
                .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::PauseAllDownloads)),
            compact_v_divider(),
            speed_select,
            view::widget(ghost_button("清理流缓存", ControlSize::Small).icon(TRASH_ICON))
                .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::ClearStreamCache)),
            accent_pill_badge(
                format!("流缓存 {} / {} GiB", format_bytes(cache_bytes), quota_gib),
                false,
            ),
            view::widget(ghost_button("打开目录", ControlSize::Small).icon(FOLDER_OPEN_ICON))
                .on_cx::<Activate>({
                let dir = app.settings.download.stream_cache_dir.clone();
                move |_, _, cx| cx.dispatch_program_all(UiMsg::OpenLocalPath(dir.clone()))
            }),
            view::widget(ghost_button("更改目录", ControlSize::Small))
                .on_cx::<Activate>(|_, _, cx| cx.dispatch_program_all(UiMsg::PickStreamCacheDir)),
            view::widget(Stack::row(0.0).with_layout(|l| l.flex_grow = Some(1.0))),
            search_box,
        ))
        .into_any()
}

fn build_filter_tabs(app: &AninekoApp) -> view::AnyView {
    let tabs = capsule_tab_bar(
        DownloadFilter::all()
            .into_iter()
            .map(|f| {
                let cnt = app.download_count(f);
                CapsuleTabItem {
                    label: format!("{} ({cnt})", f.label_zh()),
                    icon: (f == DownloadFilter::ArchivedLibrary).then_some(ARCHIVE_ICON),
                    active: app.download_filter == f,
                    on_select: Box::new(move |cx| {
                        send_action(cx, AppAction::SetDownloadFilter(f));
                    }),
                }
            })
            .collect(),
    );

    let row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    );

    if matches!(
        app.download_filter,
        DownloadFilter::ArchivedLibrary | DownloadFilter::RssSubscriptions
    ) {
        row.children((tabs,)).into_any()
    } else {
        let toggle_label = if app.cache_inspector_open {
            "收起底部检视器"
        } else {
            "展开底部检视器"
        };
        let toggle_btn = view::widget(secondary_button(toggle_label, ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::ToggleCacheInspector));
        row.children((tabs, toggle_btn)).into_any()
    }
}

fn build_archived_library_body(app: &AninekoApp) -> view::AnyView {
    let (perm_bytes, cache_bytes) = app.library_storage_usage();
    let quota_bytes = u64::from(app.settings.download.stream_cache_quota_gib) * 1024 * 1024 * 1024;
    let cache_ratio = (cache_bytes as f64 / quota_bytes.max(1) as f64).clamp(0.0, 1.0);

    let perm_ratio = if perm_bytes == 0 {
        0.0
    } else if app.free_disk_bytes > 0 {
        (perm_bytes as f64 / perm_bytes.saturating_add(app.free_disk_bytes) as f64).clamp(0.02, 1.0)
    } else {
        1.0
    };
    let cache_fill = if cache_bytes == 0 {
        0.0
    } else {
        cache_ratio.max(0.02)
    };

    let storage_card = view::widget(surface_card(None)).children((
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Xxl)
                .width(LengthSpec::Fill)
                .with_layout(|l| {
                    l.align_items = AlignSpec::End;
                    l.min_width = Some(LengthSpec::Px(0.0));
                }),
        )
        .children((
                view::widget(
                    Stack::column(0.0)
                        .gap_step(SpacingStep::Sm)
                        .with_layout(|l| {
                            l.flex_grow = Some(1.0);
                            l.flex_basis = Some(LengthSpec::Px(0.0));
                            l.align_items = AlignSpec::Stretch;
                        }),
                )
                .children((
                    view::widget(
                        Stack::row(0.0)
                            .gap_step(SpacingStep::Sm)
                            .with_layout(|l| {
                                l.justify_content = JustifySpec::SpaceBetween;
                                l.align_items = AlignSpec::Center;
                            }),
                    )
                    .children((
                        view::widget(muted_text("永久媒体库 (Windows NTFS Hardlink)")),
                        view::widget(
                            Stack::row(0.0)
                                .gap_step(SpacingStep::Xs)
                                .with_layout(|l| l.align_items = AlignSpec::Center),
                        )
                        .children((
                            view::widget(
                                ghost_button("打开", ControlSize::Small).icon(FOLDER_OPEN_ICON),
                            )
                            .on_cx::<Activate>({
                                let dir = app.settings.download.permanent_library_dir.clone();
                                move |_, _, cx| {
                                    cx.dispatch_program_all(UiMsg::OpenLocalPath(dir.clone()));
                                }
                            }),
                            view::widget(ghost_button("更改", ControlSize::Small))
                                .on_cx::<Activate>(|_, _, cx| {
                                    cx.dispatch_program_all(UiMsg::PickPermanentLibraryDir);
                                }),
                        )),
                    )),
                    view::widget(styled_text(
                        format!("{} · 同卷零冗余保做种", format_bytes(perm_bytes)),
                        TypeRole::Section,
                        TextWeight::Semibold,
                        None,
                        Some(1),
                    )),
                    view::widget(muted_text(compact_display_path(
                        &app.settings.download.permanent_library_dir,
                        44,
                    ))),
                    progress(1.0)
                        .value(perm_ratio)
                        .thickness(5.0)
                        .track(SemanticColorRole::Subtle)
                        .fill(SemanticColorRole::Success),
                )),
                view::widget(
                    Stack::column(0.0)
                        .gap_step(SpacingStep::Sm)
                        .with_layout(|l| {
                            l.flex_grow = Some(1.0);
                            l.flex_basis = Some(LengthSpec::Px(0.0));
                            l.align_items = AlignSpec::Stretch;
                        }),
                )
                .children((
                    view::widget(
                        Stack::row(0.0)
                            .gap_step(SpacingStep::Sm)
                            .with_layout(|l| {
                                l.justify_content = JustifySpec::SpaceBetween;
                                l.align_items = AlignSpec::Center;
                            }),
                    )
                    .children((
                        view::widget(muted_text(format!(
                            "边下边播临时流缓存 (LRU 配额 {} GiB)",
                            app.settings.download.stream_cache_quota_gib
                        ))),
                        view::widget(
                            Stack::row(0.0)
                                .gap_step(SpacingStep::Xs)
                                .with_layout(|l| l.align_items = AlignSpec::Center),
                        )
                        .children((
                            view::widget(
                                ghost_button("打开", ControlSize::Small).icon(FOLDER_OPEN_ICON),
                            )
                            .on_cx::<Activate>({
                                let dir = app.settings.download.stream_cache_dir.clone();
                                move |_, _, cx| {
                                    cx.dispatch_program_all(UiMsg::OpenLocalPath(dir.clone()));
                                }
                            }),
                            view::widget(ghost_button("更改", ControlSize::Small))
                                .on_cx::<Activate>(|_, _, cx| {
                                    cx.dispatch_program_all(UiMsg::PickStreamCacheDir);
                                }),
                        )),
                    )),
                    view::widget(styled_text(
                        format!(
                            "{} / {} GiB",
                            format_bytes(cache_bytes),
                            app.settings.download.stream_cache_quota_gib
                        ),
                        TypeRole::Section,
                        TextWeight::Semibold,
                        None,
                        Some(1),
                    )),
                    view::widget(muted_text(compact_display_path(
                        &app.settings.download.stream_cache_dir,
                        44,
                    ))),
                    progress(1.0)
                        .value(cache_fill)
                        .thickness(5.0)
                        .track(SemanticColorRole::Subtle)
                        .fill(SemanticColorRole::Warning),
                )),
            )),
        ));

    let list_header = section_header(
        "已归档媒体库与本地缓存索引",
        "Jellyfin / Plex 规范命名，点击播放直达统一观看页",
        view::widget(muted_text(format!(
            "共 {} 个本地媒体文件",
            app.catalog.library.len()
        ))),
    );

    let rows = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        if app.catalog.library.is_empty() {
            col.add(
                empty_state("暂无已归档或缓存的本地媒体文件")
                    .icon(ARCHIVE_ICON)
                    .into_any(),
            );
            return;
        }
        for entry in &app.catalog.library {
            let sid = entry.subject_id;
            let entry_title = entry.subject_title.clone();
            let entry_ep = entry.episode.unwrap_or(1.0);
            let entry_path = entry.file_path.clone();
            let ep_label = entry.episode.map_or_else(
                || "合集".into(),
                |e| format!("S{:02}E{}", entry.season, format_ep(e)),
            );
            let mode_badge = if entry.is_hardlinked {
                quiet_badge(
                    "NTFS 硬链接",
                    SemanticColorRole::Surface,
                    SemanticColorRole::Success,
                )
            } else if entry.intent == StorageIntent::StreamCache {
                warning_pill_badge("流缓存 (LRU)")
            } else {
                quiet_badge(
                    "本地文件",
                    SemanticColorRole::Surface,
                    SemanticColorRole::Muted,
                )
            };

            let row = view::widget(subtle_row(SpacingStep::Lg, SpacingStep::Md, SpacingStep::Sm))
                .children((
                view::widget(
                    Stack::column(0.0)
                        .gap_step(SpacingStep::Xxs)
                        .with_layout(|l| {
                            l.flex_grow = Some(1.0);
                            l.min_width = Some(LengthSpec::Px(0.0));
                            l.align_items = AlignSpec::Stretch;
                        }),
                )
                .children((
                    view::widget(
                        Stack::row(0.0)
                            .gap_step(SpacingStep::Sm)
                            .with_layout(|l| l.align_items = AlignSpec::Center),
                    )
                    .children((
                        view::widget(styled_text(
                            format!("{} · {ep_label}", entry.subject_title),
                            TypeRole::Body,
                            TextWeight::Semibold,
                            None,
                            Some(1),
                        )),
                        view::widget(muted_text(
                            entry.fansub_group.as_deref().unwrap_or("未标注字幕组"),
                        )),
                    )),
                    view::widget(muted_text(&entry.file_path)),
                )),
                mode_badge,
                view::widget(meta_text(
                    format_bytes(entry.size_bytes),
                    SemanticColorRole::Muted,
                )),
                view::widget(secondary_button("播放", ControlSize::Small).icon(PLAY_ICON))
                    .on_cx::<Activate>(move |_, _, cx| {
                        if let Some(subject_id) = sid {
                            send_action(
                                cx,
                                AppAction::PlayEpisode {
                                    subject_id,
                                    episode_id: None,
                                    source_id: None,
                                },
                            );
                        } else {
                            send_action(
                                cx,
                                AppAction::PlayLocalFile {
                                    subject_id: None,
                                    title: entry_title.clone(),
                                    episode_number: entry_ep,
                                    path: entry_path.clone(),
                                },
                            );
                        }
                    }),
                view::widget({
                    let mut btn = IconButton::new(FOLDER_OPEN_ICON, "打开所在目录")
                        .kind(ButtonKind::Ghost)
                        .size(ControlSize::Small)
                        .with_tooltip("在资源管理器中定位文件");
                    btn.icon_size = Some(15.0);
                    btn
                })
                .on_cx::<Activate>({
                    let path = entry.file_path.clone();
                    move |_, _, cx| {
                        cx.dispatch_program_all(UiMsg::OpenLocalPath(path.clone()));
                    }
                }),
                view::widget({
                    let mut btn = IconButton::new(TRASH_ICON, "删除归档文件")
                        .kind(ButtonKind::Ghost)
                        .size(ControlSize::Small)
                        .with_tooltip("移除列表或删除本地文件");
                    btn.icon_size = Some(15.0);
                    btn.style.foreground = Some(SemanticColorRole::Danger);
                    btn
                })
                .on_cx::<Activate>({
                    let path = entry.file_path.clone();
                    move |_, _, cx| {
                        send_action(cx, AppAction::OpenDeleteLibraryEntryDialog(path.clone()));
                    }
                }),
            ));
            col.add(row);
        }
    });

    let list_card = view::widget(surface_card(SpacingStep::Md)).children((list_header, rows));

    let body = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_bottom = Some(LengthSpec::Px(12.0));
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((storage_card, list_card));

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("已归档媒体库");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }
    view::widget(scroll).children((body,)).into_any()
}

fn table_row_style(is_header: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    if is_header {
        style.background = Some(SemanticColorRole::Subtle);
    }
    style.border = Some(SemanticColorRole::BorderSoft);
    let l = Arc::make_mut(&mut style.layout);
    l.position = PositionSpec::Relative;
    l.display = Some(DisplaySpec::Flex);
    l.direction = Some(FlexDirection::Row);
    l.align_items = AlignSpec::Center;
    l.width = Some(LengthSpec::Fill);
    l.min_width = Some(LengthSpec::Px(0.0));
    l.padding_left = Some(LengthSpec::Px(14.0));
    l.padding_right = Some(LengthSpec::Px(14.0));
    l.padding_top = Some(LengthSpec::Px(if is_header { 8.0 } else { 9.0 }));
    l.padding_bottom = Some(LengthSpec::Px(if is_header { 8.0 } else { 9.0 }));
    l.gap = Some(LengthSpec::Px(8.0));
    l.border_width = Some(HAIRLINE);
    l.border_sides.top_width = Some(0.0);
    l.border_sides.left_width = Some(0.0);
    l.border_sides.right_width = Some(0.0);
    l.theme.border_bottom_width = Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
    style
}

fn build_rss_subscriptions_body(app: &AninekoApp) -> view::AnyView {
    let poll_pills = capsule_tab_bar(
        [15_u32, 30, 60]
            .into_iter()
            .map(|mins| CapsuleTabItem {
                label: format!("{mins} 分钟"),
                icon: None,
                active: app.rss_store.poll_interval_mins == mins,
                on_select: Box::new(move |cx| {
                    send_action(cx, AppAction::SetRssPollIntervalMins(mins));
                }),
            })
            .collect(),
    );
    let win_toast_sig = signal(app.rss_store.windows_notifications_enabled);

    let header_bar = view::widget(surface_card(SpacingStep::Md))
        .children((view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Md)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.justify_content = JustifySpec::SpaceBetween;
                }),
        )
        .children((
            view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingStep::Md)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                    }),
            )
            .children((
                view::widget(styled_text(
                    "定时轮询间隔",
                    TypeRole::Meta,
                    TextWeight::Semibold,
                    None,
                    None,
                )),
                poll_pills,
                view::widget(muted_text("Windows 原生通知")),
                switch("")
                    .model(win_toast_sig)
                    .on_cx::<ToggleChanged>(|_, ev, cx| {
                        send_action(cx, AppAction::SetRssWindowsNotifications(ev.checked))
                    }),
            )),
            view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingRole::Buttons)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                        l.flex_shrink = Some(0.0);
                    }),
            )
            .children((
                view::widget(
                    secondary_button(
                        if app.rss_poll_busy {
                            "正在检查…"
                        } else {
                            "立即检查更新"
                        },
                        ControlSize::Small,
                    )
                    .icon(REFRESH_ICON),
                )
                .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::TriggerRssCheckNow)),
                view::widget(primary_button("新建 RSS 规则", ControlSize::Small).icon(PLUS_ICON))
                    .on_cx::<Activate>(|_, _, cx| {
                        send_action(cx, AppAction::OpenRssRuleDialog(None));
                    }),
            )),
        )),));

    let rules_panel = if app.rss_store.rules.is_empty() {
        empty_state("暂无 RSS 自动追新规则")
            .message("可在番剧观看页点击「自动追新」一键订阅，或点击右上角「新建 RSS 规则」添加全局或单番订阅。")
            .icon(REFRESH_ICON)
            .into_any()
    } else {
        let rows: Vec<view::AnyView> = app
            .rss_store
            .rules
            .iter()
            .map(|rule| {
                let id_toggle = rule.id.clone();
                let id_edit = rule.id.clone();
                let id_delete = rule.id.clone();
                let en_sig = signal(rule.enabled);
                let kind_badge = match &rule.kind {
                    RssRuleKind::SingleAnime { min_episode, .. } => accent_pill_badge(
                        format!("追新 ≥ 第 {} 话", format_ep(*min_episode)),
                        false,
                    ),
                    RssRuleKind::GlobalFeed => quiet_badge(
                        "全局 RSS",
                        SemanticColorRole::Subtle,
                        SemanticColorRole::Muted,
                    ),
                };
                let action_badge = quiet_badge(
                    rule.action.label_zh(),
                    SemanticColorRole::Subtle,
                    SemanticColorRole::Muted,
                );
                let mut detail_parts = Vec::new();
                match &rule.rss_url {
                    Some(u) if !u.trim().is_empty() => {
                        detail_parts.push(compact_display_path(u, 48))
                    }
                    _ => detail_parts.push("复用已启用 BT 聚合源".to_owned()),
                }
                if let Some(f) = &rule.preferred_fansub
                    && !f.trim().is_empty()
                {
                    detail_parts.push(format!("字幕组: {f}"));
                }
                if let Some(r) = &rule.preferred_resolution
                    && !r.trim().is_empty()
                {
                    detail_parts.push(r.clone());
                }
                if !rule.include_regex.trim().is_empty() {
                    detail_parts.push(format!("包含 /{}/", rule.include_regex.trim()));
                }
                if !rule.exclude_regex.trim().is_empty() {
                    detail_parts.push(format!("排除 /{}/", rule.exclude_regex.trim()));
                }

                let info_col = view::widget(
                    Stack::column(0.0)
                        .gap_step(SpacingStep::Xs)
                        .with_layout(|l| {
                            l.flex_grow = Some(1.0);
                            l.min_width = Some(LengthSpec::Px(0.0));
                        }),
                )
                .children((
                    view::widget(
                        Stack::row(0.0)
                            .gap_step(SpacingStep::Sm)
                            .with_layout(|l| {
                                l.align_items = AlignSpec::Center;
                            }),
                    )
                    .children((
                        view::widget(styled_text(
                            rule.name.clone(),
                            TypeRole::CardTitle,
                            TextWeight::Semibold,
                            None,
                            Some(1),
                        )),
                        kind_badge,
                        action_badge,
                    )),
                    view::widget(muted_text(detail_parts.join(" · "))),
                ));

                let controls = view::widget(
                    Stack::row(0.0)
                        .gap_step(SpacingStep::Sm)
                        .with_layout(|l| {
                            l.align_items = AlignSpec::Center;
                            l.flex_shrink = Some(0.0);
                        }),
                )
                .children((
                    view::widget(secondary_button("编辑", ControlSize::Small)).on_cx::<Activate>(
                        move |_, _, cx| {
                            send_action(cx, AppAction::OpenRssRuleDialog(Some(id_edit.clone())));
                        },
                    ),
                    view::widget(ghost_button("删除", ControlSize::Small).icon(TRASH_ICON))
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(cx, AppAction::DeleteRssRule(id_delete.clone()));
                        }),
                    switch("")
                        .model(en_sig)
                        .on_cx::<ToggleChanged>(move |_, _, cx| {
                            send_action(cx, AppAction::ToggleRssRuleEnabled(id_toggle.clone()));
                        }),
                ));

                view::widget(subtle_row(SpacingStep::Md, SpacingStep::Md, SpacingStep::Sm))
                    .children((info_col, controls))
                    .into_any()
            })
            .collect();

        view::widget(surface_card(SpacingStep::Sm))
            .children(rows)
            .into_any()
    };

    let hits_panel = if app.rss_store.seen_episodes.is_empty() {
        None
    } else {
        let hit_rows: Vec<view::AnyView> = app
            .rss_store
            .seen_episodes
            .iter()
            .take(20)
            .map(|seen| {
                let meta = format!(
                    "v{} · 评分 {} · {}",
                    seen.revision,
                    seen.score,
                    if seen.download_id.is_some() {
                        "已入库下载"
                    } else {
                        "已记录命中"
                    }
                );
                view::widget(subtle_row(SpacingStep::Sm, SpacingStep::Md, SpacingStep::Sm))
                    .children((
                        view::widget(
                            Stack::column(0.0)
                                .gap_step(SpacingStep::Xxs)
                                .with_layout(|l| {
                                    l.flex_grow = Some(1.0);
                                    l.min_width = Some(LengthSpec::Px(0.0));
                                }),
                        )
                        .children((
                            view::widget(styled_text(
                                seen.title.clone(),
                                TypeRole::Body,
                                TextWeight::Medium,
                                None,
                                Some(1),
                            )),
                            view::widget(muted_text(meta)),
                        )),
                        accent_pill_badge(seen.episode_key.clone(), false),
                    ))
                    .into_any()
            })
            .collect();

        Some(
            view::widget(surface_card(SpacingStep::Sm))
                .with(|col| {
                    col.add(view::widget(styled_text(
                        format!(
                            "最近命中与洗版记录（共 {} 条）",
                            app.rss_store.seen_episodes.len()
                        ),
                        TypeRole::CardTitle,
                        TextWeight::Semibold,
                        None,
                        Some(1),
                    )));
                    for row in hit_rows {
                        col.add(row);
                    }
                })
                .into_any(),
        )
    };

    let mut content_col = vec![header_bar.into_any(), rules_panel];
    if let Some(hp) = hits_panel {
        content_col.push(hp);
    }

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("RSS 追新规则");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.flex_grow = Some(1.0);
        l.flex_shrink = Some(1.0);
        l.min_height = Some(LengthSpec::Px(0.0));
    }
    view::widget(scroll)
        .children(
            (view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Md)
                    .width(LengthSpec::Fill),
            )
            .children(content_col),),
        )
        .into_any()
}

fn build_task_table(app: &AninekoApp) -> view::AnyView {
    let tasks = app.filtered_downloads();
    let selected_id = app.selected_download_id.as_ref();

    let header_row = view::widget(TableRow::new().style(table_row_style(true))).children((
        table_header_cell("任务名称 / 字幕组 / 存储域", None),
        table_header_cell("协议", Some(44.0)),
        table_header_cell("状态", Some(58.0)),
        table_header_cell("进度", Some(46.0)),
        table_header_cell("大小", Some(76.0)),
        table_header_cell("下载速率", Some(74.0)),
        table_header_cell("上传速率", Some(70.0)),
        table_header_cell("Peers", Some(50.0)),
        table_header_cell("ETA", Some(62.0)),
        table_header_cell("操作", Some(164.0)),
    ));

    let mut table_widget = Table::new().label("缓存任务列表");
    {
        let l = Arc::make_mut(&mut table_widget.style.layout);
        l.display = Some(DisplaySpec::Flex);
        l.direction = Some(FlexDirection::Column);
        l.align_items = AlignSpec::Stretch;
        l.width = Some(LengthSpec::Fill);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.flex_shrink = Some(0.0);
    }

    let table = view::widget(table_widget).with(|tbl| {
        tbl.add(header_row);
        if tasks.is_empty() {
            let empty_row = view::widget(
                Stack::row(0.0)
                    .padding_step(SpacingStep::Xl, SpacingStep::Xl)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.justify_content = JustifySpec::Center;
                        l.align_items = AlignSpec::Center;
                    }),
            )
            .children((view::widget(muted_text(
                "当前暂无缓存任务 · 可在「找番 / 观看页数据源」点击缓存，或点击「新建任务」粘贴磁力链 / HTTP / HLS 地址",
            )),));
            tbl.add(empty_row);
            return;
        }
        for task in tasks {
            let tid = task.id.clone();
            let selected = selected_id == Some(&task.id);
            let intent_tag = match task.intent {
                StorageIntent::StreamCache => " [流缓存]",
                StorageIntent::PermanentLibrary => " [永久库]",
            };
            let name_display = format!("{}{intent_tag}", task.name);
            let pct = format!("{:.0}%", task.progress * 100.0);
            let peers = format!("{}/{}", task.connected_peers, task.connected_seeds);

            let local_video_path = resolve_task_local_video_path(task);
            let open_target = local_video_path
                .clone()
                .unwrap_or_else(|| task.save_dir.clone());

            let row_hit = overlay_hit_button(format!("选择任务 {}", task.name), None, |s| {
                s.interaction.hovered.background = Some(if selected {
                    SemanticColorRole::SelectedHover
                } else {
                    SemanticColorRole::Hover
                });
                s.interaction.pressed.background = Some(if selected {
                    SemanticColorRole::SelectedPressed
                } else {
                    SemanticColorRole::Active
                });
            });

            let name_col = view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Xxs)
                    .with_layout(|l| {
                        l.flex_grow = Some(1.0);
                        l.flex_basis = Some(LengthSpec::Px(0.0));
                        l.min_width = Some(LengthSpec::Px(180.0));
                        l.align_items = AlignSpec::Stretch;
                        l.pointer_events = Some(PointerEventsSpec::None);
                    }),
            )
            .with(|col| {
                col.add(view::widget(styled_text(
                    name_display,
                    TypeRole::Body,
                    if selected {
                        TextWeight::Semibold
                    } else {
                        TextWeight::Regular
                    },
                    None,
                    Some(1),
                )));
                if task.state == DownloadState::Error
                    && let Some(err) = task.error_message.as_deref()
                {
                    col.add(view::widget(meta_text(err, SemanticColorRole::Danger)));
                }
            });

            let state_color = match task.state {
                DownloadState::Error => Some(SemanticColorRole::Danger),
                DownloadState::Downloading | DownloadState::ResolvingMetadata => {
                    Some(SemanticColorRole::Accent)
                }
                DownloadState::Completed | DownloadState::Seeding => {
                    Some(SemanticColorRole::Success)
                }
                _ => None,
            };

            let mut play_btn = secondary_button("播放", ControlSize::Small).icon(PLAY_ICON);
            if task.subject_id.is_none()
                && local_video_path.is_none()
                && task.state == DownloadState::Error
            {
                play_btn.disabled = true;
            }

            let is_error = task.state == DownloadState::Error;
            let is_paused = task.state == DownloadState::Paused;
            let is_completed = task.state == DownloadState::Completed;
            let mut toggle_btn = IconButton::new(
                if is_error {
                    REFRESH_ICON
                } else if is_paused || is_completed {
                    PLAY_ICON
                } else {
                    PAUSE_ICON
                },
                if is_error {
                    "重试任务"
                } else if is_paused {
                    "恢复任务"
                } else {
                    "暂停任务"
                },
            )
            .kind(ButtonKind::Ghost)
            .size(ControlSize::Small)
            .with_tooltip(if is_error {
                "重试"
            } else if is_paused {
                "恢复"
            } else if is_completed {
                "已完成"
            } else {
                "暂停"
            });
            toggle_btn.icon_size = Some(15.0);
            if is_completed {
                toggle_btn.disabled = true;
            }

            let mut open_dir_btn = IconButton::new(FOLDER_OPEN_ICON, "打开所在目录")
                .kind(ButtonKind::Ghost)
                .size(ControlSize::Small)
                .with_tooltip("打开所在文件夹");
            open_dir_btn.icon_size = Some(15.0);

            let mut delete_btn = IconButton::new(TRASH_ICON, "删除任务")
                .kind(ButtonKind::Ghost)
                .size(ControlSize::Small)
                .with_tooltip("移除或删除任务");
            delete_btn.icon_size = Some(15.0);
            delete_btn.style.foreground = Some(SemanticColorRole::Danger);

            let actions_wrap = view::widget(
                Stack::row(4.0)
                    .width(LengthSpec::Px(164.0))
                    .with_layout(|l| {
                        l.flex_shrink = Some(0.0);
                        l.align_items = AlignSpec::Center;
                    }),
            )
            .children((
                view::widget(play_btn).on_cx::<Activate>({
                    let tid = tid.clone();
                    move |_, _, cx| send_action(cx, AppAction::PlayDownloadTask(tid.clone()))
                }),
                view::widget(toggle_btn).on_cx::<Activate>({
                    let tid = tid.clone();
                    move |_, _, cx| {
                        if is_error || is_paused {
                            send_action(cx, AppAction::ResumeDownload(tid.clone()));
                        } else {
                            send_action(cx, AppAction::PauseDownload(tid.clone()));
                        }
                    }
                }),
                view::widget(open_dir_btn).on_cx::<Activate>(move |_, _, cx| {
                    cx.dispatch_program_all(UiMsg::OpenLocalPath(open_target.clone()));
                }),
                view::widget(delete_btn).on_cx::<Activate>({
                    let tid = tid.clone();
                    move |_, _, cx| {
                        send_action(cx, AppAction::OpenDeleteDownloadDialog(tid.clone()));
                    }
                }),
            ));

            let row = view::widget(
                TableRow::new()
                    .selected(selected)
                    .style(table_row_style(false)),
            )
            .children((
                view::widget(row_hit).on_cx::<Activate>({
                    let tid = tid.clone();
                    move |_, _, cx| send_action(cx, AppAction::SelectDownload(tid.clone()))
                }),
                name_col,
                table_passive_cell(backend_short_label(task.backend), 44.0, None),
                table_passive_cell(task.state.label_zh(), 58.0, state_color),
                table_passive_cell(pct, 46.0, None),
                table_passive_cell(format_bytes(task.total_bytes), 76.0, None),
                table_passive_cell(format_speed(task.download_bps), 74.0, None),
                table_passive_cell(format_speed(task.upload_bps), 70.0, None),
                table_passive_cell(peers, 50.0, None),
                table_passive_cell(format_eta(task.eta_secs), 62.0, None),
                actions_wrap,
            ));
            tbl.add(row);
        }
    });

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("缓存任务列表");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }

    // Clean elevated framed Surface card absorbing all remaining vertical height above the inspector.
    let mut table_card = framed_surface_card(None).padding(0.0);
    {
        let l = Arc::make_mut(&mut table_card.style.layout);
        l.height = Some(LengthSpec::Fill);
        l.flex_grow = Some(1.0);
        l.flex_shrink = Some(1.0);
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
        l.min_height = Some(LengthSpec::Px(0.0));
    }
    view::widget(table_card)
        .children((view::widget(scroll).children((table,)),))
        .into_any()
}

fn table_header_cell(label: &str, width_px: Option<f32>) -> view::El<TableCell> {
    let mut cell = TableCell::new(label).column_header(true);
    cell.style.foreground = Some(SemanticColorRole::Muted);
    let l = Arc::make_mut(&mut cell.style.layout);
    if let Some(w) = width_px {
        l.width = Some(LengthSpec::Px(w));
        l.flex_shrink = Some(0.0);
    } else {
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(180.0));
    }
    view::widget(cell)
}

fn table_passive_cell(
    value: impl Into<String>,
    width_px: f32,
    color: Option<SemanticColorRole>,
) -> view::AnyView {
    let mut txt = styled_text(value, TypeRole::Meta, TextWeight::Medium, color, Some(1));
    {
        let l = Arc::make_mut(&mut txt.style.layout);
        l.white_space = WhiteSpaceSpec::Nowrap;
        l.pointer_events = Some(PointerEventsSpec::None);
    }
    view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(width_px))
            .with_layout(|l| {
                l.flex_shrink = Some(0.0);
                l.align_items = AlignSpec::Center;
                l.overflow_x = OverflowSpec::Hidden;
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    )
    .children((view::widget(txt),))
    .into_any()
}

fn build_inspector(app: &AninekoApp) -> view::AnyView {
    let task = app.selected_download();
    let title_str = task.map_or("未选择任务", |t| t.name.as_str());

    let insp_tabs = capsule_tab_bar(
        DownloadInspectorTab::all()
            .into_iter()
            .map(|tab| {
                let icon = match tab {
                    DownloadInspectorTab::Overview => CHART_LINE_ICON,
                    DownloadInspectorTab::Files => FILES_ICON,
                    DownloadInspectorTab::Peers => USERS_ICON,
                    DownloadInspectorTab::Archive => LINK_ICON,
                };
                CapsuleTabItem {
                    label: tab.label_zh().to_owned(),
                    icon: Some(icon),
                    active: app.download_inspector_tab == tab,
                    on_select: Box::new(move |cx| {
                        send_action(cx, AppAction::SelectDownloadInspectorTab(tab));
                    }),
                }
            })
            .collect(),
    );

    let quick_actions: view::AnyView = if let Some(t) = task {
        let tid = t.id.clone();
        let is_paused = t.state == DownloadState::Paused;
        let is_error = t.state == DownloadState::Error;
        let is_completed = t.state == DownloadState::Completed;
        let open_target = resolve_task_local_video_path(t).unwrap_or_else(|| t.save_dir.clone());
        let mut toggle_btn = secondary_button(
            if is_error {
                "重试"
            } else if is_paused {
                "恢复"
            } else {
                "暂停"
            },
            ControlSize::Small,
        );
        Arc::make_mut(&mut toggle_btn.style.layout).white_space = WhiteSpaceSpec::Nowrap;
        if is_completed {
            toggle_btn.disabled = true;
        }

        let mut watch_btn = ghost_button("立即观看", ControlSize::Small);
        Arc::make_mut(&mut watch_btn.style.layout).white_space = WhiteSpaceSpec::Nowrap;

        let mut open_dir_btn = IconButton::new(FOLDER_OPEN_ICON, "打开所在目录")
            .kind(ButtonKind::Ghost)
            .size(ControlSize::Small)
            .with_tooltip("打开所在文件夹");
        open_dir_btn.icon_size = Some(15.0);

        let mut del_btn = IconButton::new(TRASH_ICON, "删除任务")
            .kind(ButtonKind::Ghost)
            .size(ControlSize::Small)
            .with_tooltip("移除或删除任务");
        del_btn.icon_size = Some(15.0);
        del_btn.style.foreground = Some(SemanticColorRole::Danger);

        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Sm)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.flex_shrink = Some(0.0);
                }),
        )
        .children((
            view::widget(toggle_btn).on_cx::<Activate>({
                let tid = tid.clone();
                move |_, _, cx| {
                    if is_paused || is_error {
                        send_action(cx, AppAction::ResumeDownload(tid.clone()));
                    } else {
                        send_action(cx, AppAction::PauseDownload(tid.clone()));
                    }
                }
            }),
            view::widget(watch_btn).on_cx::<Activate>({
                let tid = tid.clone();
                move |_, _, cx| send_action(cx, AppAction::PlayDownloadTask(tid.clone()))
            }),
            view::widget(open_dir_btn).on_cx::<Activate>(move |_, _, cx| {
                cx.dispatch_program_all(UiMsg::OpenLocalPath(open_target.clone()));
            }),
            view::widget(del_btn).on_cx::<Activate>(move |_, _, cx| {
                send_action(cx, AppAction::OpenDeleteDownloadDialog(tid.clone()));
            }),
        ))
        .into_any()
    } else {
        view::widget(Stack::row(0.0)).into_any()
    };

    let mut title_txt = styled_text(
        title_str,
        TypeRole::Body,
        TextWeight::Semibold,
        None,
        Some(1),
    );
    {
        let l = Arc::make_mut(&mut title_txt.style.layout);
        l.flex_grow = Some(1.0);
        l.flex_shrink = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(60.0));
        l.overflow_x = OverflowSpec::Hidden;
        l.white_space = WhiteSpaceSpec::Nowrap;
    }

    let header = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .padding_step(SpacingStep::Md, SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.theme.border_bottom_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Md)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.flex_grow = Some(1.0);
                    l.flex_shrink = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                    l.overflow_x = OverflowSpec::Hidden;
                }),
        )
        .children((view::widget(title_txt), quick_actions)),
        insp_tabs,
    ));

    let body: view::AnyView = if let Some(t) = task {
        match app.download_inspector_tab {
            DownloadInspectorTab::Overview => {
                build_inspector_overview(t, app.settings.download.stream_cache_quota_gib)
            }
            DownloadInspectorTab::Files => build_inspector_files(t),
            DownloadInspectorTab::Peers => build_inspector_peers(t),
            DownloadInspectorTab::Archive => {
                build_inspector_archive(t, app.sequential_download_enabled)
            }
        }
    } else {
        view::widget(muted_text("请在上方任务表中选择一个下载任务")).into_any()
    };

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("检视器内容");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }

    let padded = view::widget(
        Stack::column(0.0)
            .padding_step(SpacingStep::Lg, SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.flex_shrink = Some(0.0);
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((body,));

    let mut insp_card = framed_surface_card(None)
        .padding(0.0)
        .height(INSPECTOR_HEIGHT);
    {
        let l = Arc::make_mut(&mut insp_card.style.layout);
        l.flex_grow = Some(0.0);
        l.flex_shrink = Some(0.0);
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
        l.min_height = Some(LengthSpec::Px(INSPECTOR_HEIGHT));
    }
    view::widget(insp_card)
        .children((header, view::widget(scroll).children((padded,))))
        .into_any()
}

fn build_inspector_overview(task: &DownloadTaskSnapshot, quota_gib: u32) -> view::AnyView {
    let labels: Vec<String> = if task.speed_history.is_empty() {
        vec!["0s".into(), "2s".into(), "4s".into(), "6s".into()]
    } else {
        task.speed_history
            .iter()
            .enumerate()
            .map(|(i, _)| format!("{}s", i * 2))
            .collect()
    };
    let dl_series: Vec<f64> = if task.speed_history.is_empty() {
        vec![0.0, 0.0, 0.0, 0.0]
    } else {
        task.speed_history
            .iter()
            .map(|s| s.download_bps as f64 / 1_000_000.0)
            .collect()
    };
    let ul_series: Vec<f64> = if task.speed_history.is_empty() {
        vec![0.0, 0.0, 0.0, 0.0]
    } else {
        task.speed_history
            .iter()
            .map(|s| s.upload_bps as f64 / 1_000_000.0)
            .collect()
    };

    let option = ChartOption::new()
        .animation(Animation::disabled())
        .color([
            ChartColor::Role(SemanticColorRole::Accent),
            ChartColor::Role(SemanticColorRole::Success),
        ])
        .legend(Legend::default())
        .x_axis(Axis::category(labels))
        .y_axis(Axis::value())
        .series(
            LineSeries::new("下载 MB/s", dl_series)
                .smooth(true)
                .color(ChartColor::Role(SemanticColorRole::Accent)),
        )
        .series(
            LineSeries::new("上传 MB/s", ul_series)
                .smooth(true)
                .color(ChartColor::Role(SemanticColorRole::Success)),
        );

    let mut chart = Chart::new(option).label("实时传输速率曲线");
    {
        let l = Arc::make_mut(&mut chart.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Px(168.0));
    }

    let chart_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.flex_grow = Some(5.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((
        view::widget(styled_text(
            "实时传输速率曲线",
            TypeRole::Meta,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        view::widget(chart),
    ));

    let mut piece_view = GpuTextureView::new(PIECE_MAP_SLOT);
    {
        let l = Arc::make_mut(&mut piece_view.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Px(128.0));
        piece_view.corner_radius = 10.0;
    }

    let piece_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.flex_grow = Some(4.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Sm)
                .with_layout(|l| {
                    l.justify_content = JustifySpec::SpaceBetween;
                    l.align_items = AlignSpec::Center;
                }),
        )
        .children((
            view::widget(styled_text(
                "BT 分片位图 (Piece Map)",
                TypeRole::Meta,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            view::widget(muted_text(format!(
                "{} × {}",
                task.total_pieces,
                format_bytes(u64::from(task.piece_length))
            ))),
        )),
        view::widget(piece_view),
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Xs)
                .with_layout(|l| l.align_items = AlignSpec::Center),
        )
        .children((
            quiet_badge(
                "已完成",
                SemanticColorRole::Subtle,
                SemanticColorRole::Success,
            ),
            accent_pill_badge("顺序窗", false),
            warning_pill_badge("校验中"),
            quiet_badge(
                "待获取",
                SemanticColorRole::Subtle,
                SemanticColorRole::Muted,
            ),
        )),
    ));

    let intent_str = match task.intent {
        StorageIntent::StreamCache => format!("流缓存 (LRU {quota_gib} GiB)"),
        StorageIntent::PermanentLibrary => "永久媒体库 (Hardlink)".to_owned(),
    };
    let hash_short = task
        .info_hash
        .as_deref()
        .map_or("HTTP/HLS 无 InfoHash", |h| &h[..h.len().min(16)]);
    let save_dir_display = compact_display_path(&task.save_dir, 22);

    let prop_grid = view::widget(
        PropertyGrid::new([PropertySection::new(
            "task",
            "任务属性",
            [
                PropertyRow::new("engine", "引擎"),
                PropertyRow::new("intent", "存储域"),
                PropertyRow::new("hash", "InfoHash"),
                PropertyRow::new("ratio", "分享率"),
                PropertyRow::new("save", "保存目录"),
            ],
        )])
        .label_width(66.0),
    )
    .children((
        view::widget(body_text(backend_short_label(task.backend))).key("engine"),
        view::widget(body_text(intent_str)).key("intent"),
        view::widget(body_text(hash_short)).key("hash"),
        view::widget(body_text(format!("{:.2}", task.ratio))).key("ratio"),
        view::widget(body_text(save_dir_display)).key("save"),
    ));

    let prop_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| {
                l.flex_grow = Some(3.4);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((prop_grid,));

    let grid = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xl)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((chart_col, piece_col, prop_col));

    if let Some(err) = task.error_message.as_deref() {
        let tid = task.id.clone();
        let retry_btn =
            view::widget(secondary_button("重试任务", ControlSize::Small).icon(REFRESH_ICON))
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, AppAction::ResumeDownload(tid.clone()));
                });
        let banner = callout(
            ALERT_CIRCLE_ICON,
            StatusTone::Danger,
            format!("任务异常：{err}"),
        )
        .trailing(retry_btn);

        return view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Md)
                .width(LengthSpec::Fill)
                .with_layout(|l| l.align_items = AlignSpec::Stretch),
        )
        .children((banner, grid))
        .into_any();
    }

    grid.into_any()
}

fn build_inspector_files(task: &DownloadTaskSnapshot) -> view::AnyView {
    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for file in &task.files {
            let row = view::widget(subtle_row(SpacingStep::Md, SpacingStep::Md, SpacingStep::Sm))
                .children((
                    view::widget(
                        Stack::column(0.0)
                            .gap_step(SpacingStep::Xxs)
                            .with_layout(|l| {
                                l.flex_grow = Some(1.0);
                                l.min_width = Some(LengthSpec::Px(0.0));
                            }),
                    )
                    .children((view::widget(styled_text(
                        &file.relative_path,
                        TypeRole::Body,
                        TextWeight::Regular,
                        None,
                        Some(1),
                    )),)),
                    view::widget(muted_text(format_bytes(file.size_bytes))),
                    view::widget(meta_text(
                        format!("{:.0}%", file.progress() * 100.0),
                        SemanticColorRole::Accent,
                    )),
                    quiet_badge(
                        file_priority_label(file.priority),
                        SemanticColorRole::Surface,
                        SemanticColorRole::Text,
                    ),
                ));
            col.add(row);
        }
    })
    .into_any()
}

fn build_inspector_peers(task: &DownloadTaskSnapshot) -> view::AnyView {
    let trackers_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.flex_grow = Some(5.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .with(|col| {
        col.add(view::widget(styled_text(
            "Trackers 状态",
            TypeRole::Meta,
            TextWeight::Semibold,
            None,
            Some(1),
        )));
        for tr in &task.trackers {
            col.add(
                view::widget(subtle_row(SpacingStep::Md, SpacingStep::Md, SpacingStep::Sm))
                    .children((
                        view::widget(styled_text(
                            &tr.url,
                            TypeRole::Meta,
                            TextWeight::Regular,
                            None,
                            Some(1),
                        )),
                        quiet_badge(
                            &tr.status,
                            SemanticColorRole::Surface,
                            SemanticColorRole::Success,
                        ),
                        view::widget(muted_text(format!("{} peers", tr.peers))),
                    )),
            );
        }
        if task.trackers.is_empty() {
            col.add(view::widget(muted_text("无 Tracker（直连 / DHT 模式）")));
        }
    });

    let peers_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.flex_grow = Some(7.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .with(|col| {
        col.add(view::widget(styled_text(
            "已连接 Peers",
            TypeRole::Meta,
            TextWeight::Semibold,
            None,
            Some(1),
        )));
        for peer in &task.peers {
            col.add(
                view::widget(subtle_row(SpacingStep::Md, SpacingStep::Md, SpacingStep::Sm))
                    .children((
                        view::widget(body_text(&peer.addr)),
                        view::widget(muted_text(&peer.client)),
                        view::widget(meta_text(
                            format!("↓ {}", format_speed(peer.download_bps)),
                            SemanticColorRole::Accent,
                        )),
                        view::widget(meta_text(
                            format!("↑ {}", format_speed(peer.upload_bps)),
                            SemanticColorRole::Success,
                        )),
                    )),
            );
        }
        if task.peers.is_empty() {
            col.add(view::widget(muted_text("当前无活跃 Peer 连接")));
        }
    });

    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xl)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Start),
    )
    .children((trackers_col, peers_col))
    .into_any()
}

fn build_inspector_archive(task: &DownloadTaskSnapshot, sequential_enabled: bool) -> view::AnyView {
    let tid = task.id.clone();
    let link_target = task
        .hardlink_target
        .as_deref()
        .unwrap_or(r"<永久媒体库>\<番剧名>\Season 01\<规范文件名>.mkv");
    let seq_sig = signal(sequential_enabled);

    let left = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .with_layout(|l| {
                l.flex_grow = Some(7.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Start;
            }),
    )
    .children((
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Md)
                .with_layout(|l| l.align_items = AlignSpec::Center),
        )
        .children((
            view::widget(styled_text(
                "Windows NTFS 硬链接归档预览",
                TypeRole::Body,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            quiet_badge(
                "CreateHardLinkW 同卷零冗余",
                SemanticColorRole::Subtle,
                SemanticColorRole::Success,
            ),
        )),
        view::widget(muted_text(format!("做种原路径：{}", task.save_dir))),
        view::widget(meta_text(
            format!("媒体库映射：{link_target}"),
            SemanticColorRole::Accent,
        )),
        view::widget(primary_button("转为永久媒体库保留", ControlSize::Small)).on_cx::<Activate>(
            move |_, _, cx| {
                send_action(cx, AppAction::PromoteDownloadToPermanent(tid.clone()));
            },
        ),
    ));

    let right = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .with_layout(|l| {
                l.flex_grow = Some(5.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((
        view::widget(styled_text(
            "librqbit 顺序滑窗与做种策略",
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        switch("顺序下载模式（边下边播优先头尾分片）")
            .model(seq_sig)
            .on_cx::<ToggleChanged>(|_, ev, cx| {
                send_action(cx, AppAction::SetSequentialDownload(ev.checked));
            }),
        hairline_divider(),
        view::widget(muted_text(
            "完成后继续做种直至分享率达到 2.0，硬链接归档不移动原文件。",
        )),
    ));

    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xl)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Start),
    )
    .children((left, right))
    .into_any()
}

/// Clean view-local bottom transfer status bar backed by NanaUI [`StatusBar`] (present ONLY inside `缓存`).
fn build_view_local_status_bar(app: &AninekoApp) -> view::AnyView {
    let (dl, ul) = app.global_transfer_rates();
    let speed_label = match app.settings.download.speed_limit_mode {
        SpeedLimitMode::Unlimited => "限速: 全速",
        SpeedLimitMode::Manual => "限速: 4 MB/s",
        SpeedLimitMode::Scheduled => "限速: 定时计划",
    };

    let nowrap = |mut t: nana_ui::runtime::Text| {
        Arc::make_mut(&mut t.style.layout).white_space = WhiteSpaceSpec::Nowrap;
        view::widget(t)
    };

    let left_group = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        status_dot(SemanticColorRole::Success),
        nowrap(meta_text(
            "纯 Rust librqbit + HTTP/HLS",
            SemanticColorRole::Text,
        )),
        compact_v_divider(),
        nowrap(muted_text(format!("DHT {} 节点", app.dht_nodes))),
        nowrap(muted_text(format!(
            "活跃任务 {}",
            app.active_download_count()
        ))),
        nowrap(muted_text(speed_label)),
    ));

    let right_group = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        accent_pill_badge(format!("↓ {}", format_speed(dl)), false),
        quiet_badge(
            format!("↑ {}", format_speed(ul)),
            SemanticColorRole::Subtle,
            SemanticColorRole::Success,
        ),
        compact_v_divider(),
        nowrap(muted_text(if app.free_disk_gib > 0.0 {
            format!("磁盘剩余 {:.1} GiB", app.free_disk_gib)
        } else {
            "磁盘剩余 --".into()
        })),
    ));

    let mut bar = StatusBar::new().label("传输状态栏");
    bar.style.radius = Some(RadiusTier::Md);
    {
        let l = Arc::make_mut(&mut bar.style.layout);
        l.justify_content = JustifySpec::SpaceBetween;
    }

    view::widget(bar)
        .children((left_group, right_group))
        .into_any()
}

/// Constrained 18px vertical divider for horizontal `Toolbar` and `StatusBar` rows
/// (bare `Divider::vertical()` defaults to `Fill` height and can expand a row container).
fn compact_v_divider() -> view::AnyView {
    let mut div = Divider::vertical();
    let l = Arc::make_mut(&mut div.style.layout);
    l.height = Some(LengthSpec::Px(18.0));
    l.min_height = Some(LengthSpec::Px(18.0));
    l.flex_shrink = Some(0.0);
    view::widget(div).into_any()
}
