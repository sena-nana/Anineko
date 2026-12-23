//! View: 番剧详情页 (`Route::Detail(SubjectId)`).
//!
//! Seanime-inspired standalone anime detail screen:
//! - Full-bleed atmospheric blurred Hero header (`backdrop:{sid}` + 2:3 crisp poster,
//!   Bangumi score/rank/studio metadata, 5-state collection pills, primary `继续播放`/`立即观看`
//!   CTA entering pure cinema `Route::Watch(sid)`, and batch cache / permanent / RSS actions)
//! - Synopsis & clickable genre tags card (`surface_card`)
//! - Action & mode switcher bar (`选集` | `数据源`, and `卡片` | `列表` | `格子`)
//! - Default 3-column Seanime compact episode cards (`#111114` flat `1px BorderSoft` cards)

use std::sync::Arc;

use anineko_app::{
    AninekoApp, DetailEpisodeMode, DiscoverAction, DownloadAction, PlaybackAction, Route,
    RssAction, ShellAction, TrackingAction, WatchSideTab, format_ep,
};
use anineko_core::{BangumiSubject, CollectionStatus, EpisodeInfo, EpisodeStatus};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, callout, empty_state, signal};
use nana_ui::runtime::{
    ActionMenu, ActionMenuItem, Activate, AlignSpec, ContentFit, ControlSize, FlexWrap, IconButton,
    IconGlyph, JustifySpec, LengthSpec, OverflowSpec, PointerEventsSpec, PositionSpec, RadiusTier,
    ScrollAxes, ScrollView, SemanticColorRole, Stack, StatusTone, TextInput, Thumbnail,
    WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, SemanticColorMix, SpacingStep, TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar, filter_pill, surface_card,
    warning_pill_badge,
};
use crate::design::{
    ALERT_TRIANGLE_ICON, ARCHIVE_ICON, BOOK_ICON, CHECK_ICON, CIRCLE_ARROW_DOWN_ICON,
    CIRCLE_CHECK_ICON, CIRCLE_ICON, CLOUD_DOWNLOAD_ICON, DOWNLOAD_ICON, HAIRLINE, LAYOUT_GRID_ICON,
    LIST_ICON, PLAY_ICON, PLAYLIST_ICON, REFRESH_ICON, SERVER_ICON, STAR_ICON,
    apply_badge_dark_scrim_style, apply_media_poster_border_style, body_text, hero_bottom_fade,
    hero_left_scrim, hero_top_scrim, media_filter_pill, media_primary_button,
    media_secondary_button, media_secondary_trigger_style, muted_text, on_media_text,
    overlay_hit_button, primary_button, quiet_badge, secondary_button, styled_text,
};
use crate::textures::{backdrop_slot, poster_slot};
use crate::views::watch::{build_episodes_grid_view, build_episodes_list_view, build_sources_tab};
use crate::views::{grid_filler, page_bottom_padding, send_action, titlebar_clearance};

pub(crate) fn view(app: &AninekoApp, content_width: f32) -> view::AnyView {
    let subject = app.active_detail_subject();

    let hero = build_detail_hero(app, subject);
    let error_banner = app
        .hydration
        .detail_error
        .as_ref()
        .filter(|(sid, _)| *sid == subject.id)
        .map(|&(sid, ref msg)| {
            view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingStep::Sm)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                        l.justify_content = JustifySpec::SpaceBetween;
                        l.flex_wrap = FlexWrap::Wrap;
                    }),
            )
            .children((
                callout(
                    ALERT_TRIANGLE_ICON,
                    StatusTone::Warning,
                    format!("详情拉取失败：{msg}"),
                ),
                view::widget(primary_button("重试详情", ControlSize::Small).icon(REFRESH_ICON))
                    .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, DiscoverAction::RetrySubjectDetail(sid));
                }),
            ))
            .into_any()
        });
    let control_bar = build_detail_control_bar(app, subject);
    let main_body = build_detail_main_body(app, subject, content_width);

    let mut body_children = Vec::new();
    if let Some(banner) = error_banner {
        body_children.push(banner);
    }
    body_children.extend([control_bar, main_body]);

    let padded_body = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xxl)
            .padding_step(SpacingStep::Page, SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                page_bottom_padding(l);
            }),
    )
    .children(body_children)
    .into_any();

    let flow = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Lg)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((hero, padded_body));

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("番剧详情");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }

    view::widget(scroll).children((flow,)).into_any()
}

