//! View 5: 沉浸播放 (Immersive Cinema Player).

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, PlaybackState, PlayerSideTab, Route, VideoBackendKind, format_bytes,
    format_clock, format_ep, format_episode_heading, format_speed,
};
use anineko_core::{DanmakuMode, EpisodeStatus, StorageIntent};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, progress, signal, text_input};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ControlSize, GpuTextureView, JustifySpec, LengthSpec,
    MediaTransportBar, MediaTransportDensity, MediaTransportEvent, MediaTransportPlacement,
    OverflowSpec, PositionSpec, RadiusTier, ScrollAxes, ScrollView, SemanticColorRole, Stack,
    TabOption, Tabs, TabsEvent,
};
use nana_ui::theme::{BorderWidth, TextWeight, ThemeExpr, ThemeToken, TypeRole};

use crate::design::{
    BACK_ICON, CHECK_ICON, DANMAKU_ICON, HAIRLINE, SEND_ICON, body_text, flat_hairline_row,
    ghost_button, hairline_divider, meta_text, muted_text, on_media_text, primary_button,
    quiet_badge, secondary_button, styled_text, transport_icons,
};
use crate::textures::PLAYER_FRAME_SLOT;
use crate::views::send_action;

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.subject(pb.subject_id);
    let subject_title = subject.map_or("葬送的芙莉莲", |s| s.display_title());
    let subject_id = pb.subject_id;

    let backend_label = match pb.backend {
        VideoBackendKind::Dx12ZeroCopy => "DX12 ANGLE 零拷贝",
        VideoBackendKind::CpuFallback => "CPU 软件回退",
    };
    let top_bar = view::widget(
        Stack::row(12.0)
            .width(LengthSpec::Fill)
            .surface(SemanticColorRole::Surface)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(16.0));
                l.padding_right = Some(LengthSpec::Px(16.0));
                l.padding_top = Some(LengthSpec::Px(8.0));
                l.padding_bottom = Some(LengthSpec::Px(8.0));
                l.flex_shrink = Some(0.0);
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.theme.border_bottom_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((
        view::widget(Stack::row(10.0).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_grow = Some(1.0);
            l.min_width = Some(LengthSpec::Px(0.0));
            l.overflow_x = OverflowSpec::Hidden;
        }))
        .children((
            view::widget(ghost_button("详情", ControlSize::Small).icon(BACK_ICON))
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, AppAction::Navigate(Route::Detail(subject_id)));
                }),
            view::widget(styled_text(
                format!("{subject_title} · 第 {} 话", format_ep(pb.episode_number)),
                TypeRole::Body,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            view::widget(muted_text(&pb.source_label)),
        )),
        view::widget(Stack::row(10.0).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
        .children((
            quiet_badge(
                backend_label,
                SemanticColorRole::Subtle,
                SemanticColorRole::Success,
            ),
            quiet_badge(
                format!(
                    "顺序缓冲 +{}s (↓ {})",
                    pb.buffer_ahead_secs(),
                    format_speed(pb.buffer_speed_bps)
                ),
                SemanticColorRole::AccentSoft,
                SemanticColorRole::Accent,
            ),
            view::widget(primary_button("标记看过", ControlSize::Small).icon(CHECK_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::MarkCurrentEpisodeWatched);
                }),
        )),
    ));

    let mut video_tex = GpuTextureView::new(PLAYER_FRAME_SLOT);
    {
        let l = Arc::make_mut(&mut video_tex.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
    }

    let danmaku_layer = build_danmaku_overlay(app);

    let video_stage = view::widget(Stack::fill_column(0.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(420.0));
        l.position = PositionSpec::Relative;
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
    }))
    .children((view::widget(video_tex), danmaku_layer));

    // Dual-layer BT sequential buffer + playhead progress bar
    let dual_buffer_bar = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(6.0))
            .surface(SemanticColorRole::Subtle)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
            }),
    )
    .children((
        view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
            l.position = PositionSpec::Absolute;
            l.offset_left = Some(LengthSpec::Px(0.0));
            l.offset_right = Some(LengthSpec::Px(0.0));
            l.offset_top = Some(LengthSpec::Px(0.0));
        }))
        .children((progress(1.0)
            .value(pb.buffer_ratio())
            .thickness(6.0)
            .track(SemanticColorRole::Subtle)
            .fill(SemanticColorRole::AccentSoft),)),
        view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
            l.position = PositionSpec::Absolute;
            l.offset_left = Some(LengthSpec::Px(0.0));
            l.offset_right = Some(LengthSpec::Px(0.0));
            l.offset_top = Some(LengthSpec::Px(0.0));
        }))
        .children((progress(1.0)
            .value(pb.progress_ratio())
            .thickness(6.0)
            .fill(SemanticColorRole::Accent),)),
    ));

    let draft_danmaku = signal(String::new());
    let danmaku_toggle_label = if pb.danmaku_enabled {
        "弹幕: 开"
    } else {
        "弹幕: 关"
    };

    let danmaku_composer = view::widget(Stack::row(8.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.padding_left = Some(LengthSpec::Px(14.0));
        l.padding_right = Some(LengthSpec::Px(14.0));
        l.padding_bottom = Some(LengthSpec::Px(8.0));
    }))
    .children((
        view::widget(
            Button::new(danmaku_toggle_label)
                .icon(DANMAKU_ICON)
                .kind(if pb.danmaku_enabled {
                    ButtonKind::Subtle
                } else {
                    ButtonKind::Ghost
                })
                .size(ControlSize::Small),
        )
        .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::ToggleDanmaku)),
        view::widget(muted_text(format!(
            "不透明度 {}% · 弹幕池 {} 条",
            (pb.danmaku_opacity * 100.0).round() as u32,
            app.catalog.danmaku.len()
        ))),
        view::widget(Stack::row(0.0).with_layout(|l| l.flex_grow = Some(1.0))),
        view::widget(
            Stack::row(8.0)
                .width(LengthSpec::Px(360.0))
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.flex_shrink = Some(0.0);
                }),
        )
        .children((
            view::widget(Stack::row(0.0).with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
            }))
            .children((text_input()
                .placeholder("发送实时弹幕…")
                .model(draft_danmaku),)),
            view::widget(secondary_button("发送", ControlSize::Small).icon(SEND_ICON))
                .on_cx::<Activate>(move |_, _, cx| {
                    let msg = draft_danmaku.get_untracked();
                    if !msg.trim().is_empty() {
                        draft_danmaku.set(String::new());
                        send_action(cx, AppAction::SendDanmaku(msg));
                    }
                }),
        )),
    ));

    let mut bar = MediaTransportBar::new()
        .density(MediaTransportDensity::Stacked)
        .placement(MediaTransportPlacement::Inline)
        .icons(transport_icons())
        .show_play(true)
        .show_fullscreen(true);
    bar.playing = pb.state == PlaybackState::Playing;
    bar.position = pb.position_secs;
    bar.duration = pb.duration_secs;
    bar.volume = f64::from(pb.volume) * 100.0;
    bar.muted = pb.muted;
    bar.seekable = true;

    let transport = view::widget(bar).on_cx::<MediaTransportEvent>(|_, ev, cx| match ev {
        MediaTransportEvent::PlayPause => send_action(cx, AppAction::TogglePlayback),
        MediaTransportEvent::Seek(pos) => send_action(cx, AppAction::SeekPlayback(*pos)),
        MediaTransportEvent::Volume(v) => {
            send_action(cx, AppAction::SetVolume((*v as f32) / 100.0));
        }
        MediaTransportEvent::Mute(_) => send_action(cx, AppAction::ToggleMute),
        _ => {}
    });

    let transport_dock = view::widget(
        Stack::column(4.0)
            .width(LengthSpec::Fill)
            .surface(SemanticColorRole::Surface)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.flex_shrink = Some(0.0);
                l.border_sides.bottom_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.theme.border_top_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((dual_buffer_bar, transport, danmaku_composer));

    let left_cinema = view::widget(Stack::fill_column(0.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Stretch;
    }))
    .children((top_bar, video_stage, transport_dock));

    let right_drawer = build_player_drawer(app);

    view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .surface(SemanticColorRole::Background)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((left_cinema, right_drawer))
    .into_any()
}

