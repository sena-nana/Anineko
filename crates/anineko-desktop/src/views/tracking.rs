//! Default Landing View: 我的追番 (Anineko Clear Azure Blue Capsule Identity).
//!
//! Top bar features lively full-pill collection tabs (`在看` / `想看` / `看过` / `搁置` / `抛弃`)
//! paired with a right-side `海报网格 | 追番条` capsule switcher, above an airy 5-column real
//! Bangumi 2:3 poster grid with `Lg` corners and playful pill corner badges.

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, Route, TrackingViewMode, format_ep};
use anineko_core::{BangumiSubject, CollectionStatus, EpisodeStatus};
use nana_ui::runtime::view::{self, IntoView, progress};
use nana_ui::runtime::{
    Activate, AlignSpec, ContentFit, ControlSize, IconGlyph, JustifySpec, LengthSpec, NodeStyle,
    RadiusTier, ScrollAxes, ScrollView, SemanticColorRole, Stack, Thumbnail, WhiteSpaceSpec,
};
use nana_ui::theme::{TextWeight, TypeRole};

use crate::capsule::{
    CAPSULE_HEIGHT, CapsuleTabItem, capsule_tab_bar, status_dot, subtle_row, surface_panel,
};
use crate::design::{
    DISCOVER_ICON, LAYOUT_GRID_ICON, LIST_ICON, PLAY_ICON, REFRESH_ICON, SPARKLES_ICON, meta_text,
    muted_text, primary_button, secondary_button, styled_text,
};
use crate::textures::poster_slot;
use crate::views::{poster_rows, poster_tile, send_action};

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    if !app.is_bangumi_assumed_logged_in() {
        return build_unauthenticated_onboarding(app);
    }

    // Left full-pill collection tabs: 5 Bangumi states
    let state_tabs = capsule_tab_bar(
        CollectionStatus::all()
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
                    active: app.selected_collection_tab == st,
                    on_select: Box::new(move |cx| {
                        send_action(cx, AppAction::SetCollectionTab(st));
                    }),
                }
            })
            .collect(),
    );

    // Compact manual sync button next to 海报网格 | 追番条
    let sync_label = if app.bangumi_sync_busy {
        "同步中…"
    } else {
        "同步"
    };
    let mut sync_btn = secondary_button(sync_label, ControlSize::Small).icon(REFRESH_ICON);
    sync_btn.style.radius = Some(RadiusTier::Full);
    {
        let l = Arc::make_mut(&mut sync_btn.style.layout);
        l.height = Some(LengthSpec::Px(CAPSULE_HEIGHT));
        l.min_height = Some(LengthSpec::Px(CAPSULE_HEIGHT));
        l.padding_left = Some(LengthSpec::Px(13.0));
        l.padding_right = Some(LengthSpec::Px(14.0));
        l.flex_shrink = Some(0.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
    }

    // Right compact capsule switcher: 海报网格 | 追番条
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

    let right_controls = view::widget(Stack::row(10.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        view::widget(sync_btn).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AppAction::SyncBangumiCollections);
        }),
        mode_capsule,
    ));

    let top_bar = view::widget(Stack::row(16.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
        l.padding_left = Some(LengthSpec::Px(24.0));
        l.padding_right = Some(LengthSpec::Px(24.0));
        l.padding_top = Some(LengthSpec::Px(16.0));
        l.padding_bottom = Some(LengthSpec::Px(12.0));
        l.flex_shrink = Some(0.0);
    }))
    .children((state_tabs, right_controls));

    let subjects = app.subjects_in_collection(app.selected_collection_tab);
    let content: view::AnyView =
        if app.bangumi_session_checking || (app.bangumi_sync_busy && subjects.is_empty()) {
            build_loading_placeholder(app.tracking_view_mode)
        } else if subjects.is_empty() {
            view::widget(surface_panel(12.0).with_layout(|l| {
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
                            poster_tile(s, Some(sub_line), true)
                        })
                        .collect();
                    // Airy 5-column real Bangumi 2:3 poster grid
                    poster_rows(tiles, 5, 18.0, 22.0)
                }
                TrackingViewMode::TrackingRows => build_tracking_rows(&subjects),
            }
        };

    let body = view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Stretch;
        l.padding_left = Some(LengthSpec::Px(24.0));
        l.padding_right = Some(LengthSpec::Px(24.0));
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

