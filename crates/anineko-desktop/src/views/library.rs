//! View 4: 本地库 (Local Library — Cached Anime & User-Added Local Folders).
//!
//! Styled with Anineko's native Clear Azure Blue Capsule identity:
//! - Top bar: Left full-pill filter tabs (`全部 (N)` | `已缓存 (N)` | `本地添加 (N)`),
//!   Right primary `+ 添加本地目录` pill, subtle `重新扫描` pill, and `海报网格 | 文件列表` toggle.
//! - Optional user directories strip: rendered only when the user has added custom local
//!   folders, showing each removable folder pill with a compact `×` action (index-only
//!   removal; never deletes disk files).
//! - Poster Grid mode (default): airy 5-column 2:3 posters reusing real Bangumi covers when
//!   `subject_id` matches, with top-right origin pill (`已缓存` soft azure / `本地添加` soft emerald),
//!   bottom-left episode & size pill (`N 话 · 1.25 GiB`), and 2 clean caption lines below.
//! - File List mode: compact single-line rows with origin badge, parsed title/episode,
//!   resolution/codec tags, file size, compact path, and `▷ 播放` button.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, LocalLibraryFilter, LocalLibraryGroup, LocalLibraryOrigin,
    LocalLibraryViewMode, LocalMediaItem, compact_display_path, format_bytes, format_ep,
};
use nana_ui::runtime::view::{self, IntoView, empty_state};
use nana_ui::runtime::{
    Activate, AlignSpec, Chip, ChipDismissed, ContentFit, ControlSize, FlexWrap, IconGlyph,
    JustifySpec, LengthSpec, NodeStyle, PointerEventsSpec, PositionSpec, RadiusTier, ScrollAxes,
    ScrollView, SemanticColorRole, Stack, Thumbnail, WhiteSpaceSpec,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar, emerald_pill_badge, subtle_row,
    surface_card,
};
use crate::design::{
    FOLDER_OPEN_ICON, HAIRLINE, LAYOUT_GRID_ICON, LIST_ICON, PLAY_ICON, PLUS_ICON, REFRESH_ICON,
    VIDEO_ICON, apply_badge_dark_scrim_style, apply_media_emerald_badge_style,
    apply_media_scrim_style, meta_text, muted_text, on_media_text, primary_button, quiet_badge,
    secondary_button, styled_text,
};
use crate::textures::poster_slot;
use crate::views::{
    POSTER_GAP_X, POSTER_GAP_Y, POSTER_GRID_COLS, poster_art_frame, poster_hit_button, poster_rows,
    poster_title_hit_button, send_action,
};

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let top_bar = build_top_bar(app);
    let user_dirs_strip = build_user_dirs_strip(app);
    let kpi_strip = build_kpi_strip(app);

    let groups = app.filtered_local_library_groups();
    let files = app.filtered_local_media_items();

    let content: view::AnyView = if groups.is_empty() {
        build_empty_state(app)
    } else {
        match app.library_view_mode {
            LocalLibraryViewMode::PosterGrid => {
                let tiles = groups.iter().map(local_poster_tile).collect();
                poster_rows(tiles, POSTER_GRID_COLS, POSTER_GAP_X, POSTER_GAP_Y)
            }
            LocalLibraryViewMode::FileList => build_file_list(&files),
        }
    };

    let body = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Lg)
            .padding_step(SpacingStep::Page, SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_bottom = Some(LengthSpec::Px(28.0));
            }),
    )
    .children((kpi_strip, content));

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("本地库列表");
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
    .with(|root| {
        root.add(top_bar);
        if let Some(strip) = user_dirs_strip {
            root.add(strip);
        }
        root.add(view::widget(scroll).children((body,)));
    })
    .into_any()
}

