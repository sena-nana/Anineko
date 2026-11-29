//! Unified Animeko Watch Page (`Route::Watch(SubjectId)`) — Halo Capsule Edition.
//!
//! Layout:
//! - Left primary column (~68%, scrollable):
//!   - Rounded `Lg` (`16px`) 16:9 cinema viewport (`HostTexture` + full-pill danmaku overlay)
//!   - Floating `Surface` `Lg`-rounded transport & danmaku control dock
//!   - Floating `Surface` `Lg`-rounded anime metadata card (`Subtle` full-pill tags, Halo two-step
//!     blue action pills, 5-state Bangumi pill switcher, synopsis)
//! - Right column (`384px`, NanaLive Right-Stack style!):
//!   - Top right-aligned **Expand-on-Active Horizontal Capsule Tab Bar** (`选集` | `数据源` | `弹幕`):
//!     active tab expands into a solid functional-color pill with icon + label, inactive tabs stay
//!     sleek `30×30` round icon buttons with hover tooltips!
//!   - Floating `Surface` `Lg`-rounded panel card with pill-shaped 5-state episode chips and
//!     `Subtle` capsule rows (`Md` 12px radius, `4px` gap).

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, NewDownloadDraft, PlaybackState, WatchSideTab, format_bytes,
    format_clock, format_episode_heading, format_speed,
};
use anineko_core::{
    CollectionStatus, DanmakuMode, EpisodeInfo, EpisodeStatus, SourceProtocol, StorageIntent,
};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, progress, signal};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ContentFit, ControlSize, GpuTextureView, JustifySpec, LengthSpec,
    MediaTransportBar, MediaTransportDensity, MediaTransportEvent, MediaTransportPlacement,
    OverflowSpec, PositionSpec, RadiusTier, ScrollAxes, ScrollView, SemanticColorRole, Stack,
    TextInput, TextSubmitted, Thumbnail, WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, ExpandableCapsuleTab, capsule_tab_bar, domain_filter_pill, domain_pill_badge,
    expandable_capsule_tabs, floating_card, subtle_capsule_row,
};
use crate::design::{
    CHECK_ICON, DANMAKU_ICON, DOWNLOAD_ICON, PLAYLIST_ICON, SEND_ICON, SERVER_ICON, body_text,
    ghost_button, hairline_divider, meta_text, muted_text, on_media_text, primary_button,
    quiet_badge, secondary_button, styled_text, transport_icons,
};
use crate::halo_theme::{AninekoDomain, domain_tone, paint_color, paint_rgba, palette};
use crate::shell::resolve_theme;
use crate::textures::{PLAYER_FRAME_SLOT, poster_slot};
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
                l.padding_left = Some(LengthSpec::Px(6.0));
                l.padding_right = Some(LengthSpec::Px(20.0));
                l.padding_top = Some(LengthSpec::Px(6.0));
                l.padding_bottom = Some(LengthSpec::Px(14.0));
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

    // 1. Rounded Lg (16px) 16:9 Cinema Video Viewport
    let mut video_tex = GpuTextureView::new(PLAYER_FRAME_SLOT);
    video_tex.corner_radius = 16.0;
    {
        let l = Arc::make_mut(&mut video_tex.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
    }

    let danmaku_layer = build_danmaku_overlay(app);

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
            l.paint_colors.background = Some(paint_rgba([0.06, 0.08, 0.13, 0.78]));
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
    .children((view::widget(video_tex), danmaku_layer, playing_overlay));

    // 2. Dual BT Buffer + Playhead Bar inside Floating Lg Surface Transport Dock
    let dual_buffer_bar = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(5.0))
            .radius(RadiusTier::Full)
            .surface(SemanticColorRole::Subtle)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.flex_shrink = Some(0.0);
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
            .thickness(5.0)
            .track(SemanticColorRole::Subtle)
            .fill(SemanticColorRole::Selected),)),
        view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
            l.position = PositionSpec::Absolute;
            l.offset_left = Some(LengthSpec::Px(0.0));
            l.offset_right = Some(LengthSpec::Px(0.0));
            l.offset_top = Some(LengthSpec::Px(0.0));
        }))
        .children((progress(1.0)
            .value(pb.progress_ratio())
            .thickness(5.0)
            .fill(SemanticColorRole::Accent),)),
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

    let draft_danmaku = signal(String::new());
    let danmaku_toggle_label = if pb.danmaku_enabled {
        "弹幕: 开"
    } else {
        "弹幕: 关"
    };

    let mut danmaku_input = TextInput::new("")
        .placeholder("发送实时弹幕…")
        .size(ControlSize::Small);
    danmaku_input.style.radius = Some(RadiusTier::Full);
    danmaku_input.style.background = Some(SemanticColorRole::Subtle);
    danmaku_input.style.border = Some(SemanticColorRole::BorderSoft);

    let danmaku_bar = view::widget(Stack::row(10.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.padding_left = Some(LengthSpec::Px(12.0));
        l.padding_right = Some(LengthSpec::Px(12.0));
        l.padding_top = Some(LengthSpec::Px(4.0));
        l.padding_bottom = Some(LengthSpec::Px(10.0));
        l.flex_shrink = Some(0.0);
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
        view::widget(muted_text(&pb.source_label)),
        view::widget(Stack::row(0.0).with_layout(|l| l.flex_grow = Some(1.0))),
        view::widget(
            Stack::row(8.0)
                .width(LengthSpec::Px(310.0))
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
            .children((view::widget(danmaku_input)
                .model(draft_danmaku)
                .on_cx::<TextSubmitted>(move |_, ev, cx| {
                let msg = ev.value.trim().to_owned();
                if !msg.is_empty() {
                    draft_danmaku.set(String::new());
                    send_action(cx, AppAction::SendDanmaku(msg));
                }
            }),)),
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

    let transport_card = view::widget(floating_card(2.0).with_layout(|l| {
        l.flex_shrink = Some(0.0);
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
    }))
    .children((
        view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
            l.padding_left = Some(LengthSpec::Px(12.0));
            l.padding_right = Some(LengthSpec::Px(12.0));
            l.padding_top = Some(LengthSpec::Px(10.0));
        }))
        .children((dual_buffer_bar,)),
        transport,
        danmaku_bar,
    ));

    // 3. Floating Surface Metadata Card below player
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
    let appearance = resolve_theme(app.settings.theme);
    let colorful = app.settings.colorful_domains;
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

    // 5-state Bangumi collection pill switcher (Halo Capsule!)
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
        AninekoDomain::Tracking,
        appearance,
        colorful,
    );

    // Halo two-step blue action pills (`Primary` solid + `Subtle` soft sky-blue!)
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

    view::widget(floating_card(14.0).with_layout(|l| {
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

    const LANE_OFFSETS: [(f32, f32); 5] = [
        (58.0, 420.0),
        (98.0, 86.0),
        (140.0, 290.0),
        (182.0, 64.0),
        (224.0, 380.0),
    ];

    view::widget(layer)
        .with(|container| {
            if !positioned.is_empty() {
                for item in positioned.iter().take(7) {
                    let (top_px, left_px) = match item.mode {
                        DanmakuMode::Top => (
                            52.0 + (item.lane as f32) * 34.0,
                            (item.x_norm * 460.0).clamp(120.0, 320.0),
                        ),
                        DanmakuMode::Bottom => (
                            (374.0 - (item.lane as f32) * 36.0).max(250.0),
                            (item.x_norm * 460.0).clamp(120.0, 320.0),
                        ),
                        DanmakuMode::Scroll => (
                            102.0 + (item.lane as f32) * 44.0,
                            (item.x_norm * 480.0).clamp(18.0, 410.0),
                        ),
                    };
                    let pill = view::widget(Stack::row(0.0).radius(RadiusTier::Full).with_layout(
                        move |l| {
                            l.position = PositionSpec::Absolute;
                            l.offset_top = Some(LengthSpec::Px(top_px));
                            l.offset_left = Some(LengthSpec::Px(left_px));
                            l.padding_left = Some(LengthSpec::Px(11.0));
                            l.padding_right = Some(LengthSpec::Px(11.0));
                            l.padding_top = Some(LengthSpec::Px(3.0));
                            l.padding_bottom = Some(LengthSpec::Px(3.0));
                            l.paint_colors.background = Some(paint_rgba([0.06, 0.08, 0.13, 0.68]));
                        },
                    ))
                    .children((view::widget(on_media_text(
                        &item.text,
                        TypeRole::Body,
                        TextWeight::Semibold,
                        Some(1),
                    )),));
                    container.add(pill);
                }
            } else {
                for (idx, comment) in fallback_comments.iter().take(5).enumerate() {
                    let (top_px, left_px) = LANE_OFFSETS[idx % LANE_OFFSETS.len()];
                    let pill = view::widget(Stack::row(0.0).radius(RadiusTier::Full).with_layout(
                        move |l| {
                            l.position = PositionSpec::Absolute;
                            l.offset_top = Some(LengthSpec::Px(top_px));
                            l.offset_left = Some(LengthSpec::Px(left_px));
                            l.padding_left = Some(LengthSpec::Px(11.0));
                            l.padding_right = Some(LengthSpec::Px(11.0));
                            l.padding_top = Some(LengthSpec::Px(3.0));
                            l.padding_bottom = Some(LengthSpec::Px(3.0));
                            l.paint_colors.background = Some(paint_rgba([0.06, 0.08, 0.13, 0.68]));
                        },
                    ))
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

/// NanaLive Right-Stack style panel:
/// Top right-aligned **Expand-on-Active Horizontal Capsule Tab Bar** (`选集` | `数据源` | `弹幕`),
/// sitting cleanly above a floating `Surface` `Lg`-rounded panel card!
fn build_right_panel(app: &AninekoApp) -> view::AnyView {
    let appearance = resolve_theme(app.settings.theme);
    let colorful = app.settings.colorful_domains;

    let tab_bar = expandable_capsule_tabs(
        vec![
            ExpandableCapsuleTab {
                label: "选集".into(),
                icon: PLAYLIST_ICON,
                active: app.watch_side_tab == WatchSideTab::Episodes,
                on_select_btn: Box::new(|cx| {
                    send_action(cx, AppAction::SelectWatchSideTab(WatchSideTab::Episodes));
                }),
                on_select_icon: Box::new(|cx| {
                    send_action(cx, AppAction::SelectWatchSideTab(WatchSideTab::Episodes));
                }),
            },
            ExpandableCapsuleTab {
                label: "数据源".into(),
                icon: SERVER_ICON,
                active: app.watch_side_tab == WatchSideTab::Sources,
                on_select_btn: Box::new(|cx| {
                    send_action(cx, AppAction::SelectWatchSideTab(WatchSideTab::Sources));
                }),
                on_select_icon: Box::new(|cx| {
                    send_action(cx, AppAction::SelectWatchSideTab(WatchSideTab::Sources));
                }),
            },
            ExpandableCapsuleTab {
                label: "弹幕".into(),
                icon: DANMAKU_ICON,
                active: app.watch_side_tab == WatchSideTab::Danmaku,
                on_select_btn: Box::new(|cx| {
                    send_action(cx, AppAction::SelectWatchSideTab(WatchSideTab::Danmaku));
                }),
                on_select_icon: Box::new(|cx| {
                    send_action(cx, AppAction::SelectWatchSideTab(WatchSideTab::Danmaku));
                }),
            },
        ],
        AninekoDomain::Tracking,
        appearance,
        colorful,
    );

    let tab_header_row = view::widget(Stack::row(8.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        view::widget(styled_text(
            app.watch_side_tab.label_zh(),
            TypeRole::Section,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        tab_bar,
    ));

    let body_content: view::AnyView = match app.watch_side_tab {
        WatchSideTab::Episodes => build_episodes_tab(app),
        WatchSideTab::Sources => build_sources_tab(app),
        WatchSideTab::Danmaku => build_danmaku_tab(app),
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

    let floating_panel = view::widget(floating_card(0.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.min_height = Some(LengthSpec::Px(0.0));
        l.overflow_x = OverflowSpec::Hidden;
        l.overflow_y = OverflowSpec::Hidden;
    }))
    .children((view::widget(scroll).children((padded,)),));

    view::widget(
        Stack::column(10.0)
            .width(LengthSpec::Px(384.0))
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.flex_shrink = Some(0.0);
                l.align_items = AlignSpec::Stretch;
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((tab_header_row, floating_panel))
    .into_any()
}

fn build_episodes_tab(app: &AninekoApp) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();
    let subject_id = subject.id;
    let appearance = resolve_theme(app.settings.theme);
    let colorful = app.settings.colorful_domains;

    let legend = view::widget(Stack::row(5.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .children((
            quiet_badge(
                "已看",
                SemanticColorRole::Subtle,
                SemanticColorRole::Success,
            ),
            domain_pill_badge(
                "已缓存",
                AninekoDomain::Tracking,
                appearance,
                colorful,
                false,
            ),
            quiet_badge(
                "下载中",
                SemanticColorRole::WarningSoft,
                SemanticColorRole::Warning,
            ),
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
                                colorful,
                            ));
                        }
                    });
            col.add(row);
        }
    });

    // Subtle capsule rows (`Md` 12px radius, `4px` gap)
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

            let mut row_stack = subtle_capsule_row(6.0, 10.0, 7.0);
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
    colorful: bool,
) -> view::AnyView {
    let ep_id = ep.id;
    let label = format!("{:02}", ep.number.round() as u32);
    let tone = domain_tone(AninekoDomain::Tracking, appearance, colorful);
    let pal = palette(appearance);

    let mut btn = Button::new(label)
        .kind(if active {
            ButtonKind::Primary
        } else {
            ButtonKind::Subtle
        })
        .size(ControlSize::Small);
    btn.style.radius = Some(RadiusTier::Full);
    {
        let layout = Arc::make_mut(&mut btn.style.layout);
        layout.width = Some(LengthSpec::Px(52.0));
        layout.height = Some(LengthSpec::Px(28.0));
        layout.min_height = Some(LengthSpec::Px(28.0));
        layout.flex_shrink = Some(0.0);
        layout.white_space = WhiteSpaceSpec::Nowrap;
        if active {
            layout.paint_colors.background = Some(paint_color(tone.solid));
            layout.paint_colors.color = Some(paint_color(pal.accent_text));
        }
    }
    if active {
        btn.style.foreground = Some(SemanticColorRole::AccentText);
    } else {
        match ep.status {
            EpisodeStatus::Watched => {
                btn.style.background = Some(SemanticColorRole::Subtle);
                btn.style.foreground = Some(SemanticColorRole::Success);
                btn.style.border = Some(SemanticColorRole::Success);
            }
            EpisodeStatus::Cached => {
                btn.style.background = Some(SemanticColorRole::Selected);
                btn.style.foreground = Some(SemanticColorRole::AccentOnSoft);
                btn.style.border = Some(SemanticColorRole::Accent);
            }
            EpisodeStatus::Downloading => {
                btn.style.background = Some(SemanticColorRole::WarningSoft);
                btn.style.foreground = Some(SemanticColorRole::Warning);
                btn.style.border = Some(SemanticColorRole::Warning);
            }
            EpisodeStatus::Unwatched => {
                btn.style.background = Some(SemanticColorRole::Subtle);
                btn.style.foreground = Some(SemanticColorRole::Text);
                btn.style.border = Some(SemanticColorRole::BorderSoft);
            }
            EpisodeStatus::Unaired => {
                btn.style.background = Some(SemanticColorRole::Background);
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
    let appearance = resolve_theme(app.settings.theme);
    let colorful = app.settings.colorful_domains;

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

            let row = view::widget(subtle_capsule_row(8.0, 10.0, 9.0)).children((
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
                        domain_pill_badge(
                            format!("{} 分", src.quality_score),
                            AninekoDomain::Tracking,
                            appearance,
                            colorful,
                            false,
                        ),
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

fn build_danmaku_tab(app: &AninekoApp) -> view::AnyView {
    let pb = &app.playback;
    let appearance = resolve_theme(app.settings.theme);
    let colorful = app.settings.colorful_domains;
    let filter_input_sig = signal(String::new());

    let mut kw_input = TextInput::new("")
        .placeholder("添加屏蔽关键词…")
        .size(ControlSize::Small);
    kw_input.style.radius = Some(RadiusTier::Full);
    kw_input.style.background = Some(SemanticColorRole::Subtle);

    let controls = view::widget(
        Stack::column(10.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((
        view::widget(Stack::row(8.0).with_layout(|l| {
            l.justify_content = JustifySpec::SpaceBetween;
            l.align_items = AlignSpec::Center;
        }))
        .children((
            view::widget(styled_text(
                "弹幕显示与不透明度",
                TypeRole::Meta,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            view::widget(
                secondary_button(
                    if pb.danmaku_enabled {
                        "已开启"
                    } else {
                        "已关闭"
                    },
                    ControlSize::Small,
                )
                .icon(DANMAKU_ICON),
            )
            .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::ToggleDanmaku)),
        )),
        view::widget(Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center)).children(
            (
                domain_filter_pill(
                    "40%",
                    (pb.danmaku_opacity - 0.40).abs() < 0.08,
                    AninekoDomain::Tracking,
                    appearance,
                    colorful,
                    |cx| send_action(cx, AppAction::SetDanmakuOpacity(0.40)),
                ),
                domain_filter_pill(
                    "70%",
                    (pb.danmaku_opacity - 0.70).abs() < 0.08,
                    AninekoDomain::Tracking,
                    appearance,
                    colorful,
                    |cx| send_action(cx, AppAction::SetDanmakuOpacity(0.70)),
                ),
                domain_filter_pill(
                    "85%",
                    (pb.danmaku_opacity - 0.85).abs() < 0.08,
                    AninekoDomain::Tracking,
                    appearance,
                    colorful,
                    |cx| send_action(cx, AppAction::SetDanmakuOpacity(0.85)),
                ),
                domain_filter_pill(
                    "100%",
                    pb.danmaku_opacity >= 0.95,
                    AninekoDomain::Tracking,
                    appearance,
                    colorful,
                    |cx| send_action(cx, AppAction::SetDanmakuOpacity(1.0)),
                ),
            ),
        ),
        hairline_divider(),
        view::widget(styled_text(
            "弹幕关键词屏蔽",
            TypeRole::Meta,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        view::widget(Stack::row(6.0).width(LengthSpec::Fill).with_layout(|l| {
            l.align_items = AlignSpec::Center;
        }))
        .children((
            view::widget(Stack::row(0.0).with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
            }))
            .children((view::widget(kw_input)
                .model(filter_input_sig)
                .on_cx::<TextSubmitted>(move |_, ev, cx| {
                    let kw = ev.value.trim().to_owned();
                    if !kw.is_empty() {
                        filter_input_sig.set(String::new());
                        send_action(cx, AppAction::AddDanmakuFilter(kw));
                    }
                }),)),
            view::widget(secondary_button("添加", ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    let kw = filter_input_sig.get_untracked();
                    if !kw.trim().is_empty() {
                        filter_input_sig.set(String::new());
                        send_action(cx, AppAction::AddDanmakuFilter(kw));
                    }
                },
            ),
        )),
        view::widget(Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center)).with(
            |row| {
                for rule in &app.settings.danmaku_filters {
                    let id = rule.id.clone();
                    let label =
                        format!("{}{}", if rule.enabled { "✓ " } else { "○ " }, rule.pattern);
                    row.add(domain_filter_pill(
                        label,
                        rule.enabled,
                        AninekoDomain::Tracking,
                        appearance,
                        colorful,
                        move |cx| send_action(cx, AppAction::ToggleDanmakuFilter(id.clone())),
                    ));
                }
            },
        ),
        hairline_divider(),
        view::widget(styled_text(
            format!("实时弹幕池 ({} 条)", app.catalog.danmaku.len()),
            TypeRole::Meta,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
    ));

    let pool = view::widget(
        Stack::column(4.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for d in &app.catalog.danmaku {
            let row = view::widget(subtle_capsule_row(8.0, 10.0, 6.0)).children((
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
    });

    view::widget(
        Stack::column(8.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((controls, pool))
    .into_any()
}