fn build_detail_hero(app: &AninekoApp, subject: &BangumiSubject) -> view::AnyView {
    let subject_id = subject.id;

    let mut bd_thumb = Thumbnail::new(backdrop_slot(subject_id))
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

    let mut poster = Thumbnail::new(poster_slot(subject_id))
        .fit(ContentFit::Cover)
        .label(subject.display_title());
    poster.style.radius = Some(RadiusTier::Lg);
    {
        let l = Arc::make_mut(&mut poster.style.layout);
        l.width = Some(LengthSpec::Px(168.0));
        l.height = Some(LengthSpec::Px(252.0));
        l.min_width = Some(LengthSpec::Px(168.0));
        l.min_height = Some(LengthSpec::Px(252.0));
        l.flex_shrink = Some(0.0);
    }
    let poster_box = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Px(168.0))
            .height(LengthSpec::Px(252.0))
            .radius(RadiusTier::Lg)
            .elevation(ElevationRole::Overlay)
            .with_layout(|l| {
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.flex_shrink = Some(0.0);
                apply_media_poster_border_style(l);
            }),
    )
    .children((view::widget(poster),));

    let title_view = view::widget(on_media_text(
        subject.display_title(),
        TypeRole::Display,
        TextWeight::Bold,
        Some(2),
    ));

    let alt_title = (!subject.name.trim().is_empty() && subject.name != subject.display_title())
        .then(|| {
            view::widget(on_media_text(
                subject.name.clone(),
                TypeRole::Body,
                TextWeight::Regular,
                Some(1),
            ))
            .into_any()
        });

    let mut meta_items: Vec<view::AnyView> = Vec::new();
    if subject.score > 0.0 {
        let mut star = IconGlyph::new(STAR_ICON).size(13.0);
        star.style.foreground = Some(SemanticColorRole::Warning);
        let mut sc_txt = on_media_text(
            format!("{:.1}", subject.score),
            TypeRole::Meta,
            TextWeight::Bold,
            Some(1),
        );
        Arc::make_mut(&mut sc_txt.style.layout).white_space = WhiteSpaceSpec::Nowrap;
        meta_items.push(
            view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingStep::Xxs)
                    .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
                    .radius(RadiusTier::Full)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                        apply_badge_dark_scrim_style(l);
                    }),
            )
            .children((view::widget(star), view::widget(sc_txt)))
            .into_any(),
        );
    }
    let mut parts = Vec::new();
    if let Some(rank) = subject.rank {
        parts.push(format!("Bangumi #{rank}"));
    }
    if let Some(studio) = &subject.studio {
        parts.push(studio.clone());
    }
    if !subject.air_date.is_empty() {
        parts.push(subject.air_date.clone());
    }
    parts.push(format!(
        "进度 {}/{} 话",
        subject.watched_episodes, subject.total_episodes
    ));
    meta_items.push(
        view::widget(on_media_text(
            parts.join(" · "),
            TypeRole::Meta,
            TextWeight::Medium,
            Some(1),
        ))
        .into_any(),
    );
    let rating_label = match subject.user_rate {
        Some(r) => format!("我的评分：{r} 分"),
        None => "评分 / 短评".to_owned(),
    };
    meta_items.push(
        view::widget(media_secondary_button(rating_label, ControlSize::Small).icon(STAR_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, PlaybackAction::SelectWatchSideTab(WatchSideTab::Info));
            })
            .into_any(),
    );

    let meta_row = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_wrap = FlexWrap::Wrap;
    }))
    .children(meta_items);

    // 5-state Bangumi collection selector pills
    let collection_row = view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_wrap = FlexWrap::Wrap;
    }))
    .with(|row| {
        for status in CollectionStatus::all() {
            let active = subject.collection == Some(status);
            row.add(media_filter_pill(status.label_zh(), active, move |cx| {
                send_action(
                    cx,
                    TrackingAction::SetSubjectCollection { subject_id, status },
                );
            }));
        }
    });

    // Determine the best target episode to play/resume
    let target_ep = subject
        .episodes
        .iter()
        .find(|e| e.status != EpisodeStatus::Watched && e.status != EpisodeStatus::Unaired)
        .or_else(|| subject.episodes.first());
    let play_ep_id = target_ep.map(|e| e.id);
    let play_label = match target_ep {
        Some(ep) => format!("立即播放 · 第 {} 话", format_ep(ep.number)),
        None => "立即播放".to_owned(),
    };

    let play_btn =
        view::widget(media_primary_button(play_label, ControlSize::Medium).icon(PLAY_ICON))
            .on_cx::<Activate>(move |_, _, cx| {
                send_action(
                    cx,
                    PlaybackAction::PlayEpisode {
                        subject_id,
                        episode_id: play_ep_id,
                        source_id: None,
                    },
                );
            });

    let unwatched_count = subject.unwatched_aired_count();
    let batch_label = if unwatched_count > 0 {
        format!("批量缓存未看集 ({unwatched_count})")
    } else {
        "批量缓存未看集".to_owned()
    };
    let batch_btn = view::widget(
        media_secondary_button(batch_label, ControlSize::Medium)
            .icon(DOWNLOAD_ICON)
            .disabled(unwatched_count == 0),
    )
    .on_cx::<Activate>(move |_, _, cx| {
        send_action(cx, DownloadAction::BatchCacheUnwatched(subject_id));
    });

    let more_menu =
        view::widget(
            ActionMenu::new()
                .trigger("更多操作")
                .trigger_kind(ButtonKind::Ghost)
                .trigger_style(media_secondary_trigger_style()),
        )
        .children((
            view::widget(ActionMenuItem::new("标记下集已看").leading(CHECK_ICON))
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, TrackingAction::QuickCheckInNext(subject_id));
                }),
            view::widget(ActionMenuItem::new("转永久保留").leading(ARCHIVE_ICON))
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(
                        cx,
                        DownloadAction::PromoteSubjectStreamToPermanent(subject_id),
                    );
                }),
            view::widget(ActionMenuItem::new("RSS 追新").leading(REFRESH_ICON)).on_cx::<Activate>(
                move |_, _, cx| {
                    send_action(cx, RssAction::QuickFollowAnimeRss(subject_id));
                },
            ),
        ));

    let action_row = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_wrap = FlexWrap::Wrap;
    }))
    .children((play_btn, batch_btn, more_menu));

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
    .with(|col| {
        col.add(title_view);
        if let Some(alt) = alt_title {
            col.add(alt);
        }
        col.add(meta_row);
        col.add(collection_row);
        col.add(action_row);
    });

    let content_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xl)
            .padding_step(SpacingStep::Page, SpacingStep::Lg)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.align_items = AlignSpec::End;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((poster_box, info_col));

    let hero_fg = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((titlebar_clearance(), content_row));

    let _ = app;
    view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.position = PositionSpec::Relative;
        l.min_height = Some(LengthSpec::Px(320.0));
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
        l.min_width = Some(LengthSpec::Px(0.0));
        l.flex_shrink = Some(0.0);
        l.justify_content = JustifySpec::End;
    }))
    .children((
        view::widget(bd_thumb),
        hero_top_scrim(),
        hero_left_scrim(),
        hero_bottom_fade(),
        hero_fg,
    ))
    .into_any()
}

