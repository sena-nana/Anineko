//! Default Landing View: 首页 / 我的追番 (Seanime Modular Home Dashboard).
//!
//! Renders user-ordered and user-toggled modules from `app.settings.home_sections`:
//! - `Hero`: Full-bleed atmospheric Hero Carousel with `继续播放`, `查看详情`, Sync & Layout Customizer
//! - `ContinueWatching`: 4-up 16:9 episode cards with blurred backdrop & resume progress bar
//! - `TrackingGrid`: 5-state Bangumi collection tabs + 观看历史 + 6-column poster wall / rows
//! - `TodaySchedule`: Today's airing strip linking to `Route::Schedule`
//! - `LocalLibraryQuick`: Optional compact row of cached/local anime linking to `Route::Library`

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, ContinueWatchingItem, LocalLibraryFilter, Route, TrackingViewMode,
    format_ep, format_mm_ss,
};
use anineko_core::{
    BangumiSubject, CollectionStatus, EpisodeStatus, HomeSectionKind, WatchHistoryEntry,
};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, empty_state, progress};
use nana_ui::runtime::{
    Activate, AlignSpec, ContentFit, ControlSize, IconButton, IconGlyph, JustifySpec,
    LengthSpec, OverflowSpec, PointerEventsSpec, PositionSpec, RadiusTier, ScrollAxes, ScrollView,
    SemanticColorRole, Skeleton, Stack, Thumbnail,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, capsule_tab_bar, status_dot, subtle_row, surface_card,
};
use crate::design::{
    ADJUSTMENTS_ICON, CALENDAR_ICON, CHEVRON_LEFT_ICON, CHEVRON_RIGHT_ICON, CLOCK_ICON,
    CLOSE_ICON, FOLDER_OPEN_ICON, LAYOUT_GRID_ICON, LIST_ICON, PLAY_ICON, REFRESH_ICON,
    TRASH_ICON, apply_badge_dark_scrim_style, apply_hero_scrim_style,
    apply_media_progress_track_style, media_primary_button, media_secondary_button, meta_text,
    muted_text, on_media_text, overlay_hit_button, primary_button, secondary_button,
    section_header, styled_text,
};
use crate::textures::{backdrop_slot, poster_slot};
use crate::views::{
    POSTER_FRAME_HEIGHT, POSTER_GAP_X, POSTER_GAP_Y, POSTER_GRID_COLS, grid_filler,
    hero_banner_card, poster_rows, poster_tile, send_action,
};

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let mut section_views: Vec<view::AnyView> = Vec::new();
    let hero_visible = app
        .settings
        .home_sections
        .iter()
        .any(|s| s.kind == HomeSectionKind::Hero && s.visible);

    if !hero_visible {
        section_views.push(build_compact_dashboard_header(app));
    }

    for sec in &app.settings.home_sections {
        if !sec.visible {
            continue;
        }
        match sec.kind {
            HomeSectionKind::Hero => {
                section_views.push(build_hero_section(app));
            }
            HomeSectionKind::ContinueWatching => {
                if let Some(v) = build_continue_watching_section(app) {
                    section_views.push(v);
                }
            }
            HomeSectionKind::TrackingGrid => {
                section_views.push(build_tracking_grid_section(app));
            }
            HomeSectionKind::TodaySchedule => {
                if let Some(v) = build_today_schedule_section(app) {
                    section_views.push(v);
                }
            }
            HomeSectionKind::LocalLibraryQuick => {
                if let Some(v) = build_local_library_quick_section(app) {
                    section_views.push(v);
                }
            }
        }
    }

    if section_views.is_empty() {
        section_views.push(build_compact_dashboard_header(app));
        section_views.push(
            empty_state("首页模块已全部隐藏")
                .message("点击右上角「首页布局」可重新开启 Hero、继续观看与我的追番模块")
                .icon(ADJUSTMENTS_ICON)
                .action(
                    view::widget(primary_button("自定义首页布局", ControlSize::Small))
                        .on_cx::<Activate>(|_, _, cx| {
                            send_action(cx, AppAction::OpenHomeLayoutDialog);
                        }),
                )
                .into_any(),
        );
    }

    let body = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Lg)
            .padding_step(SpacingStep::Page, SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_bottom = Some(LengthSpec::Px(28.0));
            }),
    )
    .children(section_views);

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("首页与我的追番");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
        l.flex_grow = Some(1.0);
    }

    view::widget(scroll).children((body,)).into_any()
}

