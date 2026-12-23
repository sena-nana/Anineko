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

use std::collections::HashSet;
use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, DownloadAction, LibraryAction, LocalLibraryFilter, LocalLibraryGroup,
    LocalLibraryOrigin, LocalLibrarySort, LocalLibraryViewMode, LocalMediaItem, ShellAction,
    compact_display_path, format_bytes, format_ep, local_group_binding_key,
};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, empty_state, progress, signal};
use nana_ui::runtime::{
    ActionMenu, ActionMenuItem, Activate, AlignSpec, Chip, ChipDismissed, ContentFit, ControlSize,
    FlexWrap, IconButton, IconGlyph, JustifySpec, LengthSpec, NodeStyle, PointerEventsSpec,
    PopoverPlacement, PositionSpec, RadiusTier, ScrollAxes, ScrollView, SemanticColorRole, Stack,
    TextChanged, TextInput, Thumbnail, WhiteSpaceSpec,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, TypeRole};

use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar, emerald_pill_badge, library_hub_tabs,
    subtle_row, surface_card, warning_pill_badge,
};
use crate::design::{
    DOTS_ICON, FOLDER_OPEN_ICON, LAYOUT_GRID_ICON, LINK_ICON, LIST_ICON, PLAY_ICON, PLUS_ICON,
    REFRESH_ICON, TRASH_ICON, VIDEO_ICON, apply_badge_dark_scrim_style,
    apply_media_emerald_badge_style, ghost_button, meta_text, muted_text, on_media_text,
    page_header, poster_bottom_scrim, primary_button, quiet_badge, secondary_button,
    section_header, styled_text,
};
use crate::textures::poster_slot;
use crate::views::{
    POSTER_GAP_X, POSTER_GAP_Y, UiMsg, page_bottom_padding, poster_art_frame,
    poster_cols_for_width, poster_hit_button, poster_rows, poster_title_hit_button, send_action,
    titlebar_clearance,
};

pub(crate) fn view(app: &AninekoApp, content_width: f32) -> view::AnyView {
    let header_row = build_top_header_row(app);
    let control_row = build_filter_search_row(app);

    let groups = app.filtered_local_library_groups();
    let files = app.filtered_local_media_items();
    let cols = poster_cols_for_width(content_width);
    let archived_section = build_archived_section(app);

    let main_content: view::AnyView = if groups.is_empty() {
        build_empty_state(app)
    } else {
        match app.library.view_mode {
            LocalLibraryViewMode::PosterGrid => {
                let tiles = groups.iter().map(local_poster_tile).collect();
                poster_rows(tiles, cols, POSTER_GAP_X, POSTER_GAP_Y)
            }
            LocalLibraryViewMode::FileList => build_file_list(&files),
        }
    };

    let body = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Lg)
            .padding_step(SpacingStep::Page, SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                page_bottom_padding(l);
            }),
    )
    .with(|col| {
        col.add(main_content);
        if let Some(archived) = archived_section {
            col.add(archived);
        }
    });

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
        root.add(titlebar_clearance());
        // Aligns the shared header with the downloads tab, so it does not jump between tabs.
        root.add(view::widget(
            Stack::row(0.0)
                .height(LengthSpec::Px(10.0))
                .with_layout(|l| l.flex_shrink = Some(0.0)),
        ));
        root.add(header_row);
        root.add(control_row);
        root.add(view::widget(scroll).children((body,)));
    })
    .into_any()
}