fn build_danmaku_overlay(app: &AninekoApp) -> view::AnyView {
    let positioned = app.positioned_danmaku();
    let fallback_comments = if positioned.is_empty() {
        app.visible_danmaku()
    } else {
        Vec::new()
    };
    let layer = Stack::column(0.0)
        .width(LengthSpec::Fill)
        .height(LengthSpec::Fill)
        .with_layout(|l| {
            l.position = PositionSpec::Absolute;
            l.offset_left = Some(LengthSpec::Px(0.0));
            l.offset_top = Some(LengthSpec::Px(0.0));
            l.width = Some(LengthSpec::Percent(100.0));
            l.height = Some(LengthSpec::Percent(100.0));
        });

    const LANE_OFFSETS: [(f32, f32); 6] = [
        (24.0, 460.0),
        (68.0, 96.0),
        (114.0, 310.0),
        (160.0, 72.0),
        (206.0, 410.0),
        (252.0, 190.0),
    ];

    view::widget(layer)
        .with(|container| {
            if !positioned.is_empty() {
                for item in positioned.iter().take(8) {
                    let (top_px, left_px) = match item.mode {
                        DanmakuMode::Top => (
                            22.0 + (item.lane as f32) * 40.0,
                            (item.x_norm * 860.0).clamp(160.0, 420.0),
                        ),
                        DanmakuMode::Bottom => (
                            (400.0 - (item.lane as f32) * 40.0).max(260.0),
                            (item.x_norm * 860.0).clamp(160.0, 420.0),
                        ),
                        DanmakuMode::Scroll => (
                            76.0 + (item.lane as f32) * 44.0,
                            (item.x_norm * 860.0).clamp(16.0, 620.0),
                        ),
                    };
                    let pill = view::widget(
                        Stack::row(0.0)
                            .radius(RadiusTier::Sm)
                            .surface(SemanticColorRole::ModalScrim)
                            .with_layout(move |l| {
                                l.position = PositionSpec::Absolute;
                                l.offset_top = Some(LengthSpec::Px(top_px));
                                l.offset_left = Some(LengthSpec::Px(left_px));
                                l.padding_left = Some(LengthSpec::Px(10.0));
                                l.padding_right = Some(LengthSpec::Px(10.0));
                                l.padding_top = Some(LengthSpec::Px(3.0));
                                l.padding_bottom = Some(LengthSpec::Px(3.0));
                            }),
                    )
                    .children((view::widget(on_media_text(
                        &item.text,
                        TypeRole::Body,
                        TextWeight::Semibold,
                        Some(1),
                    )),));
                    container.add(pill);
                }
            } else {
                for (idx, comment) in fallback_comments.iter().take(6).enumerate() {
                    let (top_px, left_px) = match comment.mode {
                        DanmakuMode::Top => (114.0, 270.0),
                        _ => LANE_OFFSETS[idx % LANE_OFFSETS.len()],
                    };
                    let pill = view::widget(
                        Stack::row(0.0)
                            .radius(RadiusTier::Sm)
                            .surface(SemanticColorRole::ModalScrim)
                            .with_layout(move |l| {
                                l.position = PositionSpec::Absolute;
                                l.offset_top = Some(LengthSpec::Px(top_px));
                                l.offset_left = Some(LengthSpec::Px(left_px));
                                l.padding_left = Some(LengthSpec::Px(10.0));
                                l.padding_right = Some(LengthSpec::Px(10.0));
                                l.padding_top = Some(LengthSpec::Px(3.0));
                                l.padding_bottom = Some(LengthSpec::Px(3.0));
                            }),
                    )
                    .children((view::widget(on_media_text(
                        &comment.text,
                        TypeRole::Body,
                        TextWeight::Semibold,
                        Some(1),
                    )),));
                    container.add(pill);
                }
            }
        })
        .into_any()
}

