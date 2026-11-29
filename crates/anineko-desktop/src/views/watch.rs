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
//!   - Clean rounded panel with a top-right capsule mode switcher (`列表` | `格子`) toggling
//!     mutually exclusively between single-line episode rows (with watch/download status icons)
//!     and the 5-state pill episode grid.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, EpisodeDisplayMode, NewDownloadDraft, PlaybackState, Route,
    WatchSideTab, format_bytes, format_episode_compact_label, format_episode_heading, format_speed,
};
use anineko_core::{CollectionStatus, EpisodeInfo, EpisodeStatus, SourceProtocol, StorageIntent};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ContentFit, ControlSize, GpuTextureView, IconButton, JustifySpec,
    LengthSpec, MediaTransportBar, MediaTransportDensity, MediaTransportEvent,
    MediaTransportPlacement, OverflowSpec, PointerEventsSpec, PositionSpec, RadiusTier, ScrollAxes,
    ScrollView, SemanticColorRole, Stack, Thumbnail, WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_strip, capsule_tab_bar, capsule_tab_bar_fill,
    full_pill_radii, subtle_row, surface_panel, warning_pill_badge,
};
use crate::design::{
    CHECK_ICON, CIRCLE_ARROW_DOWN_ICON, CIRCLE_CHECK_ICON, CIRCLE_ICON, CLOCK_ICON,
    CLOUD_DOWNLOAD_ICON, DOWNLOAD_ICON, LAYOUT_GRID_ICON, LIST_ICON, PLAYLIST_ICON, SERVER_ICON,
    body_text, hairline_divider, meta_text, muted_text, on_media_text, primary_button, quiet_badge,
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
                if pb.download_id.is_none() && pb.buffer_speed_bps == 0 {
                    "本地文件 · 已就绪".to_owned()
                } else {
                    format!(
                        "缓冲 +{}s (↓ {})",
                        pb.buffer_ahead_secs(),
                        format_speed(pb.buffer_speed_bps)
                    )
                },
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
        l.flex_grow = Some(0.0);
        l.flex_shrink = Some(1.0);
        l.min_height = Some(LengthSpec::Px(0.0));
    }

    let padded = view::widget(
        Stack::column(12.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.flex_shrink = Some(0.0);
                l.padding_left = Some(LengthSpec::Px(14.0));
                l.padding_right = Some(LengthSpec::Px(14.0));
                l.padding_top = Some(LengthSpec::Px(14.0));
                l.padding_bottom = Some(LengthSpec::Px(14.0));
            }),
    )
    .children((body_content,));

    let side_panel = view::widget(surface_panel(0.0).with_layout(|l| {
        l.flex_grow = Some(0.0);
        l.flex_shrink = Some(1.0);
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
                l.justify_content = JustifySpec::Start;
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((tab_bar, side_panel))
    .into_any()
}

fn build_episodes_tab(app: &AninekoApp) -> view::AnyView {
    let subject = app.active_watch_subject();
    let subject_id = subject.id;
    let appearance = resolve_theme(app.settings.theme);

    let total_count = subject.episodes.len();
    let watched_count = subject
        .episodes
        .iter()
        .filter(|e| e.status == EpisodeStatus::Watched)
        .count();

    let mut summary = muted_text(format!("共 {total_count} 话 · 已看 {watched_count}"));
    Arc::make_mut(&mut summary.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    let header_row = view::widget(Stack::row(8.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.justify_content = JustifySpec::SpaceBetween;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        view::widget(summary),
        episode_mode_switcher(app.episode_display_mode),
    ));

    // Strictly mutually exclusive: NEVER show grid and list simultaneously.
    let mode_body: view::AnyView = match app.episode_display_mode {
        EpisodeDisplayMode::List => build_episodes_list_view(app, subject_id),
        EpisodeDisplayMode::Grid => build_episodes_grid_view(app, subject_id, appearance),
    };

    view::widget(
        Stack::column(10.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((header_row, mode_body))
    .into_any()
}

/// Compact top-right capsule switcher toggling between single-line `列表` and 5-state `格子`.
fn episode_mode_switcher(mode: EpisodeDisplayMode) -> view::AnyView {
    let make_pill = |target: EpisodeDisplayMode, icon: nana_ui::Icon| {
        let active = mode == target;
        let mut btn = Button::new(target.label_zh())
            .kind(if active {
                ButtonKind::Primary
            } else {
                ButtonKind::Ghost
            })
            .size(ControlSize::Small)
            .icon(icon)
            .icon_size(13.0);
        btn.style.radius = Some(RadiusTier::Full);
        if active {
            btn.style.background = Some(SemanticColorRole::Accent);
            btn.style.foreground = Some(SemanticColorRole::AccentText);
        } else {
            btn.style.foreground = Some(SemanticColorRole::Muted);
        }
        {
            let l = Arc::make_mut(&mut btn.style.layout);
            l.height = Some(LengthSpec::Px(24.0));
            l.min_height = Some(LengthSpec::Px(24.0));
            l.padding_left = Some(LengthSpec::Px(9.0));
            l.padding_right = Some(LengthSpec::Px(9.0));
            l.flex_shrink = Some(0.0);
            l.white_space = WhiteSpaceSpec::Nowrap;
        }
        view::widget(btn).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::SetEpisodeDisplayMode(target));
        })
    };

    let plate = capsule_strip(2.0).with_layout(|l| {
        l.height = Some(LengthSpec::Px(30.0));
        l.padding_left = Some(LengthSpec::Px(2.0));
        l.padding_right = Some(LengthSpec::Px(2.0));
        l.padding_top = Some(LengthSpec::Px(2.0));
        l.padding_bottom = Some(LengthSpec::Px(2.0));
    });

    view::widget(plate)
        .children((
            make_pill(EpisodeDisplayMode::List, LIST_ICON),
            make_pill(EpisodeDisplayMode::Grid, LAYOUT_GRID_ICON),
        ))
        .into_any()
}

/// Grid mode (`EpisodeDisplayMode::Grid`): compact 5-state legend + pill episode grid ONLY.
fn build_episodes_grid_view(
    app: &AninekoApp,
    subject_id: u64,
    appearance: nana_ui::ThemeAppearance,
) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();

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

    view::widget(
        Stack::column(10.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((legend, point_grid))
    .into_any()
}

/// List mode (`EpisodeDisplayMode::List`): strictly single-line (`36px`) episode rows ONLY,
/// with leading watch/download status icon, single-line title, and compact trailing icon buttons.
fn build_episodes_list_view(app: &AninekoApp, subject_id: u64) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();

    view::widget(
        Stack::column(4.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for ep in &subject.episodes {
            let active = subject_id == pb.subject_id
                && (ep.id == pb.episode_id || (ep.number - pb.episode_number).abs() < 0.05);
            col.add(episode_single_line_row(subject_id, ep, active));
        }
    })
    .into_any()
}

fn episode_single_line_row(subject_id: u64, ep: &EpisodeInfo, active: bool) -> view::AnyView {
    let ep_id = ep.id;
    let is_watched = ep.status == EpisodeStatus::Watched;
    let is_unaired = ep.status == EpisodeStatus::Unaired;
    let toggle_status = if is_watched {
        EpisodeStatus::Unwatched
    } else {
        EpisodeStatus::Watched
    };

    // Leading status icon (semantic color + hover tooltip, zero second text line)
    let (status_icon, status_role, status_tip) = match ep.status {
        EpisodeStatus::Watched => (CIRCLE_CHECK_ICON, SemanticColorRole::Success, "状态：已看"),
        EpisodeStatus::Cached => (
            CIRCLE_ARROW_DOWN_ICON,
            SemanticColorRole::Accent,
            "状态：已缓存（本地离线可播）",
        ),
        EpisodeStatus::Downloading => (
            CLOUD_DOWNLOAD_ICON,
            SemanticColorRole::Warning,
            "状态：正在下载缓存",
        ),
        EpisodeStatus::Unwatched => (CIRCLE_ICON, SemanticColorRole::Muted, "状态：未看"),
        EpisodeStatus::Unaired => (CLOCK_ICON, SemanticColorRole::Faint, "状态：尚未放送"),
    };

    let mut status_indicator = IconButton::new(status_icon, status_tip)
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small)
        .icon_size(15.0)
        .with_tooltip(status_tip)
        .colors_from_style();
    status_indicator.style.foreground = Some(status_role);
    status_indicator.style.background = None;
    status_indicator.style.interaction.hovered.background = None;
    status_indicator.style.interaction.pressed.background = None;
    status_indicator.style.radius = Some(RadiusTier::Full);
    {
        let l = Arc::make_mut(&mut status_indicator.style.layout);
        l.width = Some(LengthSpec::Px(22.0));
        l.min_width = Some(LengthSpec::Px(22.0));
        l.height = Some(LengthSpec::Px(22.0));
        l.min_height = Some(LengthSpec::Px(22.0));
        l.flex_shrink = Some(0.0);
        l.paint.border_radii = Some(full_pill_radii());
    }
    let leading_icon = view::widget(status_indicator).on_cx::<Activate>(move |_, _, cx| {
        if !is_unaired {
            send_action(
                cx,
                AppAction::PlayEpisode {
                    subject_id,
                    episode_id: Some(ep_id),
                    source_id: None,
                },
            );
        }
    });

    // Middle: strictly single-line episode label (clickable to play)
    let label_str = format!(
        "{}{}",
        if active { "▶ " } else { "" },
        format_episode_compact_label(ep.number, ep.display_title())
    );
    let label_color = if active {
        Some(SemanticColorRole::AccentOnSoft)
    } else if is_unaired {
        Some(SemanticColorRole::Faint)
    } else {
        None
    };
    let mut title_text = styled_text(
        label_str,
        TypeRole::Meta,
        if active {
            TextWeight::Semibold
        } else {
            TextWeight::Regular
        },
        label_color,
        Some(1),
    );
    {
        let l = Arc::make_mut(&mut title_text.style.layout);
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.white_space = WhiteSpaceSpec::Nowrap;
        l.text_overflow_ellipsis = true;
        l.overflow_x = OverflowSpec::Hidden;
        l.pointer_events = Some(PointerEventsSpec::None);
    }

    let middle_slot = view::widget(Stack::row(0.0).height(LengthSpec::Fill).with_layout(|l| {
        l.position = PositionSpec::Relative;
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Center;
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
    }))
    .with(|slot| {
        if !is_unaired {
            let mut hit_btn = Button::new("")
                .kind(ButtonKind::Ghost)
                .size(ControlSize::Small);
            hit_btn.style.control_padding_x = None;
            hit_btn.style.interaction.hovered.background = None;
            hit_btn.style.interaction.pressed.background = None;
            {
                let l = Arc::make_mut(&mut hit_btn.style.layout);
                l.position = PositionSpec::Absolute;
                l.offset_left = Some(LengthSpec::Px(0.0));
                l.offset_top = Some(LengthSpec::Px(0.0));
                l.width = Some(LengthSpec::Percent(100.0));
                l.height = Some(LengthSpec::Percent(100.0));
            }
            slot.add(view::widget(hit_btn).on_cx::<Activate>(move |_, _, cx| {
                send_action(
                    cx,
                    AppAction::PlayEpisode {
                        subject_id,
                        episode_id: Some(ep_id),
                        source_id: None,
                    },
                );
            }));
        }
        slot.add(view::widget(title_text));
    });

    // Trailing compact icon buttons: check-in + cache/download
    let checkin_tip = if is_unaired {
        "尚未放送"
    } else if is_watched {
        "已看（点击取消已看）"
    } else {
        "标记已看"
    };
    let checkin_fg = if is_watched {
        SemanticColorRole::Success
    } else if is_unaired {
        SemanticColorRole::Faint
    } else {
        SemanticColorRole::Muted
    };
    let checkin_btn = view::widget(compact_episode_icon_btn(
        CHECK_ICON,
        checkin_tip,
        checkin_fg,
        is_unaired,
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
    });

    let ep_status = ep.status;
    let (cache_icon, cache_fg, cache_tip) = match ep_status {
        EpisodeStatus::Cached => (
            DOWNLOAD_ICON,
            SemanticColorRole::Accent,
            "已缓存至本地 · 查看缓存",
        ),
        EpisodeStatus::Downloading => (
            CLOUD_DOWNLOAD_ICON,
            SemanticColorRole::Warning,
            "正在下载缓存 · 查看进度",
        ),
        EpisodeStatus::Unaired => (DOWNLOAD_ICON, SemanticColorRole::Faint, "尚未放送"),
        EpisodeStatus::Watched | EpisodeStatus::Unwatched => {
            (DOWNLOAD_ICON, SemanticColorRole::Muted, "缓存本集")
        }
    };
    let cache_btn = view::widget(compact_episode_icon_btn(
        cache_icon, cache_tip, cache_fg, is_unaired,
    ))
    .on_cx::<Activate>(move |_, _, cx| match ep_status {
        EpisodeStatus::Cached | EpisodeStatus::Downloading => {
            send_action(cx, AppAction::Navigate(Route::Cache));
        }
        EpisodeStatus::Watched | EpisodeStatus::Unwatched => {
            send_action(
                cx,
                AppAction::CacheSingleEpisode {
                    subject_id,
                    episode_id: ep_id,
                },
            );
        }
        EpisodeStatus::Unaired => {}
    });

    let trailing_actions = view::widget(Stack::row(2.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((checkin_btn, cache_btn));

    let row_surface = if active {
        SemanticColorRole::Selected
    } else {
        SemanticColorRole::Subtle
    };

    view::widget(
        Stack::row(6.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(36.0))
            .surface(row_surface)
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                l.min_height = Some(LengthSpec::Px(36.0));
                l.max_height = Some(LengthSpec::Px(36.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(7.0));
                l.padding_right = Some(LengthSpec::Px(6.0));
                l.padding_top = Some(LengthSpec::Px(0.0));
                l.padding_bottom = Some(LengthSpec::Px(0.0));
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((leading_icon, middle_slot, trailing_actions))
    .into_any()
}

fn compact_episode_icon_btn(
    icon: nana_ui::Icon,
    tooltip: &'static str,
    foreground: SemanticColorRole,
    disabled: bool,
) -> IconButton {
    let mut btn = IconButton::new(icon, tooltip)
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small)
        .icon_size(14.0)
        .with_tooltip(tooltip)
        .disabled(disabled)
        .colors_from_style();
    btn.style.radius = Some(RadiusTier::Full);
    btn.style.foreground = Some(foreground);
    btn.style.background = None;
    btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
    btn.style.interaction.pressed.background = Some(SemanticColorRole::Active);
    btn.style.interaction.disabled.foreground = Some(SemanticColorRole::Faint);
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.width = Some(LengthSpec::Px(26.0));
        l.min_width = Some(LengthSpec::Px(26.0));
        l.height = Some(LengthSpec::Px(26.0));
        l.min_height = Some(LengthSpec::Px(26.0));
        l.flex_shrink = Some(0.0);
        l.paint.border_radii = Some(full_pill_radii());
    }
    btn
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