fn build_compact_dashboard_header(app: &AninekoApp) -> view::AnyView {
    let mut right = Vec::new();
    if app.settings.bangumi.connected {
        let sync_label = if app.bangumi_sync_busy {
            "同步中…"
        } else {
            "同步"
        };
        right.push(
            view::widget(secondary_button(sync_label, ControlSize::Small).icon(REFRESH_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::SyncBangumiCollections);
                })
                .into_any(),
        );
    }
    right.push(
        view::widget(secondary_button("首页布局", ControlSize::Small).icon(ADJUSTMENTS_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::OpenHomeLayoutDialog);
            })
            .into_any(),
    );

    section_header(
        "首页",
        "我的追番、继续观看与每日更新",
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Sm)
                .with_layout(|l| l.align_items = AlignSpec::Center),
        )
        .children(right),
    )
}

fn build_hero_section(app: &AninekoApp) -> view::AnyView {
    let heroes = app.home_hero_subjects();
    if heroes.is_empty() {
        return build_compact_dashboard_header(app);
    }

    let len = heroes.len();
    let idx = app.hero_carousel_index % len;
    let subject = heroes[idx];
    let subject_id = subject.id;

    let next_ep = subject
        .episodes
        .iter()
        .find(|e| e.status != EpisodeStatus::Watched && e.status != EpisodeStatus::Unaired)
        .or_else(|| subject.episodes.first());
    let next_ep_id = next_ep.map(|e| e.id);

    let play_label = match next_ep {
        Some(ep) => format!("继续观看 第 {} 话", format_ep(ep.number)),
        None => "立即观看".to_owned(),
    };
    let play_cta = view::widget(media_primary_button(play_label, ControlSize::Medium).icon(PLAY_ICON))
        .on_cx::<Activate>(move |_, _, cx| {
            send_action(
                cx,
                AppAction::PlayEpisode {
                    subject_id,
                    episode_id: next_ep_id,
                    source_id: None,
                },
            );
        });
    let detail_cta = view::widget(media_secondary_button("查看详情", ControlSize::Medium))
        .on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::OpenAnimeDetail(subject_id));
        });

    let mut top_right_items = Vec::new();
    if app.settings.bangumi.connected {
        let sync_label = if app.bangumi_sync_busy {
            "同步中…"
        } else {
            "同步"
        };
        top_right_items.push(
            view::widget(media_secondary_button(sync_label, ControlSize::Small).icon(REFRESH_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::SyncBangumiCollections);
                })
                .into_any(),
        );
    }
    top_right_items.push(
        view::widget(media_secondary_button("首页布局", ControlSize::Small).icon(ADJUSTMENTS_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::OpenHomeLayoutDialog);
            })
            .into_any(),
    );
    let top_right = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children(top_right_items)
    .into_any();

    let footer = (len > 1).then(|| {
        let prev_idx = (idx + len - 1) % len;
        let next_idx = (idx + 1) % len;
        let prev_btn = hero_nav_icon_btn(CHEVRON_LEFT_ICON, "上一部", move |cx| {
            send_action(cx, AppAction::SetHeroCarouselIndex(prev_idx));
        });
        let next_btn = hero_nav_icon_btn(CHEVRON_RIGHT_ICON, "下一部", move |cx| {
            send_action(cx, AppAction::SetHeroCarouselIndex(next_idx));
        });
        let dots = super::hero_carousel_dots(len, idx, AppAction::SetHeroCarouselIndex);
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
            .children((prev_btn, next_btn)),
        ))
        .into_any()
    });

    let eyebrow = if subject.collection == Some(CollectionStatus::Watching) {
        "正在追番"
    } else {
        "推荐观看"
    };
    let extra_meta = (subject.total_episodes > 0).then(|| {
        format!(
            "已看 {}/{} 话",
            subject.watched_episodes, subject.total_episodes
        )
    });

    hero_banner_card(
        subject,
        eyebrow,
        extra_meta,
        228.0,
        vec![play_cta.into_any(), detail_cta.into_any()],
        Some(top_right),
        footer,
    )
}