fn build_player_drawer(app: &AninekoApp) -> view::AnyView {
    let tab_key = match app.player_side_tab {
        PlayerSideTab::Episodes => "episodes",
        PlayerSideTab::Sources => "sources",
        PlayerSideTab::Danmaku => "danmaku",
        PlayerSideTab::StreamCache => "cache",
    };

    let tabs = view::widget(
        Tabs::new(tab_key)
            .label("播放侧栏页签")
            .size(ControlSize::Small)
            .options([
                TabOption::new("episodes", "选集"),
                TabOption::new("sources", "双源"),
                TabOption::new("danmaku", "弹幕"),
                TabOption::new("cache", "流缓存"),
            ]),
    )
    .on_cx::<TabsEvent>(|_, ev, cx| {
        if let TabsEvent::Select(val) = ev {
            let tab = match val.as_ref() {
                "sources" => PlayerSideTab::Sources,
                "danmaku" => PlayerSideTab::Danmaku,
                "cache" => PlayerSideTab::StreamCache,
                _ => PlayerSideTab::Episodes,
            };
            send_action(cx, AppAction::SelectPlayerSideTab(tab));
        }
    });

    let header = view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Fill)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.padding_left = Some(LengthSpec::Px(12.0));
                l.padding_right = Some(LengthSpec::Px(12.0));
                l.padding_top = Some(LengthSpec::Px(8.0));
                l.padding_bottom = Some(LengthSpec::Px(8.0));
                l.flex_shrink = Some(0.0);
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.theme.border_bottom_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((tabs,));

    let body_content: view::AnyView = match app.player_side_tab {
        PlayerSideTab::Episodes => build_drawer_episodes(app),
        PlayerSideTab::Sources => build_drawer_sources(app),
        PlayerSideTab::Danmaku => build_drawer_danmaku(app),
        PlayerSideTab::StreamCache => build_drawer_cache(app),
    };

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("播放侧栏内容");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.flex_grow = Some(1.0);
        l.min_height = Some(LengthSpec::Px(0.0));
    }

    let padded = view::widget(
        Stack::column(12.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(14.0));
                l.padding_right = Some(LengthSpec::Px(14.0));
                l.padding_top = Some(LengthSpec::Px(12.0));
                l.padding_bottom = Some(LengthSpec::Px(16.0));
            }),
    )
    .children((body_content,));

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Px(308.0))
            .height(LengthSpec::Fill)
            .surface(SemanticColorRole::Surface)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.flex_shrink = Some(0.0);
                l.align_items = AlignSpec::Stretch;
                l.border_sides.top_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.border_sides.bottom_width = Some(0.0);
                l.theme.border_left_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((header, view::widget(scroll).children((padded,))))
    .into_any()
}

