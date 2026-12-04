//! Anineko desktop views styled with NanaDesign v2 (Seanime Obsidian Cinema × Halo Capsule):
//! - `tracking`: 首页 / 我的追番 (Modular Hero + Continue Watching + 6-column poster wall + Today Schedule)
//! - `schedule`: 放送日历 (7-column Mon–Sun hairline dark calendar grid)
//! - `discover`: 找番 (Spotlight Hero + 精选推荐 / 按季度 / 分类索引, 6-column poster wall)
//! - `detail`: 番剧详情页 (Atmospheric blurred Hero backdrop, 5-state collection, sources & episode cards)
//! - `watch`: 纯净影院播放页 (Full-bleed 16:9 cinema viewport + floating control bar popovers)
//! - `cache`: 缓存 (Pro PC Download Manager, Piece Map, Speed Chart & Local NTFS Hardlink Library)
//! - `library`: 本地库 (6-col KPI summary strip + 6-col poster wall + file list)
//! - `settings`: 设置 (Appearance, Windows material, layout customization, Bangumi, download, player)

pub(crate) mod cache;
pub(crate) mod detail;
pub(crate) mod discover;
pub(crate) mod library;
pub(crate) mod schedule;
pub(crate) mod settings;
pub(crate) mod tracking;
pub(crate) mod watch;

use std::sync::Arc;
use std::time::Duration;

use anineko_app::{AninekoApp, AppAction, Route};
use anineko_core::BangumiSubject;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ContentFit, Easing, JustifySpec, LengthSpec, OverflowSpec,
    PaintTransform, PointerEventsSpec, PointerHoverChanged, PositionSpec, RadiusTier,
    SemanticColorRole, Stack, Thumbnail, Toast, ViewContext, WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, SemanticColorMix, SpacingStep, TextWeight, TypeRole};

use crate::design::{
    HAIRLINE, STAR_ICON, apply_badge_dark_scrim_style, apply_hero_scrim_style,
    apply_media_poster_border_style, muted_text, on_media_text, overlay_hit_button, styled_text,
};
use crate::textures::{backdrop_slot, poster_slot};
use crate::theme::NANA_SETTLE;

/// Desktop 6-column poster wall density constants.
pub(crate) const POSTER_GRID_COLS: usize = 6;
pub(crate) const POSTER_GAP_X: f32 = 14.0;
pub(crate) const POSTER_GAP_Y: f32 = 18.0;
pub(crate) const POSTER_FRAME_HEIGHT: f32 = 256.0;

/// Program message dispatched from NanaUI view handlers to [`crate::shell::AninekoShell`].
#[derive(Debug, Clone)]
pub(crate) enum UiMsg {
    Action(AppAction),
    ToggleThemeQuick,
    PickLocalLibraryFolder,
    PickLocalLibraryFile,
    PickStreamCacheDir,
    PickPermanentLibraryDir,
    PickSourceJsonFile,
    PickExternalSubtitle,
    OpenLocalPath(String),
    OpenExternalUrl(String),
    RemoveToast { id: u64, entity: Entity<Toast> },
    CoversReady,
    SyncWatchOverlay,
}

use nana_ui::runtime::Entity;

/// Dispatches an [`AppAction`] to the runtime program message queue.
pub(crate) fn send_action<C: nana_ui::runtime::View>(
    cx: &mut ViewContext<'_, C>,
    action: AppAction,
) {
    cx.dispatch_program_all(UiMsg::Action(action));
}

/// Builds the active page view for `app.route`.
pub(crate) fn build_page(app: &AninekoApp) -> view::AnyView {
    match app.route {
        Route::Tracking => tracking::view(app),
        Route::Schedule => schedule::view(app),
        Route::Discover => discover::view(app),
        Route::Detail(_) => detail::view(app),
        Route::Watch(_) => watch::view(app),
        Route::Cache => cache::view(app),
        Route::Library => library::view(app),
        Route::Settings => settings::view(app),
    }
}

