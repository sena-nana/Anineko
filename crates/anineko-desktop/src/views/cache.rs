//! 媒体库的「下载任务」与「自动追新」两个标签页。
//!
//! The task list keeps to what decides the next step (state, progress, speed, ETA); protocol,
//! upload and peer figures live in the inspector, which opens when a task is selected.

use std::collections::BTreeSet;
use std::sync::Arc;

use anineko_app::{
    AninekoApp, CacheViewSection, DownloadAction, DownloadFilter, DownloadInspectorTab, Route,
    RssAction, SettingsSection, ShellAction, backend_short_label, compact_display_path,
    format_bytes, format_ep, format_eta, format_speed, resolve_task_local_video_path,
    speed_limit_summary,
};
use anineko_core::{
    DownloadId, DownloadState, DownloadTaskSnapshot, FilePriority, RssRuleKind, StorageIntent,
};
use nana_ui::ButtonKind;
use nana_ui::runtime::chart::{Animation, Axis, ChartColor, ChartOption, Legend, LineSeries};
use nana_ui::runtime::view::{self, IntoView, callout, empty_state, progress, signal, switch};
use nana_ui::runtime::{
    ActionMenu, ActionMenuItem, Activate, AlignSpec, Chart, ControlSize, DisplaySpec, Divider,
    FlexDirection, FlexWrap, GpuTextureView, IconButton, JustifySpec, LengthSpec, NodeStyle,
    OverflowSpec, PointerEventsSpec, PopoverPlacement, PositionSpec, PropertyGrid, PropertyRow,
    PropertySection, RadiusTier, ScrollAxes, ScrollView, SemanticColorRole, Stack, StatusBar,
    StatusTone, Table, TableCell, TableRow, TextChanged, TextInput, ToggleChanged, WhiteSpaceSpec,
};
use nana_ui::theme::{
    BorderWidth, SpacingRole, SpacingStep, TextWeight, ThemeExpr, ThemeToken, TypeRole,
};

use crate::capsule::{
    CapsuleTabItem, accent_icon_glyph, accent_pill_badge, capsule_tab_bar, framed_surface_card,
    library_hub_tabs, status_dot, subtle_row, surface_card,
};
use crate::design::{
    ALERT_CIRCLE_ICON, CHART_LINE_ICON, CHECKLIST_ICON, CLOSE_ICON, DOTS_ICON, FILES_ICON,
    FOLDER_OPEN_ICON, HAIRLINE, LINK_ICON, PAUSE_ICON, PLAY_ICON, PLUS_ICON, REFRESH_ICON,
    SETTINGS_ICON, SQUARE_CHECK_ICON, SQUARE_ICON, TRASH_ICON, USERS_ICON, body_text, ghost_button,
    hairline_divider, legend_dot_item, meta_text, muted_text, overlay_hit_button, page_header,
    primary_button, quiet_badge, secondary_button, styled_text,
};
use crate::textures::PIECE_MAP_SLOT;
use crate::views::{UiMsg, send_action, titlebar_clearance};

/// Fixed compact height for the bottom inspector panel so the speed chart,
/// BT Piece Map, and PropertyGrid sit snugly without empty void while the
/// task table above dynamically absorbs all remaining vertical height.
const INSPECTOR_HEIGHT: f32 = 286.0;
const ROW_ACTIONS_WIDTH: f32 = 128.0;

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let is_rss = app.downloads.section == CacheViewSection::RssSubscriptions;
    let header = page_header("媒体库", None, library_hub_tabs(app));

    let main_area: view::AnyView = if is_rss {
        build_rss_subscriptions_body(app)
    } else if app.downloads.inspector_open {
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
        root.children((titlebar_clearance(), header, main_area, status_bar))
            .into_any()
    } else {
        root.children((
            titlebar_clearance(),
            header,
            match &app.downloads.selection {
                Some(selection) => build_selection_bar(app, selection),
                None => build_toolbar(app),
            },
            main_area,
            status_bar,
        ))
        .into_any()
    }
}