fn hero_nav_icon_btn(
    icon: nana_ui::Icon,
    tip: &'static str,
    on_click: impl Fn(&mut nana_ui::runtime::ViewContext<'_, IconButton>) + Send + 'static,
) -> view::AnyView {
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
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

fn build_continue_watching_section(app: &AninekoApp) -> Option<view::AnyView> {
    let items = app.continue_watching_items();
    if items.is_empty() {
        return None;
    }

    let cards: Vec<view::AnyView> = items.iter().take(4).map(continue_watching_card).collect();
    let missing = 4usize.saturating_sub(cards.len());
    let row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Start;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .with(|r| {
        for card in cards {
            r.add(card);
        }
        for _ in 0..missing {
            r.add(grid_filler());
        }
    });

    let history_btn =
        view::widget(secondary_button("观看历史 →", ControlSize::Small)).on_cx::<Activate>(
            |_, _, cx| send_action(cx, AppAction::OpenTrackingHistoryTab),
        );

    Some(
        view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Md)
                .width(LengthSpec::Fill)
                .with_layout(|l| l.align_items = AlignSpec::Stretch),
        )
        .children((
            section_header("继续观看", "点击 16:9 卡片直接进入影院续播", history_btn),
            row,
        ))
        .into_any(),
    )
}

fn continue_watching_card(item: &ContinueWatchingItem) -> view::AnyView {
    let subject_id = item.subject_id;
    let ep_id = item.episode_id;

    let mut bd = Thumbnail::new(backdrop_slot(subject_id))
        .fit(ContentFit::Cover)
        .label(item.title.as_str());
    bd.style.radius = Some(RadiusTier::Lg);
    {
        let l = Arc::make_mut(&mut bd.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
        l.pointer_events = Some(PointerEventsSpec::None);
    }

    let play_circle = view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(30.0))
            .height(LengthSpec::Px(30.0))
            .radius(RadiusTier::Full)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::Center;
                l.pointer_events = Some(PointerEventsSpec::None);
                apply_badge_dark_scrim_style(l);
            }),
    )
    .children((view::widget(IconGlyph::new(PLAY_ICON).size(14.0).style(
        nana_ui::runtime::NodeStyle {
            foreground: Some(SemanticColorRole::OnMedia),
            ..Default::default()
        },
    )),));

    let ep_badge = view::widget(
        Stack::row(0.0)
            .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
            .radius(RadiusTier::Full)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.pointer_events = Some(PointerEventsSpec::None);
                apply_badge_dark_scrim_style(l);
            }),
    )
    .children((view::widget(on_media_text(
        format!("第 {} 话", format_ep(item.episode_number)),
        TypeRole::Meta,
        TextWeight::Bold,
        Some(1),
    )),));

    let pct = (item.progress_ratio * 100.0).clamp(0.0, 100.0);
    let progress_fill = view::widget(
        Stack::row(0.0)
            .height(LengthSpec::Px(3.0))
            .surface(SemanticColorRole::Accent)
            .with_layout(move |l| {
                l.width = Some(LengthSpec::Percent(pct));
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    );
    let progress_track = view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(3.0))
            .with_layout(|l| {
                l.position = PositionSpec::Absolute;
                l.offset_left = Some(LengthSpec::Px(0.0));
                l.offset_right = Some(LengthSpec::Px(0.0));
                l.offset_bottom = Some(LengthSpec::Px(0.0));
                l.pointer_events = Some(PointerEventsSpec::None);
                apply_media_progress_track_style(l);
            }),
    )
    .children((progress_fill,));

    let hit = overlay_hit_button(
        format!("继续观看 {} 第 {} 话", item.title, format_ep(item.episode_number)),
        Some(RadiusTier::Lg),
        |s| {
        s.interaction.base.border_mix = Some(nana_ui::theme::SemanticColorMix::alpha(
            SemanticColorRole::BorderSoft,
            0.55,
        ));
        s.interaction.hovered.border_mix = Some(nana_ui::theme::SemanticColorMix::alpha(
            SemanticColorRole::AccentStrong,
            0.92,
        ));
        let l = Arc::make_mut(&mut s.layout);
        l.border_width = Some(1.5);
    });

    let inner_overlay = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .padding_step(SpacingStep::Md, SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.align_items = AlignSpec::End;
                l.justify_content = JustifySpec::SpaceBetween;
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    )
    .children((play_circle, ep_badge));

    let art = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(124.0))
            .radius(RadiusTier::Lg)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((
        view::widget(bd),
        view::widget(Stack::row(0.0).with_layout(|l| {
            l.position = PositionSpec::Absolute;
            l.offset_left = Some(LengthSpec::Px(0.0));
            l.offset_top = Some(LengthSpec::Px(0.0));
            l.width = Some(LengthSpec::Percent(100.0));
            l.height = Some(LengthSpec::Percent(100.0));
            l.pointer_events = Some(PointerEventsSpec::None);
            apply_hero_scrim_style(l);
        })),
        inner_overlay,
        progress_track,
        view::widget(hit).on_cx::<Activate>(move |_, _, cx| {
            if subject_id > 0 {
                send_action(
                    cx,
                    AppAction::PlayEpisode {
                        subject_id,
                        episode_id: Some(ep_id),
                        source_id: None,
                    },
                );
            }
        }),
    ));

    let ep_base = format!("第 {} 话", format_ep(item.episode_number));
    let sub_title = item.episode_title.trim();
    let ep_heading = if sub_title.is_empty() || sub_title == ep_base {
        ep_base
    } else {
        format!("{ep_base} · {sub_title}")
    };
    let time_meta = if item.position_secs > 1.0 {
        format!(
            "{} · {} / {}",
            item.title,
            format_mm_ss(item.position_secs),
            format_mm_ss(item.duration_secs.max(item.position_secs))
        )
    } else {
        format!("{} · {}", item.title, item.source_label)
    };

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((
        art,
        view::widget(styled_text(
            ep_heading,
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        view::widget(muted_text(time_meta)),
    ))
    .into_any()
}

fn build_tracking_grid_section(app: &AninekoApp) -> view::AnyView {
    let mut tabs: Vec<CapsuleTabItem> = CollectionStatus::all()
        .into_iter()
        .map(|st| {
            let label = if app.bangumi_session_checking {
                st.label_zh().to_owned()
            } else {
                let count = app.subjects_in_collection(st).len();
                format!("{} ({count})", st.label_zh())
            };
            CapsuleTabItem {
                label,
                icon: None,
                active: !app.tracking_show_history && app.selected_collection_tab == st,
                on_select: Box::new(move |cx| {
                    send_action(cx, AppAction::SetCollectionTab(st));
                }),
            }
        })
        .collect();
    tabs.push(CapsuleTabItem {
        label: if app.watch_history.is_empty() {
            "观看历史".into()
        } else {
            format!("观看历史 ({})", app.watch_history.len())
        },
        icon: Some(CLOCK_ICON),
        active: app.tracking_show_history,
        on_select: Box::new(|cx| {
            send_action(cx, AppAction::OpenTrackingHistoryTab);
        }),
    });
    let state_tabs = capsule_tab_bar(tabs);

    let mode_capsule = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: "海报网格".into(),
            icon: Some(LAYOUT_GRID_ICON),
            active: app.tracking_view_mode == TrackingViewMode::PosterGrid,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    AppAction::SetTrackingViewMode(TrackingViewMode::PosterGrid),
                );
            }),
        },
        CapsuleTabItem {
            label: "追番条".into(),
            icon: Some(LIST_ICON),
            active: app.tracking_view_mode == TrackingViewMode::TrackingRows,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    AppAction::SetTrackingViewMode(TrackingViewMode::TrackingRows),
                );
            }),
        },
    ]);

    let right_controls = if app.tracking_show_history {
        if !app.watch_history.is_empty() {
            view::widget(secondary_button("清空历史", ControlSize::Small).icon(TRASH_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::ClearWatchHistory);
                })
                .into_any()
        } else {
            view::widget(Stack::row(0.0)).into_any()
        }
    } else {
        mode_capsule
    };

    let bar = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Lg)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((state_tabs, right_controls));

    let subjects = app.subjects_in_collection(app.selected_collection_tab);
    let content: view::AnyView = if app.tracking_show_history {
        build_watch_history_view(&app.watch_history)
    } else if app.bangumi_session_checking || (app.bangumi_sync_busy && subjects.is_empty()) {
        build_loading_placeholder(app.tracking_view_mode)
    } else if subjects.is_empty() {
        let discover_btn =
            view::widget(secondary_button("前往找番发现新番 →", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| send_action(cx, AppAction::Navigate(Route::Discover)),
            );
        let empty_actions = if app.is_bangumi_assumed_logged_in() {
            discover_btn.into_any()
        } else {
            let login_btn = view::widget(primary_button("登录 Bangumi", ControlSize::Small))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::OpenBangumiAccountDialog)
                });
            view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingRole::Buttons)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
            .children((discover_btn, login_btn))
            .into_any()
        };
        empty_state(format!(
            "「{}」暂无番剧",
            app.selected_collection_tab.label_zh()
        ))
        .message("在「找番」发现喜欢的动画加入追番，或登录 Bangumi 同步云端记录")
        .icon(CALENDAR_ICON)
        .action(empty_actions)
        .into_any()
    } else {
        match app.tracking_view_mode {
            TrackingViewMode::PosterGrid => {
                let tiles = subjects
                    .iter()
                    .map(|s| {
                        let sub_line = if s.total_episodes > 0 {
                            format!("看到 {}/{} 话", s.watched_episodes, s.total_episodes)
                        } else {
                            format!("已看 {} 话", s.watched_episodes)
                        };
                        poster_tile(s, Some(sub_line), true)
                    })
                    .collect();
                poster_rows(tiles, POSTER_GRID_COLS, POSTER_GAP_X, POSTER_GAP_Y)
            }
            TrackingViewMode::TrackingRows => build_tracking_rows(&subjects),
        }
    };

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((bar, content))
    .into_any()
}

