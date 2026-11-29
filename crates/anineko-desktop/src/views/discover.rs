//! View 2: 找番 (Discover: 每日放送 / Bangumi 热门 / 番剧检索).
//!
//! Clean sub-tabs and inline filter chips directly above a dense, full-screen 5-column
//! 2:3 real Bangumi poster grid. Clicking any poster enters the unified Watch page directly.

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, DiscoverSort, DiscoverTab};
use anineko_core::AirDay;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, JustifySpec, LengthSpec, ScrollAxes, ScrollView,
    SemanticColorRole, Stack, TabOption, Tabs, TabsEvent,
};
use nana_ui::theme::{BorderWidth, TextWeight, ThemeExpr, ThemeToken, TypeRole};

use crate::design::{HAIRLINE, ghost_button, muted_text, quiet_badge, styled_text};
use crate::views::{filter_chip, filter_row_label, poster_rows, poster_tile, send_action};

const INDEX_TAGS: [&str; 8] = [
    "奇幻", "搞笑", "校园", "科幻", "恋爱", "音乐", "推理", "悬疑",
];
const INDEX_YEARS: [(&str, &str); 5] = [
    ("2026", "2026"),
    ("2025", "2025"),
    ("2024", "2024"),
    ("2023", "2023"),
    ("earlier", "更早"),
];

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let sub_tabs = view::widget(
        Tabs::new(discover_tab_key(app.discover_tab))
            .label("找番分区")
            .size(ControlSize::Small)
            .options(DiscoverTab::all().map(|t| TabOption::new(discover_tab_key(t), t.label_zh()))),
    )
    .on_cx::<TabsEvent>(|_, ev, cx| {
        if let TabsEvent::Select(val) = ev
            && let Some(tab) = key_to_discover_tab(val.as_ref())
        {
            send_action(cx, AppAction::SetDiscoverTab(tab));
        }
    });

    let source_hint = if app.bangumi_hydrated {
        "Bangumi 实时在线数据"
    } else {
        "Bangumi 本地缓存"
    };

    let top_bar = view::widget(
        Stack::row(16.0)
            .width(LengthSpec::Fill)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(28.0));
                l.padding_right = Some(LengthSpec::Px(28.0));
                l.padding_top = Some(LengthSpec::Px(10.0));
                l.padding_bottom = Some(LengthSpec::Px(10.0));
                l.flex_shrink = Some(0.0);
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.theme.border_bottom_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((sub_tabs, view::widget(muted_text(source_hint))));

    let page_content: view::AnyView = match app.discover_tab {
        DiscoverTab::Schedule => build_schedule_view(app),
        DiscoverTab::Hot => build_hot_view(app),
        DiscoverTab::Index => build_index_view(app),
    };

    let body = view::widget(
        Stack::column(16.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(28.0));
                l.padding_right = Some(LengthSpec::Px(28.0));
                l.padding_top = Some(LengthSpec::Px(16.0));
                l.padding_bottom = Some(LengthSpec::Px(28.0));
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((page_content,));

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("找番内容");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }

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
    .children((top_bar, view::widget(scroll).children((body,))))
    .into_any()
}