fn build_toolbar(app: &AninekoApp) -> view::AnyView {
    let filters = capsule_tab_bar(
        DownloadFilter::task_filters()
            .into_iter()
            .map(|f| CapsuleTabItem {
                label: format!("{} ({})", f.label_zh(), app.download_count(f)),
                icon: None,
                active: app.downloads.filter == f,
                on_select: Box::new(move |cx| {
                    send_action(cx, DownloadAction::SetDownloadFilter(f));
                }),
            })
            .collect(),
    );

    let mut search_input = TextInput::new("")
        .placeholder("筛选任务名 / 字幕组…")
        .size(ControlSize::Small);
    search_input.style.radius = Some(RadiusTier::Full);
    search_input.style.background = Some(SemanticColorRole::Subtle);
    search_input.style.border = Some(SemanticColorRole::BorderSoft);
    let search_box = view::widget(Stack::row(0.0).with_layout(|l| {
        l.width = Some(LengthSpec::Px(180.0));
        l.min_width = Some(LengthSpec::Px(110.0));
        l.flex_shrink = Some(1.0);
        l.align_items = AlignSpec::Center;
    }))
    .children((view::widget(search_input)
        .model(signal(app.downloads.search.clone()))
        .on_cx::<TextChanged>(|_, ev, cx| {
            send_action(
                cx,
                DownloadAction::SetDownloadSearch(ev.value.as_str().to_owned()),
            );
        }),));

    let cache_dir = app.settings.download.stream_cache_dir.clone();
    let more = view::widget(
        ActionMenu::new()
            .trigger_icon(DOTS_ICON, "更多操作")
            .compact_trigger(true)
            .trigger_kind(ButtonKind::Ghost)
            .placement(PopoverPlacement::Bottom),
    )
    .children((
        view::widget(ActionMenuItem::new("全部开始").leading(PLAY_ICON))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, DownloadAction::ResumeAllDownloads)),
        view::widget(ActionMenuItem::new("全部暂停").leading(PAUSE_ICON))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, DownloadAction::PauseAllDownloads)),
        view::widget(ActionMenuItem::new("多选").leading(CHECKLIST_ICON)).on_cx::<Activate>(
            |_, _, cx| send_action(cx, DownloadAction::SetDownloadSelecting(true)),
        ),
        view::widget(ActionMenuItem::new("限速设置").leading(SETTINGS_ICON)).on_cx::<Activate>(
            |_, _, cx| {
                send_action(
                    cx,
                    ShellAction::SetSettingsSection(SettingsSection::Download),
                );
                send_action(cx, ShellAction::Navigate(Route::Settings));
            },
        ),
        view::widget(ActionMenuItem::new("打开缓存目录").leading(FOLDER_OPEN_ICON))
            .on_cx::<Activate>(move |_, _, cx| {
                cx.dispatch_program_all(UiMsg::OpenLocalPath(cache_dir.clone()));
            }),
        view::widget(ActionMenuItem::new("清理流缓存").leading(TRASH_ICON))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, DownloadAction::ClearStreamCache)),
    ));

    let cluster = || {
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.min_width = Some(LengthSpec::Px(0.0));
        }))
    };
    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::SpaceBetween;
                l.flex_wrap = FlexWrap::Wrap;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        cluster().children((filters, search_box)),
        cluster().children((
            view::widget(primary_button("新建任务", ControlSize::Small).icon(PLUS_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, DownloadAction::OpenNewDownloadDialog(None));
                }),
            more,
        )),
    ))
    .into_any()
}

