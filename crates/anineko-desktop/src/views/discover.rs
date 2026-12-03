//! View 2: 找番 (Streaming Discover Hub: 精选推荐 / 按季度 / 每日放送 / 分类索引).
//!
//! Clear-azure-blue capsule identity with real Bangumi seasonal, genre, same-type recommendation,
//! and top-ranked 5-column 2:3 poster walls (`RadiusTier::Lg` 15px corners).

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, DISCOVER_GENRES, DiscoverQuarter, DiscoverSeasonYear, DiscoverSort,
    DiscoverTab,
};
use anineko_core::{AirDay, BangumiSubject};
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
    CALENDAR_ICON, CLOCK_ICON, FILTER_ICON, SPARKLES_ICON, ghost_button, meta_text, muted_text,
    section_title, styled_text,
};
use crate::views::{filter_row_label, poster_rows, poster_tile, send_action};

const QUICK_FEATURED_SEASONS: [(DiscoverSeasonYear, DiscoverQuarter, &str); 4] = [
    (DiscoverSeasonYear::Y2026, DiscoverQuarter::Autumn, "2026秋"),
    (DiscoverSeasonYear::Y2026, DiscoverQuarter::Summer, "2026夏"),
    (DiscoverSeasonYear::Y2026, DiscoverQuarter::Spring, "2026春"),
    (DiscoverSeasonYear::Y2026, DiscoverQuarter::Winter, "2026冬"),
];

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    // Left azure blue capsule sub-tabs: 精选推荐 | 按季度 | 每日放送 | 分类索引
    let sub_tabs = capsule_tab_bar(
        DiscoverTab::all()
            .into_iter()
            .map(|t| {
                let icon = match t {
                    DiscoverTab::Featured => SPARKLES_ICON,
                    DiscoverTab::Seasonal => CALENDAR_ICON,
                    DiscoverTab::Schedule => CLOCK_ICON,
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

    let count = app.catalog.subjects.len();
    let source_hint = if app.bangumi_hydrating || app.has_pending_discover_queries() {
        format!("Bangumi 同步中… · {count} 部")
    } else if app.bangumi_hydrated {
        format!("Bangumi 实时在线 · {count} 部")
    } else if count == 0 {
        "Bangumi 暂未加载（请检查网络）".to_owned()
    } else {
        format!("Bangumi 本地缓存 · {count} 部")
    };
    let mut hint_text = meta_text(source_hint, SemanticColorRole::Muted);
    Arc::make_mut(&mut hint_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    let dot_role = if app.bangumi_hydrating || app.has_pending_discover_queries() {
        SemanticColorRole::Accent
    } else if app.bangumi_hydrated {
        SemanticColorRole::Success
    } else {
        SemanticColorRole::Muted
    };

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
    .children((status_dot(dot_role), view::widget(hint_text)));

    let top_bar = view::widget(Stack::row(16.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
        l.padding_left = Some(LengthSpec::Px(24.0));
        l.padding_right = Some(LengthSpec::Px(24.0));
        l.padding_top = Some(LengthSpec::Px(12.0));
        l.padding_bottom = Some(LengthSpec::Px(8.0));
        l.flex_shrink = Some(0.0);
    }))
    .children((sub_tabs, source_pill));

    let page_content: view::AnyView = match app.discover_tab {
        DiscoverTab::Featured => build_featured_view(app),
        DiscoverTab::Seasonal => build_seasonal_view(app),
        DiscoverTab::Schedule => build_schedule_view(app),
        DiscoverTab::Index => build_index_view(app),
    };

    let body = view::widget(
        Stack::column(18.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(24.0));
                l.padding_right = Some(LengthSpec::Px(24.0));
                l.padding_top = Some(LengthSpec::Px(10.0));
                l.padding_bottom = Some(LengthSpec::Px(32.0));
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

// ============================================================================
// Tab 1: 精选推荐 (Streaming Curated Editorial Shelves)
// ============================================================================

fn build_featured_view(app: &AninekoApp) -> view::AnyView {
    let shelf_seasonal = build_featured_seasonal_shelf(app);
    let shelf_same_type = build_featured_same_type_shelf(app);
    let shelf_genre = build_featured_genre_shelf(app);
    let shelf_top_ranked = build_featured_top_ranked_shelf(app);

    view::widget(
        Stack::column(18.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((
        shelf_seasonal,
        shelf_same_type,
        shelf_genre,
        shelf_top_ranked,
    ))
    .into_any()
}

/// Shelf 1: 「当季新番」 with quick inline 2026 season pills + `按季度浏览 →`.
fn build_featured_seasonal_shelf(app: &AninekoApp) -> view::AnyView {
    let active_year = app.discover_season_year;
    let active_quarter = app.discover_quarter;

    let left = view::widget(Stack::row(8.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.min_width = Some(LengthSpec::Px(0.0));
        l.flex_grow = Some(1.0);
    }))
    .with(|row| {
        row.add(shelf_heading("当季新番"));
        for (year, quarter, label) in QUICK_FEATURED_SEASONS {
            let selected = active_year == year && active_quarter == quarter;
            row.add(filter_pill(label, selected, move |cx| {
                send_action(cx, AppAction::SelectFeaturedSeason { year, quarter });
            }));
        }
    });

    let action_btn = shelf_more_button("按季度浏览 →", move |cx| {
        send_action(
            cx,
            AppAction::BrowseDiscoverSeason {
                year: active_year,
                quarter: active_quarter,
            },
        );
    });

    let header = shelf_header_row(left.into_any(), action_btn);

    let mut seasonal = app.seasonal_subjects(active_year, active_quarter);
    if seasonal.is_empty() {
        // Graceful fallback to live trending if an offline fixture lacks that specific quarter.
        seasonal = app.trending_subjects();
    }

    let tiles: Vec<view::AnyView> = seasonal
        .into_iter()
        .take(5)
        .map(|s| poster_tile(s, Some(format_seasonal_subtitle(s)), false))
        .collect();

    shelf_block(
        header,
        tiles_or_empty(
            tiles,
            if app.bangumi_hydrating {
                "正在从 Bangumi 获取实时数据…"
            } else {
                "该季度暂无番剧记录"
            },
        ),
    )
}

/// Shelf 2: 「同类型推荐 · 因为你在看《…》」 with matched genre chips + 5-column row.
fn build_featured_same_type_shelf(app: &AninekoApp) -> view::AnyView {
    let (reason, matched_tags, recommendations) = app.same_type_recommendations_detailed();
    let jump_genre = matched_tags
        .first()
        .cloned()
        .unwrap_or_else(|| "奇幻".to_owned());

    let title_text = format!("同类型推荐 · {reason}");
    let left = view::widget(Stack::row(8.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.min_width = Some(LengthSpec::Px(0.0));
        l.flex_grow = Some(1.0);
    }))
    .with(|row| {
        row.add(shelf_heading(&title_text));
        for tag in matched_tags.iter().take(3) {
            row.add(accent_pill_badge(tag.clone(), false));
        }
    });

    let action_btn = shelf_more_button("查看全部 →", move |cx| {
        send_action(cx, AppAction::BrowseDiscoverGenre(jump_genre.clone()));
    });

    let header = shelf_header_row(left.into_any(), action_btn);

    let tiles: Vec<view::AnyView> = recommendations
        .into_iter()
        .take(5)
        .map(|s| {
            let shared = app.shared_tags_with_watching(s);
            let sub = if !shared.is_empty() {
                format!("同题材 · {}", shared.join(" / "))
            } else {
                format_genre_subtitle(s)
            };
            poster_tile(s, Some(sub), false)
        })
        .collect();

    shelf_block(
        header,
        tiles_or_empty(tiles, "开始追番后将自动推荐同类型动画"),
    )
}

/// Shelf 3: 「题材探索」 with interactive genre capsule pills + live-switching 5-column poster row.
fn build_featured_genre_shelf(app: &AninekoApp) -> view::AnyView {
    let active_genre = app.featured_genre.clone();

    let left = view::widget(Stack::row(6.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.min_width = Some(LengthSpec::Px(0.0));
        l.flex_grow = Some(1.0);
    }))
    .with(|row| {
        row.add(shelf_heading("题材探索"));
        for genre in DISCOVER_GENRES {
            let selected = active_genre == genre;
            row.add(filter_pill(genre, selected, move |cx| {
                send_action(cx, AppAction::SetFeaturedGenre(genre.to_owned()));
            }));
        }
    });

    let action_btn = shelf_more_button("查看全部 →", move |cx| {
        send_action(cx, AppAction::BrowseDiscoverGenre(active_genre.clone()));
    });

    let header = shelf_header_row(left.into_any(), action_btn);

    let mut genre_items = app.featured_genre_subjects();
    if genre_items.is_empty() {
        genre_items = app.trending_subjects();
    }
    let tiles: Vec<view::AnyView> = genre_items
        .into_iter()
        .take(5)
        .map(|s| poster_tile(s, Some(format_genre_subtitle(s)), false))
        .collect();

    shelf_block(
        header,
        tiles_or_empty(tiles, "正在拉取该题材 Bangumi 番剧…"),
    )
}

/// Shelf 4: 「Bangumi 高分口碑榜」 top-ranked masterpieces with `#rank` & `★ score`.
fn build_featured_top_ranked_shelf(app: &AninekoApp) -> view::AnyView {
    let left = view::widget(Stack::row(10.0).with_layout(|l| {
        l.align_items = AlignSpec::Baseline;
        l.min_width = Some(LengthSpec::Px(0.0));
        l.flex_grow = Some(1.0);
    }))
    .children((
        shelf_heading("Bangumi 高分口碑榜"),
        view::widget(muted_text("全站评分与排名殿堂佳作")),
    ));

    let action_btn = shelf_more_button("查看全部 →", |cx| {
        send_action(cx, AppAction::BrowseDiscoverTopRanked);
    });

    let header = shelf_header_row(left.into_any(), action_btn);

    let tiles: Vec<view::AnyView> = app
        .top_ranked_subjects()
        .into_iter()
        .take(5)
        .map(|s| poster_tile(s, Some(format_rank_subtitle(s)), false))
        .collect();

    shelf_block(
        header,
        tiles_or_empty(
            tiles,
            if app.bangumi_hydrating {
                "正在从 Bangumi 获取实时数据…"
            } else {
                "暂无排名数据"
            },
        ),
    )
}

// ============================================================================
// Tab 2: 按季度 (Year × Quarter Archive + 5-Column Grid)
// ============================================================================

fn build_seasonal_view(app: &AninekoApp) -> view::AnyView {
    let year_row = view::widget(Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .with(|row| {
            row.add(filter_row_label("年份"));
            for year in DiscoverSeasonYear::seasonal_choices() {
                let selected = app.discover_season_year == year;
                row.add(filter_pill(year.label_zh(), selected, move |cx| {
                    send_action(cx, AppAction::SetDiscoverSeasonYear(year));
                }));
            }
        });

    let quarter_row = view::widget(
        Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .with(|row| {
        row.add(filter_row_label("季度"));
        for quarter in DiscoverQuarter::seasonal_choices() {
            let selected = app.discover_quarter == quarter;
            row.add(filter_pill(
                quarter.seasonal_label_zh(),
                selected,
                move |cx| {
                    send_action(cx, AppAction::SetDiscoverQuarter(quarter));
                },
            ));
        }
    });

    let results = app.seasonal_subjects(app.discover_season_year, app.discover_quarter);
    let season_caption = match (app.discover_season_year, app.discover_quarter) {
        (DiscoverSeasonYear::Earlier, _) => format!("2021 年及更早 · 共 {} 部", results.len()),
        (year, quarter) => format!(
            "{} 年 {} · 共 {} 部",
            year.label_zh(),
            quarter.seasonal_label_zh(),
            results.len()
        ),
    };

    let sort_left = view::widget(
        Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .with(|row| {
        row.add(filter_row_label("排序"));
        for sort in DiscoverSort::seasonal_choices() {
            let selected = app.discover_sort == sort;
            row.add(filter_pill(sort.seasonal_label_zh(), selected, move |cx| {
                send_action(cx, AppAction::SetDiscoverSort(sort));
            }));
        }
    });

    let mut summary_text = muted_text(season_caption);
    Arc::make_mut(&mut summary_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    let sort_row = view::widget(Stack::row(12.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
    }))
    .children((sort_left, view::widget(summary_text)));

    let filter_card = view::widget(surface_panel(8.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(16.0));
        l.padding_right = Some(LengthSpec::Px(16.0));
        l.padding_top = Some(LengthSpec::Px(12.0));
        l.padding_bottom = Some(LengthSpec::Px(12.0));
    }))
    .children((year_row, quarter_row, sort_row));

    let tiles: Vec<view::AnyView> = results
        .into_iter()
        .take(25)
        .map(|s| poster_tile(s, Some(format_seasonal_subtitle(s)), false))
        .collect();

    let empty_hint = if app.has_pending_discover_queries() {
        "正在从 Bangumi 获取该季度番剧…"
    } else {
        "该季度暂未检索到番剧，可切换其他年份或季度"
    };

    view::widget(
        Stack::column(16.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((filter_card, tiles_or_empty(tiles, empty_hint)))
    .into_any()
}

// ============================================================================
// Tab 3: 每日放送 (Mon–Sun Broadcast Schedule)
// ============================================================================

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

    view::widget(
        Stack::column(16.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Start;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((day_pills, tiles_or_empty(tiles, "当日暂无放送记录")))
    .into_any()
}

// ============================================================================
// Tab 4: 分类索引 (Multi-Faceted Streaming Index Filter Panel + 5-Column Grid)
// ============================================================================

fn build_index_view(app: &AninekoApp) -> view::AnyView {
    let genre_row = view::widget(
        Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .with(|row| {
        row.add(filter_row_label("类型"));
        row.add(filter_pill("全部", app.discover_genre.is_none(), |cx| {
            send_action(cx, AppAction::SetDiscoverGenre(None))
        }));
        for genre in DISCOVER_GENRES {
            let selected = app.discover_genre.as_deref() == Some(genre);
            row.add(filter_pill(genre, selected, move |cx| {
                send_action(cx, AppAction::SetDiscoverGenre(Some(genre.to_owned())));
            }));
        }
    });

    let year_row = view::widget(Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .with(|row| {
            row.add(filter_row_label("年份"));
            for year in DiscoverSeasonYear::all() {
                let selected = app.discover_index_year == year;
                row.add(filter_pill(year.label_zh(), selected, move |cx| {
                    send_action(cx, AppAction::SetDiscoverIndexYear(year));
                }));
            }
        });

    let quarter_row = view::widget(
        Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .with(|row| {
        row.add(filter_row_label("季度"));
        for quarter in DiscoverQuarter::all() {
            let selected = app.discover_index_quarter == quarter;
            row.add(filter_pill(quarter.label_zh(), selected, move |cx| {
                send_action(cx, AppAction::SetDiscoverIndexQuarter(quarter));
            }));
        }
    });

    let results = app.filtered_index_subjects();

    let sort_left = view::widget(
        Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .with(|row| {
        row.add(filter_row_label("排序"));
        for sort in DiscoverSort::all() {
            let selected = app.discover_sort == sort;
            row.add(filter_pill(sort.label_zh(), selected, move |cx| {
                send_action(cx, AppAction::SetDiscoverSort(sort));
            }));
        }
    });

    let status_right = view::widget(Stack::row(8.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .with(|row| {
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
        let mut count_text = muted_text(format!("符合条件共 {} 部", results.len()));
        Arc::make_mut(&mut count_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;
        row.add(view::widget(count_text));
    });

    let sort_row = view::widget(Stack::row(12.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
    }))
    .children((sort_left, status_right));

    let filters_card = view::widget(surface_panel(8.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(16.0));
        l.padding_right = Some(LengthSpec::Px(16.0));
        l.padding_top = Some(LengthSpec::Px(12.0));
        l.padding_bottom = Some(LengthSpec::Px(12.0));
    }))
    .children((genre_row, year_row, quarter_row, sort_row));

    let tiles: Vec<view::AnyView> = results
        .into_iter()
        .take(25)
        .map(|s| {
            let sub = if app.discover_sort == DiscoverSort::Rank {
                format_rank_subtitle(s)
            } else {
                format_seasonal_subtitle(s)
            };
            poster_tile(s, Some(sub), false)
        })
        .collect();

    let empty_hint = if app.has_pending_discover_queries() {
        "正在向 Bangumi 检索符合条件的番剧…"
    } else {
        "没有找到符合条件的番剧"
    };

    view::widget(
        Stack::column(16.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((filters_card, tiles_or_empty(tiles, empty_hint)))
    .into_any()
}

// ============================================================================
// Shared Editorial Shelf & Caption Helpers
// ============================================================================

fn shelf_heading(title: &str) -> view::AnyView {
    let mut t = section_title(title);
    Arc::make_mut(&mut t.style.layout).white_space = WhiteSpaceSpec::Nowrap;
    view::widget(t).into_any()
}

fn shelf_more_button(
    label: &str,
    on_click: impl Fn(&mut nana_ui::runtime::ViewContext<'_, nana_ui::runtime::Button>) + Send + 'static,
) -> view::AnyView {
    let mut btn = ghost_button(label, ControlSize::Small);
    btn.style.foreground = Some(SemanticColorRole::AccentOnSoft);
    btn.style.radius = Some(RadiusTier::Full);
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.height = Some(LengthSpec::Px(28.0));
        l.min_height = Some(LengthSpec::Px(28.0));
        l.padding_left = Some(LengthSpec::Px(10.0));
        l.padding_right = Some(LengthSpec::Px(10.0));
        l.flex_shrink = Some(0.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

fn shelf_header_row(left: view::AnyView, trailing: view::AnyView) -> view::AnyView {
    view::widget(Stack::row(12.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((left, trailing))
    .into_any()
}

fn shelf_block(header: view::AnyView, content: view::AnyView) -> view::AnyView {
    view::widget(
        Stack::column(10.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((header, content))
    .into_any()
}

fn tiles_or_empty(tiles: Vec<view::AnyView>, empty_label: &str) -> view::AnyView {
    if tiles.is_empty() {
        view::widget(surface_panel(8.0).with_layout(|l| {
            l.padding_top = Some(LengthSpec::Px(44.0));
            l.padding_bottom = Some(LengthSpec::Px(44.0));
            l.align_items = AlignSpec::Center;
        }))
        .children((view::widget(styled_text(
            empty_label,
            TypeRole::Body,
            TextWeight::Medium,
            Some(SemanticColorRole::Muted),
            Some(1),
        )),))
        .into_any()
    } else {
        poster_rows(tiles, 5, 18.0, 22.0)
    }
}

fn format_seasonal_subtitle(s: &BangumiSubject) -> String {
    let ep = if s.total_episodes > 0 {
        format!("全 {} 话", s.total_episodes)
    } else {
        "连载中".into()
    };
    if let Some(ym) = s.air_date.get(0..7).filter(|d| !d.trim().is_empty()) {
        format!("{ym} · {ep}")
    } else {
        ep
    }
}

fn format_genre_subtitle(s: &BangumiSubject) -> String {
    let tags: Vec<&str> = s
        .tags
        .iter()
        .map(String::as_str)
        .filter(|t| {
            let trimmed = t.trim();
            !trimmed.is_empty()
                && !trimmed.starts_with("20")
                && !matches!(trimmed, "TV" | "日本" | "漫改" | "轻改" | "原创")
        })
        .take(2)
        .collect();
    if !tags.is_empty() {
        let joined = tags.join(" / ");
        if let Some(year) = s.air_date.get(0..4).filter(|y| !y.trim().is_empty()) {
            return format!("{year} · {joined}");
        }
        return joined;
    }
    format_seasonal_subtitle(s)
}

fn format_rank_subtitle(s: &BangumiSubject) -> String {
    let rank_str = s
        .rank
        .map_or_else(String::new, |r| format!("Bangumi #{r} · "));
    let ep_str = if s.total_episodes > 0 {
        format!("全 {} 话", s.total_episodes)
    } else {
        s.air_date.get(0..7).unwrap_or("高分佳作").to_owned()
    };
    format!("{rank_str}{ep_str}")
}
