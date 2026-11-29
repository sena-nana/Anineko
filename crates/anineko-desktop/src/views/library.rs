//! View 4: 本地库 (Local Library — Cached Anime & User-Added Local Folders).
//!
//! Styled with Anineko's native Clear Azure Blue Capsule identity:
//! - Top bar: Left full-pill filter tabs (`全部 (N)` | `已缓存 (N)` | `本地添加 (N)`),
//!   Right primary `+ 添加本地目录` pill, subtle `重新扫描` pill, and `海报网格 | 文件列表` toggle.
//! - Source directories strip: shows `默认缓存库 · 自动同步` pill plus each user-added folder
//!   pill with a compact `×` remove action (index-only removal; never deletes disk files).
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
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ContentFit, ControlSize, IconButton, IconGlyph, JustifySpec,
    LengthSpec, NodeStyle, OverflowSpec, PointerEventsSpec, PositionSpec, RadiusTier, ScrollAxes,
    ScrollView, SemanticColorRole, Stack, Thumbnail, WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, TextWeight, TypeRole};
use nana_ui::{ButtonKind, ThemeAppearance};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar, emerald_pill_badge, full_pill_radii,
    subtle_row, surface_panel,
};
use crate::design::{
    CLOSE_ICON, FOLDER_OPEN_ICON, LAYOUT_GRID_ICON, LIST_ICON, PLAY_ICON, PLUS_ICON, REFRESH_ICON,
    VIDEO_ICON, meta_text, muted_text, on_media_text, primary_button, quiet_badge,
    secondary_button, styled_text,
};
use crate::shell::resolve_theme;
use crate::textures::poster_slot;
use crate::theme::paint_rgba;
use crate::views::{poster_rows, send_action};

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let is_dark = resolve_theme(app.settings.theme) == ThemeAppearance::Dark;
    let top_bar = build_top_bar(app);
    let sources_strip = build_sources_strip(app, is_dark);

    let groups = app.filtered_local_library_groups();
    let files = app.filtered_local_media_items();

    let content: view::AnyView = if groups.is_empty() {
        build_empty_state(app)
    } else {
        match app.library_view_mode {
            LocalLibraryViewMode::PosterGrid => {
                let tiles = groups
                    .iter()
                    .map(|group| local_poster_tile(group, is_dark))
                    .collect();
                poster_rows(tiles, 5, 18.0, 22.0)
            }
            LocalLibraryViewMode::FileList => build_file_list(&files),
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
    .children((
        top_bar,
        sources_strip,
        view::widget(scroll).children((body,)),
    ))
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
    add_btn.style.radius = Some(RadiusTier::Full);
    {
        let l = Arc::make_mut(&mut add_btn.style.layout);
        l.height = Some(LengthSpec::Px(34.0));
        l.min_height = Some(LengthSpec::Px(34.0));
        l.padding_left = Some(LengthSpec::Px(13.0));
        l.padding_right = Some(LengthSpec::Px(14.0));
        l.flex_shrink = Some(0.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
    }

    let mut rescan_btn = secondary_button("重新扫描", ControlSize::Small).icon(REFRESH_ICON);
    rescan_btn.style.radius = Some(RadiusTier::Full);
    {
        let l = Arc::make_mut(&mut rescan_btn.style.layout);
        l.height = Some(LengthSpec::Px(34.0));
        l.min_height = Some(LengthSpec::Px(34.0));
        l.padding_left = Some(LengthSpec::Px(12.0));
        l.padding_right = Some(LengthSpec::Px(13.0));
        l.flex_shrink = Some(0.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
    }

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

    let right_controls = view::widget(Stack::row(8.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        view::widget(add_btn).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AppAction::OpenAddLibraryDialog);
        }),
        view::widget(rescan_btn).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AppAction::RescanLocalLibrary);
        }),
        mode_capsule,
    ));

    view::widget(Stack::row(12.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
        l.padding_left = Some(LengthSpec::Px(24.0));
        l.padding_right = Some(LengthSpec::Px(24.0));
        l.padding_top = Some(LengthSpec::Px(16.0));
        l.padding_bottom = Some(LengthSpec::Px(10.0));
        l.flex_shrink = Some(0.0);
    }))
    .children((filter_tabs, right_controls))
    .into_any()
}

