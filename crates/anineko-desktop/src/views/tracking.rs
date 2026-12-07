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
    format_ep, format_mm_ss, is_synthetic_local_subject_id,
};
use anineko_core::{
    BangumiSubject, CollectionStatus, EpisodeStatus, HomeSectionKind, WatchHistoryEntry,
};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, empty_state, progress};
use nana_ui::runtime::{
    Activate, AlignSpec, ContentFit, ControlSize, FlexWrap, IconButton, JustifySpec, LengthSpec,
    OverflowSpec, PointerEventsSpec, PositionSpec, RadiusTier, ScrollAxes, ScrollView,
    SemanticColorRole, Skeleton, Stack, Thumbnail, WhiteSpaceSpec,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, TypeRole};

use crate::capsule::{CapsuleTabItem, capsule_tab_bar, status_dot, subtle_row, surface_card};
use crate::design::{
    ADJUSTMENTS_ICON, CALENDAR_ICON, CHECK_ICON, CHEVRON_LEFT_ICON, CHEVRON_RIGHT_ICON, CLOCK_ICON,
    CLOSE_ICON, FOLDER_OPEN_ICON, LAYOUT_GRID_ICON, LIST_ICON, PLAY_ICON, REFRESH_ICON,
    SPARKLES_ICON, TRASH_ICON, apply_badge_dark_scrim_style, apply_media_progress_track_style,
    ghost_button, media_primary_button, media_secondary_button, meta_text, muted_text,
    on_media_text, overlay_hit_button, poster_bottom_scrim, primary_button, secondary_button,
    section_header, styled_text,
};
use crate::textures::{backdrop_slot, poster_slot};
use crate::views::{
    POSTER_GAP_X, POSTER_GAP_Y, continue_watching_cols_for_width, grid_filler, hero_banner_card,
    page_bottom_padding, poster_cols_for_width, poster_rows, poster_tile, send_action,
    titlebar_clearance,
};

