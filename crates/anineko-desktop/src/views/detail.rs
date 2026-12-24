//! View: 番剧详情页 (`Route::Detail(SubjectId)`).
//!
//! Seanime-inspired standalone anime detail screen:
//! - Full-bleed atmospheric blurred Hero header (`backdrop:{sid}` + 2:3 crisp poster,
//!   Bangumi score/rank/studio metadata, then exactly two main buttons: `播放第 N 话` and
//!   `追这部`; everything else lives in `更多操作`)
//! - Synopsis & clickable genre tags card (`surface_card`)
//! - Action & mode switcher bar (`选集` | `数据源`, and `卡片` | `列表` | `格子`)
//! - Default 3-column Seanime compact episode cards (`#111114` flat `1px BorderSoft` cards)

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, DetailEpisodeMode, DiscoverAction, DownloadAction, LocalMediaItem,
    PlaybackAction, Route, ShellAction, TrackingAction, WatchSideTab, episode_label, format_bytes,
};
use anineko_core::{
    BangumiSubject, CollectionStatus, EpisodeInfo, EpisodeState, EpisodeStatus, RssRuleAction,
    StorageIntent, special_episode_index,
};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, callout, empty_state, signal};
use nana_ui::runtime::{
    ActionMenu, ActionMenuItem, Activate, AlignSpec, ContentFit, ControlSize, IconButton,
    IconGlyph, JustifySpec, LengthSpec, OverflowSpec, PointerEventsSpec, PositionSpec, RadiusTier,
    SemanticColorRole, Stack, StatusTone, TextHorizontalAlignment, TextInput, Thumbnail,
    WhiteSpaceSpec,
};
use nana_ui::theme::{
    ElevationRole, SemanticColorMix, SpacingRole, SpacingStep, TextWeight, TypeRole, UI_METRICS,
};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar, filter_pill, list_card, surface_card,
    warning_pill_badge,
};
use crate::design::{
    ALERT_TRIANGLE_ICON, ARCHIVE_ICON, BOOK_ICON, CHECK_ICON, CIRCLE_ARROW_DOWN_ICON,
    CIRCLE_CHECK_ICON, CIRCLE_ICON, CLOUD_DOWNLOAD_ICON, DOWNLOAD_ICON, HAIRLINE, LAYOUT_GRID_ICON,
    LIST_ICON, PLAY_ICON, PLAYLIST_ICON, PLUS_ICON, REFRESH_ICON, SERVER_ICON, STAR_ICON,
    apply_badge_dark_scrim_style, apply_media_poster_border_style, body_text, hero_bottom_fade,
    hero_left_scrim, hero_top_scrim, media_primary_button, media_secondary_button,
    media_secondary_trigger_style, muted_text, on_media_text, overlay_hit_button, quiet_badge,
    secondary_button, section_header, styled_text,
};
use crate::layout::{
    GRID_GAP, PAGE_INSET, SECTION_GAP, TITLE_GAP, column, fill_scroll, group_title, page_body,
    section, split_row, titlebar_clearance, with_load_more, wrap_row,
};
use crate::textures::{backdrop_slot, poster_slot};
use crate::views::watch::{build_episodes_grid_view, build_episodes_list_view, build_sources_tab};
use crate::views::{episode_state_role, grid_filler, send_action};

const POSTER_WIDTH: f32 = 168.0;
const POSTER_HEIGHT: f32 = 252.0;
const HERO_MIN_HEIGHT: f32 = 320.0;
const TAGS_INPUT_WIDTH: f32 = 240.0;
const EPISODE_GAP: SpacingStep = SpacingStep::Xl;
/// Number tile at the head of an episode card, as tall as the two text lines beside it.
const EPISODE_TILE_WIDTH: f32 = 54.0;
const EPISODE_TILE_HEIGHT: f32 = 48.0;