fn build_top_header_row(app: &AninekoApp) -> view::AnyView {
    let mut add_btn = primary_button("添加本地目录", ControlSize::Small).icon(PLUS_ICON);
    Arc::make_mut(&mut add_btn.style.layout).flex_shrink = Some(0.0);

    let mut rescan_btn = secondary_button("重新扫描", ControlSize::Small).icon(REFRESH_ICON);
    Arc::make_mut(&mut rescan_btn.style.layout).flex_shrink = Some(0.0);

    let mode_capsule = capsule_tab_bar(vec![
        CapsuleTabItem {
            label: "海报网格".into(),
            icon: Some(LAYOUT_GRID_ICON),
            active: app.library.view_mode == LocalLibraryViewMode::PosterGrid,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    LibraryAction::SetLibraryViewMode(LocalLibraryViewMode::PosterGrid),
                );
            }),
        },
        CapsuleTabItem {
            label: "文件列表".into(),
            icon: Some(LIST_ICON),
            active: app.library.view_mode == LocalLibraryViewMode::FileList,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    LibraryAction::SetLibraryViewMode(LocalLibraryViewMode::FileList),
                );
            }),
        },
    ]);

    let kpi = app.library_kpi_summary();
    let summary_text = format!(
        "{} 部 · {} · {} 目录",
        app.local_library_group_count(LocalLibraryFilter::All),
        format_bytes(kpi.total_bytes),
        kpi.watched_dirs_count
    );
    let kpi_pill = quiet_badge(
        summary_text,
        SemanticColorRole::Surface,
        SemanticColorRole::Muted,
    );

    let right_controls = view::widget(Stack::row(0.0).gap_step(SpacingRole::Cluster).with_layout(
        |l| {
            l.align_items = AlignSpec::Center;
            l.flex_wrap = FlexWrap::Wrap;
            l.flex_shrink = Some(0.0);
        },
    ))
    .children((
        view::widget(add_btn).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, LibraryAction::OpenAddLibraryDialog);
        }),
        view::widget(rescan_btn).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, LibraryAction::RescanLocalLibrary);
        }),
        mode_capsule,
    ));

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .padding_step(SpacingStep::Page, SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.flex_shrink = Some(0.0);
            }),
    )
    .with(|col| {
        col.add(page_header("媒体库", None, library_hub_tabs(app)));
        col.add(
            view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingStep::Md)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                        l.justify_content = JustifySpec::SpaceBetween;
                        l.flex_wrap = FlexWrap::Wrap;
                    }),
            )
            .children((kpi_pill, right_controls)),
        );
    })
    .into_any()
}