fn build_top_bar(app: &AninekoApp) -> view::AnyView {
    let filter_tabs = capsule_tab_bar(
        LocalLibraryFilter::all()
            .into_iter()
            .map(|filter| {
                let count = app.local_library_group_count(filter);
                CapsuleTabItem {
                    label: format!("{} ({count})", filter.label_zh()),
                    icon: None,
                    active: app.library_filter == filter,
                    on_select: Box::new(move |cx| {
                        send_action(cx, AppAction::SetLibraryFilter(filter));
                    }),
                }
            })
            .collect(),
    );

    let mut add_btn = primary_button("添加本地目录", ControlSize::Small).icon(PLUS_ICON);
    Arc::make_mut(&mut add_btn.style.layout).flex_shrink = Some(0.0);

    let mut rescan_btn = secondary_button("重新扫描", ControlSize::Small).icon(REFRESH_ICON);
    Arc::make_mut(&mut rescan_btn.style.layout).flex_shrink = Some(0.0);

    let mode_capsule = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: "海报网格".into(),
            icon: Some(LAYOUT_GRID_ICON),
            active: app.library_view_mode == LocalLibraryViewMode::PosterGrid,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    AppAction::SetLibraryViewMode(LocalLibraryViewMode::PosterGrid),
                );
            }),
        },
        CapsuleTabItem {
            label: "文件列表".into(),
            icon: Some(LIST_ICON),
            active: app.library_view_mode == LocalLibraryViewMode::FileList,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    AppAction::SetLibraryViewMode(LocalLibraryViewMode::FileList),
                );
            }),
        },
    ]);

    let right_controls = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingRole::Cluster)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        view::widget(add_btn).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AppAction::OpenAddLibraryDialog);
        }),
        view::widget(rescan_btn).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AppAction::RescanLocalLibrary);
        }),
        mode_capsule,
    ));

    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .padding_step(SpacingStep::Page, SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((filter_tabs, right_controls))
    .into_any()
}

fn build_user_dirs_strip(app: &AninekoApp) -> Option<view::AnyView> {
    if app.settings.user_library_dirs.is_empty() {
        return None;
    }

    let strip = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .padding_step(SpacingStep::Page, SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.flex_shrink = Some(0.0);
            }),
    )
    .with(|row| {
        for dir in &app.settings.user_library_dirs {
            let dir_for_remove = dir.clone();
            let display = compact_display_path(dir, 30);
            row.add(
                view::widget(
                    Chip::new(display)
                        .dismissible(true)
                        .close_label("移除本地目录")
                        .size(ControlSize::Small),
                )
                .on_cx::<ChipDismissed>(move |_, _, cx| {
                    send_action(cx, AppAction::RemoveUserLibraryPath(dir_for_remove.clone()));
                }),
            );
        }
    })
    .into_any();

    Some(strip)
}

fn build_kpi_strip(app: &AninekoApp) -> view::AnyView {
    let kpi = app.library_kpi_summary();
    let metrics = [
        ("总占用空间", format_bytes(kpi.total_bytes)),
        ("视频文件", format!("{} 个", kpi.file_count)),
        ("监听目录", format!("{} 个", kpi.watched_dirs_count)),
    ];

    let strip = Stack::row(0.0)
        .gap_step(SpacingStep::Lg)
        .padding_step(SpacingStep::Md, SpacingStep::Sm)
        .width(LengthSpec::Fill)
        .surface(SemanticColorRole::Surface)
        .border(SemanticColorRole::BorderSoft, HAIRLINE)
        .radius(RadiusTier::Md)
        .with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_wrap = FlexWrap::Wrap;
            l.min_width = Some(LengthSpec::Px(0.0));
            l.flex_shrink = Some(0.0);
        });

    view::widget(strip)
        .with(|row| {
            for (idx, (label, value)) in metrics.iter().enumerate() {
                if idx > 0 {
                    row.add(view::widget(muted_text("·")));
                }
                row.add(
                    view::widget(
                        Stack::row(0.0)
                            .gap_step(SpacingStep::Xs)
                            .with_layout(|l| l.align_items = AlignSpec::Center),
                    )
                    .children((
                        view::widget(muted_text(*label)),
                        view::widget(styled_text(
                            value.clone(),
                            TypeRole::Body,
                            TextWeight::Bold,
                            None,
                            Some(1),
                        )),
                    )),
                );
            }
        })
        .into_any()
}

