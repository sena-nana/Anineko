//! View: 放送日历 (`Route::Schedule`) — Seanime/Animeko Daily Poster Grid + Theme-Adaptive 7-Day Compact Board.
//!
//! Default `DailyGrid`: 7-day selector tabs (highlighting today) + responsive 2:3 poster grid
//! with real Bangumi covers, episode/time metadata, and watching status.
//! Optional `WeeklyCompact`: 7 clean theme-adaptive columns (`Surface` cards, zero stretched
//! background images, readable in both Dark and Light modes).

use std::sync::Arc;

use anineko_app::{AninekoApp, DiscoverAction, ScheduleViewMode, ShellAction};
use anineko_core::{AirDay, CollectionStatus, ScheduleEntry};
use nana_ui::runtime::view::{self, IntoView, empty_state};
use nana_ui::runtime::{
    Activate, AlignSpec, FlexWrap, JustifySpec, LengthSpec, OverflowSpec, PointerEventsSpec,
    PositionSpec, RadiusTier, ScrollAxes, ScrollView, SemanticColorRole, Stack, WhiteSpaceSpec,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar, status_dot, surface_card,
};
use crate::design::{
    CALENDAR_ICON, LAYOUT_GRID_ICON, LIST_ICON, muted_text, overlay_hit_button, page_header,
    quiet_badge, styled_text,
};
use crate::views::{
    POSTER_GAP_X, POSTER_GAP_Y, page_bottom_padding, poster_cols_for_width, poster_rows,
    poster_tile, send_action, titlebar_clearance,
};

pub(crate) fn view(app: &AninekoApp, content_width: f32) -> view::AnyView {
    let today = AninekoApp::today_air_day();
    let today_count = filtered_entries_for_day(app, today).len();

    let today_badge = accent_pill_badge(
        format!("今日 · {} · {today_count} 部", today.label_zh()),
        false,
    );

    let filter_tabs = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: "全部放送".into(),
            icon: None,
            active: !app.tracking.schedule_watching_only,
            on_select: Box::new(|cx| {
                send_action(cx, DiscoverAction::SetScheduleWatchingOnly(false));
            }),
        },
        CapsuleTabItem {
            label: "仅看在追".into(),
            icon: None,
            active: app.tracking.schedule_watching_only,
            on_select: Box::new(|cx| {
                send_action(cx, DiscoverAction::SetScheduleWatchingOnly(true));
            }),
        },
    ]);

    let mode_tabs = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: ScheduleViewMode::DailyGrid.label_zh().into(),
            icon: Some(LAYOUT_GRID_ICON),
            active: app.tracking.schedule_view_mode == ScheduleViewMode::DailyGrid,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    DiscoverAction::SetScheduleViewMode(ScheduleViewMode::DailyGrid),
                );
            }),
        },
        CapsuleTabItem {
            label: ScheduleViewMode::WeeklyCompact.label_zh().into(),
            icon: Some(LIST_ICON),
            active: app.tracking.schedule_view_mode == ScheduleViewMode::WeeklyCompact,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    DiscoverAction::SetScheduleViewMode(ScheduleViewMode::WeeklyCompact),
                );
            }),
        },
    ]);

    let right_controls = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_wrap = FlexWrap::Wrap;
        l.flex_shrink = Some(0.0);
    }))
    .children((filter_tabs, mode_tabs));

    let header_wrap = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .padding_step(SpacingStep::Page, SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.flex_shrink = Some(0.0);
            }),
    )
    .with(|col| {
        col.add(page_header("放送日历", Some(today_badge), right_controls));
        if app.tracking.schedule_view_mode == ScheduleViewMode::DailyGrid {
            col.add(build_day_selector_bar(app, today));
        }
    });

    let main_content = match app.tracking.schedule_view_mode {
        ScheduleViewMode::DailyGrid => build_daily_grid_body(app, content_width),
        ScheduleViewMode::WeeklyCompact => build_weekly_compact_body(app, today),
    };

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("每周放送日历");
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
    .children((
        titlebar_clearance(),
        header_wrap,
        view::widget(scroll).children((main_content,)),
    ))
    .into_any()
}

fn filtered_entries_for_day(app: &AninekoApp, day: AirDay) -> Vec<&ScheduleEntry> {
    app.schedule_for_day(day)
        .iter()
        .filter(|entry| {
            if !app.tracking.schedule_watching_only {
                return true;
            }
            app.subject(entry.subject_id).and_then(|s| s.collection)
                == Some(CollectionStatus::Watching)
        })
        .collect()
}