fn build_user_review_card(subject: &BangumiSubject) -> view::AnyView {
    let sid = subject.id;
    let rate_sig = signal(subject.user_rate);
    let comment_sig = signal(subject.user_comment.clone().unwrap_or_default());
    let tags_sig = signal(subject.user_tags.join(" "));

    let mut card = surface_card(SpacingStep::Sm);
    card.style = card.style.padding_step(SpacingStep::Lg, SpacingStep::Md);

    let rate_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
    .with(|row| {
        row.add(view::widget(muted_text("我的评分：")));
        for score in 1..=10_u8 {
            let selected = subject.user_rate == Some(score);
            row.add(filter_pill(format!("{score}"), selected, move |cx| {
                rate_sig.set(Some(score));
                send_action(
                    cx,
                    TrackingAction::UpdateSubjectReview {
                        subject_id: sid,
                        rate: Some(score),
                        comment: Some(comment_sig.get()),
                        tags: parse_user_tags(&tags_sig.get()),
                    },
                );
            }));
        }
        if subject.user_rate.is_some() {
            row.add(filter_pill("清除评分", false, move |cx| {
                rate_sig.set(None);
                send_action(
                    cx,
                    TrackingAction::UpdateSubjectReview {
                        subject_id: sid,
                        rate: None,
                        comment: Some(comment_sig.get()),
                        tags: parse_user_tags(&tags_sig.get()),
                    },
                );
            }));
        }
    });

    let mut comment_input = TextInput::new("")
        .placeholder("写一句短评吐槽或感想…")
        .size(ControlSize::Small);
    Arc::make_mut(&mut comment_input.style.layout).flex_grow = Some(1.0);
    let mut tags_input = TextInput::new("")
        .placeholder("个人标签（空格或逗号分隔）")
        .size(ControlSize::Small);
    Arc::make_mut(&mut tags_input.style.layout).width = Some(LengthSpec::Px(240.0));

    let editor_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
    .children((
        view::widget(comment_input).model(comment_sig),
        view::widget(tags_input).model(tags_sig),
        view::widget(secondary_button("保存评价", ControlSize::Small).icon(CHECK_ICON))
            .on_cx::<Activate>(move |_, _, cx| {
                send_action(
                    cx,
                    TrackingAction::UpdateSubjectReview {
                        subject_id: sid,
                        rate: rate_sig.get(),
                        comment: Some(comment_sig.get()),
                        tags: parse_user_tags(&tags_sig.get()),
                    },
                );
            }),
    ));

    view::widget(card)
        .children((
            view::widget(styled_text(
                "我的评分与短评",
                TypeRole::Section,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            rate_row,
            editor_row,
        ))
        .into_any()
}

fn parse_user_tags(raw: &str) -> Vec<String> {
    raw.split(|c: char| c.is_whitespace() || c == ',' || c == '，')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn build_synopsis_card(subject: &BangumiSubject) -> view::AnyView {
    let mut card = surface_card(SpacingStep::Sm);
    card.style = card.style.padding_step(SpacingStep::Lg, SpacingStep::Md);

    let tags_row = (!subject.tags.is_empty()).then(|| {
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Xs)
                .width(LengthSpec::Fill)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.flex_wrap = FlexWrap::Wrap;
                }),
        )
        .with(|row| {
            for tag in subject.tags.iter().take(10) {
                let tag_clone = tag.clone();
                row.add(filter_pill(tag.clone(), false, move |cx| {
                    send_action(cx, DiscoverAction::BrowseDiscoverGenre(tag_clone.clone()));
                }));
            }
        })
        .into_any()
    });

    let synopsis_txt = if subject.summary.trim().is_empty() {
        "暂无作品简介，Bangumi 数据将在联网后自动补全。"
    } else {
        subject.summary.trim()
    };

    view::widget(card)
        .with(|c| {
            c.add(view::widget(styled_text(
                "作品简介",
                TypeRole::Section,
                TextWeight::Semibold,
                None,
                Some(1),
            )));
            if let Some(tags) = tags_row {
                c.add(tags);
            }
            c.add(view::widget(body_text(synopsis_txt)));
        })
        .into_any()
}

