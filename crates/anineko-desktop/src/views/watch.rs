//! Unified Animeko Watch Page (`Route::Watch(SubjectId)`) — Clear Azure Blue Capsule Identity.
//!
//! Layout:
//! - Left primary column (~68%, scrollable):
//!   - Rounded `Lg` (`15px`) 16:9 cinema viewport (`HostTexture` + subtle title/buffer pill)
//!   - Clean single-progress-bar rounded transport dock (`MediaTransportBar`)
//!   - Clean rounded metadata card (real Bangumi poster, 5-state collection pills, playful
//!     azure-blue/soft-azure action pills `批量缓存未看集` / `转永久保留` / `标记本集已看`, tags & synopsis)
//! - Right column (`376px`):
//!   - Clean, directly readable **full-pill text tabs** (`选集` | `数据源` — clearly labeled
//!     with icon + text and active solid azure blue pill!)
//!   - Clean rounded panel holding the 5-state pill episode grid & crisp episode rows.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, NewDownloadDraft, PlaybackState, WatchSideTab, format_bytes,
    format_episode_heading, format_speed,
};
use anineko_core::{CollectionStatus, EpisodeInfo, EpisodeStatus, SourceProtocol, StorageIntent};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ContentFit, ControlSize, GpuTextureView, LengthSpec,
    MediaTransportBar, MediaTransportDensity, MediaTransportEvent, MediaTransportPlacement,
    OverflowSpec, PositionSpec, RadiusTier, ScrollAxes, ScrollView, SemanticColorRole, Stack,
    Thumbnail, WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar, capsule_tab_bar_fill, subtle_row,
    surface_panel, warning_pill_badge,
};
use crate::design::{
    CHECK_ICON, DOWNLOAD_ICON, PLAYLIST_ICON, SERVER_ICON, body_text, ghost_button,
    hairline_divider, meta_text, muted_text, on_media_text, primary_button, quiet_badge,
    secondary_button, styled_text, transport_icons,
};
use crate::shell::resolve_theme;
use crate::textures::{PLAYER_FRAME_SLOT, poster_slot};
use crate::theme::{paint_color, paint_rgba, palette};
use crate::views::send_action;

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let left_col = build_left_column(app);
    let right_panel = build_right_panel(app);

    view::widget(
        Stack::row(16.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(20.0));
                l.padding_right = Some(LengthSpec::Px(24.0));
                l.padding_top = Some(LengthSpec::Px(14.0));
                l.padding_bottom = Some(LengthSpec::Px(16.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((left_col, right_panel))
    .into_any()
}

fn build_left_column(app: &AninekoApp) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();
    let subject_id = subject.id;

    // 1. Rounded Lg (15px) 16:9 Cinema Video Viewport
    let mut video_tex = GpuTextureView::new(PLAYER_FRAME_SLOT);
    video_tex.corner_radius = 15.0;
    {
        let l = Arc::make_mut(&mut video_tex.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
    }

    let playing_overlay =
        view::widget(Stack::row(10.0).radius(RadiusTier::Full).with_layout(|l| {
            l.position = PositionSpec::Absolute;
            l.offset_top = Some(LengthSpec::Px(12.0));
            l.offset_left = Some(LengthSpec::Px(14.0));
            l.padding_left = Some(LengthSpec::Px(12.0));
            l.padding_right = Some(LengthSpec::Px(12.0));
            l.padding_top = Some(LengthSpec::Px(5.0));
            l.padding_bottom = Some(LengthSpec::Px(5.0));
            l.align_items = AlignSpec::Center;
            l.paint_colors.background = Some(paint_rgba([0.07, 0.09, 0.13, 0.80]));
        }))
        .children((
            view::widget(on_media_text(
                format!(
                    "{} · {}",
                    subject.display_title(),
                    format_episode_heading(pb.episode_number, &pb.episode_title)
                ),
                TypeRole::Meta,
                TextWeight::Semibold,
                Some(1),
            )),
            view::widget(on_media_text(
                format!(
                    "缓冲 +{}s (↓ {})",
                    pb.buffer_ahead_secs(),
                    format_speed(pb.buffer_speed_bps)
                ),
                TypeRole::Meta,
                TextWeight::Regular,
                Some(1),
            )),
        ));

    let video_stage = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(452.0))
            .radius(RadiusTier::Lg)
            .elevation(ElevationRole::Surface)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((view::widget(video_tex), playing_overlay));

    // 2. Clean Single-Track Transport Bar inside Rounded Surface Dock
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

    let source_pill = quiet_badge(
        &pb.source_label,
        SemanticColorRole::Subtle,
        SemanticColorRole::Muted,
    );

    let transport = view::widget(bar)
        .leading(source_pill)
        .on_cx::<MediaTransportEvent>(|_, ev, cx| match ev {
            MediaTransportEvent::PlayPause => send_action(cx, AppAction::TogglePlayback),
            MediaTransportEvent::Seek(pos) => send_action(cx, AppAction::SeekPlayback(*pos)),
            MediaTransportEvent::Volume(v) => {
                send_action(cx, AppAction::SetVolume((*v as f32) / 100.0));
            }
            MediaTransportEvent::Mute(_) => send_action(cx, AppAction::ToggleMute),
            _ => {}
        });

    let transport_card = view::widget(surface_panel(0.0).with_layout(|l| {
        l.flex_shrink = Some(0.0);
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
        l.padding_left = Some(LengthSpec::Px(4.0));
        l.padding_right = Some(LengthSpec::Px(4.0));
        l.padding_top = Some(LengthSpec::Px(2.0));
        l.padding_bottom = Some(LengthSpec::Px(2.0));
    }))
    .children((transport,));

    // 3. Clean Rounded Metadata Card below player
    let metadata_card = build_below_player_info(app, subject_id);

    let flow = view::widget(
        Stack::column(12.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_bottom = Some(LengthSpec::Px(24.0));
            }),
    )
    .children((video_stage, transport_card, metadata_card));

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("播放与番剧信息");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.height = Some(LengthSpec::Fill);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }
    view::widget(scroll).children((flow,)).into_any()
}

