//! View 4: 放送表 (Mon–Sun Weekday Tabs + Dense 2:3 Borderless Poster Wall).

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction};
use anineko_core::AirDay;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    AlignSpec, ControlSize, JustifySpec, LengthSpec, ScrollAxes, ScrollView, SemanticColorRole,
    Stack, TabOption, Tabs, TabsEvent,
};
use nana_ui::theme::{BorderWidth, ThemeExpr, ThemeToken};

use crate::design::{HAIRLINE, muted_text, section_header};
use crate::views::{poster_rows, poster_tile, send_action};

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let tabs = view::widget(
        Tabs::new(day_key(app.discover_day))
            .label("每周放送表")
            .size(ControlSize::Small)
            .options(AirDay::all().map(|day| TabOption::new(day_key(day), day.label_zh()))),
    )
    .on_cx::<TabsEvent>(|_, ev, cx| {
        if let TabsEvent::Select(val) = ev
            && let Some(day) = key_to_day(val.as_ref())
        {
            send_action(cx, AppAction::SelectScheduleDay(day));
        }
    });

    let top_bar = view::widget(
        Stack::row(16.0)
            .width(LengthSpec::Fill)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(32.0));
                l.padding_right = Some(LengthSpec::Px(32.0));
                l.padding_top = Some(LengthSpec::Px(10.0));
                l.padding_bottom = Some(LengthSpec::Px(10.0));
                l.flex_shrink = Some(0.0);
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.theme.border_bottom_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((
        tabs,
        view::widget(muted_text("Bangumi + Mikan 每日新番放送时间表")),
    ));

    let schedule_entries = app.schedule_for_day(app.discover_day);
    let day_tiles: Vec<view::AnyView> = schedule_entries
        .iter()
        .filter_map(|entry| {
            let subject = app.subject(entry.subject_id)?;
            let sub = format!(
                "{} · 第 {} 话 · {}",
                entry.air_time,
                entry.latest_episode,
                entry.best_fansub.as_deref().unwrap_or("待更新")
            );
            Some(poster_tile(subject, Some(sub)))
        })
        .collect();

    let all_tiles: Vec<view::AnyView> = app
        .catalog
        .subjects
        .iter()
        .map(|s| poster_tile(s, None))
        .collect();

    let body = view::widget(
        Stack::column(28.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(32.0));
                l.padding_right = Some(LengthSpec::Px(32.0));
                l.padding_top = Some(LengthSpec::Px(20.0));
                l.padding_bottom = Some(LengthSpec::Px(36.0));
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((
        view::widget(
            Stack::column(14.0)
                .width(LengthSpec::Fill)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Stretch;
                }),
        )
        .children((
            section_header(
                &format!("{}更新番剧", app.discover_day.label_zh()),
                &format!("共 {} 部更新 · 点击海报查看双源", day_tiles.len()),
                view::widget(Stack::row(0.0)),
            ),
            poster_rows(day_tiles, 4, 20.0, 22.0),
        )),
        view::widget(
            Stack::column(14.0)
                .width(LengthSpec::Fill)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Stretch;
                }),
        )
        .children((
            section_header(
                "本季全量番剧索引",
                "按 Bangumi 评分排序",
                view::widget(Stack::row(0.0)),
            ),
            poster_rows(all_tiles, 4, 20.0, 22.0),
        )),
    ));

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("每周放送表");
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
            .surface(SemanticColorRole::Background)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((top_bar, view::widget(scroll).children((body,))))
    .into_any()
}

fn day_key(day: AirDay) -> &'static str {
    match day {
        AirDay::Monday => "mon",
        AirDay::Tuesday => "tue",
        AirDay::Wednesday => "wed",
        AirDay::Thursday => "thu",
        AirDay::Friday => "fri",
        AirDay::Saturday => "sat",
        AirDay::Sunday => "sun",
    }
}

fn key_to_day(key: &str) -> Option<AirDay> {
    match key {
        "mon" => Some(AirDay::Monday),
        "tue" => Some(AirDay::Tuesday),
        "wed" => Some(AirDay::Wednesday),
        "thu" => Some(AirDay::Thursday),
        "fri" => Some(AirDay::Friday),
        "sat" => Some(AirDay::Saturday),
        "sun" => Some(AirDay::Sunday),
        _ => None,
    }
}