fn build_detail_control_bar(app: &AninekoApp, subject: &BangumiSubject) -> view::AnyView {
    let ep_count = subject.episodes.len();
    let watched_count = subject
        .episodes
        .iter()
        .filter(|e| e.status == EpisodeStatus::Watched)
        .count();

    let side_tabs = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: format!("选集 ({watched_count}/{ep_count})"),
            icon: Some(PLAYLIST_ICON),
            active: app.watch.side_tab == WatchSideTab::Episodes,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    PlaybackAction::SelectWatchSideTab(WatchSideTab::Episodes),
                );
            }),
        },
        CapsuleTabItem {
            label: "数据源".to_owned(),
            icon: Some(SERVER_ICON),
            active: app.watch.side_tab == WatchSideTab::Sources,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    PlaybackAction::SelectWatchSideTab(WatchSideTab::Sources),
                );
            }),
        },
        CapsuleTabItem {
            label: WatchSideTab::Info.label_zh().to_owned(),
            icon: Some(BOOK_ICON),
            active: app.watch.side_tab == WatchSideTab::Info,
            on_select: Box::new(|cx| {
                send_action(cx, PlaybackAction::SelectWatchSideTab(WatchSideTab::Info));
            }),
        },
    ]);

    let mode_switcher = (app.watch.side_tab == WatchSideTab::Episodes).then(|| {
        capsule_tab_bar(vec![
            CapsuleTabItem {
                label: DetailEpisodeMode::Cards.label_zh().to_owned(),
                icon: Some(LAYOUT_GRID_ICON),
                active: app.watch.detail_episode_mode == DetailEpisodeMode::Cards,
                on_select: Box::new(|cx| {
                    send_action(
                        cx,
                        PlaybackAction::SetDetailEpisodeMode(DetailEpisodeMode::Cards),
                    );
                }),
            },
            CapsuleTabItem {
                label: DetailEpisodeMode::List.label_zh().to_owned(),
                icon: Some(LIST_ICON),
                active: app.watch.detail_episode_mode == DetailEpisodeMode::List,
                on_select: Box::new(|cx| {
                    send_action(
                        cx,
                        PlaybackAction::SetDetailEpisodeMode(DetailEpisodeMode::List),
                    );
                }),
            },
            CapsuleTabItem {
                label: DetailEpisodeMode::Grid.label_zh().to_owned(),
                icon: Some(PLAYLIST_ICON),
                active: app.watch.detail_episode_mode == DetailEpisodeMode::Grid,
                on_select: Box::new(|cx| {
                    send_action(
                        cx,
                        PlaybackAction::SetDetailEpisodeMode(DetailEpisodeMode::Grid),
                    );
                }),
            },
        ])
    });

    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
    .with(|row| {
        row.add(side_tabs);
        if let Some(m) = mode_switcher {
            row.add(m);
        }
    })
    .into_any()
}