fn build_day_selector_bar(app: &AninekoApp, today: AirDay) -> view::AnyView {
    let day_tabs = capsule_tab_bar(
        AirDay::all()
            .into_iter()
            .map(|day| {
                let cnt = filtered_entries_for_day(app, day).len();
                let label = if day == today {
                    format!("{} · 今日 ({cnt})", day.label_zh())
                } else {
                    format!("{} ({cnt})", day.label_zh())
                };
                CapsuleTabItem {
                    label,
                    icon: None,
                    active: app.tracking.schedule_selected_day == day,
                    on_select: Box::new(move |cx| {
                        send_action(cx, DiscoverAction::SetScheduleSelectedDay(day));
                    }),
                }
            })
            .collect(),
    );

    view::widget(Stack::row(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((day_tabs,))
    .into_any()
}

fn build_daily_grid_body(app: &AninekoApp, content_width: f32) -> view::AnyView {
    let entries = filtered_entries_for_day(app, app.tracking.schedule_selected_day);
    let cols = poster_cols_for_width(content_width);

    let inner = if app.catalog.schedule.is_empty() {
        empty_state("放送日历暂未就绪")
            .message("联网后将自动拉取 Bangumi 本季每日放送表")
            .icon(CALENDAR_ICON)
            .into_any()
    } else if entries.is_empty() {
        let msg = if app.tracking.schedule_watching_only {
            "当前筛选下该日暂无正在追看的番剧，可切换「全部放送」或其他星期"
        } else {
            "该日暂无放送番剧记录"
        };
        empty_state(format!(
            "{}暂无更新",
            app.tracking.schedule_selected_day.label_zh()
        ))
        .message(msg)
        .icon(CALENDAR_ICON)
        .into_any()
    } else {
        let tiles: Vec<view::AnyView> = entries
            .iter()
            .filter_map(|entry| {
                let sub = app.subject(entry.subject_id)?;
                let air = entry.air_time.trim();
                let is_watching = sub.collection == Some(CollectionStatus::Watching);
                let mut parts = Vec::new();
                if is_watching {
                    parts.push("在追".to_owned());
                }
                if entry.latest_episode > 0 {
                    parts.push(format!("第 {} 话", entry.latest_episode));
                }
                if !air.is_empty() {
                    parts.push(air.to_owned());
                }
                let sub_line = if parts.is_empty() {
                    format!("★ {:.1}", sub.score)
                } else {
                    parts.join(" · ")
                };
                Some(poster_tile(sub, Some(sub_line), is_watching))
            })
            .collect();
        poster_rows(tiles, cols, POSTER_GAP_X, POSTER_GAP_Y)
    };

    view::widget(
        Stack::column(0.0)
            .padding_step(SpacingStep::Page, SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                page_bottom_padding(l);
            }),
    )
    .children((inner,))
    .into_any()
}

fn build_weekly_compact_body(app: &AninekoApp, today: AirDay) -> view::AnyView {
    let mut total_visible = 0usize;
    let columns: Vec<view::AnyView> = AirDay::all()
        .into_iter()
        .map(|day| {
            let entries = filtered_entries_for_day(app, day);
            total_visible += entries.len();
            build_day_column(app, day, day == today, &entries)
        })
        .collect();

    if total_visible == 0 && app.catalog.schedule.is_empty() {
        return view::widget(
            Stack::column(0.0)
                .padding_step(SpacingStep::Page, SpacingStep::Xl)
                .width(LengthSpec::Fill)
                .with_layout(|l| l.align_items = AlignSpec::Center),
        )
        .children((empty_state("放送日历暂未就绪")
            .message("联网后将自动拉取 Bangumi 本季每日放送表")
            .icon(CALENDAR_ICON)
            .into_any(),))
        .into_any();
    }

    let row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .padding_step(SpacingStep::Page, SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(1260.0));
                page_bottom_padding(l);
            }),
    )
    .children(columns);

    let mut h_scroll = ScrollView::new(ScrollAxes::Horizontal).label("7日放送简表");
    {
        let l = Arc::make_mut(&mut h_scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.min_width = Some(LengthSpec::Px(0.0));
    }
    view::widget(h_scroll).children((row,)).into_any()
}