fn build_today_schedule_section(app: &AninekoApp) -> Option<view::AnyView> {
    let today = AninekoApp::today_air_day();
    let entries = app.schedule_for_day(today);
    if entries.is_empty() {
        return None;
    }

    let tiles: Vec<view::AnyView> = entries
        .iter()
        .take(6)
        .filter_map(|e| {
            app.subject(e.subject_id).map(|sub| {
                let air = e.air_time.trim();
                let sub_line = match (e.latest_episode > 0, !air.is_empty()) {
                    (true, true) => format!("第 {} 话 · {air}", e.latest_episode),
                    (true, false) => format!("第 {} 话", e.latest_episode),
                    (false, true) => air.to_owned(),
                    (false, false) => format!("★ {:.1}", sub.score),
                };
                poster_tile(sub, Some(sub_line), false)
            })
        })
        .collect();
    if tiles.is_empty() {
        return None;
    }

    let full_cal_btn =
        view::widget(secondary_button("完整 7 日日历 →", ControlSize::Small)).on_cx::<Activate>(
            |_, _, cx| send_action(cx, AppAction::Navigate(Route::Schedule)),
        );

    Some(
        view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Md)
                .width(LengthSpec::Fill)
                .with_layout(|l| l.align_items = AlignSpec::Stretch),
        )
        .children((
            section_header(
                "今日放送",
                &format!("{} · {} 部同步更新", today.label_zh(), entries.len()),
                full_cal_btn,
            ),
            poster_rows(tiles, POSTER_GRID_COLS, POSTER_GAP_X, POSTER_GAP_Y),
        ))
        .into_any(),
    )
}