fn build_detail_main_body(
    app: &AninekoApp,
    subject: &BangumiSubject,
    content_width: f32,
) -> view::AnyView {
    let subject_id = subject.id;
    match app.watch.side_tab {
        WatchSideTab::Episodes => {
            if subject.episodes.is_empty() {
                let mut card = surface_card(SpacingStep::Sm);
                card.style = card.style.padding_step(SpacingStep::Lg, SpacingStep::Lg);
                return view::widget(card)
                    .children((empty_state("正在加载剧集列表")
                        .message("正在从 Bangumi 获取本作品真实分集信息…")
                        .icon(PLAYLIST_ICON)
                        .into_any(),))
                    .into_any();
            }
            match app.watch.detail_episode_mode {
                DetailEpisodeMode::Cards => build_episode_cards_grid(app, subject, content_width),
                DetailEpisodeMode::List => {
                    let mut card = surface_card(SpacingStep::Sm);
                    card.style = card.style.padding_step(SpacingStep::Md, SpacingStep::Md);
                    view::widget(card)
                        .children((build_episodes_list_view(app, subject_id),))
                        .into_any()
                }
                DetailEpisodeMode::Grid => {
                    let mut card = surface_card(SpacingStep::Sm);
                    card.style = card.style.padding_step(SpacingStep::Md, SpacingStep::Md);
                    view::widget(card)
                        .children((build_episodes_grid_view(app, subject_id),))
                        .into_any()
                }
            }
        }
        WatchSideTab::Sources => {
            let (ep_id, ep_num) =
                if app.playback.subject_id == subject_id && app.playback.episode_id > 0 {
                    (app.playback.episode_id, app.playback.episode_number)
                } else if let Some(ep) = subject
                    .episodes
                    .iter()
                    .find(|e| e.status != EpisodeStatus::Watched)
                    .or_else(|| subject.episodes.first())
                {
                    (ep.id, ep.number)
                } else {
                    (subject_id.saturating_mul(100).saturating_add(1), 1.0)
                };
            let mut card = surface_card(SpacingStep::Sm);
            card.style = card.style.padding_step(SpacingStep::Lg, SpacingStep::Md);
            view::widget(card)
                .children((build_sources_tab(app, subject_id, ep_id, ep_num),))
                .into_any()
        }
        WatchSideTab::Info => view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Lg)
                .width(LengthSpec::Fill)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Stretch;
                    l.min_width = Some(LengthSpec::Px(0.0));
                }),
        )
        .children((
            build_synopsis_card(subject),
            build_user_review_card(subject),
        ))
        .into_any(),
    }
}