/// Replaces the toolbar while tasks are being picked for a batch operation.
fn build_selection_bar(app: &AninekoApp, selection: &BTreeSet<DownloadId>) -> view::AnyView {
    let count = app
        .catalog
        .downloads
        .iter()
        .filter(|task| selection.contains(&task.id))
        .count();
    let button = |label: &str, icon, needs_selection: bool, action: DownloadAction| {
        let mut button = secondary_button(label, ControlSize::Small).icon(icon);
        button.disabled = needs_selection && count == 0;
        view::widget(button)
            .on_cx::<Activate>(move |_, _, cx| send_action(cx, action.clone()))
            .into_any()
    };
    let cluster = || {
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
            l.align_items = AlignSpec::Center;
        }))
    };
    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::SpaceBetween;
                l.flex_wrap = FlexWrap::Wrap;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        cluster().children((
            view::widget(body_text(format!("已选 {count} 个任务"))),
            button(
                "全选",
                CHECKLIST_ICON,
                false,
                DownloadAction::ToggleAllDownloadsSelected,
            ),
        )),
        cluster().children((
            button(
                "开始",
                PLAY_ICON,
                true,
                DownloadAction::ResumeSelectedDownloads,
            ),
            button(
                "暂停",
                PAUSE_ICON,
                true,
                DownloadAction::PauseSelectedDownloads,
            ),
            button(
                "删除…",
                TRASH_ICON,
                true,
                DownloadAction::OpenDeleteSelectedDownloadsDialog,
            ),
            view::widget(primary_button("完成", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| send_action(cx, DownloadAction::SetDownloadSelecting(false)),
            ),
        )),
    ))
    .into_any()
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
                active: app.rss.store.poll_interval_mins == mins,
                on_select: Box::new(move |cx| {
                    send_action(cx, RssAction::SetRssPollIntervalMins(mins));
                }),
            })
            .collect(),
    );
    let win_toast_sig = signal(app.rss.store.windows_notifications_enabled);

    let header_bar = view::widget(surface_card(SpacingStep::Md)).children((view::widget(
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
                    send_action(cx, RssAction::SetRssWindowsNotifications(ev.checked))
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
                    if app.rss.poll_busy {
                        "正在检查…"
                    } else {
                        "立即检查更新"
                    },
                    ControlSize::Small,
                )
                .icon(REFRESH_ICON),
            )
            .on_cx::<Activate>(|_, _, cx| send_action(cx, RssAction::TriggerRssCheckNow)),
            view::widget(primary_button("新建规则", ControlSize::Small).icon(PLUS_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, RssAction::OpenRssRuleDialog(None));
                }),
        )),
    )),));

    let rules_panel = if app.rss.store.rules.is_empty() {
        empty_state("还没有自动追新规则")
            .message("可在番剧观看页点击「自动追新」一键订阅，或点击右上角「新建规则」添加全局或单番订阅。")
            .icon(REFRESH_ICON)
            .into_any()
    } else {
        let rows: Vec<view::AnyView> = app
            .rss
            .store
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
                    view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                    }))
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

                let controls =
                    view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                        l.flex_shrink = Some(0.0);
                    }))
                    .children((
                        view::widget(secondary_button("编辑", ControlSize::Small))
                            .on_cx::<Activate>(move |_, _, cx| {
                                send_action(
                                    cx,
                                    RssAction::OpenRssRuleDialog(Some(id_edit.clone())),
                                );
                            }),
                        view::widget(ghost_button("删除", ControlSize::Small).icon(TRASH_ICON))
                            .on_cx::<Activate>(move |_, _, cx| {
                            send_action(
                                cx,
                                DownloadAction::OpenDeleteRssRuleDialog(id_delete.clone()),
                            );
                        }),
                        switch("")
                            .model(en_sig)
                            .on_cx::<ToggleChanged>(move |_, _, cx| {
                                send_action(cx, RssAction::ToggleRssRuleEnabled(id_toggle.clone()));
                            }),
                    ));

                view::widget(subtle_row(
                    SpacingStep::Md,
                    SpacingStep::Md,
                    SpacingStep::Sm,
                ))
                .children((info_col, controls))
                .into_any()
            })
            .collect();

        view::widget(surface_card(SpacingStep::Sm))
            .children(rows)
            .into_any()
    };

    let hits_panel = if app.rss.store.seen_episodes.is_empty() {
        None
    } else {
        let hit_rows: Vec<view::AnyView> =
            app.rss
                .store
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
                    view::widget(subtle_row(
                        SpacingStep::Sm,
                        SpacingStep::Md,
                        SpacingStep::Sm,
                    ))
                    .children((
                        view::widget(Stack::column(0.0).gap_step(SpacingStep::Xxs).with_layout(
                            |l| {
                                l.flex_grow = Some(1.0);
                                l.min_width = Some(LengthSpec::Px(0.0));
                            },
                        ))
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
                            app.rss.store.seen_episodes.len()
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
        .children((view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Md)
                .width(LengthSpec::Fill),
        )
        .children(content_col),))
        .into_any()
}