/// Transparent full-poster hit target with zero color mask over the artwork and a crisp
/// `1.5px` Fluent luminous rim border on hover/press.
pub(crate) fn poster_hit_button(accessible_name: impl Into<String>) -> Button {
    overlay_hit_button(accessible_name, Some(RadiusTier::Lg), |s| {
        s.interaction.base.border_mix =
            Some(SemanticColorMix::alpha(SemanticColorRole::BorderSoft, 0.55));
        s.interaction.hovered.border_mix = Some(SemanticColorMix::alpha(
            SemanticColorRole::AccentStrong,
            0.92,
        ));
        s.interaction.pressed.border = Some(SemanticColorRole::AccentStrong);
        let l = Arc::make_mut(&mut s.layout);
        l.theme.border_width = None;
        l.border_width = Some(1.5);
    })
}

/// Transparent title-area hit target placed behind caption text without any hover color wash.
pub(crate) fn poster_title_hit_button(accessible_name: impl Into<String>) -> Button {
    overlay_hit_button(accessible_name, Some(RadiusTier::Sm), |_| {})
}

/// Builds the shared 2:3 poster art frame (`256px` height for 6-col desktop density, `Lg`
/// Superellipse corners) with GPU compositor hover scale (`1.03×`), elevated shadow, and z-lift.
pub(crate) fn poster_art_frame(
    build_children: impl FnOnce(&mut view::Children),
) -> view::AnyView {
    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(POSTER_FRAME_HEIGHT))
            .radius(RadiusTier::Lg)
            .elevation(ElevationRole::Surface)
            .hittable()
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.pointer_events = Some(PointerEventsSpec::Auto);
            }),
    )
    .with(build_children)
    .on_cx::<PointerHoverChanged>(|stack, ev, cx| {
        let scale = if ev.hovered { 1.03_f32 } else { 1.0_f32 };
        cx.transition()
            .transform(PaintTransform {
                a: scale,
                d: scale,
                ..PaintTransform::IDENTITY
            })
            .duration(Duration::from_millis(if ev.hovered { 200 } else { 160 }))
            .ease(if ev.hovered {
                NANA_SETTLE
            } else {
                Easing::EaseOutCubic
            })
            .start();
        let mut style = stack.node_style();
        style.set_elevation(Some(if ev.hovered {
            ElevationRole::Overlay
        } else {
            ElevationRole::Surface
        }));
        Arc::make_mut(&mut style.layout).z_index = if ev.hovered { Some(4) } else { None };
        *stack = stack.clone().style(style);
    })
    .into_any()
}

