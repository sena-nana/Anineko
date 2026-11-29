//! View 1: 首页推荐 (Default Landing Screen).

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, Route, format_ep};
use anineko_core::{BangumiSubject, EpisodeStatus};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, progress};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ContentFit, ControlSize, GpuTextureView, JustifySpec, LengthSpec,
    OverflowSpec, PositionSpec, RadiusTier, ScrollAxes, ScrollView, SemanticColorRole, Stack,
    Thumbnail,
};
use nana_ui::theme::{TextWeight, TypeRole};

use crate::design::{
    DOWNLOAD_ICON, PLAY_ICON, flat_hairline_row, ghost_button, meta_text, muted_text,
    on_media_text, primary_button, quiet_badge, secondary_button, section_header, styled_text,
};
use crate::textures::{hero_slot, thumb_slot};
use crate::views::{poster_rows, poster_tile, send_action};

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let hero_section = build_hero(app);
    let continue_section = build_continue_watching(app);
    let today_section = build_today_timeline(app);
    let poster_wall_section = build_poster_wall(app);

    let flow_body = view::widget(
        Stack::column(18.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(28.0));
                l.padding_right = Some(LengthSpec::Px(28.0));
                l.padding_top = Some(LengthSpec::Px(16.0));
                l.padding_bottom = Some(LengthSpec::Px(28.0));
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((continue_section, today_section, poster_wall_section));

    let root = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .surface(SemanticColorRole::Background)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((hero_section, flow_body));

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("首页推荐");
    {
        let layout = Arc::make_mut(&mut scroll.style.layout);
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(LengthSpec::Fill);
        layout.min_width = Some(LengthSpec::Px(0.0));
        layout.min_height = Some(LengthSpec::Px(0.0));
    }
    view::widget(scroll).children((root,)).into_any()
}

fn build_hero(app: &AninekoApp) -> view::AnyView {
    let hero = app.active_hero();
    let hero_id = hero.id;
    let next_ep = hero
        .episodes
        .iter()
        .find(|e| e.status != EpisodeStatus::Watched && e.status != EpisodeStatus::Unaired)
        .or_else(|| hero.episodes.first());
    let next_ep_id = next_ep.map(|e| e.id);
    let next_ep_num = next_ep.map_or(1.0, |e| e.number);
    let unwatched = hero.unwatched_aired_count();

    let mut backdrop = GpuTextureView::new(hero_slot(hero.id));
    {
        let layout = Arc::make_mut(&mut backdrop.style.layout);
        layout.position = PositionSpec::Absolute;
        layout.offset_left = Some(LengthSpec::Px(0.0));
        layout.offset_top = Some(LengthSpec::Px(0.0));
        layout.width = Some(LengthSpec::Percent(100.0));
        layout.height = Some(LengthSpec::Percent(100.0));
    }

    let rank_str = hero
        .rank
        .map_or_else(String::new, |r| format!("  ·  Bangumi #{r}"));
    let studio_str = hero
        .studio
        .as_deref()
        .map_or_else(String::new, |s| format!("  ·  {s}"));
    let meta_line = format!(
        "★ {:.1}{rank_str}{studio_str}  ·  已看 {}/{} 话",
        hero.score, hero.watched_episodes, hero.total_episodes
    );

    let play_label = format!("继续第 {} 话（边下边播）", format_ep(next_ep_num));
    let cache_label = if unwatched > 0 {
        format!("缓存未看 ({unwatched})")
    } else {
        "批量缓存".into()
    };

    let mut play_btn = primary_button(play_label, ControlSize::Medium).icon(PLAY_ICON);
    {
        let mut style = std::mem::take(&mut play_btn.style);
        style.background = Some(SemanticColorRole::Accent);
        style.foreground = Some(SemanticColorRole::OnMedia);
        style.border = Some(SemanticColorRole::Accent);
        play_btn = play_btn.style(style);
    }

    let cta_row = view::widget(Stack::row(10.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
    }))
    .children((
        view::widget(play_btn).on_cx::<Activate>(move |_, _, cx| {
            send_action(
                cx,
                AppAction::PlayEpisode {
                    subject_id: hero_id,
                    episode_id: next_ep_id,
                    source_id: None,
                },
            );
        }),
        view::widget(secondary_button("番剧详情", ControlSize::Medium)).on_cx::<Activate>(
            move |_, _, cx| {
                send_action(cx, AppAction::Navigate(Route::Detail(hero_id)));
            },
        ),
        view::widget(secondary_button(cache_label, ControlSize::Medium).icon(DOWNLOAD_ICON))
            .on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::BatchCacheUnwatched(hero_id));
        }),
    ));

    let heroes = app.hero_subjects();
    let switcher = view::widget(Stack::row(6.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
    }))
    .with(|row| {
        for (idx, item) in heroes.iter().enumerate() {
            let active = idx == app.hero_index;
            let mut btn = Button::new(format!("{:02} {}", idx + 1, item.display_title()))
                .kind(if active {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Subtle
                })
                .size(ControlSize::Small);
            if active {
                let mut style = std::mem::take(&mut btn.style);
                style.background = Some(SemanticColorRole::Accent);
                style.foreground = Some(SemanticColorRole::OnMedia);
                style.border = Some(SemanticColorRole::Accent);
                Arc::make_mut(&mut style.layout).flex_shrink = Some(0.0);
                btn = btn.style(style);
            } else {
                btn.style.layout_mut().flex_shrink = Some(0.0);
            }
            row.add(view::widget(btn).on_cx::<Activate>(move |_, _, cx| {
                send_action(cx, AppAction::SelectHero(idx));
            }));
        }
    });

    let editorial_left = view::widget(Stack::column(10.0).with_layout(|l| {
        l.max_width = Some(LengthSpec::Px(640.0));
        l.align_items = AlignSpec::Start;
    }))
    .children((
        view::widget(Stack::row(8.0).with_layout(|l| l.align_items = AlignSpec::Center)).children(
            (
                quiet_badge(
                    "本季焦点",
                    SemanticColorRole::Accent,
                    SemanticColorRole::AccentText,
                ),
                view::widget(on_media_text(
                    meta_line,
                    TypeRole::Meta,
                    TextWeight::Medium,
                    Some(1),
                )),
            ),
        ),
        view::widget(on_media_text(
            hero.display_title(),
            TypeRole::Display,
            TextWeight::Bold,
            Some(1),
        )),
        view::widget(on_media_text(
            &hero.summary,
            TypeRole::Body,
            TextWeight::Regular,
            Some(2),
        )),
        view::widget(Stack::column(0.0).height(LengthSpec::Px(4.0))),
        cta_row,
    ));

    let bottom_bar = view::widget(Stack::row(16.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::End;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((editorial_left, switcher));

    let overlay = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.justify_content = JustifySpec::End;
                l.padding_left = Some(LengthSpec::Px(28.0));
                l.padding_right = Some(LengthSpec::Px(28.0));
                l.padding_top = Some(LengthSpec::Px(18.0));
                l.padding_bottom = Some(LengthSpec::Px(18.0));
            }),
    )
    .children((bottom_bar,));

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(228.0))
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((view::widget(backdrop), overlay))
    .into_any()
}