pub(crate) fn view(app: &AninekoApp, content_width: f32) -> view::AnyView {
    let heroes = app.home_hero_subjects();
    let first_visible = app.settings.home_sections.iter().find(|s| s.visible);
    let hero_is_top =
        first_visible.is_some_and(|s| s.kind == HomeSectionKind::Hero) && !heroes.is_empty();

    let mut top_hero: Option<view::AnyView> = None;
    let mut section_views: Vec<view::AnyView> = Vec::new();

    if !hero_is_top {
        section_views.push(build_compact_dashboard_header(app));
        if let Some(onboarding) = build_onboarding_strip(app) {
            section_views.push(onboarding);
        }
    }

    for sec in &app.settings.home_sections {
        if !sec.visible {
            continue;
        }
        match sec.kind {
            HomeSectionKind::Hero => {
                if !heroes.is_empty() {
                    if hero_is_top && top_hero.is_none() {
                        top_hero = Some(build_hero_section(app, &heroes, true));
                        if let Some(onboarding) = build_onboarding_strip(app) {
                            section_views.push(onboarding);
                        }
                    } else {
                        section_views.push(build_hero_section(app, &heroes, false));
                    }
                }
            }
            HomeSectionKind::ContinueWatching => {
                if let Some(v) = build_continue_watching_section(app, content_width) {
                    section_views.push(v);
                }
            }
            HomeSectionKind::TrackingGrid => {
                section_views.push(build_tracking_grid_section(app, content_width, hero_is_top));
            }
            HomeSectionKind::TodaySchedule => {
                if let Some(v) = build_today_schedule_section(app, content_width) {
                    section_views.push(v);
                }
            }
            HomeSectionKind::LocalLibraryQuick => {
                if let Some(v) = build_local_library_quick_section(app, content_width) {
                    section_views.push(v);
                }
            }
        }
    }

    if top_hero.is_none() && section_views.is_empty() {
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

    let padded_sections = view::widget(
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
    .children(section_views)
    .into_any();

    let mut root_children: Vec<view::AnyView> = Vec::new();
    if let Some(hero) = top_hero {
        root_children.push(hero);
    } else {
        root_children.push(titlebar_clearance());
    }
    root_children.push(padded_sections);

    let body = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children(root_children);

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

fn build_onboarding_strip(app: &AninekoApp) -> Option<view::AnyView> {
    if app.settings.onboarding_completed || app.bangumi_session_checking {
        return None;
    }

    let dir_done = !app.settings.user_library_dirs.is_empty();
    let bangumi_done = app.settings.bangumi.connected;
    let engine_done = app.player_runtime_info.available || app.enabled_online_source_count() > 0;

    let step_pill = |num: &str, label: &str, done: bool, action: AppAction| -> view::AnyView {
        let dot = view::widget(
            Stack::row(0.0)
                .width(LengthSpec::Px(18.0))
                .height(LengthSpec::Px(18.0))
                .radius(RadiusTier::Full)
                .surface(if done {
                    SemanticColorRole::Success
                } else {
                    SemanticColorRole::Selected
                })
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.justify_content = JustifySpec::Center;
                    l.flex_shrink = Some(0.0);
                    l.pointer_events = Some(PointerEventsSpec::None);
                }),
        )
        .children((if done {
            view::widget(
                nana_ui::runtime::IconGlyph::new(CHECK_ICON)
                    .size(11.0)
                    .style(nana_ui::runtime::NodeStyle {
                        foreground: Some(SemanticColorRole::OnMedia),
                        ..Default::default()
                    }),
            )
            .into_any()
        } else {
            view::widget(styled_text(
                num,
                TypeRole::Meta,
                TextWeight::Bold,
                Some(SemanticColorRole::AccentOnSoft),
                Some(1),
            ))
            .into_any()
        },));

        let mut btn = secondary_button(label, ControlSize::Small);
        Arc::make_mut(&mut btn.style.layout).flex_shrink = Some(0.0);
        let btn_view = view::widget(btn).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, action.clone());
        });

        view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
        .children((dot, btn_view))
        .into_any()
    };

    let lead_icon = view::widget(
        nana_ui::runtime::IconGlyph::new(SPARKLES_ICON)
            .size(18.0)
            .style(nana_ui::runtime::NodeStyle {
                foreground: Some(SemanticColorRole::Accent),
                ..Default::default()
            }),
    );
    let mut lead_title = styled_text(
        "快速上手",
        TypeRole::Body,
        TextWeight::Semibold,
        None,
        Some(1),
    );
    Arc::make_mut(&mut lead_title.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    let lead_cluster = view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((lead_icon, view::widget(lead_title)));

    let left_group = view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_wrap = FlexWrap::Wrap;
        l.row_gap = Some(LengthSpec::Px(8.0));
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((
        lead_cluster,
        step_pill(
            "1",
            if dir_done {
                "本地目录已添加"
            } else {
                "添加本地目录"
            },
            dir_done,
            AppAction::OpenAddLibraryDialog,
        ),
        step_pill(
            "2",
            if bangumi_done {
                "Bangumi 已连接"
            } else {
                "登录 Bangumi"
            },
            bangumi_done,
            AppAction::OpenBangumiAccountDialog,
        ),
        step_pill(
            "3",
            if engine_done {
                "播放与源已就绪"
            } else {
                "检查播放内核与源"
            },
            engine_done,
            AppAction::Navigate(Route::Settings),
        ),
    ));

    let mut dismiss_btn = ghost_button("暂不显示", ControlSize::Small).icon(CLOSE_ICON);
    {
        let l = Arc::make_mut(&mut dismiss_btn.style.layout);
        l.flex_shrink = Some(0.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
    }

    Some(
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Md)
                .padding_step(SpacingStep::Md, SpacingStep::Sm)
                .width(LengthSpec::Fill)
                .radius(RadiusTier::Md)
                .surface(SemanticColorRole::Subtle)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.justify_content = JustifySpec::SpaceBetween;
                    l.min_width = Some(LengthSpec::Px(0.0));
                }),
        )
        .children((
            left_group,
            view::widget(dismiss_btn).on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::DismissOnboarding);
            }),
        ))
        .into_any(),
    )
}

fn build_hero_section(
    app: &AninekoApp,
    heroes: &[&BangumiSubject],
    full_bleed: bool,
) -> view::AnyView {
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
    let play_cta =
        view::widget(media_primary_button(play_label, ControlSize::Medium).icon(PLAY_ICON))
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
        if full_bleed { 350.0 } else { 330.0 },
        vec![play_cta.into_any(), detail_cta.into_any()],
        None,
        footer,
        true,
        full_bleed,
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

fn build_continue_watching_section(app: &AninekoApp, content_width: f32) -> Option<view::AnyView> {
    let items = app.continue_watching_items();
    if items.is_empty() {
        return None;
    }

    let cols = continue_watching_cols_for_width(content_width);
    let cards: Vec<view::AnyView> = items
        .iter()
        .take(cols)
        .map(continue_watching_card)
        .collect();
    let missing = cols.saturating_sub(cards.len());
    let row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Lg)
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

    let history_btn = view::widget(secondary_button("观看历史 →", ControlSize::Small))
        .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::OpenTrackingHistoryTab));

    Some(
        view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Md)
                .width(LengthSpec::Fill)
                .with_layout(|l| l.align_items = AlignSpec::Stretch),
        )
        .children((section_header("继续观看", "", history_btn), row))
        .into_any(),
    )
}

