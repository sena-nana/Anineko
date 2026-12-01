//! View 3: 缓存 (Pro PC Download Center, Local Media Library & View-Local Bottom Status Bar).
//!
//! All pure-Rust `librqbit` + HTTP/HLS transfer controls, Piece Map, Speed Chart,
//! NTFS Hardlink archiving, LRU stream cache quota management, and the view-local bottom
//! transfer status bar live cleanly inside this view — never cluttering `我的追番`, `找番`, or `Watch`.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, DownloadFilter, DownloadInspectorTab, Route, backend_short_label,
    compact_display_path, file_priority_label, format_bytes, format_ep, format_eta, format_speed,
};
use anineko_core::{DownloadState, DownloadTaskSnapshot, SpeedLimitMode, StorageIntent};
use nana_ui::runtime::chart::{Animation, Axis, ChartColor, ChartOption, Legend, LineSeries};
use nana_ui::runtime::view::{self, IntoView, progress, select, signal, switch};
use nana_ui::runtime::{
    Activate, AlignSpec, Chart, ControlSize, DisplaySpec, FlexDirection, GpuTextureView,
    JustifySpec, LengthSpec, NodeStyle, OverflowSpec, PropertyGrid, PropertyRow, PropertySection,
    RadiusTier, ScrollAxes, ScrollView, SelectChanged, SelectOption, SemanticColorRole, Stack,
    Table, TableCell, TableRow, TextChanged, TextInput, ToggleChanged, WhiteSpaceSpec,
};
use nana_ui::theme::{BorderWidth, TextWeight, ThemeExpr, ThemeToken, TypeRole};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_strip, capsule_tab_bar, capsule_v_divider,
    status_dot, subtle_row, surface_panel, warning_pill_badge,
};
use crate::design::{
    ARCHIVE_ICON, CHART_LINE_ICON, FILES_ICON, HAIRLINE, LINK_ICON, PAUSE_ICON, PLAY_ICON,
    PLUS_ICON, TRASH_ICON, USERS_ICON, body_text, ghost_button, hairline_divider, meta_text,
    muted_text, primary_button, quiet_badge, secondary_button, section_header, styled_text,
};
use crate::textures::PIECE_MAP_SLOT;
use crate::views::send_action;