/// Clean 2:3 Bangumi anime poster tile with `RadiusTier::Lg` (`12px` Squircle) corners,
/// playful full-pill `★ 8.5` (warm amber) & `剩 21 话` corner badges, and 2-line caption.
/// Clicking anywhere on the poster or title opens the unified Watch page (`Route::Watch`).
pub(crate) fn poster_tile(
    subject: &BangumiSubject,
    subtitle_override: Option<String>,
    show_tracking_badge: bool,
) -> view::AnyView {
    let subject_id = subject.id;

    let sub_line = subtitle_override.unwrap_or_else(|| {
        let ep_part = if subject.total_episodes > 0 {
            format!("全 {} 话", subject.total_episodes)
        } else {
            "连载中".into()
        };
        if !subject.air_date.is_empty() {
            let ym = subject.air_date.get(0..7).unwrap_or(&subject.air_date);
            format!("{ep_part} · {ym}")
        } else if let Some(studio) = &subject.studio {
            format!("{ep_part} · {studio}")
        } else {
            ep_part
        }
    });

    let mut thumb = Thumbnail::new(poster_slot(subject.id))
        .fit(ContentFit::Cover)
        .label(subject.display_title());
    {
        let layout = Arc::make_mut(&mut thumb.style.layout);
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(LengthSpec::Fill);
        layout.min_width = Some(LengthSpec::Px(0.0));
        layout.min_height = Some(LengthSpec::Px(0.0));
        thumb.style.radius = Some(RadiusTier::Lg);
    }

    let poster_hit = poster_hit_button(format!("查看 {} 详情", subject.display_title()));

    let corner_left_label = if show_tracking_badge {
        if subject.total_episodes > 0 {
            Some(format!("{}/{}", subject.watched_episodes, subject.total_episodes))
        } else if subject.watched_episodes > 0 {
            Some(format!("{} 话", subject.watched_episodes))
        } else {
            None
        }
    } else if subject.total_episodes > 0 {
        Some(format!("{} 话", subject.total_episodes))
    } else {
        None
    };

    let art_box = poster_art_frame(|box_el| {
        box_el.add(view::widget(thumb));
        if subject.score > 0.0 {
            let mut star_icon = nana_ui::runtime::IconGlyph::new(STAR_ICON).size(11.0);
            star_icon.style.foreground = Some(SemanticColorRole::Warning);
            let mut score_text = styled_text(
                format!("{:.1}", subject.score),
                TypeRole::Meta,
                TextWeight::Bold,
                Some(SemanticColorRole::OnMedia),
                Some(1),
            );
            Arc::make_mut(&mut score_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;
            let score_stack = Stack::row(0.0)
                .gap_step(SpacingStep::Xxs)
                .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
                .radius(RadiusTier::Full)
                .with_layout(|l| {
                    l.position = PositionSpec::Absolute;
                    l.offset_bottom = Some(LengthSpec::Px(8.0));
                    l.offset_right = Some(LengthSpec::Px(8.0));
                    l.align_items = AlignSpec::Center;
                    l.pointer_events = Some(PointerEventsSpec::None);
                    apply_badge_dark_scrim_style(l);
                });
            let score_pill = view::widget(score_stack)
                .children((view::widget(star_icon), view::widget(score_text)));
            box_el.add(score_pill);
        }
        if let Some(left_lbl) = corner_left_label {
            let mut badge_text = styled_text(
                left_lbl,
                TypeRole::Meta,
                TextWeight::Semibold,
                Some(SemanticColorRole::OnMedia),
                Some(1),
            );
            Arc::make_mut(&mut badge_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;
            let badge = view::widget(
                Stack::row(0.0)
                    .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
                    .radius(RadiusTier::Full)
                    .with_layout(|l| {
                        l.position = PositionSpec::Absolute;
                        l.offset_bottom = Some(LengthSpec::Px(8.0));
                        l.offset_left = Some(LengthSpec::Px(8.0));
                        l.pointer_events = Some(PointerEventsSpec::None);
                        apply_badge_dark_scrim_style(l);
                    }),
            )
            .children((view::widget(badge_text),));
            box_el.add(badge);
        }
        box_el.add(view::widget(poster_hit).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::OpenAnimeDetail(subject_id));
        }));
    });

    let title_hit = poster_title_hit_button(format!("查看 {} 详情", subject.display_title()));
    let mut title_text = styled_text(
        subject.display_title(),
        TypeRole::Body,
        TextWeight::Semibold,
        None,
        Some(1),
    );
    Arc::make_mut(&mut title_text.style.layout).pointer_events = Some(PointerEventsSpec::None);
    let mut sub_text = muted_text(sub_line);
    Arc::make_mut(&mut sub_text.style.layout).pointer_events = Some(PointerEventsSpec::None);

    let meta_block = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xxs)
            .padding_step(SpacingStep::Xxs, SpacingStep::Xxs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((
        view::widget(title_hit).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::OpenAnimeDetail(subject_id));
        }),
        view::widget(title_text),
        view::widget(sub_text),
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