fn continue_watching_card(item: &ContinueWatchingItem) -> view::AnyView {
    let subject_id = item.subject_id;
    let ep_id = item.episode_id;
    let local_path = item.file_path.clone();
    let play_title = item.title.clone();
    let ep_num = item.episode_number;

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

    let pct = (item.progress_ratio * 100.0).clamp(0.0, 100.0);
    let progress_fill = view::widget(
        Stack::row(0.0)
            .height(LengthSpec::Px(2.0))
            .surface(SemanticColorRole::Accent)
            .with_layout(move |l| {
                l.width = Some(LengthSpec::Percent(pct));
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    );
    let progress_track = view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(2.0))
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
        format!(
            "继续观看 {} 第 {} 话",
            item.title,
            format_ep(item.episode_number)
        ),
        Some(RadiusTier::Lg),
        |s| {
            s.interaction.hovered.border_mix = Some(nana_ui::theme::SemanticColorMix::alpha(
                SemanticColorRole::AccentStrong,
                0.92,
            ));
            let l = Arc::make_mut(&mut s.layout);
            l.border_width = Some(1.5);
        },
    );

    let mut ep_pill_txt = on_media_text(
        format!("第 {} 话", format_ep(item.episode_number)),
        TypeRole::Meta,
        TextWeight::Bold,
        Some(1),
    );
    Arc::make_mut(&mut ep_pill_txt.style.layout).white_space = WhiteSpaceSpec::Nowrap;
    let ep_pill = view::widget(
        Stack::row(0.0)
            .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
            .radius(RadiusTier::Full)
            .with_layout(|l| {
                l.position = PositionSpec::Absolute;
                l.offset_left = Some(LengthSpec::Px(10.0));
                l.offset_top = Some(LengthSpec::Px(10.0));
                l.pointer_events = Some(PointerEventsSpec::None);
                apply_badge_dark_scrim_style(l);
            }),
    )
    .children((view::widget(ep_pill_txt),));

    let art = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .radius(RadiusTier::Lg)
            .with_layout(|l| {
                l.aspect_ratio = Some(16.0 / 9.0);
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((
        view::widget(bd),
        poster_bottom_scrim(),
        ep_pill,
        progress_track,
        view::widget(hit).on_cx::<Activate>(move |_, _, cx| {
            if let Some(path) = local_path.as_ref().filter(|p| !p.trim().is_empty())
                && (subject_id == 0 || is_synthetic_local_subject_id(subject_id))
            {
                send_action(
                    cx,
                    AppAction::PlayLocalFile {
                        subject_id: (subject_id > 0).then_some(subject_id),
                        title: play_title.clone(),
                        episode_number: ep_num,
                        path: path.clone(),
                    },
                );
            } else if subject_id > 0 {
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
    let left_meta = format!("{} · {}", item.title, item.source_label);
    let right_meta = (item.position_secs > 1.0).then(|| {
        format!(
            "{} / {}",
            format_mm_ss(item.position_secs),
            format_mm_ss(item.duration_secs.max(item.position_secs))
        )
    });

    let mut meta_children: Vec<view::AnyView> =
        vec![view::widget(muted_text(left_meta)).into_any()];
    if let Some(dur) = right_meta {
        let mut dur_txt = muted_text(dur);
        {
            let l = Arc::make_mut(&mut dur_txt.style.layout);
            l.white_space = nana_ui::runtime::WhiteSpaceSpec::Nowrap;
            l.flex_shrink = Some(0.0);
        }
        meta_children.push(view::widget(dur_txt).into_any());
    }

    let meta_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children(meta_children);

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
            TypeRole::CardTitle,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        meta_row,
    ))
    .into_any()
}

fn build_tracking_grid_section(
    app: &AninekoApp,
    content_width: f32,
    hero_is_top: bool,
) -> view::AnyView {
    let collection_counts = app.collection_counts();
    let mut tabs: Vec<CapsuleTabItem> = CollectionStatus::all()
        .into_iter()
        .enumerate()
        .map(|(idx, st)| {
            let label = if app.bangumi_session_checking {
                st.label_zh().to_owned()
            } else {
                format!("{} ({})", st.label_zh(), collection_counts[idx])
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

    let mut right_items: Vec<view::AnyView> = Vec::new();
    if app.tracking_show_history {
        if !app.watch_history.is_empty() {
            right_items.push(
                view::widget(secondary_button("清空历史", ControlSize::Small).icon(TRASH_ICON))
                    .on_cx::<Activate>(|_, _, cx| {
                        send_action(cx, AppAction::ClearWatchHistory);
                    })
                    .into_any(),
            );
        }
    } else {
        right_items.push(mode_capsule);
    }
    if hero_is_top {
        if app.settings.bangumi.connected {
            let sync_label = if app.bangumi_sync_busy {
                "同步中…"
            } else {
                "同步"
            };
            right_items.push(
                view::widget(secondary_button(sync_label, ControlSize::Small).icon(REFRESH_ICON))
                    .on_cx::<Activate>(|_, _, cx| {
                        send_action(cx, AppAction::SyncBangumiCollections);
                    })
                    .into_any(),
            );
        }
        right_items.push(
            view::widget(secondary_button("首页布局", ControlSize::Small).icon(ADJUSTMENTS_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::OpenHomeLayoutDialog);
                })
                .into_any(),
        );
    }
    let right_controls = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children(right_items);

    let bar = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
                l.row_gap = Some(LengthSpec::Px(8.0));
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((state_tabs, right_controls));

    let cols = poster_cols_for_width(content_width);
    let subjects = app.subjects_in_collection(app.selected_collection_tab);
    let content: view::AnyView = if app.tracking_show_history {
        build_watch_history_view(&app.watch_history)
    } else if app.bangumi_session_checking || (app.bangumi_sync_busy && subjects.is_empty()) {
        build_loading_placeholder(app.tracking_view_mode, cols)
    } else if subjects.is_empty() {
        let discover_btn = view::widget(secondary_button("前往找番发现新番 →", ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::Navigate(Route::Discover)));
        let empty_actions = if app.is_bangumi_assumed_logged_in() {
            discover_btn.into_any()
        } else {
            let login_btn = view::widget(secondary_button("登录 Bangumi", ControlSize::Small))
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
        let total = subjects.len();
        let shown = total.min(app.tracking_visible_limit);
        let visible_slice = &subjects[..shown];
        let list_view = match app.tracking_view_mode {
            TrackingViewMode::PosterGrid => {
                let tiles = visible_slice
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
                poster_rows(tiles, cols, POSTER_GAP_X, POSTER_GAP_Y)
            }
            TrackingViewMode::TrackingRows => build_tracking_rows(visible_slice),
        };
        if total > shown {
            let load_more_bar =
                view::widget(Stack::row(0.0).width(LengthSpec::Fill).with_layout(|l| {
                    l.padding_top = Some(LengthSpec::Px(12.0));
                    l.padding_bottom = Some(LengthSpec::Px(12.0));
                    l.justify_content = JustifySpec::Center;
                    l.align_items = AlignSpec::Center;
                }))
                .children((view::widget(secondary_button(
                    format!("加载更多（已显示 {shown} / {total} 部）"),
                    ControlSize::Small,
                ))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::LoadMoreTracking);
                }),));
            view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Md)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Stretch;
                        l.min_width = Some(LengthSpec::Px(0.0));
                    }),
            )
            .children((list_view, load_more_bar))
            .into_any()
        } else {
            list_view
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

fn build_today_schedule_section(app: &AninekoApp, content_width: f32) -> Option<view::AnyView> {
    let today = AninekoApp::today_air_day();
    let entries = app.schedule_for_day(today);
    if entries.is_empty() {
        return None;
    }

    let cols = poster_cols_for_width(content_width);
    let tiles: Vec<view::AnyView> = entries
        .iter()
        .take(cols)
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
        view::widget(secondary_button("完整 7 日日历 →", ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::Navigate(Route::Schedule)));

    Some(
        view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Md)
                .width(LengthSpec::Fill)
                .with_layout(|l| l.align_items = AlignSpec::Stretch),
        )
        .children((
            section_header(
                &format!("今日放送 · {}", today.label_zh()),
                "",
                full_cal_btn,
            ),
            poster_rows(tiles, cols, POSTER_GAP_X, POSTER_GAP_Y),
        ))
        .into_any(),
    )
}

fn build_local_library_quick_section(
    app: &AninekoApp,
    content_width: f32,
) -> Option<view::AnyView> {
    let groups = app.local_library_groups_for_filter(LocalLibraryFilter::All);
    if groups.is_empty() {
        return None;
    }

    let cols = poster_cols_for_width(content_width);
    let tiles: Vec<view::AnyView> = groups
        .iter()
        .take(cols)
        .filter_map(|g| {
            g.subject_id.and_then(|sid| {
                app.subject(sid)
                    .map(|sub| poster_tile(sub, Some(format!("{} 话本地", g.episode_count)), false))
            })
        })
        .collect();
    if tiles.is_empty() {
        return None;
    }

    let open_lib_btn =
        view::widget(secondary_button("管理本地库 →", ControlSize::Small).icon(FOLDER_OPEN_ICON))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::Navigate(Route::Library)));

    Some(
        view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Md)
                .width(LengthSpec::Fill)
                .with_layout(|l| l.align_items = AlignSpec::Stretch),
        )
        .children((
            section_header("本地库", "", open_lib_btn),
            poster_rows(tiles, cols, POSTER_GAP_X, POSTER_GAP_Y),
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

            let info_col = view::widget(Stack::column(0.0).gap_step(SpacingStep::Xs).with_layout(
                |l| {
                    l.flex_grow = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                },
            ))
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

            let actions =
                view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.flex_shrink = Some(0.0);
                }))
                .children((
                    view::widget(secondary_button("继续播放", ControlSize::Small).icon(PLAY_ICON))
                        .on_cx::<Activate>(move |_, _, cx| {
                        send_action(cx, AppAction::ResumeWatchHistory(resume_id.clone()));
                    }),
                    view::widget(secondary_button("移除", ControlSize::Small).icon(CLOSE_ICON))
                        .on_cx::<Activate>(move |_, _, cx| {
                        send_action(cx, AppAction::RemoveWatchHistoryEntry(remove_id.clone()));
                    }),
                ));

            let row = view::widget(subtle_row(
                SpacingStep::Lg,
                SpacingStep::Lg,
                SpacingStep::Md,
            ));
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

