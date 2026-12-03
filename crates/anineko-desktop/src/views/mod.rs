//! Anineko desktop views styled with Anineko's NanaDesign (Windows Fluent 2 × Halo) identity:
//! - `tracking`: 我的追番 (default landing, 5-column real Bangumi poster grid / tracking rows)
//! - `discover`: 找番 (每日放送 / Bangumi 热门 / 番剧检索, 5-column poster wall)
//! - `watch`: Unified Watch Page (16:9 cinema viewport, metadata, segmented tabs `选集`/`数据源`)
//! - `cache`: 缓存 (Pro PC Download Center, Inspector, Local Media Library & view-local bottom status bar)
//! - `library`: 本地库 (Cached Anime & User-Added Local Folders)
//! - `settings`: 设置 (Clean rounded `SettingsGroup` sections with Halo pills & toggles)

pub(crate) mod cache;
pub(crate) mod discover;
pub(crate) mod library;
pub(crate) mod settings;
pub(crate) mod tracking;
pub(crate) mod watch;

use std::sync::Arc;
use std::time::Duration;

use anineko_app::{AninekoApp, AppAction, Route};
use anineko_core::BangumiSubject;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ContentFit, Easing, LengthSpec, OverflowSpec, PaintTransform,
    PointerEventsSpec, PointerHoverChanged, PositionSpec, RadiusTier, SemanticColorRole, Stack,
    Thumbnail, Toast, ViewContext, WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, SemanticColorMix, TextWeight, TypeRole};

use crate::design::{muted_text, overlay_hit_button, styled_text};
use crate::textures::poster_slot;
use crate::theme::{NANA_SETTLE, paint_rgba};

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
        Route::Discover => discover::view(app),
        Route::Watch(_) => watch::view(app),
        Route::Cache => cache::view(app),
        Route::Library => library::view(app),
        Route::Settings => settings::view(app),
    }
}

/// Transparent full-poster hit target with zero color mask over the artwork and a crisp
/// `1.5px` Fluent luminous rim border on hover/press.
pub(crate) fn poster_hit_button() -> Button {
    overlay_hit_button(Some(RadiusTier::Lg), |s| {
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
pub(crate) fn poster_title_hit_button() -> Button {
    overlay_hit_button(Some(RadiusTier::Sm), |_| {})
}

/// Builds the shared 2:3 poster art frame (`308px` height, `Lg` Squircle corners) with smooth
/// GPU compositor hover scale (`1.025×`), elevated shadow, and top z-index lift.
pub(crate) fn poster_art_frame(
    build_children: impl FnOnce(&mut view::Children),
) -> view::AnyView {
    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(308.0))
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

    // Transparent full-poster hit target so clicking the artwork enters Watch directly.
    let poster_hit = poster_hit_button();

    let unwatched = subject.unwatched_aired_count();
    let art_box = poster_art_frame(|box_el| {
        box_el.add(view::widget(thumb));
        if subject.score > 0.0 {
            let mut score_text = styled_text(
                format!("★ {:.1}", subject.score),
                TypeRole::Meta,
                TextWeight::Bold,
                None,
                Some(1),
            );
            {
                let l = Arc::make_mut(&mut score_text.style.layout);
                l.white_space = WhiteSpaceSpec::Nowrap;
                l.paint_colors.color = Some(paint_rgba([0.98, 0.78, 0.29, 1.0]));
            }
            let score_pill =
                view::widget(Stack::row(0.0).radius(RadiusTier::Full).with_layout(|l| {
                    l.position = PositionSpec::Absolute;
                    l.offset_top = Some(LengthSpec::Px(8.0));
                    l.offset_right = Some(LengthSpec::Px(8.0));
                    l.padding_left = Some(LengthSpec::Px(8.0));
                    l.padding_right = Some(LengthSpec::Px(8.0));
                    l.padding_top = Some(LengthSpec::Px(2.0));
                    l.padding_bottom = Some(LengthSpec::Px(2.0));
                    l.border_width = Some(1.0);
                    l.pointer_events = Some(PointerEventsSpec::None);
                    l.paint_colors.background = Some(paint_rgba([0.05, 0.07, 0.10, 0.78]));
                    l.paint_colors.border = Some(paint_rgba([1.0, 1.0, 1.0, 0.16]));
                }))
                .children((view::widget(score_text),));
            box_el.add(score_pill);
        }
        if show_tracking_badge && unwatched > 0 {
            let mut badge_text = styled_text(
                format!("剩 {unwatched} 话"),
                TypeRole::Meta,
                TextWeight::Bold,
                Some(SemanticColorRole::AccentText),
                Some(1),
            );
            Arc::make_mut(&mut badge_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;
            let badge = view::widget(
                Stack::row(0.0)
                    .radius(RadiusTier::Full)
                    .surface(SemanticColorRole::Accent)
                    .with_layout(|l| {
                        l.position = PositionSpec::Absolute;
                        l.offset_bottom = Some(LengthSpec::Px(8.0));
                        l.offset_left = Some(LengthSpec::Px(8.0));
                        l.padding_left = Some(LengthSpec::Px(9.0));
                        l.padding_right = Some(LengthSpec::Px(9.0));
                        l.padding_top = Some(LengthSpec::Px(2.0));
                        l.padding_bottom = Some(LengthSpec::Px(2.0));
                        l.border_width = Some(1.0);
                        l.pointer_events = Some(PointerEventsSpec::None);
                        l.paint_colors.border = Some(paint_rgba([1.0, 1.0, 1.0, 0.18]));
                    }),
            )
            .children((view::widget(badge_text),));
            box_el.add(badge);
        }
        box_el.add(view::widget(poster_hit).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::Navigate(Route::Watch(subject_id)));
        }));
    });

    let title_hit = poster_title_hit_button();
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

    let meta_block = view::widget(Stack::column(2.0).width(LengthSpec::Fill).with_layout(|l| {
        l.position = PositionSpec::Relative;
        l.align_items = AlignSpec::Stretch;
        l.min_width = Some(LengthSpec::Px(0.0));
        l.padding_left = Some(LengthSpec::Px(2.0));
        l.padding_right = Some(LengthSpec::Px(2.0));
        l.padding_top = Some(LengthSpec::Px(2.0));
    }))
    .children((
        view::widget(title_hit).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::Navigate(Route::Watch(subject_id)));
        }),
        view::widget(title_text),
        view::widget(sub_text),
    ));

    view::widget(Stack::column(7.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Stretch;
    }))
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