fn build_local_library_quick_section(app: &AninekoApp) -> Option<view::AnyView> {
    let groups = app.local_library_groups_for_filter(LocalLibraryFilter::All);
    if groups.is_empty() {
        return None;
    }

    let tiles: Vec<view::AnyView> = groups
        .iter()
        .take(6)
        .filter_map(|g| {
            g.subject_id.and_then(|sid| {
                app.subject(sid).map(|sub| {
                    poster_tile(
                        sub,
                        Some(format!("{} 话本地", g.episode_count)),
                        false,
                    )
                })
            })
        })
        .collect();
    if tiles.is_empty() {
        return None;
    }

    let open_lib_btn = view::widget(
        secondary_button("管理本地库 →", ControlSize::Small).icon(FOLDER_OPEN_ICON),
    )
    .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::Navigate(Route::Library)));

    Some(
        view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Md)
                .width(LengthSpec::Fill)
                .with_layout(|l| l.align_items = AlignSpec::Stretch),
        )
        .children((
            section_header("本地库快捷入口", "已缓存及扫描到的本地番剧", open_lib_btn),
            poster_rows(tiles, POSTER_GRID_COLS, POSTER_GAP_X, POSTER_GAP_Y),
        ))
        .into_any(),
    )
}

fn build_watch_history_view(history: &[WatchHistoryEntry]) -> view::AnyView {
    if history.is_empty() {
        return empty_state("暂无观看历史记录")
            .message("开始播放任意番剧或本地视频后将自动记录播放进度与断点。")
            .icon(CLOCK_ICON)
            .into_any();
    }

    let rows: Vec<view::AnyView> = history
        .iter()
        .map(|entry| {
            let resume_id = entry.id.clone();
            let remove_id = entry.id.clone();
            let ratio = entry.progress_ratio();
            let ep_meta = if entry.episode_number > 0.0 {
                format!(
                    "第 {} 话 {} · {} / {} · {}",
                    format_ep(entry.episode_number),
                    entry.episode_title,
                    format_mm_ss(entry.position_secs),
                    format_mm_ss(entry.duration_secs.max(entry.position_secs)),
                    entry.source_label
                )
            } else {
                format!(
                    "{} · {} / {}",
                    entry.source_label,
                    format_mm_ss(entry.position_secs),
                    format_mm_ss(entry.duration_secs.max(entry.position_secs))
                )
            };

            let thumb = if let Some(sid) = entry.subject_id {
                let mut t = Thumbnail::new(poster_slot(sid))
                    .fit(ContentFit::Cover)
                    .label(entry.title.clone());
                t.style.radius = Some(RadiusTier::Sm);
                {
                    let l = Arc::make_mut(&mut t.style.layout);
                    l.width = Some(LengthSpec::Px(48.0));
                    l.height = Some(LengthSpec::Px(66.0));
                    l.flex_shrink = Some(0.0);
                }
                Some(view::widget(t).into_any())
            } else {
                None
            };

            let bar = progress(1.0)
                .value(ratio)
                .thickness(4.0)
                .track(SemanticColorRole::Hover)
                .fill(SemanticColorRole::Accent);

            let info_col = view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Xs)
                    .with_layout(|l| {
                        l.flex_grow = Some(1.0);
                        l.min_width = Some(LengthSpec::Px(0.0));
                    }),
            )
            .children((
                view::widget(styled_text(
                    entry.title.clone(),
                    TypeRole::CardTitle,
                    TextWeight::Semibold,
                    None,
                    Some(1),
                )),
                view::widget(muted_text(ep_meta)),
                bar,
            ));

            let actions = view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingStep::Sm)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                        l.flex_shrink = Some(0.0);
                    }),
            )
            .children((
                view::widget(primary_button("继续播放", ControlSize::Small).icon(PLAY_ICON))
                    .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, AppAction::ResumeWatchHistory(resume_id.clone()));
                }),
                view::widget(secondary_button("移除", ControlSize::Small).icon(CLOSE_ICON))
                    .on_cx::<Activate>(move |_, _, cx| {
                        send_action(cx, AppAction::RemoveWatchHistoryEntry(remove_id.clone()));
                    }),
            ));

            let row = view::widget(subtle_row(SpacingStep::Lg, SpacingStep::Lg, SpacingStep::Md));
            match thumb {
                Some(t) => row.children((t, info_col, actions)).into_any(),
                None => row.children((info_col, actions)).into_any(),
            }
        })
        .collect();

    view::widget(surface_card(SpacingStep::Md))
        .children(rows)
        .into_any()
}