fn build_day_column(
    app: &AninekoApp,
    day: AirDay,
    is_today: bool,
    entries: &[&ScheduleEntry],
) -> view::AnyView {
    let mut card = surface_card(SpacingStep::Sm);
    card.style = card.style.padding_step(SpacingStep::Md, SpacingStep::Md);
    if is_today {
        card.style.border = Some(SemanticColorRole::Accent);
        Arc::make_mut(&mut card.style.layout).border_width = Some(crate::design::HAIRLINE);
    }
    {
        let l = Arc::make_mut(&mut card.style.layout);
        l.position = PositionSpec::Relative;
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(168.0));
        l.align_items = AlignSpec::Stretch;
    }

    let mut day_title = styled_text(
        day.label_zh(),
        TypeRole::Body,
        TextWeight::Bold,
        if is_today {
            Some(SemanticColorRole::Accent)
        } else {
            None
        },
        Some(1),
    );
    Arc::make_mut(&mut day_title.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    let count_badge = if is_today {
        accent_pill_badge("今日", true)
    } else {
        quiet_badge(
            entries.len().to_string(),
            SemanticColorRole::Subtle,
            SemanticColorRole::Muted,
        )
    };

    let col_header = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
            }),
    )
    .children((view::widget(day_title), count_badge));

    let items_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xxs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .with(|col| {
        if entries.is_empty() {
            col.add(
                view::widget(
                    Stack::column(0.0)
                        .padding_step(SpacingStep::Sm, SpacingStep::Lg)
                        .width(LengthSpec::Fill)
                        .with_layout(|l| l.align_items = AlignSpec::Center),
                )
                .children((view::widget(muted_text("暂无更新")),)),
            );
            return;
        }
        for entry in entries {
            col.add(schedule_compact_row(app, entry));
        }
    });

    view::widget(card)
        .with(|c| {
            if is_today {
                c.add(view::widget(
                    Stack::row(0.0)
                        .width(LengthSpec::Fill)
                        .height(LengthSpec::Px(3.0))
                        .surface(SemanticColorRole::Accent)
                        .with_layout(|l| {
                            l.position = PositionSpec::Absolute;
                            l.offset_left = Some(LengthSpec::Px(0.0));
                            l.offset_right = Some(LengthSpec::Px(0.0));
                            l.offset_top = Some(LengthSpec::Px(0.0));
                            l.pointer_events = Some(PointerEventsSpec::None);
                        }),
                ));
            }
            c.add(col_header);
            c.add(items_col);
        })
        .into_any()
}

fn schedule_compact_row(app: &AninekoApp, entry: &ScheduleEntry) -> view::AnyView {
    let subject_id = entry.subject_id;
    let is_watching =
        app.subject(subject_id).and_then(|s| s.collection) == Some(CollectionStatus::Watching);

    let display_name = app
        .subject(subject_id)
        .map(|s| s.display_title())
        .or_else(|| {
            let cn = entry.title_cn.trim();
            (!cn.is_empty()).then_some(cn)
        })
        .unwrap_or(entry.title.as_str());

    let mut title_txt = styled_text(
        display_name,
        TypeRole::Meta,
        if is_watching {
            TextWeight::Semibold
        } else {
            TextWeight::Medium
        },
        None,
        Some(1),
    );
    {
        let l = Arc::make_mut(&mut title_txt.style.layout);
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.overflow_x = OverflowSpec::Hidden;
        l.text_overflow_ellipsis = true;
        l.pointer_events = Some(PointerEventsSpec::None);
    }

    let trailing_str = if entry.latest_episode > 0 {
        format!("E{}", entry.latest_episode)
    } else if entry.score > 0.0 {
        format!("★ {:.1}", entry.score)
    } else {
        String::new()
    };

    let hit = overlay_hit_button(
        format!("查看 {display_name} 详情"),
        Some(RadiusTier::Sm),
        |s| {
            s.interaction.hovered.background = Some(SemanticColorRole::Hover);
            s.interaction.pressed.background = Some(SemanticColorRole::Active);
        },
    );

    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .padding_step(SpacingStep::Xs, SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .radius(RadiusTier::Sm)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.align_items = AlignSpec::Center;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .with(|r| {
        r.add(view::widget(hit).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, ShellAction::OpenAnimeDetail(subject_id));
        }));
        if is_watching {
            r.add(status_dot(SemanticColorRole::Accent));
        }
        r.add(view::widget(title_txt));
        if !trailing_str.is_empty() {
            let mut sub_txt = muted_text(trailing_str);
            {
                let l = Arc::make_mut(&mut sub_txt.style.layout);
                l.white_space = WhiteSpaceSpec::Nowrap;
                l.flex_shrink = Some(0.0);
                l.pointer_events = Some(PointerEventsSpec::None);
            }
            r.add(view::widget(sub_txt));
        }
    })
    .into_any()
}