/// Fixed compact height for the bottom inspector panel so the speed chart,
/// BT Piece Map, and PropertyGrid sit snugly without empty void while the
/// task table above dynamically absorbs all remaining vertical height.
const INSPECTOR_HEIGHT: f32 = 286.0;

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let toolbar = build_toolbar(app);
    let filter_bar = build_filter_tabs(app);

    let main_area: view::AnyView = if app.download_filter == DownloadFilter::ArchivedLibrary {
        build_archived_library_body(app)
    } else if app.cache_inspector_open {
        let table_pane = build_task_table(app);
        let inspector_pane = build_inspector(app);
        view::widget(
            Stack::column(12.0)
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

    view::widget(
        Stack::column(10.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(20.0));
                l.padding_right = Some(LengthSpec::Px(24.0));
                l.padding_top = Some(LengthSpec::Px(14.0));
                l.padding_bottom = Some(LengthSpec::Px(12.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((toolbar, filter_bar, main_area, status_bar))
    .into_any()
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
    let speed_select = select()
        .label("限速模式")
        .fit_options(true)
        .options(vec![
            SelectOption::new("unlimited", "限速: 全速"),
            SelectOption::new("manual", "限速: 4 MB/s"),
            SelectOption::new("scheduled", "限速: 定时计划"),
        ])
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

    let plate = Stack::row(8.0)
        .width(LengthSpec::Fill)
        .surface(SemanticColorRole::Surface)
        .border(SemanticColorRole::BorderSoft, 1.0)
        .radius(RadiusTier::Lg)
        .with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.padding_left = Some(LengthSpec::Px(10.0));
            l.padding_right = Some(LengthSpec::Px(10.0));
            l.padding_top = Some(LengthSpec::Px(7.0));
            l.padding_bottom = Some(LengthSpec::Px(7.0));
            l.flex_shrink = Some(0.0);
        });

    view::widget(plate)
        .children((
            view::widget(primary_button("新建任务", ControlSize::Small).icon(PLUS_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::OpenNewDownloadDialog(None));
                }),
            view::widget(secondary_button("全部开始", ControlSize::Small).icon(PLAY_ICON))
                .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::ResumeAllDownloads)),
            view::widget(secondary_button("全部暂停", ControlSize::Small).icon(PAUSE_ICON))
                .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::PauseAllDownloads)),
            capsule_v_divider(18.0),
            speed_select,
            view::widget(ghost_button("清理流缓存", ControlSize::Small).icon(TRASH_ICON))
                .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::ClearStreamCache)),
            accent_pill_badge(
                format!("流缓存 {} / {} GiB", format_bytes(cache_bytes), quota_gib),
                false,
            ),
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

    let toggle_label = if app.cache_inspector_open {
        "收起底部检视器"
    } else {
        "展开底部检视器"
    };
    let toggle_pill = view::widget(capsule_strip(0.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(4.0));
        l.padding_right = Some(LengthSpec::Px(4.0));
        l.padding_top = Some(LengthSpec::Px(2.0));
        l.padding_bottom = Some(LengthSpec::Px(2.0));
    }))
    .children(
        (view::widget(ghost_button(toggle_label, ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::ToggleCacheInspector)),),
    );

    view::widget(Stack::row(12.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((tabs, toggle_pill))
    .into_any()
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

    let storage_card = view::widget(surface_panel(0.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(20.0));
        l.padding_right = Some(LengthSpec::Px(20.0));
        l.padding_top = Some(LengthSpec::Px(16.0));
        l.padding_bottom = Some(LengthSpec::Px(16.0));
    }))
    .children((
        view::widget(Stack::row(28.0).width(LengthSpec::Fill).with_layout(|l| {
            l.align_items = AlignSpec::End;
            l.min_width = Some(LengthSpec::Px(0.0));
        }))
        .children((
            view::widget(Stack::column(6.0).with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }))
            .children((
                view::widget(muted_text("永久媒体库 (Windows NTFS Hardlink)")),
                view::widget(styled_text(
                    format!("{} · 同卷零冗余保做种", format_bytes(perm_bytes)),
                    TypeRole::Section,
                    TextWeight::Semibold,
                    None,
                    Some(1),
                )),
                progress(1.0)
                    .value(perm_ratio)
                    .thickness(5.0)
                    .track(SemanticColorRole::Subtle)
                    .fill(SemanticColorRole::Success),
            )),
            view::widget(Stack::column(6.0).with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }))
            .children((
                view::widget(muted_text(format!(
                    "边下边播临时流缓存 (LRU 配额 {} GiB)",
                    app.settings.download.stream_cache_quota_gib
                ))),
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
        Stack::column(6.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        if app.catalog.library.is_empty() {
            col.add(
                view::widget(subtle_row(14.0, 14.0, 14.0))
                    .children((view::widget(muted_text("暂无已归档或缓存的本地媒体文件")),)),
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

            let row = view::widget(subtle_row(14.0, 12.0, 10.0)).children((
                view::widget(Stack::column(2.0).with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                    l.align_items = AlignSpec::Stretch;
                }))
                .children((
                    view::widget(
                        Stack::row(8.0).with_layout(|l| l.align_items = AlignSpec::Center),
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
                view::widget(primary_button("播放", ControlSize::Small).icon(PLAY_ICON))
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
            ));
            col.add(row);
        }
    });

    let list_card = view::widget(surface_panel(12.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(18.0));
        l.padding_right = Some(LengthSpec::Px(18.0));
        l.padding_top = Some(LengthSpec::Px(14.0));
        l.padding_bottom = Some(LengthSpec::Px(16.0));
    }))
    .children((list_header, rows));

    let body = view::widget(
        Stack::column(14.0)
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

fn build_task_table(app: &AninekoApp) -> view::AnyView {
    let tasks = app.filtered_downloads();
    let selected_id = app.selected_download_id.as_ref();

    let header_row = view::widget(TableRow::new().style(table_row_style(true))).children((
        table_header_cell("任务名称 / 字幕组 / 存储域", None),
        table_header_cell("协议", Some(48.0)),
        table_header_cell("状态", Some(62.0)),
        table_header_cell("进度", Some(52.0)),
        table_header_cell("大小", Some(88.0)),
        table_header_cell("下载速率", Some(82.0)),
        table_header_cell("上传速率", Some(78.0)),
        table_header_cell("Peers", Some(54.0)),
        table_header_cell("ETA", Some(70.0)),
        table_header_cell("操作", Some(68.0)),
    ));

    let mut table_widget = Table::new().label("缓存任务队列");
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
                    .width(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.justify_content = JustifySpec::Center;
                        l.align_items = AlignSpec::Center;
                        l.padding_top = Some(LengthSpec::Px(48.0));
                        l.padding_bottom = Some(LengthSpec::Px(48.0));
                        l.padding_left = Some(LengthSpec::Px(24.0));
                        l.padding_right = Some(LengthSpec::Px(24.0));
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
            let sid = task.subject_id;
            let task_name = task.name.clone();
            let task_ep = task.episode_number.unwrap_or(1.0);
            let local_video_path = task.hardlink_target.clone().or_else(|| {
                task.files
                    .iter()
                    .find(|f| f.is_video)
                    .map(|f| {
                        std::path::Path::new(&task.save_dir)
                            .join(&f.relative_path)
                            .to_string_lossy()
                            .into_owned()
                    })
            });
            let selected = selected_id == Some(&task.id);
            let intent_tag = match task.intent {
                StorageIntent::StreamCache => " [流缓存]",
                StorageIntent::PermanentLibrary => " [永久库]",
            };
            let name_display = format!("{}{intent_tag}", task.name);
            let pct = format!("{:.0}%", task.progress * 100.0);
            let peers = format!("{}/{}", task.connected_peers, task.connected_seeds);

            let tid_click = tid.clone();
            let mut play_btn = if selected {
                primary_button("播放", ControlSize::Small).icon(PLAY_ICON)
            } else {
                secondary_button("播放", ControlSize::Small).icon(PLAY_ICON)
            };
            if sid.is_none() && local_video_path.is_none() {
                play_btn.disabled = true;
            }
            let play_wrap = view::widget(Stack::row(0.0).width(LengthSpec::Px(68.0)).with_layout(
                |l| {
                    l.flex_shrink = Some(0.0);
                    l.align_items = AlignSpec::Center;
                },
            ))
            .children((view::widget(play_btn).on_cx::<Activate>(move |_, _, cx| {
                if let Some(target_id) = sid {
                    send_action(cx, AppAction::Navigate(Route::Watch(target_id)));
                } else if let Some(path) = local_video_path.clone() {
                    send_action(
                        cx,
                        AppAction::PlayLocalFile {
                            subject_id: None,
                            title: task_name.clone(),
                            episode_number: task_ep,
                            path,
                        },
                    );
                }
            }),));

            let row = view::widget(
                TableRow::new()
                    .selected(selected)
                    .style(table_row_style(false)),
            )
            .children((
                table_body_cell(name_display, None, tid_click.clone()),
                table_body_cell(
                    backend_short_label(task.backend),
                    Some(48.0),
                    tid_click.clone(),
                ),
                table_body_cell(task.state.label_zh(), Some(62.0), tid_click.clone()),
                table_body_cell(pct, Some(52.0), tid_click.clone()),
                table_body_cell(
                    format_bytes(task.total_bytes),
                    Some(88.0),
                    tid_click.clone(),
                ),
                table_body_cell(
                    format_speed(task.download_bps),
                    Some(82.0),
                    tid_click.clone(),
                ),
                table_body_cell(format_speed(task.upload_bps), Some(78.0), tid_click.clone()),
                table_body_cell(peers, Some(54.0), tid_click.clone()),
                table_body_cell(format_eta(task.eta_secs), Some(70.0), tid_click),
                play_wrap,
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

    // Clean rounded Surface panel absorbing all remaining vertical height above the inspector
    // (or down to the status bar when the inspector is collapsed).
    view::widget(
        surface_panel(0.0)
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.flex_shrink = Some(1.0);
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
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
        l.min_width = Some(LengthSpec::Px(200.0));
    }
    view::widget(cell)
}

fn table_body_cell(
    value: impl Into<String>,
    width_px: Option<f32>,
    task_id: anineko_core::DownloadId,
) -> view::El<TableCell> {
    let mut cell = TableCell::new(value.into());
    let l = Arc::make_mut(&mut cell.style.layout);
    if let Some(w) = width_px {
        l.width = Some(LengthSpec::Px(w));
        l.flex_shrink = Some(0.0);
    } else {
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(200.0));
    }
    view::widget(cell).on_cx::<Activate>(move |_, _, cx| {
        send_action(cx, AppAction::SelectDownload(task_id.clone()));
    })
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
        let sub_id = t.subject_id;
        view::widget(Stack::row(6.0).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
        .children((
            view::widget(secondary_button(
                if is_paused { "恢复" } else { "暂停" },
                ControlSize::Small,
            ))
            .on_cx::<Activate>(move |_, _, cx| {
                if is_paused {
                    send_action(cx, AppAction::ResumeDownload(tid.clone()));
                } else {
                    send_action(cx, AppAction::PauseDownload(tid.clone()));
                }
            }),
            view::widget(ghost_button("立即观看", ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    if let Some(sid) = sub_id {
                        send_action(cx, AppAction::Navigate(Route::Watch(sid)));
                    }
                },
            ),
        ))
        .into_any()
    } else {
        view::widget(Stack::row(0.0)).into_any()
    };

    let header = view::widget(
        Stack::row(12.0)
            .width(LengthSpec::Fill)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(14.0));
                l.padding_right = Some(LengthSpec::Px(14.0));
                l.padding_top = Some(LengthSpec::Px(8.0));
                l.padding_bottom = Some(LengthSpec::Px(8.0));
                l.flex_shrink = Some(0.0);
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.theme.border_bottom_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((
        view::widget(Stack::row(10.0).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_grow = Some(1.0);
            l.min_width = Some(LengthSpec::Px(0.0));
        }))
        .children((
            view::widget(styled_text(
                title_str,
                TypeRole::Body,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            quick_actions,
        )),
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

    let padded = view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.flex_shrink = Some(0.0);
        l.padding_left = Some(LengthSpec::Px(14.0));
        l.padding_right = Some(LengthSpec::Px(14.0));
        l.padding_top = Some(LengthSpec::Px(10.0));
        l.padding_bottom = Some(LengthSpec::Px(10.0));
        l.align_items = AlignSpec::Stretch;
    }))
    .children((body,));

    view::widget(
        surface_panel(0.0)
            .height(LengthSpec::Px(INSPECTOR_HEIGHT))
            .with_layout(|l| {
                l.flex_grow = Some(0.0);
                l.flex_shrink = Some(0.0);
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.min_height = Some(LengthSpec::Px(INSPECTOR_HEIGHT));
            }),
    )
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
        Stack::column(6.0)
            .surface(SemanticColorRole::Subtle)
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                l.flex_grow = Some(5.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_left = Some(LengthSpec::Px(12.0));
                l.padding_right = Some(LengthSpec::Px(12.0));
                l.padding_top = Some(LengthSpec::Px(10.0));
                l.padding_bottom = Some(LengthSpec::Px(8.0));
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
        Stack::column(8.0)
            .surface(SemanticColorRole::Subtle)
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                l.flex_grow = Some(4.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_left = Some(LengthSpec::Px(12.0));
                l.padding_right = Some(LengthSpec::Px(12.0));
                l.padding_top = Some(LengthSpec::Px(10.0));
                l.padding_bottom = Some(LengthSpec::Px(10.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((
        view::widget(Stack::row(8.0).with_layout(|l| {
            l.justify_content = JustifySpec::SpaceBetween;
            l.align_items = AlignSpec::Center;
        }))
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
        view::widget(Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center)).children(
            (
                quiet_badge(
                    "已完成",
                    SemanticColorRole::Surface,
                    SemanticColorRole::Success,
                ),
                accent_pill_badge("顺序窗", false),
                warning_pill_badge("校验中"),
                quiet_badge(
                    "待获取",
                    SemanticColorRole::Surface,
                    SemanticColorRole::Muted,
                ),
            ),
        ),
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
        Stack::column(4.0)
            .surface(SemanticColorRole::Subtle)
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                l.flex_grow = Some(3.4);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_left = Some(LengthSpec::Px(10.0));
                l.padding_right = Some(LengthSpec::Px(10.0));
                l.padding_top = Some(LengthSpec::Px(8.0));
                l.padding_bottom = Some(LengthSpec::Px(8.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((prop_grid,));

    view::widget(Stack::row(12.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Stretch;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((chart_col, piece_col, prop_col))
    .into_any()
}

fn build_inspector_files(task: &DownloadTaskSnapshot) -> view::AnyView {
    view::widget(
        Stack::column(4.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for file in &task.files {
            let row = view::widget(subtle_row(12.0, 12.0, 8.0)).children((
                view::widget(Stack::column(2.0).with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                }))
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
    let trackers_col = view::widget(Stack::column(6.0).with_layout(|l| {
        l.flex_grow = Some(5.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Stretch;
    }))
    .with(|col| {
        col.add(view::widget(styled_text(
            "Trackers 状态",
            TypeRole::Meta,
            TextWeight::Semibold,
            None,
            Some(1),
        )));
        for tr in &task.trackers {
            col.add(view::widget(subtle_row(10.0, 10.0, 7.0)).children((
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
            )));
        }
        if task.trackers.is_empty() {
            col.add(view::widget(muted_text("无 Tracker（直连 / DHT 模式）")));
        }
    });

    let peers_col = view::widget(Stack::column(6.0).with_layout(|l| {
        l.flex_grow = Some(7.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Stretch;
    }))
    .with(|col| {
        col.add(view::widget(styled_text(
            "已连接 Peers",
            TypeRole::Meta,
            TextWeight::Semibold,
            None,
            Some(1),
        )));
        for peer in &task.peers {
            col.add(view::widget(subtle_row(12.0, 10.0, 7.0)).children((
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
            )));
        }
        if task.peers.is_empty() {
            col.add(view::widget(muted_text("当前无活跃 Peer 连接")));
        }
    });

    view::widget(
        Stack::row(20.0)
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

    let left =
        view::widget(
            Stack::column(10.0)
                .surface(SemanticColorRole::Subtle)
                .radius(RadiusTier::Md)
                .with_layout(|l| {
                    l.flex_grow = Some(7.0);
                    l.flex_basis = Some(LengthSpec::Px(0.0));
                    l.min_width = Some(LengthSpec::Px(0.0));
                    l.padding_left = Some(LengthSpec::Px(14.0));
                    l.padding_right = Some(LengthSpec::Px(14.0));
                    l.padding_top = Some(LengthSpec::Px(12.0));
                    l.padding_bottom = Some(LengthSpec::Px(12.0));
                    l.align_items = AlignSpec::Start;
                }),
        )
        .children((
            view::widget(Stack::row(10.0).with_layout(|l| l.align_items = AlignSpec::Center))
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
                        SemanticColorRole::Surface,
                        SemanticColorRole::Success,
                    ),
                )),
            view::widget(muted_text(format!("做种原路径：{}", task.save_dir))),
            view::widget(meta_text(
                format!("媒体库映射：{link_target}"),
                SemanticColorRole::Accent,
            )),
            view::widget(primary_button("转为永久媒体库保留", ControlSize::Small))
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, AppAction::PromoteDownloadToPermanent(tid.clone()));
                }),
        ));

    let right = view::widget(
        Stack::column(10.0)
            .surface(SemanticColorRole::Subtle)
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                l.flex_grow = Some(5.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_left = Some(LengthSpec::Px(14.0));
                l.padding_right = Some(LengthSpec::Px(14.0));
                l.padding_top = Some(LengthSpec::Px(12.0));
                l.padding_bottom = Some(LengthSpec::Px(12.0));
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
        Stack::row(16.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Start),
    )
    .children((left, right))
    .into_any()
}

/// Clean view-local bottom transfer status bar (present ONLY inside `缓存`).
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

    let left_group = view::widget(Stack::row(12.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        status_dot(SemanticColorRole::Success),
        nowrap(meta_text(
            "纯 Rust librqbit + HTTP/HLS",
            SemanticColorRole::Text,
        )),
        capsule_v_divider(14.0),
        nowrap(muted_text(format!("DHT {} 节点", app.dht_nodes))),
        nowrap(muted_text(format!(
            "活跃任务 {}",
            app.active_download_count()
        ))),
        nowrap(muted_text(speed_label)),
    ));

    let right_group = view::widget(Stack::row(12.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        accent_pill_badge(format!("↓ {}", format_speed(dl)), false),
        quiet_badge(
            format!("↑ {}", format_speed(ul)),
            SemanticColorRole::Subtle,
            SemanticColorRole::Success,
        ),
        capsule_v_divider(14.0),
        nowrap(muted_text(if app.free_disk_gib > 0.0 {
            format!("磁盘剩余 {:.1} GiB", app.free_disk_gib)
        } else {
            "磁盘剩余 --".into()
        })),
    ));

    view::widget(
        Stack::row(12.0)
            .width(LengthSpec::Fill)
            .surface(SemanticColorRole::Surface)
            .border(SemanticColorRole::BorderSoft, 1.0)
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                l.height = Some(LengthSpec::Px(36.0));
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(14.0));
                l.padding_right = Some(LengthSpec::Px(14.0));
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((left_group, right_group))
    .into_any()
}