pub(crate) fn view(app: &AninekoApp, content_width: f32) -> view::AnyView {
    let subject = app.active_detail_subject();

    let hero = build_detail_hero(app, subject);
    let error_banner = app
        .hydration
        .detail_error
        .as_ref()
        .filter(|(sid, _)| *sid == subject.id)
        .map(|&(sid, ref msg)| {
            callout(
                ALERT_TRIANGLE_ICON,
                StatusTone::Warning,
                format!("详情拉取失败：{msg}"),
            )
            .trailing(
                view::widget(secondary_button("重试详情", ControlSize::Small).icon(REFRESH_ICON))
                    .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, DiscoverAction::RetrySubjectDetail(sid));
                }),
            )
            .into_any()
        });
    let control_bar = build_detail_control_bar(app, subject);
    let main_body = build_detail_main_body(app, subject, content_width);

    let body = view::widget(page_body(SECTION_GAP)).with(|col| {
        if let Some(banner) = error_banner {
            col.add(banner);
        }
        col.add(section(control_bar, main_body));
    });
    let flow = view::widget(column(TITLE_GAP)).children((hero, body));
    fill_scroll("番剧详情", flow)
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
        l.width = Some(LengthSpec::Px(POSTER_WIDTH));
        l.height = Some(LengthSpec::Px(POSTER_HEIGHT));
        l.min_width = Some(LengthSpec::Px(POSTER_WIDTH));
        l.min_height = Some(LengthSpec::Px(POSTER_HEIGHT));
        l.flex_shrink = Some(0.0);
    }
    let poster_box = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Px(POSTER_WIDTH))
            .height(LengthSpec::Px(POSTER_HEIGHT))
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
    let meta_row = view::widget(wrap_row(SpacingRole::Label)).children(meta_items);

    let action_row = view::widget(wrap_row(SpacingRole::Buttons)).children((
        play_button(app, subject),
        follow_button(app, subject),
        more_menu(app, subject),
    ));

    let info_col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingRole::GroupInPane)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((
        view::widget(column(SpacingRole::Label)).with(|copy| {
            copy.add(view::widget(column(SpacingRole::Copy)).with(|names| {
                names.add(title_view);
                if let Some(alt) = alt_title {
                    names.add(alt);
                }
            }));
            copy.add(meta_row);
        }),
        action_row,
    ));

    let content_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Page)
            .padding_step(PAGE_INSET, SpacingStep::Xl)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.align_items = AlignSpec::End;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((poster_box, info_col));

    let hero_fg = view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.position = PositionSpec::Relative;
        l.align_items = AlignSpec::Stretch;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((titlebar_clearance(), content_row));

    view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.position = PositionSpec::Relative;
        l.min_height = Some(LengthSpec::Px(HERO_MIN_HEIGHT));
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

/// `播放第 N 话`: the next unwatched episode, or the first one once everything has been seen.
fn play_button(app: &AninekoApp, subject: &BangumiSubject) -> view::AnyView {
    let subject_id = subject.id;
    let next = subject.next_episode();
    let caught_up = next.is_none() && subject.upcoming_episode().is_some();
    let target = next
        .or_else(|| subject.episodes.first())
        .filter(|_| !caught_up);
    let label = match target {
        _ if caught_up => {
            let ep = subject.upcoming_episode().map_or(1.0, |ep| ep.number);
            match app.next_air_label(subject) {
                Some(when) => format!("{}{when}放送", episode_label(ep)),
                None => format!("{}还没放送", episode_label(ep)),
            }
        }
        Some(ep) if ep.resume_position_secs.is_some_and(|at| at > 1.0) => {
            format!("继续播放{}", episode_label(ep.number))
        }
        Some(ep) if next.is_none() => format!("重看{}", episode_label(ep.number)),
        Some(ep) => format!("播放{}", episode_label(ep.number)),
        None => "播放".to_owned(),
    };
    let episode_id = target.map(|ep| ep.id);
    view::widget(
        media_primary_button(label, ControlSize::Medium)
            .icon(PLAY_ICON)
            .disabled(caught_up),
    )
    .on_cx::<Activate>(move |_, _, cx| {
        send_action(
            cx,
            PlaybackAction::PlayEpisode {
                subject_id,
                episode_id,
                source_id: None,
            },
        );
    })
    .into_any()
}