fn build_schedule_view(app: &AninekoApp) -> view::AnyView {
    let day_pills = view::widget(Stack::row(6.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
    }))
    .with(|row| {
        for day in AirDay::all() {
            let count = app.schedule_for_day(day).len();
            let selected = app.discover_day == day;
            let label = if count > 0 {
                format!("{} ({count})", day.label_zh())
            } else {
                day.label_zh().to_owned()
            };
            row.add(filter_chip(label, selected, move |cx| {
                send_action(cx, AppAction::SelectScheduleDay(day));
            }));
        }
    });

    let schedule_entries = app.schedule_for_day(app.discover_day);
    let tiles: Vec<view::AnyView> = schedule_entries
        .iter()
        .filter_map(|entry| {
            let subject = app.subject(entry.subject_id)?;
            let sub = if subject.total_episodes > 0 {
                format!("{} · 全 {} 话", entry.air_time, subject.total_episodes)
            } else {
                format!("{} · 更新中", entry.air_time)
            };
            Some(poster_tile(subject, Some(sub), false))
        })
        .collect();

    let grid: view::AnyView = if tiles.is_empty() {
        view::widget(muted_text("当日暂无放送记录")).into_any()
    } else {
        poster_rows(tiles, 5, 18.0, 22.0)
    };

    view::widget(
        Stack::column(16.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((day_pills, grid))
    .into_any()
}

fn build_hot_view(app: &AninekoApp) -> view::AnyView {
    let subjects = app.trending_subjects();
    let tiles: Vec<view::AnyView> = subjects
        .into_iter()
        .take(25)
        .map(|s| {
            let rank_str = s
                .rank
                .map_or_else(String::new, |r| format!("Bangumi #{r} · "));
            let ep_str = if s.total_episodes > 0 {
                format!("全 {} 话", s.total_episodes)
            } else {
                s.air_date.get(0..7).unwrap_or("连载中").to_owned()
            };
            poster_tile(s, Some(format!("{rank_str}{ep_str}")), false)
        })
        .collect();

    poster_rows(tiles, 5, 18.0, 22.0)
}

fn build_index_view(app: &AninekoApp) -> view::AnyView {
    let tag_row = view::widget(Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .with(|row| {
            row.add(filter_row_label("题材"));
            row.add(filter_chip(
                "全部",
                app.discover_tag_filter.is_none(),
                |cx| send_action(cx, AppAction::SetDiscoverTag(None)),
            ));
            for tag in INDEX_TAGS {
                let selected = app.discover_tag_filter.as_deref() == Some(tag);
                row.add(filter_chip(tag, selected, move |cx| {
                    send_action(cx, AppAction::SetDiscoverTag(Some(tag.to_owned())));
                }));
            }
        });

    let year_row = view::widget(Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .with(|row| {
            row.add(filter_row_label("年份"));
            row.add(filter_chip(
                "全部",
                app.discover_year_filter.is_none(),
                |cx| send_action(cx, AppAction::SetDiscoverYear(None)),
            ));
            for (val, label) in INDEX_YEARS {
                let selected = app.discover_year_filter.as_deref() == Some(val);
                row.add(filter_chip(label, selected, move |cx| {
                    send_action(cx, AppAction::SetDiscoverYear(Some(val.to_owned())));
                }));
            }
        });

    let sort_row = view::widget(Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .with(|row| {
            row.add(filter_row_label("排序"));
            for sort in DiscoverSort::all() {
                let selected = app.discover_sort == sort;
                row.add(filter_chip(sort.label_zh(), selected, move |cx| {
                    send_action(cx, AppAction::SetDiscoverSort(sort));
                }));
            }
        });

    let results = app.discover_index_subjects();
    let count_line = view::widget(Stack::row(10.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
    }))
    .with(|row| {
        row.add(view::widget(muted_text(format!(
            "符合条件共 {} 部",
            results.len()
        ))));
        if !app.discover_search_query.trim().is_empty() {
            row.add(quiet_badge(
                format!("搜索：{}", app.discover_search_query),
                SemanticColorRole::AccentSoft,
                SemanticColorRole::Accent,
            ));
            row.add(
                view::widget(ghost_button("清除搜索", ControlSize::Small)).on_cx::<Activate>(
                    |_, _, cx| send_action(cx, AppAction::SearchBangumi(String::new())),
                ),
            );
        }
    });

    let filters = view::widget(
        Stack::column(6.0)
            .width(LengthSpec::Fill)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_bottom = Some(LengthSpec::Px(12.0));
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.theme.border_bottom_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((tag_row, year_row, sort_row, count_line));

    let grid: view::AnyView = if results.is_empty() {
        view::widget(Stack::column(8.0).width(LengthSpec::Fill).with_layout(|l| {
            l.padding_top = Some(LengthSpec::Px(48.0));
            l.align_items = AlignSpec::Center;
        }))
        .children((view::widget(styled_text(
            "没有找到符合条件的番剧",
            TypeRole::Section,
            TextWeight::Medium,
            Some(SemanticColorRole::Muted),
            Some(1),
        )),))
        .into_any()
    } else {
        let tiles = results
            .into_iter()
            .take(25)
            .map(|s| poster_tile(s, None, false))
            .collect();
        poster_rows(tiles, 5, 18.0, 22.0)
    };

    view::widget(
        Stack::column(16.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((filters, grid))
    .into_any()
}

fn discover_tab_key(tab: DiscoverTab) -> &'static str {
    match tab {
        DiscoverTab::Schedule => "schedule",
        DiscoverTab::Hot => "hot",
        DiscoverTab::Index => "index",
    }
}

fn key_to_discover_tab(key: &str) -> Option<DiscoverTab> {
    match key {
        "schedule" => Some(DiscoverTab::Schedule),
        "hot" => Some(DiscoverTab::Hot),
        "index" => Some(DiscoverTab::Index),
        _ => None,
    }
}
