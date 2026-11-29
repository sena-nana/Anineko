//! View 6: 下载管理中心 (Flat Pro Table + 4-Tab SplitPane Inspector).

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, DownloadFilter, DownloadInspectorTab, Route, backend_short_label,
    compact_display_path, file_priority_label, format_bytes, format_eta, format_speed,
};
use anineko_core::{DownloadState, DownloadTaskSnapshot, SpeedLimitMode, StorageIntent};
use nana_ui::SplitAxis;
use nana_ui::runtime::chart::{Animation, Axis, ChartOption, Legend, LineSeries};
use nana_ui::runtime::view::{self, IntoView, select, signal, switch, text_input};
use nana_ui::runtime::{
    Activate, AlignSpec, Chart, ControlSize, DisplaySpec, FlexDirection, GpuTextureView,
    JustifySpec, LengthSpec, NodeStyle, PropertyGrid, PropertyRow, PropertySection, ScrollAxes,
    ScrollView, SelectChanged, SelectOption, SemanticColorRole, SplitPane, SplitPaneModel, Stack,
    TabOption, Table, TableCell, TableRow, Tabs, TabsEvent, TextChanged, ToggleChanged, Toolbar,
};
use nana_ui::theme::{BorderWidth, TextWeight, ThemeExpr, ThemeToken, TypeRole};

use crate::design::{
    HAIRLINE, PAUSE_ICON, PLAY_ICON, PLUS_ICON, body_text, flat_hairline_row, ghost_button,
    hairline_divider, meta_text, muted_text, primary_button, quiet_badge, secondary_button,
    styled_text,
};
use crate::textures::PIECE_MAP_SLOT;
use crate::views::send_action;

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let toolbar = build_toolbar(app);
    let filter_bar = build_filter_tabs(app);

    let table_pane = build_task_table(app);
    let inspector_pane = build_inspector(app);

    let split_model = SplitPaneModel::new(SplitAxis::Vertical, 330.0, 180.0, 560.0);
    let split = view::widget(SplitPane::new(&split_model).surface(SemanticColorRole::Background))
        .first(table_pane)
        .second(inspector_pane);

    let split_wrap = view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Stretch;
    }))
    .children((split,));

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .surface(SemanticColorRole::Background)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((toolbar, filter_bar, split_wrap))
    .into_any()
}

fn build_toolbar(app: &AninekoApp) -> view::AnyView {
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
            SelectOption::new("manual", "限速: 4 MB/s (办公)"),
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
    let search_box =
        view::widget(Stack::row(6.0).width(LengthSpec::Px(220.0))).children((text_input()
            .placeholder("过滤任务名 / 字幕组…")
            .model(search_sig)
            .on_cx::<TextChanged>(|_, ev, cx| {
                send_action(
                    cx,
                    AppAction::SetDownloadSearch(ev.value.as_str().to_owned()),
                );
            }),));

    view::widget(Toolbar::new().label("下载管理操作栏"))
        .children((
            view::widget(primary_button("新建任务", ControlSize::Small).icon(PLUS_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::OpenNewDownloadDialog(None));
                }),
            view::widget(secondary_button("全部开始", ControlSize::Small).icon(PLAY_ICON))
                .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::ResumeAllDownloads)),
            view::widget(secondary_button("全部暂停", ControlSize::Small).icon(PAUSE_ICON))
                .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::PauseAllDownloads)),
            speed_select,
            view::widget(muted_text("引擎: 纯 Rust librqbit + HTTP/HLS")),
            view::widget(Stack::row(0.0).with_layout(|l| l.flex_grow = Some(1.0))),
            search_box,
        ))
        .into_any()
}