/// Dark-banner menu trigger as tall as the buttons beside it.
fn media_menu(label: impl Into<String>) -> ActionMenu {
    ActionMenu::new()
        .trigger(label.into())
        .trigger_kind(ButtonKind::Ghost)
        .trigger_style({
            let mut style = media_secondary_trigger_style();
            Arc::make_mut(&mut style.layout).height =
                Some(LengthSpec::Px(ControlSize::Medium.height_in(UI_METRICS)));
            style
        })
}

fn menu_item(item: ActionMenuItem, action: impl Into<AppAction>) -> view::AnyView {
    let action = action.into();
    view::widget(item)
        .on_cx::<Activate>(move |_, _, cx| send_action(cx, action.clone()))
        .into_any()
}

/// `追这部` until the show is in a collection; then its status, and what happens with new episodes.
fn follow_button(app: &AninekoApp, subject: &BangumiSubject) -> view::AnyView {
    let subject_id = subject.id;
    let follow = TrackingAction::SetSubjectCollection {
        subject_id,
        status: CollectionStatus::Watching,
    };
    let Some(current) = subject.collection else {
        return view::widget(media_secondary_button("追这部", ControlSize::Medium).icon(PLUS_ICON))
            .on_cx::<Activate>(move |_, _, cx| send_action(cx, follow.clone()))
            .into_any();
    };

    let airing = current == CollectionStatus::Watching && app.is_airing(subject);
    let mode = app.subject_follow_mode(subject_id);
    let label = match (current, airing) {
        (CollectionStatus::Watching, true) => match mode {
            Some(RssRuleAction::AutoDownload) => "在追 · 自动下载".to_owned(),
            Some(RssRuleAction::NotifyOnly) => "在追 · 更新提醒".to_owned(),
            None => "在追 · 未开提醒".to_owned(),
        },
        (CollectionStatus::Watching, false) => "在追".to_owned(),
        (other, _) => other.label_zh().to_owned(),
    };
    view::widget(media_menu(label))
        .with(|menu| {
            if airing {
                for (text, value) in [
                    ("新一话自动下载", Some(RssRuleAction::AutoDownload)),
                    ("新一话仅提醒", Some(RssRuleAction::NotifyOnly)),
                    ("新一话不提醒", None),
                ] {
                    menu.add(menu_item(
                        ActionMenuItem::new(text).radio(mode == value),
                        TrackingAction::SetSubjectFollowMode {
                            subject_id,
                            mode: value,
                        },
                    ));
                }
            }
            for status in CollectionStatus::all() {
                let text = match status {
                    CollectionStatus::Watching => "标为在追",
                    CollectionStatus::Wish => "标为想看",
                    CollectionStatus::Done => "标为看过",
                    CollectionStatus::OnHold => "搁置",
                    CollectionStatus::Dropped => "抛弃",
                };
                menu.add(menu_item(
                    ActionMenuItem::new(text).radio(current == status),
                    TrackingAction::SetSubjectCollection { subject_id, status },
                ));
            }
        })
        .into_any()
}

fn more_menu(app: &AninekoApp, subject: &BangumiSubject) -> view::AnyView {
    let subject_id = subject.id;
    let next = subject.next_episode();
    let unwatched = subject.unwatched_aired_count();
    let streamed = app.catalog.downloads.iter().any(|task| {
        task.subject_id == Some(subject_id) && task.intent == StorageIntent::StreamCache
    });
    view::widget(media_menu("更多操作"))
        .with(|menu| {
            if let Some(ep) = next {
                menu.add(menu_item(
                    ActionMenuItem::new(format!("标记{}已看", episode_label(ep.number)))
                        .leading(CHECK_ICON),
                    TrackingAction::QuickCheckInNext(subject_id),
                ));
            }
            if unwatched > 0 {
                menu.add(menu_item(
                    ActionMenuItem::new(format!("下载没看的 {unwatched} 话"))
                        .leading(DOWNLOAD_ICON),
                    DownloadAction::BatchCacheUnwatched(subject_id),
                ));
            }
            if streamed {
                menu.add(menu_item(
                    ActionMenuItem::new("永久保留看过的视频").leading(ARCHIVE_ICON),
                    DownloadAction::PromoteSubjectStreamToPermanent(subject_id),
                ));
            }
            if subject.collection.is_none() {
                menu.add(menu_item(
                    ActionMenuItem::new("标为想看").leading(BOOK_ICON),
                    TrackingAction::SetSubjectCollection {
                        subject_id,
                        status: CollectionStatus::Wish,
                    },
                ));
            }
            menu.add(menu_item(
                ActionMenuItem::new(match subject.user_rate {
                    Some(rate) => format!("我的评分：{rate} 分"),
                    None => "评分与短评".to_owned(),
                })
                .leading(STAR_ICON),
                PlaybackAction::SelectWatchSideTab(WatchSideTab::Info),
            ));
        })
        .into_any()
}