fn build_drawer_episodes(app: &AninekoApp) -> view::AnyView {
    let pb = &app.playback;
    let subject_id = pb.subject_id;
    let episodes = app
        .subject(subject_id)
        .map_or(&[][..], |s| s.episodes.as_slice());

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for ep in episodes {
            let ep_id = ep.id;
            let active = ep.id == pb.episode_id;
            let status_role = match ep.status {
                EpisodeStatus::Watched => SemanticColorRole::Success,
                EpisodeStatus::Cached => SemanticColorRole::Accent,
                EpisodeStatus::Downloading => SemanticColorRole::Warning,
                EpisodeStatus::Unwatched => SemanticColorRole::Muted,
                EpisodeStatus::Unaired => SemanticColorRole::Faint,
            };
            let row = view::widget(flat_hairline_row(8.0, 7.0)).children((
                view::widget(Stack::column(2.0).with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                    l.align_items = AlignSpec::Stretch;
                }))
                .children((
                    view::widget(styled_text(
                        format!(
                            "{}{}",
                            if active { "▶ " } else { "" },
                            format_episode_heading(ep.number, ep.display_title())
                        ),
                        TypeRole::Meta,
                        if active {
                            TextWeight::Semibold
                        } else {
                            TextWeight::Regular
                        },
                        if active {
                            Some(SemanticColorRole::Accent)
                        } else {
                            None
                        },
                        Some(1),
                    )),
                    view::widget(meta_text(ep.status.label_zh(), status_role)),
                )),
                view::widget(ghost_button(
                    if active { "播放中" } else { "切换" },
                    ControlSize::Small,
                ))
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(
                        cx,
                        AppAction::PlayEpisode {
                            subject_id,
                            episode_id: Some(ep_id),
                            source_id: None,
                        },
                    );
                }),
            ));
            col.add(row);
        }
    })
    .into_any()
}

