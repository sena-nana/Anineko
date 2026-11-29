//! Default Landing View: 我的追番 (Halo Sky Blue Domain).
//!
//! Top bar features NanaLive-style floating 38px Horizontal Capsule Tab Bars:
//! - Left capsule: Bangumi 5-state collection tabs (`在看` / `想看` / `看过` / `搁置` / `抛弃`)
//!   with solid sky-blue active pill.
//! - Right capsule: Compact `海报网格 | 追番条` floating pill switcher.
//!
//! Below: airy 6-column real Bangumi 2:3 posters (`RadiusTier::Lg` 16px corners, full-pill
//! floating score & unwatched badges) or Halo floating `Surface` card with `Subtle` capsule rows.

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, Route, TrackingViewMode, format_ep};
use anineko_core::{BangumiSubject, CollectionStatus, EpisodeStatus};
use nana_ui::runtime::view::{self, IntoView, progress};
use nana_ui::runtime::{
    Activate, AlignSpec, ContentFit, ControlSize, JustifySpec, LengthSpec, RadiusTier, ScrollAxes,
    ScrollView, SemanticColorRole, Stack, Thumbnail,
};
use nana_ui::theme::{TextWeight, TypeRole};

use crate::capsule::{CapsuleTabItem, capsule_tab_bar, floating_card, subtle_capsule_row};
use crate::design::{
    LAYOUT_GRID_ICON, LIST_ICON, PLAY_ICON, meta_text, muted_text, primary_button,
    secondary_button, styled_text,
};
use crate::halo_theme::AninekoDomain;
use crate::shell::resolve_theme;
use crate::textures::poster_slot;
use crate::views::{poster_rows, poster_tile, send_action};

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let appearance = resolve_theme(app.settings.theme);
    let colorful = app.settings.colorful_domains;

    // Left floating 38px Horizontal Capsule: 5 Bangumi states
    let state_tabs = capsule_tab_bar(
        CollectionStatus::all()
            .into_iter()
            .map(|st| {
                let count = app.subjects_in_collection(st).len();
                CapsuleTabItem {
                    label: format!("{} ({count})", st.label_zh()),
                    icon: None,
                    active: app.selected_collection_tab == st,
                    on_select: Box::new(move |cx| {
                        send_action(cx, AppAction::SetCollectionTab(st));
                    }),
                }
            })
            .collect(),
        AninekoDomain::Tracking,
        appearance,
        colorful,
    );

    // Right compact floating 38px Capsule: 海报网格 | 追番条
    let mode_capsule = capsule_tab_bar(
        vec![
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
        ],
        AninekoDomain::Tracking,
        appearance,
        colorful,
    );

    let top_bar = view::widget(Stack::row(16.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
        l.padding_left = Some(LengthSpec::Px(6.0));
        l.padding_right = Some(LengthSpec::Px(20.0));
        l.padding_top = Some(LengthSpec::Px(8.0));
        l.padding_bottom = Some(LengthSpec::Px(12.0));
        l.flex_shrink = Some(0.0);
    }))
    .children((state_tabs, mode_capsule));

    let subjects = app.subjects_in_collection(app.selected_collection_tab);
    let content: view::AnyView = if subjects.is_empty() {
        view::widget(floating_card(12.0).with_layout(|l| {
            l.padding_top = Some(LengthSpec::Px(56.0));
            l.padding_bottom = Some(LengthSpec::Px(56.0));
            l.align_items = AlignSpec::Center;
        }))
        .children((
            view::widget(styled_text(
                format!("「{}」暂无番剧", app.selected_collection_tab.label_zh()),
                TypeRole::Section,
                TextWeight::Medium,
                Some(SemanticColorRole::Muted),
                Some(1),
            )),
            view::widget(secondary_button("前往找番发现新番 →", ControlSize::Small))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::Navigate(Route::Discover))
                }),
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
                        poster_tile(app, s, Some(sub_line), true)
                    })
                    .collect();
                // 6-column real Bangumi poster wall taking advantage of the reclaimed sidebar width!
                poster_rows(tiles, 6, 16.0, 22.0)
            }
            TrackingViewMode::TrackingRows => build_tracking_rows(&subjects),
        }
    };

    let body = view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Stretch;
        l.padding_left = Some(LengthSpec::Px(6.0));
        l.padding_right = Some(LengthSpec::Px(20.0));
        l.padding_top = Some(LengthSpec::Px(4.0));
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
    view::widget(floating_card(6.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(12.0));
        l.padding_right = Some(LengthSpec::Px(12.0));
        l.padding_top = Some(LengthSpec::Px(12.0));
        l.padding_bottom = Some(LengthSpec::Px(12.0));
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
                thumb.style.radius = Some(RadiusTier::Md);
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
                    .track(SemanticColorRole::Hover)
                    .fill(SemanticColorRole::Accent),
            ));

            let row = view::widget(subtle_capsule_row(16.0, 12.0, 10.0)).children((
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