fn build_filter_tabs(app: &AninekoApp) -> view::AnyView {
    let tabs = view::widget(
        Tabs::new(filter_key(app.download_filter))
            .label("下载状态筛选")
            .size(ControlSize::Small)
            .options(DownloadFilter::all().map(|f| {
                let cnt = app.download_count(f);
                TabOption::new(filter_key(f), format!("{} ({cnt})", f.label_zh()))
            })),
    )
    .on_cx::<TabsEvent>(|_, ev, cx| {
        if let TabsEvent::Select(val) = ev
            && let Some(filter) = key_to_filter(val.as_ref())
        {
            send_action(cx, AppAction::SetDownloadFilter(filter));
        }
    });

    view::widget(
        Stack::row(12.0)
            .width(LengthSpec::Fill)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(16.0));
                l.padding_right = Some(LengthSpec::Px(16.0));
                l.padding_top = Some(LengthSpec::Px(6.0));
                l.padding_bottom = Some(LengthSpec::Px(6.0));
                l.flex_shrink = Some(0.0);
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.theme.border_bottom_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((
        tabs,
        view::widget(muted_text("选中任意任务查看底部 4 标签专业检视器")),
    ))
    .into_any()
}

fn table_row_style(is_header: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    if is_header {
        style.background = Some(SemanticColorRole::Surface);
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
        table_header_cell("协议", Some(54.0)),
        table_header_cell("状态", Some(72.0)),
        table_header_cell("进度", Some(62.0)),
        table_header_cell("大小", Some(82.0)),
        table_header_cell("下载速率", Some(88.0)),
        table_header_cell("上传速率", Some(84.0)),
        table_header_cell("Peers", Some(60.0)),
        table_header_cell("ETA", Some(68.0)),
    ));

    let mut table_widget = Table::new().label("下载任务队列");
    {
        let l = Arc::make_mut(&mut table_widget.style.layout);
        l.display = Some(DisplaySpec::Flex);
        l.direction = Some(FlexDirection::Column);
        l.align_items = AlignSpec::Stretch;
        l.width = Some(LengthSpec::Fill);
        l.min_width = Some(LengthSpec::Px(0.0));
    }

    let table = view::widget(table_widget).with(|tbl| {
        tbl.add(header_row);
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

            let tid_click = tid.clone();
            let row = view::widget(
                TableRow::new()
                    .selected(selected)
                    .style(table_row_style(false)),
            )
            .children((
                table_body_cell(name_display, None, tid_click.clone()),
                table_body_cell(
                    backend_short_label(task.backend),
                    Some(54.0),
                    tid_click.clone(),
                ),
                table_body_cell(task.state.label_zh(), Some(72.0), tid_click.clone()),
                table_body_cell(pct, Some(62.0), tid_click.clone()),
                table_body_cell(
                    format_bytes(task.total_bytes),
                    Some(82.0),
                    tid_click.clone(),
                ),
                table_body_cell(
                    format_speed(task.download_bps),
                    Some(88.0),
                    tid_click.clone(),
                ),
                table_body_cell(format_speed(task.upload_bps), Some(84.0), tid_click.clone()),
                table_body_cell(peers, Some(60.0), tid_click.clone()),
                table_body_cell(format_eta(task.eta_secs), Some(68.0), tid_click),
            ));
            tbl.add(row);
        }
    });

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("下载任务列表");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }
    view::widget(scroll).children((table,)).into_any()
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
        l.min_width = Some(LengthSpec::Px(220.0));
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
        l.min_width = Some(LengthSpec::Px(220.0));
    }
    view::widget(cell).on_cx::<Activate>(move |_, _, cx| {
        send_action(cx, AppAction::SelectDownload(task_id.clone()));
    })
}