fn build_below_player_info(app: &AninekoApp, subject_id: u64) -> view::AnyView {
    let subject = app.active_watch_subject();
    let unwatched = subject.unwatched_aired_count();

    let linked_is_stream_cache = app
        .playback
        .download_id
        .as_ref()
        .and_then(|id| app.catalog.downloads.iter().find(|d| &d.id == id))
        .is_some_and(|t| t.intent == StorageIntent::StreamCache);

    let mut poster = Thumbnail::new(poster_slot(subject.id))
        .fit(ContentFit::Cover)
        .label(subject.display_title());
    {
        let l = Arc::make_mut(&mut poster.style.layout);
        l.width = Some(LengthSpec::Px(96.0));
        l.height = Some(LengthSpec::Px(142.0));
        l.flex_shrink = Some(0.0);
        poster.style.radius = Some(RadiusTier::Md);
    }

    let rank_part = subject
        .rank
        .map_or_else(String::new, |r| format!("  ·  Bangumi #{r}"));
    let studio_part = subject
        .studio
        .as_deref()
        .map_or_else(String::new, |st| format!("  ·  {st}"));
    let date_part = if subject.air_date.is_empty() {
        String::new()
    } else {
        format!("  ·  {}", subject.air_date)
    };
    let meta_line = format!(
        "★ {:.1}{rank_part}{studio_part}{date_part}  ·  进度 {}/{} 话",
        subject.score, subject.watched_episodes, subject.total_episodes
    );

    // 5-state Bangumi collection pill switcher
    let current_collection = subject.collection;
    let collection_pills = capsule_tab_bar(
        [
            CollectionStatus::Wish,
            CollectionStatus::Watching,
            CollectionStatus::Done,
            CollectionStatus::OnHold,
            CollectionStatus::Dropped,
        ]
        .into_iter()
        .map(|status| CapsuleTabItem {
            label: status.label_zh().to_owned(),
            icon: None,
            active: current_collection == Some(status),
            on_select: Box::new(move |cx| {
                send_action(cx, AppAction::SetSubjectCollection { subject_id, status });
            }),
        })
        .collect(),
    );

    // Playful two-step azure blue action pills (`Primary` solid + `Subtle` soft azure)
    let action_row = view::widget(Stack::row(8.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
    }))
    .with(|row| {
        if linked_is_stream_cache {
            row.add(
                view::widget(primary_button("转永久保留", ControlSize::Small)).on_cx::<Activate>(
                    |_, _, cx| {
                        send_action(cx, AppAction::PromoteActiveStreamToPermanent);
                    },
                ),
            );
            row.add(
                view::widget(
                    secondary_button(format!("批量缓存未看集 ({unwatched})"), ControlSize::Small)
                        .icon(DOWNLOAD_ICON),
                )
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, AppAction::BatchCacheUnwatched(subject_id));
                }),
            );
        } else {
            row.add(
                view::widget(
                    primary_button(format!("批量缓存未看集 ({unwatched})"), ControlSize::Small)
                        .icon(DOWNLOAD_ICON),
                )
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, AppAction::BatchCacheUnwatched(subject_id));
                }),
            );
        }
        row.add(
            view::widget(secondary_button("标记本集已看", ControlSize::Small).icon(CHECK_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AppAction::MarkCurrentEpisodeWatched);
            }),
        );
    });

    let tags_row = view::widget(Stack::row(6.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
    }))
    .with(|r| {
        for tag in subject.tags.iter().take(7) {
            r.add(quiet_badge(
                tag,
                SemanticColorRole::Subtle,
                SemanticColorRole::Muted,
            ));
        }
    });

    let info_col = view::widget(Stack::column(9.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Start;
    }))
    .children((
        view::widget(Stack::row(10.0).with_layout(|l| {
            l.align_items = AlignSpec::Baseline;
            l.min_width = Some(LengthSpec::Px(0.0));
        }))
        .children((
            view::widget(styled_text(
                subject.display_title(),
                TypeRole::Heading,
                TextWeight::Bold,
                None,
                Some(1),
            )),
            view::widget(muted_text(&subject.name)),
        )),
        view::widget(meta_text(meta_line, SemanticColorRole::Warning)),
        collection_pills,
        action_row,
        tags_row,
    ));

    let header_row = view::widget(Stack::row(18.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Start;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((view::widget(poster), info_col));

    let synopsis = if subject.summary.trim().is_empty() {
        "暂无 Bangumi 剧情简介。".to_owned()
    } else {
        subject.summary.clone()
    };

    view::widget(surface_panel(14.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(20.0));
        l.padding_right = Some(LengthSpec::Px(20.0));
        l.padding_top = Some(LengthSpec::Px(18.0));
        l.padding_bottom = Some(LengthSpec::Px(18.0));
    }))
    .children((
        header_row,
        hairline_divider(),
        view::widget(styled_text(
            "作品简介",
            TypeRole::Meta,
            TextWeight::Semibold,
            Some(SemanticColorRole::Muted),
            Some(1),
        )),
        view::widget(body_text(synopsis)),
    ))
    .into_any()
}