fn build_task_table(app: &AninekoApp) -> view::AnyView {
    let tasks = app.filtered_downloads();
    // The highlight marks the task shown in the inspector, so it goes away with it.
    let selected_id = app
        .downloads
        .selected_id
        .as_ref()
        .filter(|_| app.downloads.inspector_open);

    let header_row = view::widget(TableRow::new().style(table_row_style(true))).children((
        table_header_cell("任务", None),
        table_header_cell("状态", Some(56.0)),
        table_header_cell("进度", Some(120.0)),
        table_header_cell("大小", Some(72.0)),
        table_header_cell("速度", Some(80.0)),
        table_header_cell("剩余时间", Some(64.0)),
        table_header_cell("操作", Some(ROW_ACTIONS_WIDTH)),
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
            let selecting = app.downloads.selection.is_some();
            let selected = match &app.downloads.selection {
                Some(selection) => selection.contains(&task.id),
                None => selected_id == Some(&task.id),
            };
            let intent_label = match task.intent {
                StorageIntent::StreamCache => "流缓存",
                StorageIntent::PermanentLibrary => "永久库",
            };
            let pct = format!("{:.0}%", task.progress * 100.0);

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

            let mut title_txt = styled_text(
                task.name.clone(),
                TypeRole::Body,
                if selected {
                    TextWeight::Semibold
                } else {
                    TextWeight::Regular
                },
                None,
                Some(1),
            );
            {
                let l = Arc::make_mut(&mut title_txt.style.layout);
                l.flex_shrink = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
            }
            let title_row = view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingStep::Xs)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                        l.min_width = Some(LengthSpec::Px(0.0));
                        l.overflow_x = OverflowSpec::Hidden;
                    }),
            )
            .with(|row| {
                if selecting {
                    row.add(accent_icon_glyph(
                        if selected {
                            SQUARE_CHECK_ICON
                        } else {
                            SQUARE_ICON
                        },
                        16.0,
                    ));
                }
                row.add(view::widget(title_txt));
                row.add(quiet_badge(
                    intent_label,
                    SemanticColorRole::Subtle,
                    SemanticColorRole::Muted,
                ));
            });

            let name_col = view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Xxs)
                    .with_layout(|l| {
                        l.flex_grow = Some(1.0);
                        l.flex_basis = Some(LengthSpec::Px(0.0));
                        l.min_width = Some(LengthSpec::Px(136.0));
                        l.overflow_x = OverflowSpec::Hidden;
                        l.align_items = AlignSpec::Stretch;
                        l.pointer_events = Some(PointerEventsSpec::None);
                    }),
            )
            .with(|col| {
                col.add(title_row);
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

            let progress_bar = progress(1.0)
                .value(f64::from(task.progress).clamp(0.0, 1.0))
                .thickness(4.0)
                .track(SemanticColorRole::Subtle)
                .fill(state_color.unwrap_or(SemanticColorRole::Accent));
            let progress_wrap = view::widget(Stack::row(0.0).with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Center;
            }))
            .children((progress_bar,));
            let mut pct_txt = meta_text(pct, SemanticColorRole::Muted);
            {
                let l = Arc::make_mut(&mut pct_txt.style.layout);
                l.white_space = WhiteSpaceSpec::Nowrap;
                l.flex_shrink = Some(0.0);
            }
            let progress_cell = view::widget(
                Stack::row(6.0)
                    .width(LengthSpec::Px(120.0))
                    .with_layout(|l| {
                        l.flex_shrink = Some(0.0);
                        l.align_items = AlignSpec::Center;
                        l.pointer_events = Some(PointerEventsSpec::None);
                    }),
            )
            .children((progress_wrap, view::widget(pct_txt)));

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
            let is_finished = is_completed || task.state == DownloadState::Seeding;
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

            let more = view::widget(
                ActionMenu::new()
                    .trigger_icon(DOTS_ICON, "更多任务操作")
                    .compact_trigger(true)
                    .trigger_kind(ButtonKind::Ghost)
                    .placement(PopoverPlacement::Bottom),
            )
            .with(|menu| {
                menu.add(
                    view::widget(ActionMenuItem::new("打开所在目录").leading(FOLDER_OPEN_ICON))
                        .on_cx::<Activate>(move |_, _, cx| {
                            cx.dispatch_program_all(UiMsg::OpenLocalPath(open_target.clone()));
                        }),
                );
                if task.intent == StorageIntent::StreamCache && is_finished {
                    let tid = tid.clone();
                    menu.add(
                        view::widget(ActionMenuItem::new("归档到永久库").leading(LINK_ICON))
                            .on_cx::<Activate>(move |_, _, cx| {
                                send_action(cx, DownloadAction::HardlinkDownload(tid.clone()));
                            }),
                    );
                }
                let tid = tid.clone();
                menu.add(
                    view::widget(ActionMenuItem::new("删除任务…").leading(TRASH_ICON))
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(cx, DownloadAction::OpenDeleteDownloadDialog(tid.clone()));
                        }),
                );
            });

            let actions_wrap = view::widget(
                Stack::row(2.0)
                    .width(LengthSpec::Px(ROW_ACTIONS_WIDTH))
                    .with_layout(|l| {
                        l.flex_shrink = Some(0.0);
                        l.align_items = AlignSpec::Center;
                    }),
            )
            .children((
                view::widget(play_btn).on_cx::<Activate>({
                    let tid = tid.clone();
                    move |_, _, cx| send_action(cx, DownloadAction::PlayDownloadTask(tid.clone()))
                }),
                view::widget(toggle_btn).on_cx::<Activate>({
                    let tid = tid.clone();
                    move |_, _, cx| {
                        if is_error || is_paused {
                            send_action(cx, DownloadAction::ResumeDownload(tid.clone()));
                        } else {
                            send_action(cx, DownloadAction::PauseDownload(tid.clone()));
                        }
                    }
                }),
                more,
            ));

            let row = view::widget(
                TableRow::new()
                    .selected(selected)
                    .style(table_row_style(false)),
            )
            .children((
                view::widget(row_hit).on_cx::<Activate>({
                    let tid = tid.clone();
                    move |_, _, cx| {
                        let id = tid.clone();
                        send_action(
                            cx,
                            if selecting {
                                DownloadAction::ToggleDownloadSelected(id)
                            } else {
                                DownloadAction::SelectDownload(id)
                            },
                        );
                    }
                }),
                name_col,
                table_passive_cell(task.state.label_zh(), 56.0, state_color),
                progress_cell,
                table_passive_cell(format_bytes(task.total_bytes), 72.0, None),
                table_passive_cell(format_speed(task.download_bps), 80.0, None),
                table_passive_cell(format_eta(task.eta_secs), 64.0, None),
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
    l.white_space = WhiteSpaceSpec::Nowrap;
    l.padding_left = Some(LengthSpec::Px(0.0));
    l.padding_right = Some(LengthSpec::Px(0.0));
    if let Some(w) = width_px {
        l.width = Some(LengthSpec::Px(w));
        l.flex_shrink = Some(0.0);
    } else {
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(136.0));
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
                    active: app.downloads.inspector_tab == tab,
                    on_select: Box::new(move |cx| {
                        send_action(cx, DownloadAction::SelectDownloadInspectorTab(tab));
                    }),
                }
            })
            .collect(),
    );

    let close_btn = view::widget(
        IconButton::new(CLOSE_ICON, "收起任务详情")
            .kind(ButtonKind::Ghost)
            .size(ControlSize::Small)
            .with_tooltip("收起"),
    )
    .on_cx::<Activate>(|_, _, cx| send_action(cx, DownloadAction::ToggleCacheInspector));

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
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_grow = Some(1.0);
            l.flex_shrink = Some(1.0);
            l.min_width = Some(LengthSpec::Px(0.0));
            l.overflow_x = OverflowSpec::Hidden;
        }))
        .children((view::widget(title_txt),)),
        insp_tabs,
        close_btn,
    ));

    let body: view::AnyView = if let Some(t) = task {
        match app.downloads.inspector_tab {
            DownloadInspectorTab::Overview => {
                build_inspector_overview(t, app.settings.download.stream_cache_quota_gib)
            }
            DownloadInspectorTab::Files => build_inspector_files(t),
            DownloadInspectorTab::Peers => build_inspector_peers(t),
            DownloadInspectorTab::Archive => build_inspector_archive(t, app.downloads.sequential),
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
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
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
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_wrap = nana_ui::runtime::FlexWrap::Wrap;
        }))
        .children((
            legend_dot_item(SemanticColorRole::Success, "已就绪"),
            legend_dot_item(SemanticColorRole::Accent, "下载中"),
            legend_dot_item(SemanticColorRole::Warning, "优先头尾"),
            legend_dot_item(SemanticColorRole::Border, "未下载"),
        )),
    ));

    let intent_str = match task.intent {
        StorageIntent::StreamCache => format!("流缓存 (LRU {quota_gib} GiB)"),
        StorageIntent::PermanentLibrary => "永久媒体库 (硬链接)".to_owned(),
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
                PropertyRow::new("peers", "连接"),
                PropertyRow::new("upload", "上传"),
                PropertyRow::new("save", "保存目录"),
            ],
        )])
        .label_width(66.0),
    )
    .children((
        view::widget(body_text(backend_short_label(task.backend))).key("engine"),
        view::widget(body_text(intent_str)).key("intent"),
        view::widget(body_text(hash_short)).key("hash"),
        view::widget(body_text(format!(
            "{} 节点 · {} 做种",
            task.connected_peers, task.connected_seeds
        )))
        .key("peers"),
        view::widget(body_text(format!(
            "{} · 分享率 {:.2}",
            format_speed(task.upload_bps),
            task.ratio
        )))
        .key("upload"),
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
                send_action(cx, DownloadAction::ResumeDownload(tid.clone()));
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
    let dl_id = task.id.clone();
    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for (file_idx, file) in task.files.iter().enumerate() {
            let active_priority = file.priority;
            let choices = [
                (FilePriority::Skip, "跳过"),
                (FilePriority::Normal, "正常"),
                (FilePriority::High, "优先"),
            ];
            let prio_tabs = capsule_tab_bar(
                choices
                    .into_iter()
                    .map(|(prio, label)| {
                        let task_id = dl_id.clone();
                        let is_active = match prio {
                            FilePriority::High => matches!(
                                active_priority,
                                FilePriority::High | FilePriority::StreamCritical
                            ),
                            other => active_priority == other,
                        };
                        CapsuleTabItem {
                            label: label.to_owned(),
                            icon: None,
                            active: is_active,
                            on_select: Box::new(move |cx| {
                                send_action(
                                    cx,
                                    DownloadAction::SetFilePriority {
                                        id: task_id.clone(),
                                        file_index: file_idx,
                                        priority: prio,
                                    },
                                );
                            }),
                        }
                    })
                    .collect(),
            );

            let row = view::widget(subtle_row(
                SpacingStep::Md,
                SpacingStep::Md,
                SpacingStep::Sm,
            ))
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
                prio_tabs,
            ));
            col.add(row);
        }
    })
    .into_any()
}