fn build_sources_strip(app: &AninekoApp, is_dark: bool) -> view::AnyView {
    let default_pill_icon = view::widget(IconGlyph::new(FOLDER_OPEN_ICON).size(14.0).style(
        NodeStyle {
            foreground: Some(SemanticColorRole::AccentOnSoft),
            ..NodeStyle::default()
        },
    ));
    let mut default_label = meta_text("默认缓存库 · 自动同步", SemanticColorRole::AccentOnSoft);
    Arc::make_mut(&mut default_label.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    let default_pill = view::widget(
        Stack::row(6.0)
            .radius(RadiusTier::Full)
            .surface(SemanticColorRole::Selected)
            .with_layout(|l| {
                l.height = Some(LengthSpec::Px(28.0));
                l.padding_left = Some(LengthSpec::Px(11.0));
                l.padding_right = Some(LengthSpec::Px(12.0));
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((default_pill_icon, view::widget(default_label)));

    let pills_row =
        view::widget(Stack::row(8.0).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_grow = Some(1.0);
            l.min_width = Some(LengthSpec::Px(0.0));
            l.overflow_x = OverflowSpec::Hidden;
        }))
        .with(|row| {
            row.add(default_pill);
            for dir in &app.settings.user_library_dirs {
                let dir_for_remove = dir.clone();
                let display = compact_display_path(dir, 30);

                let icon = view::widget(IconGlyph::new(FOLDER_OPEN_ICON).size(14.0).style(
                    NodeStyle {
                        foreground: Some(SemanticColorRole::Success),
                        ..NodeStyle::default()
                    },
                ));
                let mut text = styled_text(
                    display,
                    TypeRole::Meta,
                    TextWeight::Medium,
                    Some(SemanticColorRole::Text),
                    Some(1),
                );
                Arc::make_mut(&mut text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

                let mut remove_btn = IconButton::new(CLOSE_ICON, "移除本地目录")
                    .kind(ButtonKind::Ghost)
                    .size(ControlSize::Small)
                    .with_tooltip("仅从本地库索引移除（不删除磁盘文件）");
                remove_btn.icon_size = Some(12.0);
                remove_btn.style.radius = Some(RadiusTier::Full);
                remove_btn.style.foreground = Some(SemanticColorRole::Muted);
                {
                    let l = Arc::make_mut(&mut remove_btn.style.layout);
                    l.width = Some(LengthSpec::Px(20.0));
                    l.min_width = Some(LengthSpec::Px(20.0));
                    l.height = Some(LengthSpec::Px(20.0));
                    l.min_height = Some(LengthSpec::Px(20.0));
                    l.paint.border_radii = Some(full_pill_radii());
                }

                let pill_bg = if is_dark {
                    paint_rgba([0.06, 0.72, 0.50, 0.14])
                } else {
                    paint_rgba([0.06, 0.72, 0.50, 0.12])
                };

                let dir_pill = view::widget(
                    Stack::row(6.0)
                        .radius(RadiusTier::Full)
                        .border(SemanticColorRole::BorderSoft, 1.0)
                        .with_layout(move |l| {
                            l.height = Some(LengthSpec::Px(28.0));
                            l.padding_left = Some(LengthSpec::Px(10.0));
                            l.padding_right = Some(LengthSpec::Px(5.0));
                            l.align_items = AlignSpec::Center;
                            l.flex_shrink = Some(0.0);
                            l.paint_colors.background = Some(pill_bg);
                        }),
                )
                .children((
                    icon,
                    view::widget(text),
                    view::widget(remove_btn).on_cx::<Activate>(move |_, _, cx| {
                        send_action(cx, AppAction::RemoveUserLibraryPath(dir_for_remove.clone()));
                    }),
                ));
                row.add(dir_pill);
            }
        });

    let group_cnt = app.local_library_group_count(app.library_filter);
    let file_cnt = app.local_media_items_for_filter(app.library_filter).len();
    let total_bytes = app.local_library_total_bytes(app.library_filter);
    let mut summary = muted_text(format!(
        "共 {group_cnt} 部番剧 · {file_cnt} 个文件 · {}",
        format_bytes(total_bytes)
    ));
    Arc::make_mut(&mut summary.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    view::widget(Stack::row(12.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
        l.padding_left = Some(LengthSpec::Px(24.0));
        l.padding_right = Some(LengthSpec::Px(24.0));
        l.padding_bottom = Some(LengthSpec::Px(12.0));
        l.flex_shrink = Some(0.0);
    }))
    .children((pills_row, view::widget(summary)))
    .into_any()
}

fn local_poster_tile(group: &LocalLibraryGroup, is_dark: bool) -> view::AnyView {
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
        let bg_rgba = if is_dark {
            paint_rgba([0.13, 0.17, 0.24, 1.0])
        } else {
            paint_rgba([0.89, 0.93, 0.98, 1.0])
        };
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
            Stack::column(10.0)
                .width(LengthSpec::Fill)
                .height(LengthSpec::Fill)
                .with_layout(move |l| {
                    l.align_items = AlignSpec::Center;
                    l.justify_content = JustifySpec::Center;
                    l.padding_left = Some(LengthSpec::Px(16.0));
                    l.padding_right = Some(LengthSpec::Px(16.0));
                    l.paint_colors.background = Some(bg_rgba);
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

    // Top-right origin badge: soft azure for 已缓存, soft emerald for 本地添加
    let origin_badge = match group.origin {
        LocalLibraryOrigin::Cached => {
            let mut label = styled_text(
                "已缓存",
                TypeRole::Meta,
                TextWeight::Bold,
                Some(SemanticColorRole::AccentOnSoft),
                Some(1),
            );
            Arc::make_mut(&mut label.style.layout).white_space = WhiteSpaceSpec::Nowrap;
            view::widget(
                Stack::row(0.0)
                    .radius(RadiusTier::Full)
                    .surface(SemanticColorRole::Selected)
                    .with_layout(|l| {
                        l.position = PositionSpec::Absolute;
                        l.offset_top = Some(LengthSpec::Px(8.0));
                        l.offset_right = Some(LengthSpec::Px(8.0));
                        l.padding_left = Some(LengthSpec::Px(9.0));
                        l.padding_right = Some(LengthSpec::Px(9.0));
                        l.padding_top = Some(LengthSpec::Px(2.0));
                        l.padding_bottom = Some(LengthSpec::Px(2.0));
                        l.pointer_events = Some(PointerEventsSpec::None);
                    }),
            )
            .children((view::widget(label),))
        }
        LocalLibraryOrigin::UserAdded => {
            let bg = if is_dark {
                paint_rgba([0.07, 0.24, 0.19, 0.94])
            } else {
                paint_rgba([0.82, 0.98, 0.90, 0.96])
            };
            let fg = if is_dark {
                paint_rgba([0.43, 0.91, 0.72, 1.0])
            } else {
                paint_rgba([0.02, 0.37, 0.27, 1.0])
            };
            let mut label =
                styled_text("本地添加", TypeRole::Meta, TextWeight::Bold, None, Some(1));
            {
                let l = Arc::make_mut(&mut label.style.layout);
                l.white_space = WhiteSpaceSpec::Nowrap;
                l.paint_colors.color = Some(fg);
            }
            view::widget(
                Stack::row(0.0)
                    .radius(RadiusTier::Full)
                    .with_layout(move |l| {
                        l.position = PositionSpec::Absolute;
                        l.offset_top = Some(LengthSpec::Px(8.0));
                        l.offset_right = Some(LengthSpec::Px(8.0));
                        l.padding_left = Some(LengthSpec::Px(9.0));
                        l.padding_right = Some(LengthSpec::Px(9.0));
                        l.padding_top = Some(LengthSpec::Px(2.0));
                        l.padding_bottom = Some(LengthSpec::Px(2.0));
                        l.pointer_events = Some(PointerEventsSpec::None);
                        l.paint_colors.background = Some(bg);
                    }),
            )
            .children((view::widget(label),))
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
    let bottom_pill = view::widget(Stack::row(0.0).radius(RadiusTier::Full).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_bottom = Some(LengthSpec::Px(8.0));
        l.offset_left = Some(LengthSpec::Px(8.0));
        l.padding_left = Some(LengthSpec::Px(9.0));
        l.padding_right = Some(LengthSpec::Px(9.0));
        l.padding_top = Some(LengthSpec::Px(2.0));
        l.padding_bottom = Some(LengthSpec::Px(2.0));
        l.pointer_events = Some(PointerEventsSpec::None);
        l.paint_colors.background = Some(paint_rgba([0.07, 0.09, 0.13, 0.84]));
    }))
    .children((view::widget(bottom_text),));

    let mut poster_hit = Button::new("")
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small);
    {
        let l = Arc::make_mut(&mut poster_hit.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
        poster_hit.style.control_padding_x = None;
        poster_hit.style.radius = Some(RadiusTier::Lg);
    }

    let play_title_art = play_title.clone();
    let play_path_art = play_path.clone();

    let art_box = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(308.0))
            .radius(RadiusTier::Lg)
            .elevation(ElevationRole::Surface)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((
        art_layer,
        origin_badge,
        bottom_pill,
        view::widget(poster_hit).on_cx::<Activate>(move |_, _, cx| {
            send_action(
                cx,
                AppAction::PlayLocalFile {
                    subject_id: play_subject_id,
                    title: play_title_art.clone(),
                    episode_number: play_ep_num,
                    path: play_path_art.clone(),
                },
            );
        }),
    ));

    let mut title_hit = Button::new("")
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small);
    {
        let l = Arc::make_mut(&mut title_hit.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
        title_hit.style.control_padding_x = None;
    }

    let sub_line = format!("{} · 点击本地播放", group.origin.label_zh());
    let meta_block = view::widget(Stack::column(2.0).width(LengthSpec::Fill).with_layout(|l| {
        l.position = PositionSpec::Relative;
        l.align_items = AlignSpec::Stretch;
        l.min_width = Some(LengthSpec::Px(0.0));
        l.padding_left = Some(LengthSpec::Px(2.0));
        l.padding_right = Some(LengthSpec::Px(2.0));
        l.padding_top = Some(LengthSpec::Px(2.0));
    }))
    .children((
        view::widget(styled_text(
            &group.title,
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        view::widget(muted_text(sub_line)),
        view::widget(title_hit).on_cx::<Activate>(move |_, _, cx| {
            send_action(
                cx,
                AppAction::PlayLocalFile {
                    subject_id: play_subject_id,
                    title: play_title.clone(),
                    episode_number: play_ep_num,
                    path: play_path.clone(),
                },
            );
        }),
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

fn build_file_list(files: &[&LocalMediaItem]) -> view::AnyView {
    view::widget(surface_panel(6.0).with_layout(|l| {
        l.padding_left = Some(LengthSpec::Px(12.0));
        l.padding_right = Some(LengthSpec::Px(12.0));
        l.padding_top = Some(LengthSpec::Px(12.0));
        l.padding_bottom = Some(LengthSpec::Px(12.0));
    }))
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

            let tags_row = view::widget(Stack::row(6.0).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }))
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

            let mut size_text = meta_text(format_bytes(item.size_bytes), SemanticColorRole::Muted);
            Arc::make_mut(&mut size_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

            let mut path_text = muted_text(compact_display_path(&item.path, 38));
            Arc::make_mut(&mut path_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

            let left_block = view::widget(Stack::row(10.0).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
            }))
            .children((origin_pill, view::widget(title_text), ep_tag, tags_row));

            let right_block = view::widget(Stack::row(12.0).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }))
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

            let row =
                view::widget(subtle_row(14.0, 14.0, 10.0)).children((left_block, right_block));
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

    let buttons = view::widget(Stack::row(10.0).with_layout(|l| {
        l.align_items = AlignSpec::Center;
    }))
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

    view::widget(surface_panel(12.0).with_layout(|l| {
        l.padding_top = Some(LengthSpec::Px(56.0));
        l.padding_bottom = Some(LengthSpec::Px(56.0));
        l.padding_left = Some(LengthSpec::Px(24.0));
        l.padding_right = Some(LengthSpec::Px(24.0));
        l.align_items = AlignSpec::Center;
    }))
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
                }),
        )
        .children((view::widget(
            IconGlyph::new(FOLDER_OPEN_ICON)
                .size(24.0)
                .style(NodeStyle {
                    foreground: Some(SemanticColorRole::AccentOnSoft),
                    ..NodeStyle::default()
                }),
        ),)),
        view::widget(styled_text(
            heading,
            TypeRole::Section,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        view::widget(muted_text(subtitle)),
        buttons,
    ))
    .into_any()
}