/// Seanime-style compact episode cards (borderless `surface_card`, whole-card clickable).
fn build_episode_cards_grid(
    app: &AninekoApp,
    subject: &BangumiSubject,
    content_width: f32,
) -> view::AnyView {
    let subject_id = subject.id;
    let pb = &app.playback;
    let cols = if content_width < 920.0 { 2 } else { 3 };
    let total = subject.episodes.len();
    let shown = total.min(app.watch.detail_episode_limit);
    let visible_episodes = &subject.episodes[..shown];

    let mut rows = Vec::new();
    for chunk in visible_episodes.chunks(cols) {
        let missing = cols.saturating_sub(chunk.len());
        let row = view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Md)
                .width(LengthSpec::Fill)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Stretch;
                    l.min_width = Some(LengthSpec::Px(0.0));
                }),
        )
        .with(|r| {
            for ep in chunk {
                let active = subject_id == pb.subject_id
                    && (ep.id == pb.episode_id || (ep.number - pb.episode_number).abs() < 0.05);
                r.add(episode_compact_card(subject_id, ep, active));
            }
            for _ in 0..missing {
                r.add(grid_filler());
            }
        });
        rows.push(row.into_any());
    }

    if total > shown {
        let load_more_row =
            view::widget(Stack::row(0.0).width(LengthSpec::Fill).with_layout(|l| {
                l.padding_top = Some(LengthSpec::Px(8.0));
                l.padding_bottom = Some(LengthSpec::Px(8.0));
                l.justify_content = JustifySpec::Center;
                l.align_items = AlignSpec::Center;
            }))
            .children((view::widget(secondary_button(
                format!("展开更多剧集（已显示 {shown} / {total} 话）"),
                ControlSize::Small,
            ))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, TrackingAction::LoadMoreDetailEpisodes);
            }),));
        rows.push(load_more_row.into_any());
    }

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children(rows)
    .into_any()
}