fn build_loading_placeholder(mode: TrackingViewMode) -> view::AnyView {
    let status_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.padding_bottom = Some(LengthSpec::Px(14.0));
            }),
    )
    .children((
        status_dot(SemanticColorRole::Accent),
        view::widget(muted_text("正在同步 Bangumi 追番列表…")),
    ));

    let body = match mode {
        TrackingViewMode::PosterGrid => {
            let tiles = (0..12).map(|_| placeholder_poster_tile()).collect();
            poster_rows(tiles, POSTER_GRID_COLS, POSTER_GAP_X, POSTER_GAP_Y)
        }
        TrackingViewMode::TrackingRows => build_placeholder_rows(),
    };

    view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Stretch;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((status_row, body))
    .into_any()
}

fn skeleton_bar(width: LengthSpec, height: f32) -> view::AnyView {
    let mut skel = Skeleton::new(width, height);
    skel.style.radius = Some(RadiusTier::Full);
    view::widget(skel).into_any()
}

fn placeholder_poster_tile() -> view::AnyView {
    let mut art_skel = Skeleton::fill_width(POSTER_FRAME_HEIGHT);
    art_skel.style.radius = Some(RadiusTier::Lg);
    Arc::make_mut(&mut art_skel.style.layout).min_width = Some(LengthSpec::Px(0.0));
    let art_box = view::widget(art_skel);

    let meta_block = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Start;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_left = Some(LengthSpec::Px(2.0));
                l.padding_right = Some(LengthSpec::Px(2.0));
                l.padding_top = Some(LengthSpec::Px(4.0));
            }),
    )
    .children((
        skeleton_bar(LengthSpec::Percent(78.0), 14.0),
        skeleton_bar(LengthSpec::Percent(48.0), 11.0),
    ));

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((art_box, meta_block))
    .into_any()
}