fn local_poster_tile(group: &LocalLibraryGroup) -> view::AnyView {
    let first_ep = group.episodes.first();
    let play_subject_id = group.subject_id;
    let play_title = group.title.clone();
    let play_ep_num = first_ep.map_or(1.0, |e| e.episode_number);
    let play_path = first_ep
        .map(|e| e.path.clone())
        .unwrap_or_else(|| group.directory.clone());

    let art_layer: view::AnyView = if let Some(sid) = group.subject_id {
        let mut thumb = Thumbnail::new(poster_slot(sid))
            .fit(ContentFit::Cover)
            .label(group.title.as_str());
        {
            let layout = Arc::make_mut(&mut thumb.style.layout);
            layout.width = Some(LengthSpec::Fill);
            layout.height = Some(LengthSpec::Fill);
            layout.min_width = Some(LengthSpec::Px(0.0));
            layout.min_height = Some(LengthSpec::Px(0.0));
            thumb.style.radius = Some(RadiusTier::Lg);
        }
        view::widget(thumb).into_any()
    } else {
        // Stylized 2:3 fallback poster for unmatched user-added local anime
        let mut fallback_title = styled_text(
            &group.title,
            TypeRole::Section,
            TextWeight::Semibold,
            None,
            Some(3),
        );
        Arc::make_mut(&mut fallback_title.style.layout).min_width = Some(LengthSpec::Px(0.0));

        let mut dir_hint = muted_text(compact_display_path(&group.directory, 22));
        Arc::make_mut(&mut dir_hint.style.layout).min_width = Some(LengthSpec::Px(0.0));

        view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Md)
                .padding_step(SpacingStep::Lg, SpacingStep::Lg)
                .width(LengthSpec::Fill)
                .height(LengthSpec::Fill)
                .surface(SemanticColorRole::Surface)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.justify_content = JustifySpec::Center;
                }),
        )
        .children((
            view::widget(
                Stack::row(0.0)
                    .width(LengthSpec::Px(48.0))
                    .height(LengthSpec::Px(48.0))
                    .radius(RadiusTier::Full)
                    .surface(SemanticColorRole::Selected)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                        l.justify_content = JustifySpec::Center;
                        l.flex_shrink = Some(0.0);
                    }),
            )
            .children((view::widget(IconGlyph::new(VIDEO_ICON).size(24.0).style(
                NodeStyle {
                    foreground: Some(SemanticColorRole::AccentOnSoft),
                    ..NodeStyle::default()
                },
            )),)),
            view::widget(fallback_title),
            view::widget(dir_hint),
        ))
        .into_any()
    };

    // Top-right origin badge: understated dark scrim for 已缓存, dark emerald scrim for 本地添加
    let origin_badge = match group.origin {
        LocalLibraryOrigin::Cached => {
            let mut label = on_media_text("已缓存", TypeRole::Meta, TextWeight::Semibold, Some(1));
            Arc::make_mut(&mut label.style.layout).white_space = WhiteSpaceSpec::Nowrap;
            view::widget(
                Stack::row(0.0)
                    .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
                    .radius(RadiusTier::Full)
                    .with_layout(|l| {
                        l.position = PositionSpec::Absolute;
                        l.offset_top = Some(LengthSpec::Px(8.0));
                        l.offset_right = Some(LengthSpec::Px(8.0));
                        l.pointer_events = Some(PointerEventsSpec::None);
                        apply_badge_dark_scrim_style(l);
                    }),
            )
            .children((view::widget(label),))
        }
        LocalLibraryOrigin::UserAdded => {
            let mut label = on_media_text("本地添加", TypeRole::Meta, TextWeight::Bold, Some(1));
            Arc::make_mut(&mut label.style.layout).white_space = WhiteSpaceSpec::Nowrap;
            let badge = Stack::row(0.0)
                .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
                .radius(RadiusTier::Full)
                .with_layout(|l| {
                    l.position = PositionSpec::Absolute;
                    l.offset_top = Some(LengthSpec::Px(8.0));
                    l.offset_right = Some(LengthSpec::Px(8.0));
                    l.pointer_events = Some(PointerEventsSpec::None);
                    apply_media_emerald_badge_style(l);
                });
            view::widget(badge).children((view::widget(label),))
        }
    };

    // Bottom-left episode count & total size pill (`N 话 · 1.25 GiB`)
    let mut bottom_text = on_media_text(
        format!(
            "{} 话 · {}",
            group.episode_count,
            format_bytes(group.total_size_bytes)
        ),
        TypeRole::Meta,
        TextWeight::Bold,
        Some(1),
    );
    Arc::make_mut(&mut bottom_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;
    let bottom_stack = Stack::row(0.0)
        .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
        .radius(RadiusTier::Full)
        .with_layout(|l| {
            l.position = PositionSpec::Absolute;
            l.offset_bottom = Some(LengthSpec::Px(8.0));
            l.offset_left = Some(LengthSpec::Px(8.0));
            l.pointer_events = Some(PointerEventsSpec::None);
            apply_media_scrim_style(l, 0.80, 0.16);
        });
    let bottom_pill = view::widget(bottom_stack).children((view::widget(bottom_text),));

    let poster_hit = poster_hit_button(format!("打开 {}", group.title));

    let play_title_art = play_title.clone();
    let play_path_art = play_path.clone();

    let art_box = poster_art_frame(|box_el| {
        box_el.add(art_layer);
        box_el.add(origin_badge);
        box_el.add(bottom_pill);
        box_el.add(view::widget(poster_hit).on_cx::<Activate>(move |_, _, cx| {
            if let Some(sid) = play_subject_id {
                send_action(cx, AppAction::OpenAnimeDetail(sid));
            } else {
                send_action(
                    cx,
                    AppAction::PlayLocalFile {
                        subject_id: None,
                        title: play_title_art.clone(),
                        episode_number: play_ep_num,
                        path: play_path_art.clone(),
                    },
                );
            }
        }));
    });

    let title_hit = poster_title_hit_button(format!("打开 {}", group.title));

    let mut tech_parts = Vec::new();
    if let Some(ep) = first_ep {
        if let Some(res) = ep
            .resolution
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            tech_parts.push(res.to_owned());
        }
        if let Some(codec) = ep.codec.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            tech_parts.push(codec.to_owned());
        }
        if let Some(fg) = ep
            .fansub_group
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            tech_parts.push(fg.to_owned());
        }
    }
    let sub_line = if !tech_parts.is_empty() {
        tech_parts.join(" · ")
    } else {
        compact_display_path(&group.directory, 22)
    };
    let mut title_text = styled_text(
        &group.title,
        TypeRole::Body,
        TextWeight::Semibold,
        None,
        Some(1),
    );
    Arc::make_mut(&mut title_text.style.layout).pointer_events = Some(PointerEventsSpec::None);
    let mut sub_text = muted_text(sub_line);
    Arc::make_mut(&mut sub_text.style.layout).pointer_events = Some(PointerEventsSpec::None);

    let meta_block = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xxs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_left = Some(LengthSpec::Px(2.0));
                l.padding_right = Some(LengthSpec::Px(2.0));
                l.padding_top = Some(LengthSpec::Px(2.0));
            }),
    )
    .children((
        view::widget(title_hit).on_cx::<Activate>(move |_, _, cx| {
            if let Some(sid) = play_subject_id {
                send_action(cx, AppAction::OpenAnimeDetail(sid));
            } else {
                send_action(
                    cx,
                    AppAction::PlayLocalFile {
                        subject_id: None,
                        title: play_title.clone(),
                        episode_number: play_ep_num,
                        path: play_path.clone(),
                    },
                );
            }
        }),
        view::widget(title_text),
        view::widget(sub_text),
    ));

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((art_box, meta_block))
    .into_any()
}