fn build_unauthenticated_onboarding(app: &AninekoApp) -> view::AnyView {
    let badge_emblem = view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(54.0))
            .height(LengthSpec::Px(54.0))
            .radius(RadiusTier::Full)
            .surface(SemanticColorRole::Selected)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((view::widget(
        IconGlyph::new(SPARKLES_ICON).size(26.0).style(NodeStyle {
            foreground: Some(SemanticColorRole::Accent),
            ..NodeStyle::default()
        }),
    ),));

    let heading = view::widget(styled_text(
        "登录 Bangumi 账号，开启真实追番同步",
        TypeRole::Title,
        TextWeight::Bold,
        None,
        Some(2),
    ));

    let mut desc = styled_text(
        "登录你的 Bangumi 账号以同步真实追番进度、收藏状态与单集点格子。支持 Personal Access Token 与 OAuth2 授权，凭据仅加密保存于 Windows 凭据管理器。",
        TypeRole::Body,
        TextWeight::Regular,
        Some(SemanticColorRole::Muted),
        None,
    );
    {
        let l = Arc::make_mut(&mut desc.style.layout);
        l.max_width = Some(LengthSpec::Px(520.0));
    }

    let status_hint = if app.bangumi_auth_busy || app.bangumi_oauth_waiting {
        Some(view::widget(meta_text(
            "正在登录 Bangumi…",
            SemanticColorRole::AccentOnSoft,
        )))
    } else {
        None
    };

    let actions = view::widget(Stack::row(12.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.justify_content = JustifySpec::Center;
        l.padding_top = Some(LengthSpec::Px(8.0));
    }))
    .children((
        view::widget(primary_button("立即登录 Bangumi", ControlSize::Medium)).on_cx::<Activate>(
            |_, _, cx| {
                send_action(cx, AppAction::OpenBangumiAccountDialog);
            },
        ),
        view::widget(secondary_button("先去「找番」探索", ControlSize::Medium).icon(DISCOVER_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::Navigate(Route::Discover));
            }),
    ));

    let card = view::widget(surface_panel(14.0).with_layout(|l| {
        l.max_width = Some(LengthSpec::Px(640.0));
        l.padding_left = Some(LengthSpec::Px(40.0));
        l.padding_right = Some(LengthSpec::Px(40.0));
        l.padding_top = Some(LengthSpec::Px(44.0));
        l.padding_bottom = Some(LengthSpec::Px(44.0));
        l.align_items = AlignSpec::Center;
    }))
    .with(|col| {
        col.add(badge_emblem);
        col.add(heading);
        col.add(view::widget(desc));
        if let Some(hint) = status_hint {
            col.add(hint);
        }
        col.add(actions);
    });

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::Center;
                l.padding_left = Some(LengthSpec::Px(24.0));
                l.padding_right = Some(LengthSpec::Px(24.0));
                l.padding_top = Some(LengthSpec::Px(24.0));
                l.padding_bottom = Some(LengthSpec::Px(48.0));
            }),
    )
    .children((card,))
    .into_any()
}

fn build_loading_placeholder(mode: TrackingViewMode) -> view::AnyView {
    let status_row = view::widget(Stack::row(8.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.padding_bottom = Some(LengthSpec::Px(14.0));
    }))
    .children((
        status_dot(SemanticColorRole::Accent),
        view::widget(muted_text("正在同步 Bangumi 追番列表…")),
    ));

    let body = match mode {
        TrackingViewMode::PosterGrid => {
            let tiles = (0..10).map(|_| placeholder_poster_tile()).collect();
            poster_rows(tiles, 5, 18.0, 22.0)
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
    view::widget(
        Stack::row(0.0)
            .width(width)
            .height(LengthSpec::Px(height))
            .radius(RadiusTier::Full)
            .surface(SemanticColorRole::Hover),
    )
    .into_any()
}

fn placeholder_poster_tile() -> view::AnyView {
    let art_box = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(308.0))
            .radius(RadiusTier::Lg)
            .surface(SemanticColorRole::Surface)
            .border(SemanticColorRole::BorderSoft, 1.0)
            .with_layout(|l| {
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    );

    let meta_block = view::widget(Stack::column(6.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Start;
        l.min_width = Some(LengthSpec::Px(0.0));
        l.padding_left = Some(LengthSpec::Px(2.0));
        l.padding_right = Some(LengthSpec::Px(2.0));
        l.padding_top = Some(LengthSpec::Px(4.0));
    }))
    .children((
        skeleton_bar(LengthSpec::Percent(78.0), 14.0),
        skeleton_bar(LengthSpec::Percent(48.0), 11.0),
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

fn build_placeholder_rows() -> view::AnyView {
    view::widget(surface_panel(6.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(12.0));
        l.padding_right = Some(LengthSpec::Px(12.0));
        l.padding_top = Some(LengthSpec::Px(12.0));
        l.padding_bottom = Some(LengthSpec::Px(12.0));
    }))
    .with(|list| {
        for _ in 0..5 {
            let thumb = view::widget(
                Stack::column(0.0)
                    .width(LengthSpec::Px(54.0))
                    .height(LengthSpec::Px(80.0))
                    .radius(RadiusTier::Md)
                    .surface(SemanticColorRole::Hover)
                    .with_layout(|l| {
                        l.flex_shrink = Some(0.0);
                    }),
            );

            let mid = view::widget(Stack::column(8.0).with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Start;
            }))
            .children((
                skeleton_bar(LengthSpec::Percent(42.0), 14.0),
                skeleton_bar(LengthSpec::Percent(60.0), 11.0),
                skeleton_bar(LengthSpec::Percent(100.0), 4.0),
            ));

            let right = view::widget(Stack::row(8.0).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }))
            .children((
                skeleton_bar(LengthSpec::Px(88.0), 28.0),
                skeleton_bar(LengthSpec::Px(68.0), 28.0),
            ));

            list.add(view::widget(subtle_row(16.0, 12.0, 10.0)).children((thumb, mid, right)));
        }
    })
    .into_any()
}

fn build_tracking_rows(subjects: &[&BangumiSubject]) -> view::AnyView {
    view::widget(surface_panel(6.0).with_layout(|l| {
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

            let row = view::widget(subtle_row(16.0, 12.0, 10.0)).children((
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