fn build_continue_watching(app: &AninekoApp) -> view::AnyView {
    let header = section_header(
        "继续追番",
        "Bangumi 在看实时同步 · 点击即刻边下边播",
        view::widget(ghost_button("查看全部 →", ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::Navigate(Route::Tracking))),
    );

    let watching = app.continue_watching_subjects();
    let strip = view::widget(Stack::row(18.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Start;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .with(|row| {
        for subject in watching.iter().take(4) {
            row.add(continue_tile(subject));
        }
    });

    view::widget(
        Stack::column(14.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((header, strip))
    .into_any()
}

fn continue_tile(subject: &BangumiSubject) -> view::AnyView {
    let subject_id = subject.id;
    let next_ep = subject
        .episodes
        .iter()
        .find(|e| e.status != EpisodeStatus::Watched && e.status != EpisodeStatus::Unaired);
    let next_ep_id = next_ep.map(|e| e.id);
    let next_label = next_ep.map_or_else(
        || format!("已看完 {} 话", subject.total_episodes),
        |e| format!("下一话 第 {} 话", format_ep(e.number)),
    );
    let unwatched = subject.unwatched_aired_count();
    let sub_meta = if unwatched > 0 {
        format!("{next_label} · 剩 {unwatched} 话未看")
    } else {
        format!(
            "已同步至最新 · {}/{}",
            subject.watched_episodes, subject.total_episodes
        )
    };

    let mut thumb = Thumbnail::new(thumb_slot(subject.id))
        .fit(ContentFit::Cover)
        .label(subject.display_title());
    {
        let layout = Arc::make_mut(&mut thumb.style.layout);
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(LengthSpec::Fill);
        thumb.style.radius = Some(RadiusTier::Md);
    }

    let progress_bar = view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_right = Some(LengthSpec::Px(0.0));
        l.offset_bottom = Some(LengthSpec::Px(0.0));
    }))
    .children((progress(1.0)
        .value(f64::from(subject.watch_progress()))
        .thickness(3.5)
        .track(SemanticColorRole::ModalScrim)
        .fill(SemanticColorRole::Accent),));

    let ep_tag = view::widget(
        Stack::row(0.0)
            .radius(RadiusTier::Sm)
            .surface(SemanticColorRole::ModalScrim)
            .with_layout(|l| {
                l.position = PositionSpec::Absolute;
                l.offset_top = Some(LengthSpec::Px(8.0));
                l.offset_left = Some(LengthSpec::Px(8.0));
                l.padding_left = Some(LengthSpec::Px(6.0));
                l.padding_right = Some(LengthSpec::Px(6.0));
                l.padding_top = Some(LengthSpec::Px(2.0));
                l.padding_bottom = Some(LengthSpec::Px(2.0));
            }),
    )
    .children((view::widget(on_media_text(
        format!("{}/{} 话", subject.watched_episodes, subject.total_episodes),
        TypeRole::Meta,
        TextWeight::Semibold,
        Some(1),
    )),));

    let art = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(118.0))
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
            }),
    )
    .children((view::widget(thumb), ep_tag, progress_bar));

    let footer_row = view::widget(Stack::row(6.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((
        view::widget(Stack::column(2.0).with_layout(|l| {
            l.flex_grow = Some(1.0);
            l.min_width = Some(LengthSpec::Px(0.0));
            l.align_items = AlignSpec::Stretch;
        }))
        .children((
            view::widget(styled_text(
                subject.display_title(),
                TypeRole::Body,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            view::widget(muted_text(sub_meta)),
        )),
        view::widget(Stack::row(2.0).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
        .children((
            view::widget(ghost_button("▶", ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    send_action(
                        cx,
                        AppAction::PlayEpisode {
                            subject_id,
                            episode_id: next_ep_id,
                            source_id: None,
                        },
                    );
                },
            ),
            view::widget(ghost_button("+1", ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    send_action(cx, AppAction::QuickCheckInNext(subject_id));
                },
            ),
        )),
    ));

    view::widget(Stack::column(8.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Stretch;
    }))
    .children((art, footer_row))
    .into_any()
}

fn build_today_timeline(app: &AninekoApp) -> view::AnyView {
    let header = section_header(
        "今日放送",
        "周五新番更新 · Mikan / DMHY 字幕组双源已就绪",
        view::widget(ghost_button("完整周更表 →", ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::Navigate(Route::Discover))),
    );

    let entries = app.today_airing_entries();
    let rows = view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Stretch;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .with(|col| {
        for entry in entries {
            let sid = entry.subject_id;
            let fansub = entry.best_fansub.as_deref().unwrap_or("在线源");
            let row = view::widget(flat_hairline_row(14.0, 5.0)).children((
                view::widget(
                    Stack::row(0.0)
                        .width(LengthSpec::Px(56.0))
                        .with_layout(|l| l.flex_shrink = Some(0.0)),
                )
                .children((view::widget(meta_text(
                    &entry.air_time,
                    SemanticColorRole::Accent,
                )),)),
                view::widget(Stack::row(10.0).with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                    l.align_items = AlignSpec::Center;
                }))
                .children((
                    view::widget(styled_text(
                        &entry.title_cn,
                        TypeRole::Body,
                        TextWeight::Medium,
                        None,
                        Some(1),
                    )),
                    view::widget(muted_text(format!("第 {} 话", entry.latest_episode))),
                    quiet_badge(fansub, SemanticColorRole::Subtle, SemanticColorRole::Muted),
                )),
                view::widget(meta_text(
                    format!("★ {:.1}", entry.score),
                    SemanticColorRole::Warning,
                )),
                view::widget(ghost_button("边下边播", ControlSize::Small)).on_cx::<Activate>(
                    move |_, _, cx| {
                        send_action(
                            cx,
                            AppAction::PlayEpisode {
                                subject_id: sid,
                                episode_id: None,
                                source_id: None,
                            },
                        );
                    },
                ),
                view::widget(ghost_button("详情", ControlSize::Small)).on_cx::<Activate>(
                    move |_, _, cx| {
                        send_action(cx, AppAction::Navigate(Route::Detail(sid)));
                    },
                ),
            ));
            col.add(row);
        }
    });

    view::widget(Stack::column(6.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Stretch;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((header, rows))
    .into_any()
}

fn build_poster_wall(app: &AninekoApp) -> view::AnyView {
    let tags = app.available_home_tags();
    let tag_bar = view::widget(Stack::row(4.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .with(|row| {
            let all_active = app.home_selected_tag.is_none();
            row.add(
                view::widget(
                    Button::new("全部")
                        .kind(if all_active {
                            ButtonKind::Primary
                        } else {
                            ButtonKind::Ghost
                        })
                        .size(ControlSize::Small),
                )
                .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::SelectHomeTag(None))),
            );
            for tag in tags {
                let active = app.home_selected_tag.as_deref() == Some(tag.as_str());
                let tag_clone = tag.clone();
                row.add(
                    view::widget(
                        Button::new(tag)
                            .kind(if active {
                                ButtonKind::Primary
                            } else {
                                ButtonKind::Ghost
                            })
                            .size(ControlSize::Small),
                    )
                    .on_cx::<Activate>(move |_, _, cx| {
                        send_action(cx, AppAction::SelectHomeTag(Some(tag_clone.clone())));
                    }),
                );
            }
        });

    let header = section_header(
        "Bangumi 当季热门与高分推荐",
        "点击 2:3 海报进入番剧详情与点格子枢纽",
        tag_bar,
    );

    let tiles: Vec<view::AnyView> = app
        .filtered_home_subjects()
        .into_iter()
        .map(|sub| poster_tile(sub, None))
        .collect();

    let grid = poster_rows(tiles, 4, 20.0, 22.0);

    view::widget(
        Stack::column(16.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((header, grid))
    .into_any()
}