fn build_file_list(files: &[&LocalMediaItem]) -> view::AnyView {
    view::widget(surface_card(SpacingStep::Sm))
        .with(|list| {
            for item in files {
                let sid = item.subject_id;
                let title = item.title.clone();
                let ep_num = item.episode_number;
                let path = item.path.clone();

                let origin_pill = match item.origin {
                    LocalLibraryOrigin::Cached => accent_pill_badge("已缓存", false),
                    LocalLibraryOrigin::UserAdded => emerald_pill_badge("本地添加"),
                };

                let ep_tag = quiet_badge(
                    format!("第 {} 话", format_ep(item.episode_number)),
                    SemanticColorRole::Surface,
                    SemanticColorRole::Text,
                );

                let tags_row = view::widget(
                    Stack::row(0.0)
                        .gap_step(SpacingStep::Xs)
                        .with_layout(|l| {
                            l.align_items = AlignSpec::Center;
                            l.flex_shrink = Some(0.0);
                        }),
                )
                .with(|tags| {
                    if let Some(res) = &item.resolution {
                        tags.add(quiet_badge(
                            res,
                            SemanticColorRole::Surface,
                            SemanticColorRole::Muted,
                        ));
                    }
                    if let Some(codec) = &item.codec {
                        tags.add(quiet_badge(
                            codec,
                            SemanticColorRole::Surface,
                            SemanticColorRole::Muted,
                        ));
                    }
                    if let Some(group) = &item.fansub_group {
                        tags.add(quiet_badge(
                            group,
                            SemanticColorRole::Surface,
                            SemanticColorRole::Muted,
                        ));
                    }
                });

                let mut title_text = styled_text(
                    &item.title,
                    TypeRole::Body,
                    TextWeight::Semibold,
                    None,
                    Some(1),
                );
                Arc::make_mut(&mut title_text.style.layout).flex_shrink = Some(1.0);

                let mut size_text =
                    meta_text(format_bytes(item.size_bytes), SemanticColorRole::Muted);
                Arc::make_mut(&mut size_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

                let mut path_text = muted_text(compact_display_path(&item.path, 38));
                Arc::make_mut(&mut path_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

                let left_block = view::widget(
                    Stack::row(0.0)
                        .gap_step(SpacingStep::Md)
                        .with_layout(|l| {
                            l.align_items = AlignSpec::Center;
                            l.flex_grow = Some(1.0);
                            l.min_width = Some(LengthSpec::Px(0.0));
                        }),
                )
                .children((origin_pill, view::widget(title_text), ep_tag, tags_row));

                let right_block = view::widget(
                    Stack::row(0.0)
                        .gap_step(SpacingStep::Md)
                        .with_layout(|l| {
                            l.align_items = AlignSpec::Center;
                            l.flex_shrink = Some(0.0);
                        }),
                )
                .children((
                    view::widget(size_text),
                    view::widget(path_text),
                    view::widget(primary_button("播放", ControlSize::Small).icon(PLAY_ICON))
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(
                                cx,
                                AppAction::PlayLocalFile {
                                    subject_id: sid,
                                    title: title.clone(),
                                    episode_number: ep_num,
                                    path: path.clone(),
                                },
                            );
                        }),
                ));

                let row = view::widget(subtle_row(SpacingStep::Lg, SpacingStep::Md, SpacingStep::Sm))
                    .children((left_block, right_block));
                list.add(row);
            }
        })
        .into_any()
}