fn build_loading_placeholder(mode: TrackingViewMode, cols: usize) -> view::AnyView {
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
            let tiles = (0..(cols * 2)).map(|_| placeholder_poster_tile()).collect();
            poster_rows(tiles, cols, POSTER_GAP_X, POSTER_GAP_Y)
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

pub(crate) fn placeholder_poster_tile() -> view::AnyView {
    let mut art_skel = Skeleton::new(LengthSpec::Percent(100.0), 0.0);
    art_skel.style.radius = Some(RadiusTier::Lg);
    {
        let l = Arc::make_mut(&mut art_skel.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
        l.min_width = Some(LengthSpec::Px(0.0));
    }
    let art_box = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .radius(RadiusTier::Lg)
            .with_layout(|l| {
                l.aspect_ratio = Some(2.0 / 3.0);
                l.position = PositionSpec::Relative;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((view::widget(art_skel),));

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

                let mid = view::widget(Stack::column(0.0).gap_step(SpacingStep::Sm).with_layout(
                    |l| {
                        l.flex_grow = Some(1.0);
                        l.min_width = Some(LengthSpec::Px(0.0));
                        l.align_items = AlignSpec::Start;
                    },
                ))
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
                    view::widget(subtle_row(
                        SpacingStep::Lg,
                        SpacingStep::Md,
                        SpacingStep::Md,
                    ))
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
                let next_ep = subject.episodes.iter().find(|e| {
                    e.status != EpisodeStatus::Watched && e.status != EpisodeStatus::Unaired
                });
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

                let mid = view::widget(Stack::column(0.0).gap_step(SpacingStep::Sm).with_layout(
                    |l| {
                        l.flex_grow = Some(1.0);
                        l.min_width = Some(LengthSpec::Px(0.0));
                        l.align_items = AlignSpec::Stretch;
                    },
                ))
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

                let row =
                    view::widget(subtle_row(
                        SpacingStep::Lg,
                        SpacingStep::Md,
                        SpacingStep::Md,
                    ))
                    .children((
                        view::widget(thumb),
                        mid,
                        view::widget(Stack::row(0.0).gap_step(SpacingRole::Buttons).with_layout(
                            |l| {
                                l.align_items = AlignSpec::Center;
                                l.flex_shrink = Some(0.0);
                            },
                        ))
                        .children((
                            view::widget(
                                secondary_button(next_str, ControlSize::Small).icon(PLAY_ICON),
                            )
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