fn build_filter_search_row(app: &AninekoApp) -> view::AnyView {
    let filter_tabs = capsule_tab_bar(
        LocalLibraryFilter::all()
            .into_iter()
            .map(|filter| {
                let count = app.local_library_group_count(filter);
                CapsuleTabItem {
                    label: format!("{} ({count})", filter.label_zh()),
                    icon: None,
                    active: app.library.filter == filter,
                    on_select: Box::new(move |cx| {
                        send_action(cx, LibraryAction::SetLibraryFilter(filter));
                    }),
                }
            })
            .collect(),
    );

    let search_sig = signal(app.library.search.clone());
    let mut search_input = TextInput::new("")
        .placeholder("筛选本地番剧、目录或字幕组…")
        .size(ControlSize::Small);
    {
        let l = Arc::make_mut(&mut search_input.style.layout);
        l.width = Some(LengthSpec::Px(210.0));
        l.min_width = Some(LengthSpec::Px(150.0));
        l.flex_shrink = Some(1.0);
    }
    let search_box = view::widget(search_input)
        .model(search_sig)
        .on_cx::<TextChanged>(|_, ev, cx| {
            send_action(
                cx,
                LibraryAction::SetLocalLibrarySearch(ev.value.to_string()),
            );
        });

    let left_cluster = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_wrap = FlexWrap::Wrap;
        l.min_width = Some(LengthSpec::Px(0.0));
        l.flex_grow = Some(1.0);
    }))
    .with(|row| {
        row.add(filter_tabs);
        row.add(search_box);
        for dir in &app.settings.user_library_dirs {
            let dir_for_remove = dir.clone();
            let display = compact_display_path(dir, 26);
            row.add(
                view::widget(
                    Chip::new(display)
                        .dismissible(true)
                        .close_label("移除本地目录")
                        .size(ControlSize::Small),
                )
                .on_cx::<ChipDismissed>(move |_, _, cx| {
                    send_action(
                        cx,
                        DownloadAction::OpenDeleteUserLibraryDirDialog(dir_for_remove.clone()),
                    );
                }),
            );
        }
    });

    let sort_tabs = capsule_tab_bar(
        LocalLibrarySort::all()
            .into_iter()
            .map(|sort| CapsuleTabItem {
                label: sort.label_zh().to_owned(),
                icon: None,
                active: app.library.sort == sort,
                on_select: Box::new(move |cx| {
                    send_action(cx, LibraryAction::SetLocalLibrarySort(sort));
                }),
            })
            .collect(),
    );

    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .padding_step(SpacingStep::Page, SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((left_cluster, sort_tabs))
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
            layout.position = PositionSpec::Absolute;
            layout.offset_left = Some(LengthSpec::Px(0.0));
            layout.offset_top = Some(LengthSpec::Px(0.0));
            layout.width = Some(LengthSpec::Percent(100.0));
            layout.height = Some(LengthSpec::Percent(100.0));
            layout.pointer_events = Some(PointerEventsSpec::None);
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
                .surface(SemanticColorRole::Surface)
                .with_layout(|l| {
                    l.position = PositionSpec::Absolute;
                    l.offset_left = Some(LengthSpec::Px(0.0));
                    l.offset_top = Some(LengthSpec::Px(0.0));
                    l.width = Some(LengthSpec::Percent(100.0));
                    l.height = Some(LengthSpec::Percent(100.0));
                    l.pointer_events = Some(PointerEventsSpec::None);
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

    let meta_str = format!(
        "{} 话 · {}",
        group.episode_count,
        format_bytes(group.total_size_bytes)
    );
    let mut bottom_text = if group.subject_id.is_some() {
        on_media_text(meta_str, TypeRole::Meta, TextWeight::Bold, Some(1))
    } else {
        styled_text(
            meta_str,
            TypeRole::Meta,
            TextWeight::Medium,
            Some(SemanticColorRole::Muted),
            Some(1),
        )
    };
    Arc::make_mut(&mut bottom_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;
    let bottom_label = view::widget(Stack::row(0.0).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_bottom = Some(LengthSpec::Px(8.0));
        l.offset_left = Some(LengthSpec::Px(10.0));
        l.pointer_events = Some(PointerEventsSpec::None);
    }))
    .children((view::widget(bottom_text),));

    let poster_hit = poster_hit_button(format!("查看 {} 剧集", group.title));
    let group_key = local_group_binding_key(&group.title, &group.directory);
    let dir_for_open = group.directory.clone();
    let group_title_for_bind = group.title.clone();
    let art_group_key = group_key.clone();
    let art_play_title = play_title.clone();
    let art_play_path = play_path.clone();
    let art_episode_count = group.episode_count;

    let art_box = poster_art_frame(|box_el| {
        box_el.add(art_layer);
        if group.subject_id.is_some() {
            box_el.add(poster_bottom_scrim());
        }
        box_el.add(origin_badge);
        box_el.add(bottom_label);
        box_el.add(view::widget(poster_hit).on_cx::<Activate>(move |_, _, cx| {
            if let Some(sid) = play_subject_id {
                send_action(cx, ShellAction::OpenAnimeDetail(sid));
            } else if art_episode_count > 1 {
                send_action(
                    cx,
                    LibraryAction::OpenLocalEpisodesDrawer(art_group_key.clone()),
                );
            } else {
                send_action(
                    cx,
                    LibraryAction::PlayLocalFile {
                        subject_id: None,
                        title: art_play_title.clone(),
                        episode_number: play_ep_num,
                        path: art_play_path.clone(),
                    },
                );
            }
        }));
    });

    let title_hit = poster_title_hit_button(format!("打开 {}", group.title));
    let title_group_key = group_key.clone();
    let title_ep_count = group.episode_count;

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

    let title_meta_col = view::widget(Stack::column(0.0).gap_step(SpacingStep::Xxs).with_layout(
        |l| {
            l.position = PositionSpec::Relative;
            l.flex_grow = Some(1.0);
            l.flex_basis = Some(LengthSpec::Px(0.0));
            l.min_width = Some(LengthSpec::Px(0.0));
            l.align_items = AlignSpec::Stretch;
        },
    ))
    .children((
        view::widget(title_hit).on_cx::<Activate>(move |_, _, cx| {
            if let Some(sid) = play_subject_id {
                send_action(cx, ShellAction::OpenAnimeDetail(sid));
            } else if title_ep_count > 1 {
                send_action(
                    cx,
                    LibraryAction::OpenLocalEpisodesDrawer(title_group_key.clone()),
                );
            } else {
                send_action(
                    cx,
                    LibraryAction::PlayLocalFile {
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

    let episodes_key = group_key.clone();
    let bind_key = group_key;
    let bind_label = if play_subject_id.is_some() {
        "重绑 Bangumi"
    } else {
        "绑定 Bangumi 条目"
    };
    let more_menu = view::widget(
        ActionMenu::new()
            .trigger_icon(DOTS_ICON, "更多操作")
            .compact_trigger(true)
            .trigger_kind(ButtonKind::Ghost)
            .placement(PopoverPlacement::Bottom),
    )
    .children((
        view::widget(
            ActionMenuItem::new(format!("查看剧集 ({})", group.episode_count)).leading(LIST_ICON),
        )
        .on_cx::<Activate>(move |_, _, cx| {
            send_action(
                cx,
                LibraryAction::OpenLocalEpisodesDrawer(episodes_key.clone()),
            );
        }),
        view::widget(ActionMenuItem::new(bind_label).leading(LINK_ICON)).on_cx::<Activate>(
            move |_, _, cx| {
                send_action(
                    cx,
                    LibraryAction::OpenBangumiBindDialog {
                        group_key: bind_key.clone(),
                        initial_query: group_title_for_bind.clone(),
                    },
                );
            },
        ),
        view::widget(ActionMenuItem::new("打开所在目录").leading(FOLDER_OPEN_ICON))
            .on_cx::<Activate>(move |_, _, cx| {
                cx.dispatch_program_all(UiMsg::OpenLocalPath(dir_for_open.clone()));
            }),
    ));

    let meta_block = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Start;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.padding_left = Some(LengthSpec::Px(2.0));
                l.padding_right = Some(LengthSpec::Px(2.0));
                l.padding_top = Some(LengthSpec::Px(2.0));
            }),
    )
    .children((title_meta_col, more_menu));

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

                let tags_row =
                    view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs).with_layout(|l| {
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

                let mut size_text =
                    meta_text(format_bytes(item.size_bytes), SemanticColorRole::Muted);
                Arc::make_mut(&mut size_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

                let mut path_text = muted_text(compact_display_path(&item.path, 38));
                Arc::make_mut(&mut path_text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

                let left_block =
                    view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                        l.flex_grow = Some(1.0);
                        l.min_width = Some(LengthSpec::Px(0.0));
                    }))
                    .children((
                        origin_pill,
                        view::widget(title_text),
                        ep_tag,
                        tags_row,
                    ));

                let play_path = path.clone();
                let open_path = path.clone();
                let del_path = path;
                let right_block =
                    view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                        l.flex_shrink = Some(0.0);
                    }))
                    .children((
                        view::widget(size_text),
                        view::widget(path_text),
                        view::widget(secondary_button("播放", ControlSize::Small).icon(PLAY_ICON))
                            .on_cx::<Activate>(move |_, _, cx| {
                            send_action(
                                cx,
                                LibraryAction::PlayLocalFile {
                                    subject_id: sid,
                                    title: title.clone(),
                                    episode_number: ep_num,
                                    path: play_path.clone(),
                                },
                            );
                        }),
                        view::widget({
                            let mut btn = IconButton::new(FOLDER_OPEN_ICON, "打开所在目录")
                                .kind(ButtonKind::Ghost)
                                .size(ControlSize::Small)
                                .with_tooltip("在资源管理器中定位文件");
                            btn.icon_size = Some(15.0);
                            btn
                        })
                        .on_cx::<Activate>(move |_, _, cx| {
                            cx.dispatch_program_all(UiMsg::OpenLocalPath(open_path.clone()));
                        }),
                        view::widget({
                            let mut btn = IconButton::new(TRASH_ICON, "移除或删除文件")
                                .kind(ButtonKind::Ghost)
                                .size(ControlSize::Small)
                                .with_tooltip("从媒体库移除或删除磁盘文件");
                            btn.icon_size = Some(15.0);
                            btn.style.foreground = Some(SemanticColorRole::Danger);
                            btn
                        })
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(
                                cx,
                                DownloadAction::OpenDeleteLibraryEntryDialog(del_path.clone()),
                            );
                        }),
                    ));

                let row = view::widget(subtle_row(
                    SpacingStep::Lg,
                    SpacingStep::Md,
                    SpacingStep::Sm,
                ))
                .children((left_block, right_block));
                list.add(row);
            }
        })
        .into_any()
}