/// Right side panel with directly readable **full-pill text tabs** (`选集` | `数据源`),
/// clearly labeled with icon + text and active solid azure blue pill.
fn build_right_panel(app: &AninekoApp) -> view::AnyView {
    let tab_bar = capsule_tab_bar_fill(vec![
        CapsuleTabItem {
            label: "选集".into(),
            icon: Some(PLAYLIST_ICON),
            active: app.watch_side_tab == WatchSideTab::Episodes,
            on_select: Box::new(|cx| {
                send_action(cx, AppAction::SelectWatchSideTab(WatchSideTab::Episodes));
            }),
        },
        CapsuleTabItem {
            label: "数据源".into(),
            icon: Some(SERVER_ICON),
            active: app.watch_side_tab == WatchSideTab::Sources,
            on_select: Box::new(|cx| {
                send_action(cx, AppAction::SelectWatchSideTab(WatchSideTab::Sources));
            }),
        },
    ]);

    let body_content: view::AnyView = match app.watch_side_tab {
        WatchSideTab::Episodes => build_episodes_tab(app),
        WatchSideTab::Sources => build_sources_tab(app),
    };

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("观看侧栏内容");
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
                l.padding_top = Some(LengthSpec::Px(14.0));
                l.padding_bottom = Some(LengthSpec::Px(18.0));
            }),
    )
    .children((body_content,));

    let side_panel = view::widget(surface_panel(0.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.min_height = Some(LengthSpec::Px(0.0));
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
    }))
    .children((view::widget(scroll).children((padded,)),));

    view::widget(
        Stack::column(10.0)
            .width(LengthSpec::Px(376.0))
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.flex_shrink = Some(0.0);
                l.align_items = AlignSpec::Stretch;
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((tab_bar, side_panel))
    .into_any()
}