fn build_inspector_peers(task: &DownloadTaskSnapshot) -> view::AnyView {
    let trackers_col = view::widget(Stack::column(0.0).gap_step(SpacingStep::Sm).with_layout(
        |l| {
            l.flex_grow = Some(5.0);
            l.flex_basis = Some(LengthSpec::Px(0.0));
            l.min_width = Some(LengthSpec::Px(0.0));
            l.align_items = AlignSpec::Stretch;
        },
    ))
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
                view::widget(subtle_row(
                    SpacingStep::Md,
                    SpacingStep::Md,
                    SpacingStep::Sm,
                ))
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
                view::widget(subtle_row(
                    SpacingStep::Md,
                    SpacingStep::Md,
                    SpacingStep::Sm,
                ))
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
                "同盘硬链接 · 零额外空间",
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
                send_action(cx, DownloadAction::PromoteDownloadToPermanent(tid.clone()));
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
            "顺序流式下载与做种策略",
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        switch("顺序下载模式（边下边播优先头尾分片）")
            .model(seq_sig)
            .on_cx::<ToggleChanged>(|_, ev, cx| {
                send_action(cx, DownloadAction::SetSequentialDownload(ev.checked));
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
    let speed_label = format!("限速 {}", speed_limit_summary(&app.settings.download));
    let (_, cache_bytes) = app.library_storage_usage();

    let nowrap = |mut t: nana_ui::runtime::Text| {
        Arc::make_mut(&mut t.style.layout).white_space = WhiteSpaceSpec::Nowrap;
        view::widget(t)
    };

    let left_group = view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        status_dot(SemanticColorRole::Success),
        nowrap(meta_text("BT / HTTP 下载引擎", SemanticColorRole::Text)),
        compact_v_divider(),
        nowrap(muted_text(format!("DHT {} 节点", app.downloads.dht_nodes))),
        nowrap(muted_text(format!(
            "活跃任务 {}",
            app.active_download_count()
        ))),
        nowrap(muted_text(speed_label)),
        nowrap(muted_text(format!(
            "流缓存 {} / {} GiB",
            format_bytes(cache_bytes),
            app.settings.download.stream_cache_quota_gib
        ))),
    ));

    let right_group = view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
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
        compact_v_divider(),
        nowrap(muted_text(if app.downloads.free_disk_gib > 0.0 {
            format!("磁盘剩余 {:.1} GiB", app.downloads.free_disk_gib)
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