fn build_placeholder_rows() -> view::AnyView {
    view::widget(surface_card(SpacingStep::Sm))
        .with(|list| {
            for _ in 0..5 {
                let mut thumb_skel = Skeleton::new(LengthSpec::Px(54.0), 80.0);
                thumb_skel.style.radius = Some(RadiusTier::Sm);
                Arc::make_mut(&mut thumb_skel.style.layout).flex_shrink = Some(0.0);
                let thumb = view::widget(thumb_skel);

                let mid = view::widget(
                    Stack::column(0.0)
                        .gap_step(SpacingStep::Sm)
                        .with_layout(|l| {
                            l.flex_grow = Some(1.0);
                            l.min_width = Some(LengthSpec::Px(0.0));
                            l.align_items = AlignSpec::Start;
                        }),
                )
                .children((
                    skeleton_bar(LengthSpec::Percent(42.0), 14.0),
                    skeleton_bar(LengthSpec::Percent(60.0), 11.0),
                    skeleton_bar(LengthSpec::Percent(100.0), 4.0),
                ));

                let right = view::widget(
                    Stack::row(0.0)
                        .gap_step(SpacingRole::Buttons)
                        .with_layout(|l| {
                            l.align_items = AlignSpec::Center;
                            l.flex_shrink = Some(0.0);
                        }),
                )
                .children((
                    skeleton_bar(LengthSpec::Px(88.0), 28.0),
                    skeleton_bar(LengthSpec::Px(68.0), 28.0),
                ));

                list.add(
                    view::widget(subtle_row(SpacingStep::Lg, SpacingStep::Md, SpacingStep::Md))
                        .children((thumb, mid, right)),
                );
            }
        })
        .into_any()
}