fn build_empty_state(app: &AninekoApp) -> view::AnyView {
    let heading = match app.library.filter {
        LocalLibraryFilter::UserAdded => "还没有添加本地番剧目录",
        LocalLibraryFilter::Cached => "暂无已缓存的番剧文件",
        LocalLibraryFilter::All => "本地库中暂无视频文件",
    };
    let subtitle = match app.library.filter {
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
                send_action(cx, LibraryAction::OpenAddLibraryDialog);
            }),
        );
        if app.library.filter != LocalLibraryFilter::All {
            row.add(
                view::widget(secondary_button("查看全部", ControlSize::Small)).on_cx::<Activate>(
                    |_, _, cx| {
                        send_action(cx, LibraryAction::SetLibraryFilter(LocalLibraryFilter::All));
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

fn build_archived_section(app: &AninekoApp) -> Option<view::AnyView> {
    let indexed_paths: HashSet<String> = app
        .library
        .items
        .iter()
        .map(|i| i.path.to_lowercase())
        .collect();
    let extra_entries: Vec<_> = app
        .catalog
        .library
        .iter()
        .filter(|e| !indexed_paths.contains(&e.file_path.to_lowercase()))
        .collect();
    let (perm_bytes, cache_bytes) = app.library_storage_usage();
    let quota_bytes = u64::from(app.settings.download.stream_cache_quota_gib) * 1024 * 1024 * 1024;
    let cache_ratio = (cache_bytes as f64 / quota_bytes.max(1) as f64).clamp(0.0, 1.0);
    let perm_ratio = if perm_bytes == 0 {
        0.0
    } else if app.downloads.free_disk_bytes > 0 {
        (perm_bytes as f64 / perm_bytes.saturating_add(app.downloads.free_disk_bytes) as f64)
            .clamp(0.02, 1.0)
    } else {
        1.0
    };

    if extra_entries.is_empty() && perm_bytes == 0 && cache_bytes == 0 {
        return None;
    }

    let storage_card = view::widget(surface_card(SpacingStep::Md)).children((view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xxl)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::End;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((
        view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Xs)
                .with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.flex_basis = Some(LengthSpec::Px(0.0));
                    l.align_items = AlignSpec::Stretch;
                }),
        )
        .children((
            view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
            }))
            .children((
                view::widget(muted_text("永久媒体库目录")),
                view::widget(ghost_button("打开目录", ControlSize::Small).icon(FOLDER_OPEN_ICON))
                    .on_cx::<Activate>({
                    let dir = app.settings.download.permanent_library_dir.clone();
                    move |_, _, cx| {
                        cx.dispatch_program_all(UiMsg::OpenLocalPath(dir.clone()));
                    }
                }),
            )),
            view::widget(styled_text(
                format_bytes(perm_bytes),
                TypeRole::Section,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            progress(1.0)
                .value(perm_ratio)
                .thickness(4.0)
                .track(SemanticColorRole::Subtle)
                .fill(SemanticColorRole::Success),
        )),
        view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Xs)
                .with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.flex_basis = Some(LengthSpec::Px(0.0));
                    l.align_items = AlignSpec::Stretch;
                }),
        )
        .children((
            view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
            }))
            .children((
                view::widget(muted_text(format!(
                    "临时流缓存 ({} GiB 上限)",
                    app.settings.download.stream_cache_quota_gib
                ))),
                view::widget(ghost_button("打开目录", ControlSize::Small).icon(FOLDER_OPEN_ICON))
                    .on_cx::<Activate>({
                    let dir = app.settings.download.stream_cache_dir.clone();
                    move |_, _, cx| {
                        cx.dispatch_program_all(UiMsg::OpenLocalPath(dir.clone()));
                    }
                }),
            )),
            view::widget(styled_text(
                format!(
                    "{} / {} GiB",
                    format_bytes(cache_bytes),
                    app.settings.download.stream_cache_quota_gib
                ),
                TypeRole::Section,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            progress(1.0)
                .value(if cache_bytes == 0 {
                    0.0
                } else {
                    cache_ratio.max(0.02)
                })
                .thickness(4.0)
                .track(SemanticColorRole::Subtle)
                .fill(SemanticColorRole::Warning),
        )),
    )),));

    let col = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|wrap| {
        wrap.add(storage_card);
        if !extra_entries.is_empty() {
            let header = section_header(
                "已归档媒体记录",
                "已完成归档或缓存索引中的媒体文件",
                view::widget(muted_text(format!("{} 项", extra_entries.len()))),
            );
            let rows = view::widget(surface_card(SpacingStep::Sm)).with(|list| {
                for entry in extra_entries {
                    let sid = entry.subject_id;
                    let entry_title = entry.subject_title.clone();
                    let ep_num = entry.episode.unwrap_or(1.0);
                    let entry_path = entry.file_path.clone();
                    let open_path = entry_path.clone();
                    let del_path = entry_path.clone();
                    let ep_label = entry.episode.map_or_else(
                        || "合集".into(),
                        |e| format!("S{:02}E{}", entry.season, format_ep(e)),
                    );
                    let badge = if entry.is_hardlinked {
                        quiet_badge(
                            "硬链接",
                            SemanticColorRole::Surface,
                            SemanticColorRole::Success,
                        )
                    } else {
                        warning_pill_badge("流缓存")
                    };
                    let row = view::widget(subtle_row(
                        SpacingStep::Lg,
                        SpacingStep::Md,
                        SpacingStep::Sm,
                    ))
                    .children((
                        view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
                            l.align_items = AlignSpec::Center;
                            l.flex_grow = Some(1.0);
                            l.min_width = Some(LengthSpec::Px(0.0));
                        }))
                        .children((
                            badge,
                            view::widget(styled_text(
                                format!("{} · {ep_label}", entry.subject_title),
                                TypeRole::Body,
                                TextWeight::Semibold,
                                None,
                                Some(1),
                            )),
                            view::widget(muted_text(compact_display_path(&entry.file_path, 42))),
                        )),
                        view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
                            l.align_items = AlignSpec::Center;
                            l.flex_shrink = Some(0.0);
                        }))
                        .children((
                            view::widget(meta_text(
                                format_bytes(entry.size_bytes),
                                SemanticColorRole::Muted,
                            )),
                            view::widget(
                                secondary_button("播放", ControlSize::Small).icon(PLAY_ICON),
                            )
                            .on_cx::<Activate>(move |_, _, cx| {
                                send_action(
                                    cx,
                                    LibraryAction::PlayLocalFile {
                                        subject_id: sid,
                                        title: entry_title.clone(),
                                        episode_number: ep_num,
                                        path: entry_path.clone(),
                                    },
                                );
                            }),
                            view::widget({
                                let mut btn = IconButton::new(FOLDER_OPEN_ICON, "打开位置")
                                    .kind(ButtonKind::Ghost)
                                    .size(ControlSize::Small);
                                btn.icon_size = Some(15.0);
                                btn
                            })
                            .on_cx::<Activate>(move |_, _, cx| {
                                cx.dispatch_program_all(UiMsg::OpenLocalPath(open_path.clone()));
                            }),
                            view::widget({
                                let mut btn = IconButton::new(TRASH_ICON, "移除")
                                    .kind(ButtonKind::Ghost)
                                    .size(ControlSize::Small);
                                btn.icon_size = Some(15.0);
                                btn.style.foreground = Some(SemanticColorRole::Danger);
                                btn
                            })
                            .on_cx::<Activate>(move |_, _, cx| {
                                send_action(
                                    cx,
                                    AppAction::Download(
                                        DownloadAction::OpenDeleteLibraryEntryDialog(
                                            del_path.clone(),
                                        ),
                                    ),
                                );
                            }),
                        )),
                    ));
                    list.add(row);
                }
            });
            wrap.add(view::widget(surface_card(SpacingStep::Md)).children((header, rows)));
        }
    });

    Some(col.into_any())
}