fn build_user_review_card(subject: &BangumiSubject) -> view::AnyView {
    let sid = subject.id;
    let rate_sig = signal(subject.user_rate);
    let comment_sig = signal(subject.user_comment.clone().unwrap_or_default());
    let tags_sig = signal(subject.user_tags.join(" "));

    let rate_row = view::widget(wrap_row(SpacingRole::Cluster)).with(|row| {
        row.add(group_title("我的评分"));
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
    Arc::make_mut(&mut tags_input.style.layout).width = Some(LengthSpec::Px(TAGS_INPUT_WIDTH));

    let editor_row = view::widget(wrap_row(SpacingRole::Buttons)).children((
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

    view::widget(surface_card(TITLE_GAP.step()))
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
    let tags_row = (!subject.tags.is_empty()).then(|| {
        view::widget(wrap_row(SpacingRole::Cluster))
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

    view::widget(surface_card(TITLE_GAP.step()))
        .with(|c| {
            c.add(view::widget(styled_text(
                "作品简介",
                TypeRole::Section,
                TextWeight::Semibold,
                None,
                Some(1),
            )));
            c.add(view::widget(body_text(synopsis_txt)));
            if let Some(tags) = tags_row {
                c.add(tags);
            }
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
            label: "片源".to_owned(),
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

    match mode_switcher {
        Some(modes) => split_row(side_tabs, modes),
        None => side_tabs,
    }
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
                return empty_state("正在加载剧集列表")
                    .message("正在从 Bangumi 获取本作品真实分集信息…")
                    .icon(PLAYLIST_ICON)
                    .into_any();
            }
            let episodes = match app.watch.detail_episode_mode {
                DetailEpisodeMode::Cards => build_episode_cards_grid(app, subject, content_width),
                DetailEpisodeMode::List => view::widget(list_card())
                    .children((build_episodes_list_view(app, subject_id),))
                    .into_any(),
                DetailEpisodeMode::Grid => view::widget(surface_card(None))
                    .children((build_episodes_grid_view(app, subject_id),))
                    .into_any(),
            };
            view::widget(column(SECTION_GAP))
                .with(|col| {
                    col.add(episodes);
                    if !subject.specials.is_empty() {
                        col.add(section(
                            section_header("番外与 OVA", "不计入观看进度", ()),
                            episode_cards(app, subject, &subject.specials, content_width),
                        ));
                    }
                    if !subject.related.is_empty() {
                        col.add(section(
                            section_header("相关动画", "", ()),
                            related_cards(subject, content_width),
                        ));
                    }
                })
                .into_any()
        }
        WatchSideTab::Sources => {
            let (ep_id, ep_num) = if app.playback.subject_id == subject_id
                && app.playback.episode_id > 0
            {
                (app.playback.episode_id, app.playback.episode_number)
            } else if let Some(ep) = subject.next_episode().or_else(|| subject.episodes.first()) {
                (ep.id, ep.number)
            } else {
                (subject_id.saturating_mul(100).saturating_add(1), 1.0)
            };
            view::widget(surface_card(None))
                .children((build_sources_tab(app, subject_id, ep_id, ep_num),))
                .into_any()
        }
        WatchSideTab::Info => view::widget(column(GRID_GAP))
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
    let total = subject.episodes.len();
    let shown = total.min(app.watch.detail_episode_limit);
    let grid = episode_cards(app, subject, &subject.episodes[..shown], content_width);
    if total <= shown {
        return grid;
    }
    with_load_more(
        grid,
        view::widget(secondary_button(
            format!("展开更多剧集（已显示 {shown} / {total} 话）"),
            ControlSize::Small,
        ))
        .on_cx::<Activate>(|_, _, cx| {
            send_action(cx, TrackingAction::LoadMoreDetailEpisodes);
        }),
    )
}

const fn detail_cols(content_width: f32) -> usize {
    if content_width < 920.0 { 2 } else { 3 }
}

fn card_rows(cards: Vec<view::AnyView>, cols: usize) -> view::AnyView {
    let mut cards = cards.into_iter().peekable();
    let mut rows = Vec::new();
    while cards.peek().is_some() {
        let chunk: Vec<_> = cards.by_ref().take(cols).collect();
        let missing = cols - chunk.len();
        rows.push(
            view::widget(
                Stack::row(0.0)
                    .gap_step(EPISODE_GAP)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Stretch;
                        l.min_width = Some(LengthSpec::Px(0.0));
                    }),
            )
            .with(|row| {
                for card in chunk {
                    row.add(card);
                }
                for _ in 0..missing {
                    row.add(grid_filler());
                }
            })
            .into_any(),
        );
    }
    view::widget(column(EPISODE_GAP)).children(rows).into_any()
}

fn episode_cards(
    app: &AninekoApp,
    subject: &BangumiSubject,
    episodes: &[EpisodeInfo],
    content_width: f32,
) -> view::AnyView {
    let pb = &app.playback;
    let cards = episodes
        .iter()
        .map(|ep| {
            let active = subject.id == pb.subject_id
                && (ep.id == pb.episode_id || (ep.number - pb.episode_number).abs() < 0.05);
            let file = app
                .library
                .items
                .iter()
                .find(|item| {
                    item.subject_id == Some(subject.id)
                        && (item.episode_number - ep.number).abs() < 0.05
                })
                .map(file_summary);
            episode_compact_card(subject.id, ep, app.episode_state(subject, ep), active, file)
        })
        .collect();
    card_rows(cards, detail_cols(content_width))
}

/// `1080p · HEVC · 1.2 GiB` of a local file.
fn file_summary(item: &LocalMediaItem) -> String {
    [item.resolution.as_deref(), item.codec.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(ToOwned::to_owned)
        .chain((item.size_bytes > 0).then(|| format_bytes(item.size_bytes)))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Sequels, prequels and spin-offs; opening one loads its details.
fn related_cards(subject: &BangumiSubject, content_width: f32) -> view::AnyView {
    let cards = subject
        .related
        .iter()
        .map(|related| {
            let id = related.id;
            let mut card = surface_card(SpacingStep::Xl);
            card.style =
                std::mem::take(&mut card.style).padding_step(SpacingStep::Xl, SpacingStep::Lg);
            {
                let l = Arc::make_mut(&mut card.style.layout);
                l.position = PositionSpec::Relative;
                l.direction = Some(nana_ui::runtime::FlexDirection::Row);
                l.align_items = AlignSpec::Center;
                l.flex_grow = Some(1.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
            }
            let hit = overlay_hit_button(
                format!("查看 {} 详情", related.display_title()),
                Some(RadiusTier::Lg),
                |s| s.interaction.hovered.background = Some(SemanticColorRole::Hover),
            );
            let mut title = styled_text(
                related.display_title(),
                TypeRole::Body,
                TextWeight::Semibold,
                None,
                Some(1),
            );
            {
                let l = Arc::make_mut(&mut title.style.layout);
                l.pointer_events = Some(PointerEventsSpec::None);
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
            }
            view::widget(card)
                .children((
                    view::widget(hit).on_cx::<Activate>(move |_, _, cx| {
                        send_action(cx, ShellAction::OpenAnimeDetail(id));
                    }),
                    quiet_badge(
                        related.relation.clone(),
                        SemanticColorRole::Subtle,
                        SemanticColorRole::Muted,
                    ),
                    view::widget(title),
                ))
                .into_any()
        })
        .collect();
    card_rows(cards, detail_cols(content_width))
}

fn episode_compact_card(
    subject_id: u64,
    ep: &EpisodeInfo,
    state: EpisodeState,
    active: bool,
    file: Option<String>,
) -> view::AnyView {
    let ep_id = ep.id;
    let is_watched = ep.status == EpisodeStatus::Watched;
    let is_unaired = ep.status == EpisodeStatus::Unaired;
    let toggle_status = if is_watched {
        EpisodeStatus::Unwatched
    } else {
        EpisodeStatus::Watched
    };

    let ep_badge_num = special_episode_index(ep.number).map_or_else(
        || format!("{:02}", ep.number.round() as u32),
        |index| format!("SP{index}"),
    );
    let num_fg = if active {
        SemanticColorRole::AccentText
    } else {
        match state {
            EpisodeState::Watched => SemanticColorRole::Success,
            EpisodeState::Ready => SemanticColorRole::AccentOnSoft,
            EpisodeState::Downloading => SemanticColorRole::Warning,
            EpisodeState::Waiting => SemanticColorRole::Text,
            EpisodeState::Unaired => SemanticColorRole::Faint,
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
        l.width = Some(LengthSpec::Fill);
    }
    num_txt.style.text_horizontal_alignment = TextHorizontalAlignment::Center;

    let mut tile_style = nana_ui::runtime::NodeStyle::default();
    if active {
        tile_style.background = Some(SemanticColorRole::Accent);
    } else {
        match state {
            EpisodeState::Watched => {
                tile_style.interaction.base.background_mix =
                    Some(SemanticColorMix::alpha(SemanticColorRole::Success, 0.12));
                tile_style.border = Some(SemanticColorRole::Success);
            }
            EpisodeState::Ready => {
                tile_style.background = Some(SemanticColorRole::Selected);
                tile_style.border = Some(SemanticColorRole::Accent);
            }
            EpisodeState::Downloading => {
                tile_style.background = Some(SemanticColorRole::WarningSoft);
                tile_style.border = Some(SemanticColorRole::Warning);
            }
            EpisodeState::Waiting => {
                tile_style.background = Some(SemanticColorRole::Subtle);
                tile_style.border = Some(SemanticColorRole::BorderSoft);
            }
            EpisodeState::Unaired => {
                tile_style.background = Some(SemanticColorRole::Background);
                tile_style.border = Some(SemanticColorRole::BorderSoft);
            }
        }
    }

    let left_tile = view::widget(
        Stack::column(0.0)
            .style(tile_style)
            .width(LengthSpec::Px(EPISODE_TILE_WIDTH))
            .height(LengthSpec::Px(EPISODE_TILE_HEIGHT))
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
    let mut ep_meta = muted_text(match file {
        Some(file) => format!("{} · {file}", episode_label(ep.number)),
        None => format!("{} · {dur_str}", episode_label(ep.number)),
    });
    Arc::make_mut(&mut ep_meta.style.layout).pointer_events = Some(PointerEventsSpec::None);
    let status_badge = if active {
        accent_pill_badge("播放中", true)
    } else {
        let label = state.label_zh();
        match state {
            EpisodeState::Ready => accent_pill_badge(label, false),
            EpisodeState::Downloading => warning_pill_badge(label),
            EpisodeState::Watched | EpisodeState::Waiting | EpisodeState::Unaired => {
                quiet_badge(label, SemanticColorRole::Subtle, episode_state_role(state))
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
        episode_label(ep.number)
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
    let mut cache_btn = IconButton::new(cache_icon, "下载本集")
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
            .gap_step(SpacingRole::Copy)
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
        format!("播放 {}", episode_label(ep.number)),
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

    let mut card = surface_card(SpacingStep::Xl);
    card.style = card.style.padding_step(SpacingStep::Lg, SpacingStep::Lg);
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