fn build_drawer_sources(app: &AninekoApp) -> view::AnyView {
    let pb = &app.playback;
    let subject_id = pb.subject_id;
    let ep_id = pb.episode_id;
    let sources = app.sources_for_episode(subject_id, Some(pb.episode_number));

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for src in sources {
            let sid = src.id.clone();
            let row = view::widget(flat_hairline_row(8.0, 9.0)).children((
                view::widget(Stack::column(2.0).with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                    l.align_items = AlignSpec::Stretch;
                }))
                .children((
                    view::widget(styled_text(
                        format!(
                            "{} · {}",
                            src.fansub_group.as_deref().unwrap_or(&src.provider),
                            src.resolution.as_deref().unwrap_or("1080p")
                        ),
                        TypeRole::Body,
                        TextWeight::Medium,
                        None,
                        Some(1),
                    )),
                    view::widget(muted_text(format!(
                        "{} · {} 分 · {}",
                        src.provider,
                        src.quality_score,
                        src.file_size_bytes
                            .map_or_else(|| "HLS".into(), format_bytes)
                    ))),
                )),
                view::widget(ghost_button("切源", ControlSize::Small)).on_cx::<Activate>(
                    move |_, _, cx| {
                        send_action(
                            cx,
                            AppAction::PlayEpisode {
                                subject_id,
                                episode_id: Some(ep_id),
                                source_id: Some(sid.clone()),
                            },
                        );
                    },
                ),
            ));
            col.add(row);
        }
    })
    .into_any()
}

fn build_drawer_danmaku(app: &AninekoApp) -> view::AnyView {
    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for d in &app.catalog.danmaku {
            let row = view::widget(flat_hairline_row(8.0, 6.0)).children((
                view::widget(meta_text(
                    format_clock(d.time_secs),
                    SemanticColorRole::Muted,
                )),
                view::widget(styled_text(
                    &d.text,
                    TypeRole::Meta,
                    TextWeight::Regular,
                    None,
                    Some(2),
                )),
            ));
            col.add(row);
        }
    })
    .into_any()
}

fn build_drawer_cache(app: &AninekoApp) -> view::AnyView {
    let linked_task = app
        .playback
        .download_id
        .as_ref()
        .and_then(|id| app.catalog.downloads.iter().find(|d| &d.id == id));

    let intent_label = linked_task.map_or("边下边播临时缓存", |t| match t.intent {
        StorageIntent::StreamCache => "边下边播临时缓存 (LRU 20 GiB)",
        StorageIntent::PermanentLibrary => "已转为永久媒体库保留",
    });

    let target_preview = linked_task
        .and_then(|t| t.hardlink_target.as_deref())
        .unwrap_or(r"D:\Anime\葬送的芙莉莲\Season 01\葬送的芙莉莲 - S01E09 [LoliHouse].mkv");

    view::widget(
        Stack::column(12.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((
        view::widget(styled_text(
            "边下边播流缓存状态",
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        view::widget(muted_text(intent_label)),
        hairline_divider(),
        view::widget(muted_text("NTFS 硬链接永久归档目标路径：")),
        view::widget(body_text(target_preview)),
        view::widget(primary_button("转为永久媒体库保留", ControlSize::Medium)).on_cx::<Activate>(
            |_, _, cx| {
                send_action(cx, AppAction::PromoteActiveStreamToPermanent);
            },
        ),
        view::widget(ghost_button("前往下载管理中心 →", ControlSize::Small))
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::Navigate(Route::Downloads))),
    ))
    .into_any()
}