/// Invisible flex spacer filling empty grid cells on the last row so posters keep uniform widths.
pub(crate) fn grid_filler() -> view::AnyView {
    view::widget(Stack::column(0.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .into_any()
}

/// Renders poster tiles into fixed-column rows without wrapping them in boxed cards.
pub(crate) fn poster_rows(
    items: Vec<view::AnyView>,
    cols: usize,
    gap_x: f32,
    gap_y: f32,
) -> view::AnyView {
    let cols = cols.max(1);
    let mut rows = Vec::new();
    let mut iter = items.into_iter();
    loop {
        let chunk: Vec<view::AnyView> = iter.by_ref().take(cols).collect();
        if chunk.is_empty() {
            break;
        }
        let missing = cols.saturating_sub(chunk.len());
        let row_el = view::widget(Stack::row(gap_x).width(LengthSpec::Fill).with_layout(|l| {
            l.align_items = AlignSpec::Start;
            l.min_width = Some(LengthSpec::Px(0.0));
        }))
        .with(|r| {
            for item in chunk {
                r.add(item);
            }
            for _ in 0..missing {
                r.add(grid_filler());
            }
        });
        rows.push(row_el.into_any());
    }
    view::widget(
        Stack::column(gap_y)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .with(|col| {
        for r in rows {
            col.add(r);
        }
    })
    .into_any()
}

/// Small muted row label for inline filter strips (`题材`, `年份`, `排序`).
pub(crate) fn filter_row_label(label: &str) -> view::AnyView {
    view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(42.0))
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((view::widget(styled_text(
        label,
        TypeRole::Meta,
        TextWeight::Medium,
        Some(SemanticColorRole::Muted),
        Some(1),
    )),))
    .into_any()
}

/// Shared Seanime-inspired atmospheric Hero Banner Card rendered with the subject's local
/// blurred 16:9 `backdrop:{subject_id}`, layered dark scrim, crisp 2:3 mini poster, metadata,
/// synopsis, and caller-supplied CTA / top-right / footer controls.
#[allow(clippy::too_many_arguments)]
pub(crate) fn hero_banner_card(
    subject: &BangumiSubject,
    eyebrow: &str,
    extra_meta: Option<String>,
    height: f32,
    actions: Vec<view::AnyView>,
    top_right: Option<view::AnyView>,
    footer_controls: Option<view::AnyView>,
) -> view::AnyView {
    let mut bd_thumb = Thumbnail::new(backdrop_slot(subject.id))
        .fit(ContentFit::Cover)
        .label(format!("{} 背景", subject.display_title()));
    {
        let l = Arc::make_mut(&mut bd_thumb.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
        l.pointer_events = Some(PointerEventsSpec::None);
    }

    let scrim = view::widget(Stack::row(0.0).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
        l.pointer_events = Some(PointerEventsSpec::None);
        apply_hero_scrim_style(l);
    }));

    let mut mini_poster = Thumbnail::new(poster_slot(subject.id))
        .fit(ContentFit::Cover)
        .label(subject.display_title());
    mini_poster.style.radius = Some(RadiusTier::Lg);
    {
        let l = Arc::make_mut(&mut mini_poster.style.layout);
        l.width = Some(LengthSpec::Px(108.0));
        l.height = Some(LengthSpec::Px(154.0));
        l.min_width = Some(LengthSpec::Px(108.0));
        l.min_height = Some(LengthSpec::Px(154.0));
        l.flex_shrink = Some(0.0);
    }
    let poster_box = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Px(108.0))
            .height(LengthSpec::Px(154.0))
            .radius(RadiusTier::Lg)
            .elevation(ElevationRole::Overlay)
            .with_layout(|l| {
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.flex_shrink = Some(0.0);
                apply_media_poster_border_style(l);
            }),
    )
    .children((view::widget(mini_poster),));

    let mut eyebrow_txt = on_media_text(eyebrow, TypeRole::Meta, TextWeight::Semibold, Some(1));
    Arc::make_mut(&mut eyebrow_txt.style.layout).white_space = WhiteSpaceSpec::Nowrap;
    let eyebrow_pill = view::widget(
        Stack::row(0.0)
            .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
            .radius(RadiusTier::Full)
            .with_layout(|l| {
                apply_badge_dark_scrim_style(l);
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((view::widget(eyebrow_txt),));

    let mut meta_parts = Vec::new();
    if subject.score > 0.0 {
        meta_parts.push(format!("★ {:.1}", subject.score));
    }
    if let Some(extra) = extra_meta {
        meta_parts.push(extra);
    } else if subject.total_episodes > 0 {
        meta_parts.push(format!("全 {} 话", subject.total_episodes));
    }
    if let Some(studio) = &subject.studio {
        meta_parts.push(studio.clone());
    }
    let meta_str = meta_parts.join(" · ");

    let top_meta_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .with(|r| {
        r.add(eyebrow_pill);
        if !meta_str.is_empty() {
            r.add(view::widget(on_media_text(
                meta_str,
                TypeRole::Meta,
                TextWeight::Medium,
                Some(1),
            )));
        }
    });

    let title = view::widget(on_media_text(
        subject.display_title(),
        TypeRole::Display,
        TextWeight::Bold,
        Some(1),
    ));

    let synopsis = if subject.summary.trim().is_empty() {
        "暂无作品简介，点击查看详情以浏览分集、数据源与追番进度。"
    } else {
        subject.summary.trim()
    };
    let synopsis_view = view::widget(on_media_text(
        synopsis,
        TypeRole::Body,
        TextWeight::Regular,
        Some(2),
    ));

    let cta_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = nana_ui::runtime::FlexWrap::Wrap;
            }),
    )
    .children(actions);

    let info_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((top_meta_row, title, synopsis_view, cta_row));

    let main_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xl)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.flex_grow = Some(1.0);
            }),
    )
    .children((poster_box, info_col));

    let mut header_bar = Vec::new();
    header_bar.push(
        view::widget(Stack::row(0.0).with_layout(|l| l.flex_grow = Some(1.0))).into_any(),
    );
    if let Some(tr) = top_right {
        header_bar.push(tr);
    }

    let foreground_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .padding_step(SpacingStep::Lg, SpacingStep::Md)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .with(|col| {
        if !header_bar.is_empty() {
            col.add(
                view::widget(
                    Stack::row(0.0)
                        .width(LengthSpec::Fill)
                        .with_layout(|l| {
                            l.align_items = AlignSpec::Center;
                            l.justify_content = JustifySpec::End;
                            l.flex_shrink = Some(0.0);
                        }),
                )
                .children(header_bar),
            );
        }
        col.add(main_row);
        if let Some(footer) = footer_controls {
            col.add(footer);
        }
    });

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(height))
            .radius(RadiusTier::Lg)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((view::widget(bd_thumb), scrim, foreground_col))
    .into_any()
}

