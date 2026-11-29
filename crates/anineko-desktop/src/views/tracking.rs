//! Default Landing View: 我的追番.
//!
//! Opens immediately above the fold with Bangumi 5-state collection tabs
//! (`在看` / `想看` / `看过` / `搁置` / `抛弃`) + a subtle `海报网格` / `追番条` toggle
//! and full-screen breathable 2:3 real Bangumi posters. Clicking any anime enters the
//! unified Watch page (`Route::Watch`) directly.

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, Route, TrackingViewMode, format_ep};
use anineko_core::{BangumiSubject, CollectionStatus, EpisodeStatus};
use nana_ui::runtime::view::{self, IntoView, progress, segmented_option};
use nana_ui::runtime::{
    Activate, AlignSpec, ContentFit, ControlSize, JustifySpec, LengthSpec, RadiusTier, ScrollAxes,
    ScrollView, SegmentedControl, SegmentedOptionChosen, SemanticColorRole, Stack, TabOption, Tabs,
    TabsEvent, Thumbnail,
};
use nana_ui::theme::{BorderWidth, TextWeight, ThemeExpr, ThemeToken, TypeRole};

use crate::design::{
    HAIRLINE, PLAY_ICON, flat_hairline_row, ghost_button, meta_text, muted_text, primary_button,
    styled_text,
};
use crate::textures::poster_slot;
use crate::views::{poster_rows, poster_tile, send_action};

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let selected_key = collection_key(app.selected_collection_tab);
    let tabs = view::widget(
        Tabs::new(selected_key)
            .label("Bangumi 五态收藏")
            .size(ControlSize::Small)
            .options(CollectionStatus::all().map(|st| {
                let count = app.subjects_in_collection(st).len();
                TabOption::new(collection_key(st), format!("{} ({count})", st.label_zh()))
            })),
    )
    .on_cx::<TabsEvent>(|_, ev, cx| {
        if let TabsEvent::Select(val) = ev
            && let Some(status) = key_to_collection(val.as_ref())
        {
            send_action(cx, AppAction::SetCollectionTab(status));
        }
    });

    let mode_toggle = view::widget(
        SegmentedControl::new()
            .label("视图模式")
            .size(ControlSize::Small),
    )
    .children((
        segmented_option("海报网格")
            .selected(app.tracking_view_mode == TrackingViewMode::PosterGrid)
            .on_cx::<SegmentedOptionChosen>(|_, _, cx| {
                send_action(
                    cx,
                    AppAction::SetTrackingViewMode(TrackingViewMode::PosterGrid),
                );
            }),
        segmented_option("追番条")
            .selected(app.tracking_view_mode == TrackingViewMode::TrackingRows)
            .on_cx::<SegmentedOptionChosen>(|_, _, cx| {
                send_action(
                    cx,
                    AppAction::SetTrackingViewMode(TrackingViewMode::TrackingRows),
                );
            }),
    ));

    let top_bar = view::widget(
        Stack::row(16.0)
            .width(LengthSpec::Fill)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(28.0));
                l.padding_right = Some(LengthSpec::Px(28.0));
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
    .children((tabs, mode_toggle));

    let subjects = app.subjects_in_collection(app.selected_collection_tab);
    let content: view::AnyView = if subjects.is_empty() {
        view::widget(
            Stack::column(10.0)
                .width(LengthSpec::Fill)
                .with_layout(|l| {
                    l.padding_top = Some(LengthSpec::Px(72.0));
                    l.align_items = AlignSpec::Center;
                }),
        )
        .children((
            view::widget(styled_text(
                format!("「{}」暂无番剧", app.selected_collection_tab.label_zh()),
                TypeRole::Section,
                TextWeight::Medium,
                Some(SemanticColorRole::Muted),
                Some(1),
            )),
            view::widget(ghost_button("前往找番发现新番 →", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| send_action(cx, AppAction::Navigate(Route::Discover)),
            ),
        ))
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
                poster_rows(tiles, 5, 18.0, 22.0)
            }
            TrackingViewMode::TrackingRows => build_tracking_rows(&subjects),
        }
    };

    let body = view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Stretch;
        l.padding_left = Some(LengthSpec::Px(28.0));
        l.padding_right = Some(LengthSpec::Px(28.0));
        l.padding_top = Some(LengthSpec::Px(18.0));
        l.padding_bottom = Some(LengthSpec::Px(28.0));
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((content,));

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("我的追番列表");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
        l.flex_grow = Some(1.0);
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

fn build_tracking_rows(subjects: &[&BangumiSubject]) -> view::AnyView {
    view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Stretch;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .with(|list| {
        for subject in subjects {
            let sid = subject.id;
            let next_ep = subject
                .episodes
                .iter()
                .find(|e| e.status != EpisodeStatus::Watched && e.status != EpisodeStatus::Unaired);
            let next_ep_id = next_ep.map(|e| e.id);
            let next_str = next_ep.map_or_else(
                || "打开观看".into(),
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

            let mid = view::widget(Stack::column(6.0).with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }))
            .children((
                view::widget(Stack::row(10.0).with_layout(|l| l.align_items = AlignSpec::Center))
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
                    .track(SemanticColorRole::Subtle)
                    .fill(SemanticColorRole::Accent),
            ));

            let row = view::widget(flat_hairline_row(16.0, 12.0)).children((
                view::widget(thumb),
                mid,
                view::widget(Stack::row(8.0).with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.flex_shrink = Some(0.0);
                }))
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
                    view::widget(ghost_button("+1 看过", ControlSize::Small)).on_cx::<Activate>(
                        move |_, _, cx| send_action(cx, AppAction::QuickCheckInNext(sid)),
                    ),
                )),
            ));
            list.add(row);
        }
    })
    .into_any()
}

fn collection_key(status: CollectionStatus) -> &'static str {
    match status {
        CollectionStatus::Watching => "watching",
        CollectionStatus::Wish => "wish",
        CollectionStatus::Done => "done",
        CollectionStatus::OnHold => "on_hold",
        CollectionStatus::Dropped => "dropped",
    }
}

fn key_to_collection(key: &str) -> Option<CollectionStatus> {
    match key {
        "watching" => Some(CollectionStatus::Watching),
        "wish" => Some(CollectionStatus::Wish),
        "done" => Some(CollectionStatus::Done),
        "on_hold" => Some(CollectionStatus::OnHold),
        "dropped" => Some(CollectionStatus::Dropped),
        _ => None,
    }
}
