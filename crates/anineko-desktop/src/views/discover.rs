//! View 2: 找番 (Streaming Discover Hub: 精选推荐 / 按季度 / 分类索引).
//!
//! Seanime-inspired Spotlight Hero Banner + 6-column 2:3 dense Bangumi poster walls.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, DISCOVER_GENRES, DiscoverQuarter, DiscoverSeasonYear, DiscoverSort,
    DiscoverTab, Route,
};
use anineko_core::BangumiSubject;
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, empty_state, heading_row};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, FlexWrap, IconButton, JustifySpec, LengthSpec, ScrollAxes,
    ScrollView, SemanticColorRole, Stack, StatusBadge, StatusTone, WhiteSpaceSpec,
};
use nana_ui::theme::SpacingStep;

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar, filter_pill, surface_card,
};
use crate::design::{
    CALENDAR_ICON, CHEVRON_LEFT_ICON, CHEVRON_RIGHT_ICON, DISCOVER_ICON, FILTER_ICON, PLAY_ICON,
    SPARKLES_ICON, apply_badge_dark_scrim_style, ghost_button, media_primary_button,
    media_secondary_button, muted_text, secondary_button, section_title,
};
use crate::views::{
    POSTER_GAP_X, POSTER_GAP_Y, filter_row_label, hero_banner_card, page_bottom_padding,
    poster_cols_for_width, poster_rows, poster_tile, send_action, titlebar_clearance,
};

const QUICK_FEATURED_SEASONS: [(DiscoverSeasonYear, DiscoverQuarter, &str); 4] = [
    (DiscoverSeasonYear::Y2026, DiscoverQuarter::Autumn, "2026秋"),
    (DiscoverSeasonYear::Y2026, DiscoverQuarter::Summer, "2026夏"),
    (DiscoverSeasonYear::Y2026, DiscoverQuarter::Spring, "2026春"),
    (DiscoverSeasonYear::Y2026, DiscoverQuarter::Winter, "2026冬"),
];

pub(crate) fn view(app: &AninekoApp, content_width: f32) -> view::AnyView {
    if app.discover_tab == DiscoverTab::Schedule {
        return crate::views::schedule::view(app);
    }

    let sub_tabs = capsule_tab_bar(
        DiscoverTab::all()
            .into_iter()
            .map(|t| {
                let icon = match t {
                    DiscoverTab::Featured => SPARKLES_ICON,
                    DiscoverTab::Seasonal => CALENDAR_ICON,
                    DiscoverTab::Schedule => CALENDAR_ICON,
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
    let show_source_pill =
        app.bangumi_hydrating || app.has_pending_discover_queries() || count == 0;
    let schedule_btn =
        view::widget(secondary_button("放送日历 →", ControlSize::Small).icon(CALENDAR_ICON))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::Navigate(Route::Schedule)));

    let mut right_items: Vec<view::AnyView> = vec![schedule_btn.into_any()];
    if show_source_pill {
        let (source_hint, tone) = if app.bangumi_hydrating || app.has_pending_discover_queries() {
            (format!("Bangumi 同步中… · {count} 部"), StatusTone::Info)
        } else {
            ("Bangumi 暂未加载（请检查网络）".to_owned(), StatusTone::Neutral)
        };
        let mut status_badge = StatusBadge::new(source_hint, tone);
        Arc::make_mut(&mut status_badge.style.layout).flex_shrink = Some(0.0);
        right_items.push(view::widget(status_badge).into_any());
    }

    let right_group = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children(right_items);

    let top_bar = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Lg)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((sub_tabs, right_group))
    .into_any();

    let cols = poster_cols_for_width(content_width);
    let root_content = match app.discover_tab {
        DiscoverTab::Featured => build_featured_view(app, top_bar, cols),
        DiscoverTab::Seasonal => build_subpage_scroll_body(top_bar, build_seasonal_view(app, cols)),
        DiscoverTab::Index => build_subpage_scroll_body(top_bar, build_index_view(app, cols)),
        DiscoverTab::Schedule => unreachable!(),
    };

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("找番内容");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }

    view::widget(scroll).children((root_content,)).into_any()
}

fn build_subpage_scroll_body(top_bar: view::AnyView, content: view::AnyView) -> view::AnyView {
    let padded = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xl)
            .padding_step(SpacingStep::Page, SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                page_bottom_padding(l);
            }),
    )
    .children((top_bar, content))
    .into_any();

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((titlebar_clearance(), padded))
    .into_any()
}

// ============================================================================
// Tab 1: 精选推荐 (Streaming Curated Editorial Shelves)
// ============================================================================