fn build_tracking_rows(subjects: &[&BangumiSubject]) -> view::AnyView {
    view::widget(surface_card(SpacingStep::Sm))
        .with(|list| {
            for subject in subjects {
                let sid = subject.id;
                let next_ep = subject
                    .episodes
                    .iter()
                    .find(|e| e.status != EpisodeStatus::Watched && e.status != EpisodeStatus::Unaired);
                let next_ep_id = next_ep.map(|e| e.id);
                let next_str = next_ep.map_or_else(
                    || "立即观看".into(),
                    |e| format!("续播第 {} 话", format_ep(e.number)),
                );

                let mut thumb = Thumbnail::new(poster_slot(subject.id))
                    .fit(ContentFit::Cover)
                    .label(subject.display_title());
                {
                    let l = Arc::make_mut(&mut thumb.style.layout);
                    l.width = Some(LengthSpec::Px(54.0));
                    l.height = Some(LengthSpec::Px(80.0));
                    l.flex_shrink = Some(0.0);
                    thumb.style.radius = Some(RadiusTier::Sm);
                }

                let mid = view::widget(
                    Stack::column(0.0)
                        .gap_step(SpacingStep::Sm)
                        .with_layout(|l| {
                            l.flex_grow = Some(1.0);
                            l.min_width = Some(LengthSpec::Px(0.0));
                            l.align_items = AlignSpec::Stretch;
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
                            subject.display_title(),
                            TypeRole::Body,
                            TextWeight::Semibold,
                            None,
                            Some(1),
                        )),
                        view::widget(meta_text(
                            format!("★ {:.1}", subject.score),
                            SemanticColorRole::Warning,
                        )),
                        view::widget(muted_text(
                            subject.studio.as_deref().unwrap_or(&subject.name),
                        )),
                    )),
                    view::widget(muted_text(format!(
                        "已看 {}/{} 话 · 已放送 {} 话 · 剩 {} 话未看",
                        subject.watched_episodes,
                        subject.total_episodes,
                        subject.aired_episodes,
                        subject.unwatched_aired_count()
                    ))),
                    progress(1.0)
                        .value(f64::from(subject.watch_progress()))
                        .thickness(4.0)
                        .track(SemanticColorRole::Hover)
                        .fill(SemanticColorRole::Accent),
                ));

                let row = view::widget(subtle_row(SpacingStep::Lg, SpacingStep::Md, SpacingStep::Md))
                    .children((
                        view::widget(thumb),
                        mid,
                        view::widget(
                            Stack::row(0.0)
                                .gap_step(SpacingRole::Buttons)
                                .with_layout(|l| {
                                    l.align_items = AlignSpec::Center;
                                    l.flex_shrink = Some(0.0);
                                }),
                        )
                        .children((
                            view::widget(primary_button(next_str, ControlSize::Small).icon(PLAY_ICON))
                                .on_cx::<Activate>(move |_, _, cx| {
                                    send_action(
                                        cx,
                                        AppAction::PlayEpisode {
                                            subject_id: sid,
                                            episode_id: next_ep_id,
                                            source_id: None,
                                        },
                                    );
                                }),
                            view::widget(secondary_button("详情", ControlSize::Small))
                                .on_cx::<Activate>(move |_, _, cx| {
                                    send_action(cx, AppAction::OpenAnimeDetail(sid));
                                }),
                            view::widget(secondary_button("+1 看过", ControlSize::Small))
                                .on_cx::<Activate>(move |_, _, cx| {
                                    send_action(cx, AppAction::QuickCheckInNext(sid))
                                }),
                        )),
                    ));
                list.add(row);
            }
        })
        .into_any()
}
