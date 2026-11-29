//! Declarative anti-cardified NanaUI views for all 8 Anineko screens.

pub(crate) mod detail;
pub(crate) mod discover;
pub(crate) mod downloads;
pub(crate) mod home;
pub(crate) mod library;
pub(crate) mod player;
pub(crate) mod settings;
pub(crate) mod tracking;

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, Route};
use anineko_core::BangumiSubject;
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ContentFit, ControlSize, Entity, JustifySpec, LengthSpec,
    OverflowSpec, PositionSpec, RadiusTier, SemanticColorRole, Stack, Thumbnail, Toast,
    ViewContext,
};
use nana_ui::theme::{TextWeight, TypeRole};

use crate::design::{muted_text, on_media_text};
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
        Route::Home => home::view(app),
        Route::Detail(_) => detail::view(app),
        Route::Tracking => tracking::view(app),
        Route::Discover => discover::view(app),
        Route::Player => player::view(app),
        Route::Downloads => downloads::view(app),
        Route::Library => library::view(app),
        Route::Settings => settings::view(app),
    }
}

/// Borderless 2:3 vertical anime poster tile (anti-cardified: no outer border/box!).
/// Clicking on the title navigates to `Route::Detail(subject.id)`.
pub(crate) fn poster_tile(
    subject: &BangumiSubject,
    subtitle_override: Option<String>,
) -> view::AnyView {
    let subject_id = subject.id;
    let score_text = format!("★ {:.1}", subject.score);
    let sub_line = subtitle_override.unwrap_or_else(|| {
        let studio = subject.studio.as_deref().unwrap_or("TV 动画");
        format!("{} · 全 {} 话", studio, subject.total_episodes)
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
        thumb.style.radius = Some(RadiusTier::Md);
    }

    let score_pill = view::widget(
        Stack::row(0.0)
            .radius(RadiusTier::Sm)
            .surface(SemanticColorRole::ModalScrim)
            .with_layout(|l| {
                l.position = PositionSpec::Absolute;
                l.offset_top = Some(LengthSpec::Px(8.0));
                l.offset_right = Some(LengthSpec::Px(8.0));
                l.padding_left = Some(LengthSpec::Px(6.0));
                l.padding_right = Some(LengthSpec::Px(6.0));
                l.padding_top = Some(LengthSpec::Px(2.0));
                l.padding_bottom = Some(LengthSpec::Px(2.0));
            }),
    )
    .children((view::widget(on_media_text(
        score_text,
        TypeRole::Meta,
        TextWeight::Semibold,
        Some(1),
    )),));

    let unwatched = subject.unwatched_aired_count();
    let art_box = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(246.0))
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .with(|box_el| {
        box_el.add(view::widget(thumb));
        box_el.add(score_pill);
        if unwatched > 0 && subject.collection.is_some() {
            let badge = view::widget(
                Stack::row(0.0)
                    .radius(RadiusTier::Sm)
                    .surface(SemanticColorRole::Accent)
                    .with_layout(|l| {
                        l.position = PositionSpec::Absolute;
                        l.offset_bottom = Some(LengthSpec::Px(8.0));
                        l.offset_left = Some(LengthSpec::Px(8.0));
                        l.padding_left = Some(LengthSpec::Px(6.0));
                        l.padding_right = Some(LengthSpec::Px(6.0));
                        l.padding_top = Some(LengthSpec::Px(2.0));
                        l.padding_bottom = Some(LengthSpec::Px(2.0));
                    }),
            )
            .children((view::widget(on_media_text(
                format!("更新至 {} 话 · 剩 {unwatched}", subject.aired_episodes),
                TypeRole::Meta,
                TextWeight::Medium,
                Some(1),
            )),));
            box_el.add(badge);
        }
    });

    let mut title_btn = Button::new(subject.display_title())
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small);
    {
        let layout = Arc::make_mut(&mut title_btn.style.layout);
        layout.width = Some(LengthSpec::Fill);
        layout.padding_left = Some(LengthSpec::Px(0.0));
        layout.padding_right = Some(LengthSpec::Px(0.0));
        layout.padding_top = Some(LengthSpec::Px(2.0));
        layout.padding_bottom = Some(LengthSpec::Px(0.0));
        layout.justify_content = JustifySpec::Start;
        title_btn.style.control_padding_x = None;
    }

    view::widget(Stack::column(6.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Stretch;
    }))
    .children((
        art_box,
        view::widget(Stack::column(2.0).width(LengthSpec::Fill).with_layout(|l| {
            l.align_items = AlignSpec::Stretch;
            l.min_width = Some(LengthSpec::Px(0.0));
        }))
        .children((
            view::widget(title_btn).on_cx::<Activate>(move |_, _, cx| {
                send_action(cx, AppAction::Navigate(Route::Detail(subject_id)));
            }),
            view::widget(muted_text(sub_line)),
        )),
    ))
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

/// Renders a slice of items into fixed-column rows without wrapping them in boxed cards.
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