fn episode_compact_card(subject_id: u64, ep: &EpisodeInfo, active: bool) -> view::AnyView {
    let ep_id = ep.id;
    let is_watched = ep.status == EpisodeStatus::Watched;
    let is_unaired = ep.status == EpisodeStatus::Unaired;
    let toggle_status = if is_watched {
        EpisodeStatus::Unwatched
    } else {
        EpisodeStatus::Watched
    };

    let ep_badge_num = format!("{:02}", ep.number.round() as u32);
    let num_fg = if active {
        SemanticColorRole::AccentText
    } else {
        match ep.status {
            EpisodeStatus::Watched => SemanticColorRole::Success,
            EpisodeStatus::Cached => SemanticColorRole::AccentOnSoft,
            EpisodeStatus::Downloading => SemanticColorRole::Warning,
            EpisodeStatus::Unwatched => SemanticColorRole::Text,
            EpisodeStatus::Unaired => SemanticColorRole::Faint,
        }
    };
    let mut num_txt = styled_text(
        ep_badge_num,
        TypeRole::Section,
        TextWeight::Bold,
        Some(num_fg),
        Some(1),
    );
    {
        let l = Arc::make_mut(&mut num_txt.style.layout);
        l.white_space = WhiteSpaceSpec::Nowrap;
        l.pointer_events = Some(PointerEventsSpec::None);
    }

    let mut tile_style = nana_ui::runtime::NodeStyle::default();
    if active {
        tile_style.background = Some(SemanticColorRole::Accent);
    } else {
        match ep.status {
            EpisodeStatus::Watched => {
                tile_style.interaction.base.background_mix =
                    Some(SemanticColorMix::alpha(SemanticColorRole::Success, 0.12));
                tile_style.border = Some(SemanticColorRole::Success);
            }
            EpisodeStatus::Cached => {
                tile_style.background = Some(SemanticColorRole::Selected);
                tile_style.border = Some(SemanticColorRole::Accent);
            }
            EpisodeStatus::Downloading => {
                tile_style.background = Some(SemanticColorRole::WarningSoft);
                tile_style.border = Some(SemanticColorRole::Warning);
            }
            EpisodeStatus::Unwatched => {
                tile_style.background = Some(SemanticColorRole::Subtle);
                tile_style.border = Some(SemanticColorRole::BorderSoft);
            }
            EpisodeStatus::Unaired => {
                tile_style.background = Some(SemanticColorRole::Background);
                tile_style.border = Some(SemanticColorRole::BorderSoft);
            }
        }
    }

    let left_tile = view::widget(
        Stack::column(0.0)
            .style(tile_style)
            .width(LengthSpec::Px(54.0))
            .height(LengthSpec::Px(48.0))
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                if !active {
                    l.border_width = Some(HAIRLINE);
                }
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::Center;
                l.flex_shrink = Some(0.0);
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    )
    .children((view::widget(num_txt),));

    let dur_str = ep
        .duration_secs
        .map(|s| format!("{}m", (s / 60).max(1)))
        .unwrap_or_else(|| "24m".to_owned());
    let mut ep_meta = muted_text(format!("第 {} 话 · {dur_str}", format_ep(ep.number)));
    Arc::make_mut(&mut ep_meta.style.layout).pointer_events = Some(PointerEventsSpec::None);
    let status_badge = if active {
        accent_pill_badge("播放中", true)
    } else {
        match ep.status {
            EpisodeStatus::Watched => quiet_badge(
                "已看",
                SemanticColorRole::Subtle,
                SemanticColorRole::Success,
            ),
            EpisodeStatus::Cached => accent_pill_badge("已缓存", false),
            EpisodeStatus::Downloading => warning_pill_badge("下载中"),
            EpisodeStatus::Unwatched => {
                quiet_badge("未看", SemanticColorRole::Subtle, SemanticColorRole::Muted)
            }
            EpisodeStatus::Unaired => {
                quiet_badge("未播", SemanticColorRole::Subtle, SemanticColorRole::Faint)
            }
        }
    };

    let top_meta_line = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::SpaceBetween;
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    )
    .children((view::widget(ep_meta), status_badge));

    let ep_title_str = if ep.display_title().trim().is_empty() {
        format!("第 {} 话", format_ep(ep.number))
    } else {
        ep.display_title().to_owned()
    };
    let mut ep_title_txt = styled_text(
        ep_title_str,
        TypeRole::Body,
        TextWeight::Semibold,
        None,
        Some(1),
    );
    Arc::make_mut(&mut ep_title_txt.style.layout).pointer_events = Some(PointerEventsSpec::None);
    let ep_title = view::widget(ep_title_txt);

    let mut check_btn = IconButton::new(
        if is_watched {
            CIRCLE_CHECK_ICON
        } else {
            CIRCLE_ICON
        },
        if is_watched {
            "取消已看"
        } else {
            "标记已看"
        },
    )
    .kind(ButtonKind::Ghost)
    .size(ControlSize::Small)
    .icon_size(15.0)
    .disabled(is_unaired)
    .colors_from_style();
    check_btn.style.foreground = Some(if is_watched {
        SemanticColorRole::Success
    } else {
        SemanticColorRole::Muted
    });
    check_btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
    let check_view = view::widget(check_btn).on_cx::<Activate>(move |_, _, cx| {
        send_action(
            cx,
            TrackingAction::SetEpisodeStatus {
                subject_id,
                episode_id: ep_id,
                status: toggle_status,
            },
        );
    });

    let cache_icon = match ep.status {
        EpisodeStatus::Cached => CIRCLE_ARROW_DOWN_ICON,
        EpisodeStatus::Downloading => CLOUD_DOWNLOAD_ICON,
        _ => DOWNLOAD_ICON,
    };
    let mut cache_btn = IconButton::new(cache_icon, "缓存本集")
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small)
        .icon_size(15.0)
        .disabled(is_unaired)
        .colors_from_style();
    cache_btn.style.foreground = Some(match ep.status {
        EpisodeStatus::Cached => SemanticColorRole::AccentOnSoft,
        EpisodeStatus::Downloading => SemanticColorRole::Warning,
        _ => SemanticColorRole::Muted,
    });
    cache_btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
    let ep_status = ep.status;
    let cache_view = view::widget(cache_btn).on_cx::<Activate>(move |_, _, cx| match ep_status {
        EpisodeStatus::Cached | EpisodeStatus::Downloading => {
            send_action(cx, ShellAction::Navigate(Route::Cache));
        }
        EpisodeStatus::Watched | EpisodeStatus::Unwatched => {
            send_action(
                cx,
                DownloadAction::CacheSingleEpisode {
                    subject_id,
                    episode_id: ep_id,
                },
            );
        }
        EpisodeStatus::Unaired => {}
    });

    let title_and_actions = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::SpaceBetween;
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    )
    .children((
        ep_title,
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Xxs).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
            l.pointer_events = Some(PointerEventsSpec::Auto);
        }))
        .children((check_view, cache_view)),
    ));

    let right_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    )
    .children((top_meta_line, title_and_actions));

    let hit = overlay_hit_button(
        format!("播放 第 {} 话", format_ep(ep.number)),
        Some(RadiusTier::Lg),
        |s| {
            s.interaction.hovered.border_mix = Some(nana_ui::theme::SemanticColorMix::alpha(
                SemanticColorRole::AccentStrong,
                0.75,
            ));
            s.interaction.hovered.background = Some(SemanticColorRole::Hover);
            let l = Arc::make_mut(&mut s.layout);
            l.border_width = Some(1.5);
        },
    );

    let mut card = surface_card(SpacingStep::Sm);
    card.style = card.style.padding_step(SpacingStep::Md, SpacingStep::Sm);
    if active {
        card.style.border = Some(SemanticColorRole::Accent);
    }
    {
        let l = Arc::make_mut(&mut card.style.layout);
        l.position = PositionSpec::Relative;
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
        l.direction = Some(nana_ui::runtime::FlexDirection::Row);
        l.align_items = AlignSpec::Center;
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
    }

    view::widget(card)
        .children((
            view::widget(hit).on_cx::<Activate>(move |_, _, cx| {
                if !is_unaired {
                    send_action(
                        cx,
                        PlaybackAction::PlayEpisode {
                            subject_id,
                            episode_id: Some(ep_id),
                            source_id: None,
                        },
                    );
                }
            }),
            left_tile,
            right_col,
        ))
        .into_any()
}