fn build_featured_view(
    app: &AninekoApp,
    top_bar: view::AnyView,
    cols: usize,
) -> view::AnyView {
    let spotlight = build_discover_spotlight_hero(app);
    let shelf_seasonal = build_featured_seasonal_shelf(app, cols);
    let shelf_same_type = build_featured_same_type_shelf(app, cols);
    let shelf_genre = build_featured_genre_shelf(app, cols);
    let shelf_top_ranked = build_featured_top_ranked_shelf(app, cols);

    let shelves = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xxxl)
            .padding_step(SpacingStep::Page, SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                page_bottom_padding(l);
            }),
    )
    .children((
        top_bar,
        shelf_seasonal,
        shelf_same_type,
        shelf_genre,
        shelf_top_ranked,
    ))
    .into_any();

    let mut root_children: Vec<view::AnyView> = Vec::new();
    if let Some(hero) = spotlight {
        root_children.push(hero);
    } else {
        root_children.push(titlebar_clearance());
    }
    root_children.push(shelves);

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children(root_children)
    .into_any()
}

fn build_discover_spotlight_hero(app: &AninekoApp) -> Option<view::AnyView> {
    let mut pool = app.seasonal_subjects(app.discover_season_year, app.discover_quarter);
    if pool.is_empty() {
        pool = app.trending_subjects();
    }
    if pool.is_empty() {
        return None;
    }
    let len = pool.len().min(5);
    let idx = app.discover_hero_index % len;
    let subject = pool[idx];
    let subject_id = subject.id;

    let detail_cta = view::widget(media_primary_button("查看作品详情", ControlSize::Medium))
        .on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::OpenAnimeDetail(subject_id));
        });
    let play_cta =
        view::widget(media_secondary_button("立即播放", ControlSize::Medium).icon(PLAY_ICON))
            .on_cx::<Activate>(move |_, _, cx| {
                send_action(
                    cx,
                    AppAction::PlayEpisode {
                        subject_id,
                        episode_id: None,
                        source_id: None,
                    },
                );
            });

    let footer = (len > 1).then(|| {
        let prev_idx = (idx + len - 1) % len;
        let next_idx = (idx + 1) % len;
        let nav_btn = |icon: nana_ui::Icon, tip: &'static str, target_idx: usize| -> view::AnyView {
            let mut btn = IconButton::new(icon, tip)
                .kind(ButtonKind::Ghost)
                .size(ControlSize::Small)
                .icon_size(14.0)
                .with_tooltip(tip)
                .colors_from_style();
            btn.style.foreground = Some(SemanticColorRole::OnMedia);
            {
                let l = Arc::make_mut(&mut btn.style.layout);
                l.width = Some(LengthSpec::Px(28.0));
                l.height = Some(LengthSpec::Px(28.0));
                apply_badge_dark_scrim_style(l);
            }
            view::widget(btn)
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, AppAction::SetDiscoverHeroIndex(target_idx));
                })
                .into_any()
        };
        let dots = super::hero_carousel_dots(len, idx, AppAction::SetDiscoverHeroIndex);
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Sm)
                .width(LengthSpec::Fill)
                .with_layout(|l| {
                    l.justify_content = JustifySpec::SpaceBetween;
                    l.align_items = AlignSpec::Center;
                }),
        )
        .children((
            dots,
            view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingStep::Sm)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
                .children((
                    nav_btn(CHEVRON_LEFT_ICON, "上一部", prev_idx),
                    nav_btn(CHEVRON_RIGHT_ICON, "下一部", next_idx),
                )),
        ))
        .into_any()
    });

    let rank_meta = subject.rank.map(|r| format!("Bangumi #{r}"));
    Some(hero_banner_card(
        subject,
        "精选聚光灯",
        rank_meta,
        380.0,
        vec![detail_cta.into_any(), play_cta.into_any()],
        None,
        footer,
        true,
    ))
}

/// Shelf 1: 「当季新番」 with SegmentedControl 2026 season selector + `按季度浏览 →`.
fn build_featured_seasonal_shelf(app: &AninekoApp, cols: usize) -> view::AnyView {
    let active_year = app.discover_season_year;
    let active_quarter = app.discover_quarter;

    let season_tabs = capsule_tab_bar(
        QUICK_FEATURED_SEASONS
            .into_iter()
            .map(|(year, quarter, label)| CapsuleTabItem {
                label: label.to_owned(),
                icon: None,
                active: active_year == year && active_quarter == quarter,
                on_select: Box::new(move |cx| {
                    send_action(cx, AppAction::SelectFeaturedSeason { year, quarter });
                }),
            })
            .collect(),
    );

    let left = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.flex_grow = Some(1.0);
            }),
    )
    .children((shelf_heading("当季新番"), season_tabs));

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
        .take(cols)
        .map(|s| poster_tile(s, Some(format_seasonal_subtitle(s)), false))
        .collect();

    shelf_block(
        header,
        tiles_or_empty(
            tiles,
            cols,
            if app.bangumi_hydrating {
                "正在从 Bangumi 获取实时数据…"
            } else {
                "该季度暂无番剧记录"
            },
        ),
    )
}