fn build_episodes_tab(app: &AninekoApp) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();
    let subject_id = subject.id;
    let appearance = resolve_theme(app.settings.theme);

    let legend = view::widget(Stack::row(5.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .children((
            quiet_badge(
                "已看",
                SemanticColorRole::Subtle,
                SemanticColorRole::Success,
            ),
            accent_pill_badge("已缓存", false),
            warning_pill_badge("下载中"),
            quiet_badge("未看", SemanticColorRole::Subtle, SemanticColorRole::Text),
            quiet_badge("未播", SemanticColorRole::Subtle, SemanticColorRole::Faint),
        ));

    // Pill-shaped 5-state episode grid chips (6 per row)
    let point_grid = view::widget(
        Stack::column(6.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for chunk in subject.episodes.chunks(6) {
            let row =
                view::widget(Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center))
                    .with(|r| {
                        for ep in chunk {
                            r.add(episode_grid_chip(
                                subject_id,
                                ep,
                                subject_id == pb.subject_id
                                    && (ep.id == pb.episode_id
                                        || (ep.number - pb.episode_number).abs() < 0.05),
                                appearance,
                            ));
                        }
                    });
            col.add(row);
        }
    });

    // Crisp rounded episode rows (`Md` radius, `4px` gap)
    let ep_list = view::widget(
        Stack::column(4.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for ep in &subject.episodes {
            let ep_id = ep.id;
            let active = subject_id == pb.subject_id
                && (ep.id == pb.episode_id || (ep.number - pb.episode_number).abs() < 0.05);
            let is_watched = ep.status == EpisodeStatus::Watched;
            let toggle_status = if is_watched {
                EpisodeStatus::Unwatched
            } else {
                EpisodeStatus::Watched
            };
            let status_role = match ep.status {
                EpisodeStatus::Watched => SemanticColorRole::Success,
                EpisodeStatus::Cached => SemanticColorRole::Accent,
                EpisodeStatus::Downloading => SemanticColorRole::Warning,
                EpisodeStatus::Unwatched => SemanticColorRole::Muted,
                EpisodeStatus::Unaired => SemanticColorRole::Faint,
            };

            let mut row_stack = subtle_row(6.0, 10.0, 7.0);
            if active {
                row_stack = row_stack.surface(SemanticColorRole::Selected);
            }

            let row = view::widget(row_stack).children((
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
                            Some(SemanticColorRole::AccentOnSoft)
                        } else {
                            None
                        },
                        Some(1),
                    )),
                    view::widget(meta_text(ep.status.label_zh(), status_role)),
                )),
                view::widget(ghost_button(
                    if is_watched { "已看" } else { "标记已看" },
                    ControlSize::Small,
                ))
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(
                        cx,
                        AppAction::SetEpisodeStatus {
                            subject_id,
                            episode_id: ep_id,
                            status: toggle_status,
                        },
                    );
                }),
                view::widget(ghost_button("缓存", ControlSize::Small)).on_cx::<Activate>(
                    move |_, _, cx| {
                        send_action(
                            cx,
                            AppAction::CacheSingleEpisode {
                                subject_id,
                                episode_id: ep_id,
                            },
                        );
                    },
                ),
            ));
            col.add(row);
        }
    });

    view::widget(
        Stack::column(12.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((legend, point_grid, hairline_divider(), ep_list))
    .into_any()
}

fn episode_grid_chip(
    subject_id: u64,
    ep: &EpisodeInfo,
    active: bool,
    appearance: nana_ui::ThemeAppearance,
) -> view::AnyView {
    let ep_id = ep.id;
    let label = format!("{:02}", ep.number.round() as u32);
    let pal = palette(appearance);

    let mut btn = Button::new(label)
        .kind(if active {
            ButtonKind::Primary
        } else {
            ButtonKind::Ghost
        })
        .size(ControlSize::Small);
    btn.style.radius = Some(RadiusTier::Full);
    {
        let layout = Arc::make_mut(&mut btn.style.layout);
        layout.width = Some(LengthSpec::Px(51.0));
        layout.height = Some(LengthSpec::Px(28.0));
        layout.min_height = Some(LengthSpec::Px(28.0));
        layout.flex_shrink = Some(0.0);
        layout.white_space = WhiteSpaceSpec::Nowrap;
        if active {
            layout.paint_colors.background = Some(paint_color(pal.accent));
            layout.paint_colors.color = Some(paint_color(pal.accent_text));
        } else {
            layout.border_width = Some(1.0);
            match ep.status {
                EpisodeStatus::Watched => {
                    layout.paint_colors.background = Some(paint_rgba([0.06, 0.72, 0.51, 0.14]));
                    layout.paint_colors.color = Some(paint_color(pal.success));
                }
                EpisodeStatus::Cached => {
                    layout.paint_colors.background = Some(paint_color(pal.selected));
                    layout.paint_colors.color = Some(paint_color(pal.accent_on_soft));
                }
                EpisodeStatus::Downloading => {
                    layout.paint_colors.background = Some(paint_rgba([0.96, 0.62, 0.04, 0.18]));
                    layout.paint_colors.color = Some(paint_color(pal.warning));
                }
                EpisodeStatus::Unwatched => {
                    layout.paint_colors.background = Some(paint_color(pal.subtle));
                    layout.paint_colors.color = Some(paint_color(pal.text));
                }
                EpisodeStatus::Unaired => {
                    layout.paint_colors.background = Some(paint_color(pal.background));
                    layout.paint_colors.color = Some(paint_color(pal.faint));
                }
            }
        }
    }
    if active {
        btn.style.foreground = Some(SemanticColorRole::AccentText);
    } else {
        match ep.status {
            EpisodeStatus::Watched => {
                btn.style.foreground = Some(SemanticColorRole::Success);
                btn.style.border = Some(SemanticColorRole::Success);
            }
            EpisodeStatus::Cached => {
                btn.style.foreground = Some(SemanticColorRole::AccentOnSoft);
                btn.style.border = Some(SemanticColorRole::Accent);
            }
            EpisodeStatus::Downloading => {
                btn.style.foreground = Some(SemanticColorRole::Warning);
                btn.style.border = Some(SemanticColorRole::Warning);
            }
            EpisodeStatus::Unwatched => {
                btn.style.foreground = Some(SemanticColorRole::Text);
                btn.style.border = Some(SemanticColorRole::BorderSoft);
            }
            EpisodeStatus::Unaired => {
                btn.style.foreground = Some(SemanticColorRole::Faint);
                btn.style.border = Some(SemanticColorRole::BorderSoft);
                btn.disabled = true;
            }
        }
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| {
            send_action(
                cx,
                AppAction::PlayEpisode {
                    subject_id,
                    episode_id: Some(ep_id),
                    source_id: None,
                },
            );
        })
        .into_any()
}

fn build_sources_tab(app: &AninekoApp) -> view::AnyView {
    let pb = &app.playback;
    let subject_id = app.active_watch_subject().id;
    let ep_id = pb.episode_id;
    let ep_num = pb.episode_number;
    let sources = app.sources_for_episode(subject_id, Some(ep_num));

    view::widget(
        Stack::column(6.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        col.add(view::widget(muted_text(
            "按偏好字幕组、画质编码与做种健康度自动排序",
        )));
        for src in sources {
            let sid = src.id.clone();
            let src_uri = src.uri.clone();
            let src_title = src.title.clone();
            let proto = match src.protocol {
                SourceProtocol::BitTorrent => "BT",
                SourceProtocol::Http => "HTTP",
                SourceProtocol::Hls => "HLS",
            };
            let seeds_str = src
                .seeders
                .map_or_else(|| "直连秒播".into(), |s| format!("S:{s}"));
            let size_str = src
                .file_size_bytes
                .map_or_else(|| "流媒体".into(), format_bytes);

            let row = view::widget(subtle_row(8.0, 10.0, 9.0)).children((
                view::widget(Stack::column(3.0).with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                    l.align_items = AlignSpec::Stretch;
                }))
                .children((
                    view::widget(
                        Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center),
                    )
                    .children((
                        accent_pill_badge(format!("{} 分", src.quality_score), false),
                        view::widget(styled_text(
                            format!(
                                "{} · {}",
                                src.fansub_group.as_deref().unwrap_or(&src.provider),
                                src.resolution.as_deref().unwrap_or("1080p")
                            ),
                            TypeRole::Meta,
                            TextWeight::Semibold,
                            None,
                            Some(1),
                        )),
                    )),
                    view::widget(muted_text(format!(
                        "{} ({proto}) · {} · {size_str} · {seeds_str}",
                        src.provider,
                        src.video_codec.as_deref().unwrap_or("HEVC")
                    ))),
                )),
                view::widget(primary_button("播放", ControlSize::Small)).on_cx::<Activate>(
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
                view::widget(secondary_button("缓存", ControlSize::Small)).on_cx::<Activate>(
                    move |_, _, cx| {
                        send_action(
                            cx,
                            AppAction::EnqueueDownload(NewDownloadDraft {
                                uri: src_uri.clone(),
                                title_hint: src_title.clone(),
                                subject_id: Some(subject_id),
                                episode_number: Some(ep_num.round() as u32),
                                intent: StorageIntent::PermanentLibrary,
                                start_paused: false,
                            }),
                        );
                    },
                ),
            ));
            col.add(row);
        }
    })
    .into_any()
}
