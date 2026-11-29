//! View 2: 找番 (Discover: 每日放送 / Bangumi 热门 / 番剧检索 — Anineko Clear Azure Blue Capsule).
//!
//! Lively azure blue capsule sub-tabs + weekday/filter pills directly above a full-width
//! 5-column real Bangumi 2:3 poster wall (`RadiusTier::Lg` 15px corners).

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, DiscoverSort, DiscoverTab};
use anineko_core::AirDay;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, JustifySpec, LengthSpec, RadiusTier, ScrollAxes, ScrollView,
    SemanticColorRole, Stack, WhiteSpaceSpec,
};
use nana_ui::theme::{TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar, filter_pill, status_dot, surface_panel,
};
use crate::design::{
    CLOCK_ICON, FILTER_ICON, FLAME_ICON, ghost_button, meta_text, muted_text, styled_text,
};
use crate::views::{filter_row_label, poster_rows, poster_tile, send_action};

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
    // Azure blue capsule sub-tabs: 每日放送 / Bangumi 热门 / 番剧检索
    let sub_tabs = capsule_tab_bar(
        DiscoverTab::all()
            .into_iter()
            .map(|t| {
                let icon = match t {
                    DiscoverTab::Schedule => CLOCK_ICON,
                    DiscoverTab::Hot => FLAME_ICON,
                    DiscoverTab::Index => FILTER_ICON,
                };
                CapsuleTabItem {
                    label: t.label_zh().to_owned(),
                    icon: Some(icon),
                    active: app.discover_tab == t,
                    on_select: Box::new(move |cx| {
                        send_action(cx, AppAction::SetDiscoverTab(t));
                    }),
                }
            })
            .collect(),
    );

    let source_hint = if app.bangumi_hydrated {
        "Bangumi 实时在线数据"
    } else {
        "Bangumi 本地缓存"
    };
    let mut hint_text = meta_text(source_hint, SemanticColorRole::Muted);
    Arc::make_mut(&mut hint_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    let source_pill = view::widget(
        Stack::row(7.0)
            .surface(SemanticColorRole::Surface)
            .border(SemanticColorRole::BorderSoft, 1.0)
            .radius(RadiusTier::Full)
            .with_layout(|l| {
                l.height = Some(LengthSpec::Px(30.0));
                l.padding_left = Some(LengthSpec::Px(12.0));
                l.padding_right = Some(LengthSpec::Px(12.0));
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        status_dot(if app.bangumi_hydrated {
            SemanticColorRole::Success
        } else {
            SemanticColorRole::Muted
        }),
        view::widget(hint_text),
    ));

    let top_bar = view::widget(Stack::row(16.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
        l.padding_left = Some(LengthSpec::Px(24.0));
        l.padding_right = Some(LengthSpec::Px(24.0));
        l.padding_top = Some(LengthSpec::Px(16.0));
        l.padding_bottom = Some(LengthSpec::Px(12.0));
        l.flex_shrink = Some(0.0);
    }))
    .children((sub_tabs, source_pill));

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
                l.padding_left = Some(LengthSpec::Px(24.0));
                l.padding_right = Some(LengthSpec::Px(24.0));
                l.padding_top = Some(LengthSpec::Px(4.0));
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
    let day_pills = capsule_tab_bar(
        AirDay::all()
            .into_iter()
            .map(|day| {
                let count = app.schedule_for_day(day).len();
                let label = if count > 0 {
                    format!("{} ({count})", day.label_zh())
                } else {
                    day.label_zh().to_owned()
                };
                CapsuleTabItem {
                    label,
                    icon: None,
                    active: app.discover_day == day,
                    on_select: Box::new(move |cx| {
                        send_action(cx, AppAction::SelectScheduleDay(day));
                    }),
                }
            })
            .collect(),
    );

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
        view::widget(surface_panel(8.0).with_layout(|l| {
            l.padding_top = Some(LengthSpec::Px(48.0));
            l.padding_bottom = Some(LengthSpec::Px(48.0));
            l.align_items = AlignSpec::Center;
        }))
        .children((view::widget(muted_text("当日暂无放送记录")),))
        .into_any()
    } else {
        poster_rows(tiles, 5, 18.0, 22.0)
    };

    view::widget(
        Stack::column(16.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Start;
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
            row.add(filter_pill(
                "全部",
                app.discover_tag_filter.is_none(),
                |cx| send_action(cx, AppAction::SetDiscoverTag(None)),
            ));
            for tag in INDEX_TAGS {
                let selected = app.discover_tag_filter.as_deref() == Some(tag);
                row.add(filter_pill(tag, selected, move |cx| {
                    send_action(cx, AppAction::SetDiscoverTag(Some(tag.to_owned())))
                }));
            }
        });

    let year_row = view::widget(Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .with(|row| {
            row.add(filter_row_label("年份"));
            row.add(filter_pill(
                "全部",
                app.discover_year_filter.is_none(),
                |cx| send_action(cx, AppAction::SetDiscoverYear(None)),
            ));
            for (val, label) in INDEX_YEARS {
                let selected = app.discover_year_filter.as_deref() == Some(val);
                row.add(filter_pill(label, selected, move |cx| {
                    send_action(cx, AppAction::SetDiscoverYear(Some(val.to_owned())))
                }));
            }
        });

    let sort_row = view::widget(Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .with(|row| {
            row.add(filter_row_label("排序"));
            for sort in DiscoverSort::all() {
                let selected = app.discover_sort == sort;
                row.add(filter_pill(sort.label_zh(), selected, move |cx| {
                    send_action(cx, AppAction::SetDiscoverSort(sort))
                }));
            }
        });

    let results = app.discover_index_subjects();
    let count_line = view::widget(Stack::row(10.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.padding_top = Some(LengthSpec::Px(2.0));
    }))
    .with(|row| {
        row.add(view::widget(muted_text(format!(
            "符合条件共 {} 部",
            results.len()
        ))));
        if !app.discover_search_query.trim().is_empty() {
            row.add(accent_pill_badge(
                format!("搜索：{}", app.discover_search_query),
                false,
            ));
            row.add(
                view::widget(ghost_button("清除搜索", ControlSize::Small)).on_cx::<Activate>(
                    |_, _, cx| send_action(cx, AppAction::SearchBangumi(String::new())),
                ),
            );
        }
    });

    let filters_card = view::widget(surface_panel(8.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(16.0));
        l.padding_right = Some(LengthSpec::Px(16.0));
        l.padding_top = Some(LengthSpec::Px(14.0));
        l.padding_bottom = Some(LengthSpec::Px(14.0));
    }))
    .children((tag_row, year_row, sort_row, count_line));

    let grid: view::AnyView = if results.is_empty() {
        view::widget(surface_panel(8.0).with_layout(|l| {
            l.padding_top = Some(LengthSpec::Px(48.0));
            l.padding_bottom = Some(LengthSpec::Px(48.0));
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
    .children((filters_card, grid))
    .into_any()
}