/// Shelf 2: 「同类型推荐 · 因为你在看《…》」 with matched genre chips + responsive row.
fn build_featured_same_type_shelf(app: &AninekoApp, cols: usize) -> view::AnyView {
    let (reason, matched_tags, recommendations) = app.same_type_recommendations_detailed();
    let jump_genre = matched_tags
        .first()
        .cloned()
        .unwrap_or_else(|| "奇幻".to_owned());

    let title_text = format!("同类型推荐 · {reason}");
    let left = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.flex_grow = Some(1.0);
            }),
    )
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
        .take(cols)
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
        tiles_or_empty(tiles, cols, "开始追番后将自动推荐同类型动画"),
    )
}

/// Shelf 3: 「题材探索」 with interactive genre chips + live-switching responsive poster row.
fn build_featured_genre_shelf(app: &AninekoApp, cols: usize) -> view::AnyView {
    let active_genre = app.featured_genre.clone();

    let left = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.flex_grow = Some(1.0);
            }),
    )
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
        .take(cols)
        .map(|s| poster_tile(s, Some(format_genre_subtitle(s)), false))
        .collect();

    shelf_block(
        header,
        tiles_or_empty(tiles, cols, "正在拉取该题材 Bangumi 番剧…"),
    )
}

/// Shelf 4: 「Bangumi 高分口碑榜」 top-ranked masterpieces with `#rank` & `★ score`.
fn build_featured_top_ranked_shelf(app: &AninekoApp, cols: usize) -> view::AnyView {
    let left = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .with_layout(|l| {
                l.align_items = AlignSpec::Baseline;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.flex_grow = Some(1.0);
            }),
    )
    .children((shelf_heading("Bangumi 高分口碑榜"),));

    let action_btn = shelf_more_button("查看全部 →", |cx| {
        send_action(cx, AppAction::BrowseDiscoverTopRanked);
    });

    let header = shelf_header_row(left.into_any(), action_btn);

    let tiles: Vec<view::AnyView> = app
        .top_ranked_subjects()
        .into_iter()
        .take(cols)
        .map(|s| poster_tile(s, Some(format_rank_subtitle(s)), false))
        .collect();

    shelf_block(
        header,
        tiles_or_empty(
            tiles,
            cols,
            if app.bangumi_hydrating {
                "正在从 Bangumi 获取实时数据…"
            } else {
                "暂无排名数据"
            },
        ),
    )
}

// ============================================================================
// Tab 2: 按季度 (Seasonal Archive Browser + Filter Header + Responsive Grid)
// ============================================================================

fn build_seasonal_view(app: &AninekoApp, cols: usize) -> view::AnyView {
    let year_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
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
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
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
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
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

    let sort_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
            }),
    )
    .children((sort_left, view::widget(summary_text)));

    let filter_card = view::widget(surface_card(SpacingStep::Sm))
        .children((year_row, quarter_row, sort_row));

    let tiles: Vec<view::AnyView> = results
        .into_iter()
        .take(30)
        .map(|s| poster_tile(s, Some(format_seasonal_subtitle(s)), false))
        .collect();

    let empty_hint = if app.has_pending_discover_queries() {
        "正在从 Bangumi 获取该季度番剧…"
    } else {
        "该季度暂未检索到番剧，可切换其他年份或季度"
    };

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Lg)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((filter_card, tiles_or_empty(tiles, cols, empty_hint)))
    .into_any()
}

// ============================================================================
// Tab 3: 分类索引 (Multi-Faceted Streaming Index Filter Panel + Responsive Grid)
// ============================================================================

fn build_index_view(app: &AninekoApp, cols: usize) -> view::AnyView {
    let genre_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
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

    let year_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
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
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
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
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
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

    let status_right = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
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

    let sort_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
            }),
    )
    .children((sort_left, status_right));

    let filters_card = view::widget(surface_card(SpacingStep::Sm))
        .children((genre_row, year_row, quarter_row, sort_row));

    let tiles: Vec<view::AnyView> = results
        .into_iter()
        .take(30)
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
        Stack::column(0.0)
            .gap_step(SpacingStep::Lg)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((filters_card, tiles_or_empty(tiles, cols, empty_hint)))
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
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.flex_shrink = Some(0.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

fn shelf_header_row(left: view::AnyView, trailing: view::AnyView) -> view::AnyView {
    heading_row(left, trailing).into_any()
}

fn shelf_block(header: view::AnyView, content: view::AnyView) -> view::AnyView {
    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((header, content))
    .into_any()
}

fn tiles_or_empty(tiles: Vec<view::AnyView>, cols: usize, empty_label: &str) -> view::AnyView {
    if tiles.is_empty() {
        empty_state(empty_label.to_owned())
            .icon(DISCOVER_ICON)
            .into_any()
    } else {
        poster_rows(tiles, cols, POSTER_GAP_X, POSTER_GAP_Y)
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
