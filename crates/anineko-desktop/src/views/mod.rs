//! Authentic Animeko desktop views styled with NanaLive's 「光环 Halo」 Capsule Design System:
//! - `tracking`: 我的追番 (default landing, Sky Blue domain)
//! - `discover`: 找番 (Daily Schedule / Bangumi Hot / Search & Index, Lavender domain)
//! - `watch`: Unified Watch Page (Cinema viewport + Floating Metadata + NanaLive Right-Stack Capsule Tabs)
//! - `cache`: 缓存 (Pro PC Download Manager, Inspector, Local Media Library & Floating Bottom Status Capsule, Teal domain)
//! - `settings`: 设置 (Floating Surface Lg cards + Subtle capsule rows + Colorful/Monochrome & Light/Dark toggles)

pub(crate) mod cache;
pub(crate) mod discover;
pub(crate) mod settings;
pub(crate) mod tracking;
pub(crate) mod watch;

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, Route};
use anineko_core::BangumiSubject;
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ContentFit, ControlSize, Entity, LengthSpec, OverflowSpec,
    PositionSpec, RadiusTier, SemanticColorRole, Stack, Thumbnail, Toast, ViewContext,
    WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, TextWeight, TypeRole};

use crate::design::{muted_text, on_media_text, styled_text};
use crate::halo_theme::{AninekoDomain, domain_tone, paint_color, paint_rgba, palette};
use crate::shell::resolve_theme;
use crate::textures::poster_slot;

/// Program message dispatched from NanaUI view handlers to [`crate::shell::AninekoShell`].
#[derive(Debug, Clone)]
pub(crate) enum UiMsg {
    Action(AppAction),
    ToggleThemeQuick,
    RemoveToast { id: u64, entity: Entity<Toast> },
}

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
        Route::Settings => settings::view(app),
    }
}

/// Clean Halo 2:3 Bangumi anime poster tile with `RadiusTier::Lg` (`16px`) corners,
/// crisp full-pill floating `★ 8.5` & `剩 21 话` corner pills, and 2-line caption.
/// Clicking anywhere on the poster or title opens the unified Watch page (`Route::Watch`).
pub(crate) fn poster_tile(
    app: &AninekoApp,
    subject: &BangumiSubject,
    subtitle_override: Option<String>,
    show_tracking_badge: bool,
) -> view::AnyView {
    let subject_id = subject.id;
    let appearance = resolve_theme(app.settings.theme);
    let colorful = app.settings.colorful_domains;
    let tracking_tone = domain_tone(AninekoDomain::Tracking, appearance, colorful);
    let pal = palette(appearance);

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
    let mut poster_hit = Button::new("")
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small);
    {
        let l = Arc::make_mut(&mut poster_hit.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
        poster_hit.style.control_padding_x = None;
        poster_hit.style.radius = Some(RadiusTier::Lg);
    }

    let unwatched = subject.unwatched_aired_count();
    let art_box = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(288.0))
            .radius(RadiusTier::Lg)
            .elevation(ElevationRole::Surface)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .with(|box_el| {
        box_el.add(view::widget(thumb));
        if subject.score > 0.0 {
            let mut score_text = on_media_text(
                format!("★ {:.1}", subject.score),
                TypeRole::Meta,
                TextWeight::Semibold,
                Some(1),
            );
            Arc::make_mut(&mut score_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;
            let score_pill =
                view::widget(Stack::row(0.0).radius(RadiusTier::Full).with_layout(|l| {
                    l.position = PositionSpec::Absolute;
                    l.offset_top = Some(LengthSpec::Px(8.0));
                    l.offset_right = Some(LengthSpec::Px(8.0));
                    l.padding_left = Some(LengthSpec::Px(8.0));
                    l.padding_right = Some(LengthSpec::Px(8.0));
                    l.padding_top = Some(LengthSpec::Px(2.0));
                    l.padding_bottom = Some(LengthSpec::Px(2.0));
                    l.paint_colors.background = Some(paint_rgba([0.07, 0.09, 0.14, 0.78]));
                }))
                .children((view::widget(score_text),));
            box_el.add(score_pill);
        }
        if show_tracking_badge && unwatched > 0 {
            let mut badge_text = styled_text(
                format!("剩 {unwatched} 话"),
                TypeRole::Meta,
                TextWeight::Semibold,
                None,
                Some(1),
            );
            {
                let l = Arc::make_mut(&mut badge_text.style.layout);
                l.white_space = WhiteSpaceSpec::Nowrap;
                l.paint_colors.color = Some(paint_color(pal.accent_text));
            }
            let badge = view::widget(Stack::row(0.0).radius(RadiusTier::Full).with_layout(
                move |l| {
                    l.position = PositionSpec::Absolute;
                    l.offset_bottom = Some(LengthSpec::Px(8.0));
                    l.offset_left = Some(LengthSpec::Px(8.0));
                    l.padding_left = Some(LengthSpec::Px(8.0));
                    l.padding_right = Some(LengthSpec::Px(8.0));
                    l.padding_top = Some(LengthSpec::Px(2.0));
                    l.padding_bottom = Some(LengthSpec::Px(2.0));
                    l.paint_colors.background = Some(paint_color(tracking_tone.solid));
                },
            ))
            .children((view::widget(badge_text),));
            box_el.add(badge);
        }
        box_el.add(view::widget(poster_hit).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::Navigate(Route::Watch(subject_id)));
        }));
    });

    let mut title_hit = Button::new("")
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small);
    {
        let l = Arc::make_mut(&mut title_hit.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
        title_hit.style.control_padding_x = None;
    }

    let meta_block = view::widget(Stack::column(2.0).width(LengthSpec::Fill).with_layout(|l| {
        l.position = PositionSpec::Relative;
        l.align_items = AlignSpec::Stretch;
        l.min_width = Some(LengthSpec::Px(0.0));
        l.padding_left = Some(LengthSpec::Px(2.0));
        l.padding_right = Some(LengthSpec::Px(2.0));
        l.padding_top = Some(LengthSpec::Px(2.0));
    }))
    .children((
        view::widget(styled_text(
            subject.display_title(),
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        view::widget(muted_text(sub_line)),
        view::widget(title_hit).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::Navigate(Route::Watch(subject_id)));
        }),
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