fn build_empty_state(app: &AninekoApp) -> view::AnyView {
    let heading = match app.library_filter {
        LocalLibraryFilter::UserAdded => "还没有添加本地番剧目录",
        LocalLibraryFilter::Cached => "暂无已缓存的番剧文件",
        LocalLibraryFilter::All => "本地库中暂无视频文件",
    };
    let subtitle = match app.library_filter {
        LocalLibraryFilter::UserAdded => {
            "点击「添加本地目录」导入电脑里现有的 .mkv / .mp4 动画文件夹，Anineko 仅建立只读索引"
        }
        LocalLibraryFilter::Cached => "在「找番」或「缓存」中下载番剧后会自动同步显示在这里",
        LocalLibraryFilter::All => "你可以缓存番剧或直接添加本地动画文件夹",
    };

    let buttons = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingRole::Buttons)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
            }),
    )
    .with(|row| {
        row.add(
            view::widget(primary_button("添加本地目录", ControlSize::Small).icon(PLUS_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AppAction::OpenAddLibraryDialog);
                }),
        );
        if app.library_filter != LocalLibraryFilter::All {
            row.add(
                view::widget(secondary_button("查看全部", ControlSize::Small)).on_cx::<Activate>(
                    |_, _, cx| {
                        send_action(cx, AppAction::SetLibraryFilter(LocalLibraryFilter::All));
                    },
                ),
            );
        }
    });

    empty_state(heading)
        .message(subtitle)
        .icon(FOLDER_OPEN_ICON)
        .action(buttons)
        .into_any()
}