fn build_inspector(app: &AninekoApp) -> view::AnyView {
    let task = app.selected_download();
    let title_str = task.map_or("未选择任务", |t| t.name.as_str());

    let insp_tabs = view::widget(
        Tabs::new(inspector_key(app.download_inspector_tab))
            .label("下载检视器页签")
            .size(ControlSize::Small)
            .options(
                DownloadInspectorTab::all()
                    .map(|tab| TabOption::new(inspector_key(tab), tab.label_zh())),
            ),
    )
    .on_cx::<TabsEvent>(|_, ev, cx| {
        if let TabsEvent::Select(val) = ev
            && let Some(tab) = key_to_inspector(val.as_ref())
        {
            send_action(cx, AppAction::SelectDownloadInspectorTab(tab));
        }
    });

    let quick_actions: view::AnyView = if let Some(t) = task {
        let tid = t.id.clone();
        let is_paused = t.state == DownloadState::Paused;
        let sub_id = t.subject_id;
        view::widget(Stack::row(6.0).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
        .children((
            view::widget(ghost_button(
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
            view::widget(ghost_button("番剧详情", ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    if let Some(sid) = sub_id {
                        send_action(cx, AppAction::Navigate(Route::Detail(sid)));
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
            .surface(SemanticColorRole::Surface)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(16.0));
                l.padding_right = Some(LengthSpec::Px(16.0));
                l.padding_top = Some(LengthSpec::Px(6.0));
                l.padding_bottom = Some(LengthSpec::Px(6.0));
                l.flex_shrink = Some(0.0);
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.theme.border_bottom_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((
        view::widget(Stack::row(8.0).with_layout(|l| {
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
            DownloadInspectorTab::Overview => build_inspector_overview(t),
            DownloadInspectorTab::Files => build_inspector_files(t),
            DownloadInspectorTab::Peers => build_inspector_peers(t),
            DownloadInspectorTab::Archive => build_inspector_archive(t),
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
        l.padding_left = Some(LengthSpec::Px(16.0));
        l.padding_right = Some(LengthSpec::Px(16.0));
        l.padding_top = Some(LengthSpec::Px(12.0));
        l.padding_bottom = Some(LengthSpec::Px(14.0));
        l.align_items = AlignSpec::Stretch;
    }))
    .children((body,));

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .surface(SemanticColorRole::Background)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((header, view::widget(scroll).children((padded,))))
    .into_any()
}

fn build_inspector_overview(task: &DownloadTaskSnapshot) -> view::AnyView {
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
        .legend(Legend::default())
        .x_axis(Axis::category(labels))
        .y_axis(Axis::value())
        .series(LineSeries::new("下载 MB/s", dl_series).smooth(true))
        .series(LineSeries::new("上传 MB/s", ul_series).smooth(true));

    let mut chart = Chart::new(option).label("实时传输速率曲线");
    {
        let l = Arc::make_mut(&mut chart.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Px(188.0));
    }

    let chart_col = view::widget(
        Stack::column(6.0)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.flex_grow = Some(5.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_right = Some(LengthSpec::Px(16.0));
                l.align_items = AlignSpec::Stretch;
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.bottom_width = Some(0.0);
                l.theme.border_right_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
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
        l.height = Some(LengthSpec::Px(116.0));
        piece_view.corner_radius = 6.0;
    }

    let piece_col = view::widget(
        Stack::column(8.0)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.flex_grow = Some(4.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_right = Some(LengthSpec::Px(16.0));
                l.align_items = AlignSpec::Stretch;
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.bottom_width = Some(0.0);
                l.theme.border_right_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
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
                    SemanticColorRole::Subtle,
                    SemanticColorRole::Success,
                ),
                quiet_badge(
                    "顺序窗",
                    SemanticColorRole::AccentSoft,
                    SemanticColorRole::Accent,
                ),
                quiet_badge(
                    "校验中",
                    SemanticColorRole::WarningSoft,
                    SemanticColorRole::Warning,
                ),
                quiet_badge(
                    "待获取",
                    SemanticColorRole::Subtle,
                    SemanticColorRole::Muted,
                ),
            ),
        ),
    ));

    let intent_str = match task.intent {
        StorageIntent::StreamCache => "流缓存 (LRU 20 GiB)",
        StorageIntent::PermanentLibrary => "永久媒体库 (Hardlink)",
    };
    let hash_short = task
        .info_hash
        .as_deref()
        .map_or("HTTP/HLS 无 InfoHash", |h| &h[..h.len().min(16)]);

    let save_dir_display = compact_display_path(&task.save_dir, 26);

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
        .label_width(68.0),
    )
    .children((
        view::widget(body_text(backend_short_label(task.backend))).key("engine"),
        view::widget(body_text(intent_str)).key("intent"),
        view::widget(body_text(hash_short)).key("hash"),
        view::widget(body_text(format!("{:.2}", task.ratio))).key("ratio"),
        view::widget(body_text(save_dir_display)).key("save"),
    ));

    let prop_col = view::widget(Stack::column(4.0).with_layout(|l| {
        l.flex_grow = Some(3.4);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Stretch;
    }))
    .children((prop_grid,));

    view::widget(Stack::row(16.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Start;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((chart_col, piece_col, prop_col))
    .into_any()
}

fn build_inspector_files(task: &DownloadTaskSnapshot) -> view::AnyView {
    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for file in &task.files {
            let row = view::widget(flat_hairline_row(12.0, 8.0)).children((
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
                    SemanticColorRole::Subtle,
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
            col.add(view::widget(flat_hairline_row(10.0, 6.0)).children((
                view::widget(styled_text(
                    &tr.url,
                    TypeRole::Meta,
                    TextWeight::Regular,
                    None,
                    Some(1),
                )),
                quiet_badge(
                    &tr.status,
                    SemanticColorRole::Subtle,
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
            col.add(view::widget(flat_hairline_row(12.0, 6.0)).children((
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
        Stack::row(24.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Start),
    )
    .children((trackers_col, peers_col))
    .into_any()
}

fn build_inspector_archive(task: &DownloadTaskSnapshot) -> view::AnyView {
    let tid = task.id.clone();
    let link_target = task
        .hardlink_target
        .as_deref()
        .unwrap_or(r"D:\Anime\Library\<番剧名>\Season 01\<规范文件名>.mkv");
    let seq_sig = signal(true);

    let left =
        view::widget(Stack::column(10.0).with_layout(|l| {
            l.flex_grow = Some(7.0);
            l.flex_basis = Some(LengthSpec::Px(0.0));
            l.min_width = Some(LengthSpec::Px(0.0));
            l.align_items = AlignSpec::Start;
        }))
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
                        SemanticColorRole::Subtle,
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

    let right = view::widget(Stack::column(10.0).with_layout(|l| {
        l.flex_grow = Some(5.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Stretch;
    }))
    .children((
        view::widget(styled_text(
            "librqbit 顺序滑窗与做种策略",
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        hairline_divider(),
        switch("启用顺序高优滑窗（边下边播 48 MiB 前瞻）")
            .model(seq_sig)
            .on_cx::<ToggleChanged>(|_, _, _| {}),
        view::widget(muted_text(
            "原始做种文件保持原位，归档仅在同卷生成 NTFS 硬链接，100% 校验保做种。",
        )),
    ));

    view::widget(
        Stack::row(24.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Start),
    )
    .children((left, right))
    .into_any()
}

fn filter_key(filter: DownloadFilter) -> &'static str {
    match filter {
        DownloadFilter::All => "all",
        DownloadFilter::Downloading => "downloading",
        DownloadFilter::Seeding => "seeding",
        DownloadFilter::StreamCache => "stream_cache",
        DownloadFilter::Completed => "completed",
        DownloadFilter::Paused => "paused",
    }
}

fn key_to_filter(key: &str) -> Option<DownloadFilter> {
    match key {
        "all" => Some(DownloadFilter::All),
        "downloading" => Some(DownloadFilter::Downloading),
        "seeding" => Some(DownloadFilter::Seeding),
        "stream_cache" => Some(DownloadFilter::StreamCache),
        "completed" => Some(DownloadFilter::Completed),
        "paused" => Some(DownloadFilter::Paused),
        _ => None,
    }
}

fn inspector_key(tab: DownloadInspectorTab) -> &'static str {
    match tab {
        DownloadInspectorTab::Overview => "overview",
        DownloadInspectorTab::Files => "files",
        DownloadInspectorTab::Peers => "peers",
        DownloadInspectorTab::Archive => "archive",
    }
}

fn key_to_inspector(key: &str) -> Option<DownloadInspectorTab> {
    match key {
        "overview" => Some(DownloadInspectorTab::Overview),
        "files" => Some(DownloadInspectorTab::Files),
        "peers" => Some(DownloadInspectorTab::Peers),
        "archive" => Some(DownloadInspectorTab::Archive),
        _ => None,
    }
}
