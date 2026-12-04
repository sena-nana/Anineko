//! View: 放送日历 (`Route::Schedule`) — Seanime-inspired 7-Column Weekly Grid.
//!
//! Displays Monday–Sunday side-by-side inside hairline-bordered dark columns, highlighting
//! today's column with a sky-blue accent header and embedding compact artwork cards that
//! open `Route::Detail(subject_id)`.

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction};
use anineko_core::{AirDay, CollectionStatus, ScheduleEntry};
use nana_ui::runtime::view::{self, IntoView, empty_state};
use nana_ui::runtime::{
    Activate, AlignSpec, ContentFit, JustifySpec, LengthSpec, OverflowSpec, PointerEventsSpec,
    PositionSpec, RadiusTier, ScrollAxes, ScrollView, SemanticColorRole, Stack, Thumbnail,
    WhiteSpaceSpec,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

use crate::capsule::{accent_pill_badge, filter_pill, status_dot, surface_card};
use crate::design::{
    CALENDAR_ICON, HAIRLINE, muted_text, overlay_hit_button, quiet_badge, styled_text,
};
use crate::textures::poster_slot;
use crate::views::send_action;

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let today = AninekoApp::today_air_day();
    let today_count = app.schedule_for_day(today).len();

    let left_header = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .children((
        view::widget(styled_text(
            "放送日历",
            TypeRole::Title,
            TextWeight::Bold,
            None,
            Some(1),
        )),
        accent_pill_badge(
            format!("今日 · {} · {today_count} 部", today.label_zh()),
            false,
        ),
    ));

    let filter_pills = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .children((
        filter_pill("全部放送", !app.schedule_watching_only, |cx| {
            send_action(cx, AppAction::SetScheduleWatchingOnly(false));
        }),
        filter_pill("仅看在追", app.schedule_watching_only, |cx| {
            send_action(cx, AppAction::SetScheduleWatchingOnly(true));
        }),
    ));

    let top_bar = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Lg)
            .padding_step(SpacingStep::Page, SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((left_header, filter_pills));

    let mut total_visible = 0usize;
    let columns: Vec<view::AnyView> = AirDay::all()
        .into_iter()
        .map(|day| {
            let entries: Vec<&ScheduleEntry> = app
                .schedule_for_day(day)
                .iter()
                .filter(|entry| {
                    if !app.schedule_watching_only {
                        return true;
                    }
                    app.subject(entry.subject_id)
                        .and_then(|s| s.collection)
                        == Some(CollectionStatus::Watching)
                })
                .collect();
            total_visible += entries.len();
            build_day_column(app, day, day == today, &entries)
        })
        .collect();

    let main_content = if total_visible == 0 && app.catalog.schedule.is_empty() {
        view::widget(
            Stack::column(0.0)
                .padding_step(SpacingStep::Page, SpacingStep::Xl)
                .width(LengthSpec::Fill)
                .with_layout(|l| l.align_items = AlignSpec::Center),
        )
        .children((empty_state("放送日历暂未就绪")
            .message("联网后将自动拉取 Bangumi 本季每日放送表")
            .icon(CALENDAR_ICON)
            .into_any(),))
        .into_any()
    } else {
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Md)
                .padding_step(SpacingStep::Page, SpacingStep::Md)
                .width(LengthSpec::Fill)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Stretch;
                    l.min_width = Some(LengthSpec::Px(0.0));
                    l.padding_bottom = Some(LengthSpec::Px(28.0));
                }),
        )
        .children(columns)
        .into_any()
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
    .children((top_bar, view::widget(scroll).children((main_content,))))
    .into_any()
}

fn build_day_column(
    app: &AninekoApp,
    day: AirDay,
    is_today: bool,
    entries: &[&ScheduleEntry],
) -> view::AnyView {
    let mut card = surface_card(SpacingStep::Sm);
    card.style = card.style.padding_step(SpacingStep::Sm, SpacingStep::Sm);
    if is_today {
        card.style.border = Some(SemanticColorRole::Accent);
    }
    {
        let l = Arc::make_mut(&mut card.style.layout);
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(360.0));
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
            .padding_step(SpacingStep::Xs, SpacingStep::Xxs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
            }),
    )
    .children((view::widget(day_title), count_badge));

    let items_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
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
            col.add(schedule_cell_card(app, entry));
        }
    });

    view::widget(card)
        .children((col_header, items_col))
        .into_any()
}

fn schedule_cell_card(app: &AninekoApp, entry: &ScheduleEntry) -> view::AnyView {
    let subject_id = entry.subject_id;
    let is_watching = app
        .subject(subject_id)
        .and_then(|s| s.collection)
        == Some(CollectionStatus::Watching);

    let display_name = app
        .subject(subject_id)
        .map(|s| s.display_title())
        .or_else(|| {
            let cn = entry.title_cn.trim();
            (!cn.is_empty()).then_some(cn)
        })
        .unwrap_or(entry.title.as_str());

    let mut thumb = Thumbnail::new(poster_slot(subject_id))
        .fit(ContentFit::Cover)
        .label(display_name);
    thumb.style.radius = Some(RadiusTier::Sm);
    {
        let l = Arc::make_mut(&mut thumb.style.layout);
        l.width = Some(LengthSpec::Px(36.0));
        l.height = Some(LengthSpec::Px(50.0));
        l.min_width = Some(LengthSpec::Px(36.0));
        l.min_height = Some(LengthSpec::Px(50.0));
        l.flex_shrink = Some(0.0);
        l.pointer_events = Some(PointerEventsSpec::None);
    }

    let mut title_txt = styled_text(
        display_name,
        TypeRole::Meta,
        TextWeight::Semibold,
        None,
        Some(2),
    );
    {
        let l = Arc::make_mut(&mut title_txt.style.layout);
        l.overflow_x = OverflowSpec::Hidden;
        l.text_overflow_ellipsis = true;
        l.pointer_events = Some(PointerEventsSpec::None);
    }

    let air = entry.air_time.trim();
    let sub_str = match (entry.latest_episode > 0, !air.is_empty()) {
        (true, true) => format!("第 {} 话 · {air}", entry.latest_episode),
        (true, false) => format!("第 {} 话", entry.latest_episode),
        (false, true) => air.to_owned(),
        (false, false) => format!("★ {:.1}", entry.score),
    };
    let mut sub_txt = muted_text(sub_str);
    {
        let l = Arc::make_mut(&mut sub_txt.style.layout);
        l.overflow_x = OverflowSpec::Hidden;
        l.text_overflow_ellipsis = true;
        l.pointer_events = Some(PointerEventsSpec::None);
    }

    let bottom_meta = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    )
    .with(|r| {
        if is_watching {
            r.add(status_dot(SemanticColorRole::Accent));
        }
        r.add(view::widget(sub_txt));
    });

    let info_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xxs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    )
    .children((view::widget(title_txt), bottom_meta));

    let hit = overlay_hit_button(
        format!("查看 {display_name} 详情"),
        Some(RadiusTier::Md),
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
            .surface(SemanticColorRole::Subtle)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.align_items = AlignSpec::Center;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((
        view::widget(hit).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::OpenAnimeDetail(subject_id));
        }),
        view::widget(thumb),
        info_col,
    ))
    .into_any()
}