/// Shared crisp 6px-tall Seanime-style capsule dot strip for Hero / Spotlight carousels.
pub(crate) fn hero_carousel_dots(
    len: usize,
    active_idx: usize,
    make_action: impl Fn(usize) -> AppAction + Copy + Send + 'static,
) -> view::AnyView {
    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
            }),
    )
    .with(|r| {
        for i in 0..len {
            let active = i == active_idx;
            let w = if active { 22.0 } else { 7.0 };
            let hit = overlay_hit_button(format!("切换到第 {} 项", i + 1), Some(RadiusTier::Full), move |s| {
                s.interaction.hovered.background = Some(SemanticColorRole::OnMedia);
                let l = Arc::make_mut(&mut s.layout);
                l.width = Some(LengthSpec::Px(w));
                l.height = Some(LengthSpec::Px(6.0));
                l.min_width = Some(LengthSpec::Px(w));
                l.min_height = Some(LengthSpec::Px(6.0));
                l.max_height = Some(LengthSpec::Px(6.0));
                l.padding_top = Some(LengthSpec::Px(0.0));
                l.padding_bottom = Some(LengthSpec::Px(0.0));
                l.padding_left = Some(LengthSpec::Px(0.0));
                l.padding_right = Some(LengthSpec::Px(0.0));
                l.theme.min_height = None;
            });
            let dot = view::widget(
                Stack::row(0.0)
                    .radius(RadiusTier::Full)
                    .surface(if active {
                        SemanticColorRole::OnMedia
                    } else {
                        SemanticColorRole::BorderStrong
                    })
                    .with_layout(move |l| {
                        l.position = PositionSpec::Relative;
                        l.width = Some(LengthSpec::Px(w));
                        l.height = Some(LengthSpec::Px(6.0));
                        l.min_width = Some(LengthSpec::Px(w));
                        l.min_height = Some(LengthSpec::Px(6.0));
                        l.max_height = Some(LengthSpec::Px(6.0));
                        l.flex_shrink = Some(0.0);
                    }),
            )
            .children((view::widget(hit).on_cx::<Activate>(move |_, _, cx| {
                send_action(cx, make_action(i));
            }),));
            r.add(dot);
        }
    })
    .into_any()
}
