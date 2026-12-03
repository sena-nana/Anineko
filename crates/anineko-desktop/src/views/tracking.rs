//! Default Landing View: 我的追番 (Anineko Clear Azure Blue Capsule Identity).
//!
//! Top bar features lively full-pill collection tabs (`在看` / `想看` / `看过` / `搁置` / `抛弃`)
//! paired with a right-side `海报网格 | 追番条` capsule switcher, above an airy 5-column real
//! Bangumi 2:3 poster grid with `Lg` corners and playful pill corner badges.

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, Route, TrackingViewMode, format_ep, format_mm_ss};
use anineko_core::{BangumiSubject, CollectionStatus, EpisodeStatus, WatchHistoryEntry};
use nana_ui::runtime::view::{self, IntoView, progress};
use nana_ui::runtime::{
    Activate, AlignSpec, ContentFit, ControlSize, JustifySpec, LengthSpec, OverflowSpec,
    RadiusTier, ScrollAxes, ScrollView, SemanticColorRole, Stack, Thumbnail, WhiteSpaceSpec,
};
use nana_ui::theme::{TextWeight, TypeRole};

use crate::capsule::{
    CAPSULE_HEIGHT, CapsuleTabItem, capsule_tab_bar, icon_medallion, status_dot, subtle_row,
    surface_panel,
};
use crate::design::{
    CALENDAR_ICON, CLOCK_ICON, CLOSE_ICON, LAYOUT_GRID_ICON, LIST_ICON, PLAY_ICON, REFRESH_ICON,
    SPARKLES_ICON, TRASH_ICON, meta_text, muted_text, primary_button, secondary_button,
    styled_text,
};
use crate::textures::poster_slot;
use crate::views::{poster_rows, poster_tile, send_action};

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    // Left full-pill collection tabs: 5 Bangumi states + 观看历史
    let mut tabs: Vec<CapsuleTabItem> = CollectionStatus::all()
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

    let mut right_items = Vec::new();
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
        if app.settings.bangumi.connected {
            right_items.push(
                view::widget(sync_btn)
                    .on_cx::<Activate>(|_, _, cx| {
                        send_action(cx, AppAction::SyncBangumiCollections);
                    })
                    .into_any(),
            );
        }
        right_items.push(mode_capsule);
    }

    let right_controls = view::widget(Stack::row(10.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children(right_items);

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
    let mut body_sections: Vec<view::AnyView> = Vec::new();

    if !app.is_bangumi_assumed_logged_in() {
        let auth_text = view::widget(Stack::column(3.0).with_layout(|l| {
            l.flex_grow = Some(1.0);
            l.min_width = Some(LengthSpec::Px(0.0));
        }))
        .children((
            view::widget(styled_text(
                "登录 Bangumi 账号，开启真实追番同步",
                TypeRole::CardTitle,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            view::widget(muted_text(
                "当前已启用本地追番模式，离线收藏与播放进度自动保存在本机；登录 Bangumi 后可跨设备云同步。",
            )),
        ));
        let mut login_btn_w = primary_button("立即登录 Bangumi", ControlSize::Small);
        {
            let l = Arc::make_mut(&mut login_btn_w.style.layout);
            l.flex_shrink = Some(0.0);
            l.white_space = WhiteSpaceSpec::Nowrap;
        }
        let login_btn = view::widget(login_btn_w).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AppAction::OpenBangumiAccountDialog);
        });
        let auth_icon = icon_medallion(
            SPARKLES_ICON,
            SemanticColorRole::Selected,
            SemanticColorRole::AccentOnSoft,
            40.0,
        );
        let auth_banner = view::widget(surface_panel(0.0).with_layout(|l| {
            l.padding_left = Some(LengthSpec::Px(18.0));
            l.padding_right = Some(LengthSpec::Px(18.0));
            l.padding_top = Some(LengthSpec::Px(14.0));
            l.padding_bottom = Some(LengthSpec::Px(14.0));
        }))
        .children((view::widget(
            Stack::row(14.0)
                .width(LengthSpec::Fill)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.justify_content = JustifySpec::SpaceBetween;
                    l.min_width = Some(LengthSpec::Px(0.0));
                }),
        )
        .children((auth_icon, auth_text, login_btn)),));
        body_sections.push(auth_banner.into_any());
    }

    if let Some(summary) = &app.pending_local_bangumi_merge {
        let merge_text = view::widget(Stack::column(3.0).with_layout(|l| {
            l.flex_grow = Some(1.0);
            l.min_width = Some(LengthSpec::Px(0.0));
        }))
        .children((
            view::widget(styled_text(
                "检测到未同步的本地追番记录",
                TypeRole::CardTitle,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            view::widget(muted_text(format!(
                "共有 {} 部本地收藏与 {} 话已看进度尚未覆盖到云端，是否补充合并至 Bangumi？",
                summary.collection_count, summary.watched_episode_count
            ))),
        ));
        let merge_actions = view::widget(Stack::row(8.0).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
        .children((
            view::widget(primary_button("立即合并", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| {
                    send_action(cx, AppAction::ConfirmMergeLocalToBangumi);
                },
            ),
            view::widget(secondary_button("暂不", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| {
                    send_action(cx, AppAction::DismissLocalBangumiMerge);
                },
            ),
        ));
        let merge_banner = view::widget(surface_panel(0.0).with_layout(|l| {
            l.padding_left = Some(LengthSpec::Px(18.0));
            l.padding_right = Some(LengthSpec::Px(18.0));
            l.padding_top = Some(LengthSpec::Px(14.0));
            l.padding_bottom = Some(LengthSpec::Px(14.0));
        }))
        .children((view::widget(
            Stack::row(14.0)
                .width(LengthSpec::Fill)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.justify_content = JustifySpec::SpaceBetween;
                    l.min_width = Some(LengthSpec::Px(0.0));
                }),
        )
        .children((merge_text, merge_actions)),));
        body_sections.push(merge_banner.into_any());
    }

    let content: view::AnyView = if app.tracking_show_history {
        build_watch_history_view(&app.watch_history)
    } else {
        let continue_entries = app.continue_watching_entries(5);
        if !continue_entries.is_empty() && !app.bangumi_session_checking {
            body_sections.push(build_continue_watching_shelf(&continue_entries));
        }
        if app.bangumi_session_checking || (app.bangumi_sync_busy && subjects.is_empty()) {
            build_loading_placeholder(app.tracking_view_mode)
        } else if subjects.is_empty() {
            view::widget(surface_panel(12.0).with_layout(|l| {
                l.padding_top = Some(LengthSpec::Px(56.0));
                l.padding_bottom = Some(LengthSpec::Px(56.0));
                l.align_items = AlignSpec::Center;
            }))
            .children((
                icon_medallion(
                    CALENDAR_ICON,
                    SemanticColorRole::Selected,
                    SemanticColorRole::AccentOnSoft,
                    48.0,
                ),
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
        }
    };
    body_sections.push(content);

    let body = view::widget(
        Stack::column(14.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(24.0));
                l.padding_right = Some(LengthSpec::Px(24.0));
                l.padding_top = Some(LengthSpec::Px(10.0));
                l.padding_bottom = Some(LengthSpec::Px(28.0));
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children(body_sections);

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

fn build_continue_watching_shelf(entries: &[&WatchHistoryEntry]) -> view::AnyView {
    let cards: Vec<view::AnyView> = entries
        .iter()
        .map(|entry| {
            let entry_id = entry.id.clone();
            let ratio = entry.progress_ratio();
            let ep_label = if entry.episode_number > 0.0 {
                format!(
                    "第 {} 话 · {} / {}",
                    format_ep(entry.episode_number),
                    format_mm_ss(entry.position_secs),
                    format_mm_ss(entry.duration_secs.max(entry.position_secs))
                )
            } else {
                format!("已播放 {}", format_mm_ss(entry.position_secs))
            };
            let title = view::widget(styled_text(
                entry.title.clone(),
                TypeRole::CardTitle,
                TextWeight::Semibold,
                None,
                Some(1),
            ));
            let sub = view::widget(meta_text(ep_label, SemanticColorRole::AccentOnSoft));
            let bar = progress(1.0)
                .value(ratio)
                .thickness(4.0)
                .track(SemanticColorRole::Hover)
                .fill(SemanticColorRole::Accent);
            let play_btn = view::widget(primary_button("继续", ControlSize::Small).icon(PLAY_ICON))
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, AppAction::ResumeWatchHistory(entry_id.clone()));
                });
            let top_row = view::widget(Stack::row(8.0).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::SpaceBetween;
            }))
            .children((
                view::widget(Stack::column(3.0).with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                }))
                .children((title, sub)),
                play_btn,
            ));
            view::widget(
                Stack::column(8.0)
                    .width(LengthSpec::Px(240.0))
                    .surface(SemanticColorRole::Subtle)
                    .radius(RadiusTier::Md)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Stretch;
                        l.padding_left = Some(LengthSpec::Px(14.0));
                        l.padding_right = Some(LengthSpec::Px(14.0));
                        l.padding_top = Some(LengthSpec::Px(10.0));
                        l.padding_bottom = Some(LengthSpec::Px(10.0));
                        l.overflow_x = OverflowSpec::Hidden;
                    }),
            )
            .children((top_row, bar))
            .into_any()
        })
        .collect();

    view::widget(surface_panel(10.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(18.0));
        l.padding_right = Some(LengthSpec::Px(18.0));
        l.padding_top = Some(LengthSpec::Px(14.0));
        l.padding_bottom = Some(LengthSpec::Px(14.0));
    }))
    .children((
        view::widget(styled_text(
            "继续观看",
            TypeRole::Section,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        view::widget(Stack::row(10.0).with_layout(|l| {
            l.align_items = AlignSpec::Stretch;
            l.overflow_x = OverflowSpec::Hidden;
        }))
        .children(cards),
    ))
    .into_any()
}

fn build_watch_history_view(history: &[WatchHistoryEntry]) -> view::AnyView {
    if history.is_empty() {
        return view::widget(surface_panel(12.0).with_layout(|l| {
            l.padding_top = Some(LengthSpec::Px(56.0));
            l.padding_bottom = Some(LengthSpec::Px(56.0));
            l.align_items = AlignSpec::Center;
        }))
        .children((
            view::widget(styled_text(
                "暂无观看历史记录",
                TypeRole::Section,
                TextWeight::Medium,
                Some(SemanticColorRole::Muted),
                Some(1),
            )),
            view::widget(muted_text(
                "开始播放任意番剧或本地视频后将自动记录播放进度与断点。",
            )),
        ))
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

            let info_col = view::widget(Stack::column(5.0).with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
            }))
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

            let actions = view::widget(Stack::row(8.0).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }))
            .children((
                view::widget(primary_button("继续播放", ControlSize::Small).icon(PLAY_ICON))
                    .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, AppAction::ResumeWatchHistory(resume_id.clone()));
                }),
                view::widget(secondary_button("移除", ControlSize::Small).icon(CLOSE_ICON))
                    .on_cx::<Activate>(move |_, _, cx| {
                        send_action(cx, AppAction::RemoveWatchHistoryEntry(remove_id.clone()));
                    }),
            ));

            let row = view::widget(subtle_row(14.0, 14.0, 12.0));
            match thumb {
                Some(t) => row.children((t, info_col, actions)).into_any(),
                None => row.children((info_col, actions)).into_any(),
            }
        })
        .collect();

    view::widget(surface_panel(10.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(16.0));
        l.padding_right = Some(LengthSpec::Px(16.0));
        l.padding_top = Some(LengthSpec::Px(16.0));
        l.padding_bottom = Some(LengthSpec::Px(16.0));
    }))
    .children(rows)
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
                    .radius(RadiusTier::Sm)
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
