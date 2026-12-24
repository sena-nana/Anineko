//! Episode grid and list, shared with the detail page.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, DownloadAction, EpisodeDisplayMode, PlaybackAction, Route, ShellAction,
    TrackingAction, format_episode_compact_label,
};
use anineko_core::{EpisodeInfo, EpisodeState, EpisodeStatus, special_episode_index};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, empty_state};
use nana_ui::runtime::{
    Activate, Button, ControlSize, IconButton, LengthSpec, ListItem, PointerEventsSpec,
    SemanticColorRole, WhiteSpaceSpec,
};
use nana_ui::theme::{SemanticColorMix, SpacingRole, SpacingStep};

use crate::capsule::{CapsuleTabItem, capsule_tab_bar};
use crate::design::{
    CHECK_ICON, CIRCLE_ARROW_DOWN_ICON, CIRCLE_CHECK_ICON, CIRCLE_ICON, CLOCK_ICON,
    CLOUD_DOWNLOAD_ICON, DOWNLOAD_ICON, LAYOUT_GRID_ICON, LIST_ICON, PLAYLIST_ICON,
    legend_dot_item, muted_text,
};

use crate::layout::{LIST_GAP, TITLE_GAP, cluster, column, split_row, wrap_row};
use crate::views::{episode_state_role, send_action};

const STATUS_ICON_SIZE: f32 = 22.0;
/// Icon tools inside a 28px row.
const ROW_ICON_SIZE: f32 = 26.0;
/// Eight chips fill one line of the 480px panel.
const CHIP_WIDTH: f32 = 51.0;
const CHIP_HEIGHT: f32 = 28.0;

pub(super) fn build_episodes_tab(app: &AninekoApp) -> view::AnyView {
    let subject = app.active_watch_subject();
    let subject_id = subject.id;

    let total_count = subject.episodes.len();
    let watched_count = subject
        .episodes
        .iter()
        .filter(|e| e.status == EpisodeStatus::Watched)
        .count();

    let mut summary = muted_text(format!("共 {total_count} 话 · 已看 {watched_count}"));
    Arc::make_mut(&mut summary.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    let header_row = split_row(
        view::widget(summary),
        episode_mode_switcher(app.watch.episode_display_mode),
    );

    // Strictly mutually exclusive: NEVER show grid and list simultaneously.
    let mode_body: view::AnyView = if subject.episodes.is_empty() {
        empty_state("正在加载剧集列表")
            .message("正在从 Bangumi 获取本作品真实分集信息…")
            .icon(PLAYLIST_ICON)
            .into_any()
    } else {
        match app.watch.episode_display_mode {
            EpisodeDisplayMode::List => build_episodes_list_view(app, subject_id),
            EpisodeDisplayMode::Grid => build_episodes_grid_view(app, subject_id),
        }
    };

    view::widget(column(TITLE_GAP))
        .children((header_row, mode_body))
        .into_any()
}

/// Compact top-right Nana segmented switcher toggling between single-line `列表` and 5-state `格子`.
pub(super) fn episode_mode_switcher(mode: EpisodeDisplayMode) -> view::AnyView {
    capsule_tab_bar(vec![
        CapsuleTabItem {
            label: EpisodeDisplayMode::List.label_zh().to_owned(),
            icon: Some(LIST_ICON),
            active: mode == EpisodeDisplayMode::List,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    PlaybackAction::SetEpisodeDisplayMode(EpisodeDisplayMode::List),
                );
            }),
        },
        CapsuleTabItem {
            label: EpisodeDisplayMode::Grid.label_zh().to_owned(),
            icon: Some(LAYOUT_GRID_ICON),
            active: mode == EpisodeDisplayMode::Grid,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    PlaybackAction::SetEpisodeDisplayMode(EpisodeDisplayMode::Grid),
                );
            }),
        },
    ])
}

/// Grid mode (`EpisodeDisplayMode::Grid`): compact 5-state legend + pill episode grid ONLY.
pub(crate) fn build_episodes_grid_view(app: &AninekoApp, subject_id: u64) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();

    let legend = view::widget(wrap_row(SpacingStep::Xl)).children((
        legend_dot_item(SemanticColorRole::Accent, EpisodeState::Ready.label_zh()),
        legend_dot_item(
            SemanticColorRole::Warning,
            EpisodeState::Downloading.label_zh(),
        ),
        legend_dot_item(SemanticColorRole::Text, EpisodeState::Waiting.label_zh()),
        legend_dot_item(SemanticColorRole::Success, EpisodeState::Watched.label_zh()),
        legend_dot_item(SemanticColorRole::Faint, EpisodeState::Unaired.label_zh()),
    ));

    let point_grid = view::widget(wrap_row(SpacingRole::Cluster)).with(|grid| {
        for ep in &subject.episodes {
            grid.add(episode_grid_chip(
                subject_id,
                ep,
                app.episode_state(subject, ep),
                subject_id == pb.subject_id
                    && (ep.id == pb.episode_id || (ep.number - pb.episode_number).abs() < 0.05),
            ));
        }
    });

    view::widget(column(TITLE_GAP))
        .children((legend, point_grid))
        .into_any()
}

/// List mode (`EpisodeDisplayMode::List`): NanaUI [`ListItem`] episode rows with semantic
/// leading status icons, single-line title, and compact trailing check-in/cache actions.
pub(crate) fn build_episodes_list_view(app: &AninekoApp, subject_id: u64) -> view::AnyView {
    let pb = &app.playback;
    let subject = app.active_watch_subject();

    view::widget(column(LIST_GAP))
        .with(|col| {
            for ep in &subject.episodes {
                let active = subject_id == pb.subject_id
                    && (ep.id == pb.episode_id || (ep.number - pb.episode_number).abs() < 0.05);
                col.add(episode_single_line_row(
                    subject_id,
                    ep,
                    app.episode_state(subject, ep),
                    active,
                ));
            }
        })
        .into_any()
}

fn episode_single_line_row(
    subject_id: u64,
    ep: &EpisodeInfo,
    state: EpisodeState,
    active: bool,
) -> view::AnyView {
    let ep_id = ep.id;
    let is_watched = ep.status == EpisodeStatus::Watched;
    let is_unaired = ep.status == EpisodeStatus::Unaired;
    let toggle_status = if is_watched {
        EpisodeStatus::Unwatched
    } else {
        EpisodeStatus::Watched
    };

    let status_icon = match state {
        EpisodeState::Watched => CIRCLE_CHECK_ICON,
        EpisodeState::Ready => CIRCLE_ARROW_DOWN_ICON,
        EpisodeState::Downloading => CLOUD_DOWNLOAD_ICON,
        EpisodeState::Waiting => CIRCLE_ICON,
        EpisodeState::Unaired => CLOCK_ICON,
    };
    let status_role = episode_state_role(state);
    let status_tip = state.label_zh();

    let mut status_indicator = IconButton::new(status_icon, status_tip)
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small)
        .icon_size(15.0)
        .with_tooltip(status_tip)
        .disabled(is_unaired)
        .colors_from_style();
    status_indicator.style.foreground = Some(status_role);
    status_indicator.style.background = None;
    status_indicator.style.interaction.hovered.background = None;
    status_indicator.style.interaction.pressed.background = None;
    {
        let l = Arc::make_mut(&mut status_indicator.style.layout);
        l.width = Some(LengthSpec::Px(STATUS_ICON_SIZE));
        l.min_width = Some(LengthSpec::Px(STATUS_ICON_SIZE));
        l.height = Some(LengthSpec::Px(STATUS_ICON_SIZE));
        l.min_height = Some(LengthSpec::Px(STATUS_ICON_SIZE));
        l.flex_shrink = Some(0.0);
        l.pointer_events = Some(PointerEventsSpec::None);
    }
    let leading_icon = view::widget(status_indicator);

    let label_str = format!(
        "{}{}",
        if active { "▶ " } else { "" },
        format_episode_compact_label(ep.number, ep.display_title())
    );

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
            TrackingAction::SetEpisodeStatus {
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
            SemanticColorRole::AccentOnSoft,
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

    let trailing_actions =
        view::widget(cluster(SpacingRole::IconTools)).children((checkin_btn, cache_btn));

    let item = ListItem::new(label_str)
        .selected(active)
        .disabled(is_unaired)
        .size(ControlSize::Small);
    view::widget(item)
        .leading(leading_icon)
        .trailing(trailing_actions)
        .on_cx::<Activate>(move |_, _, cx| {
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
        })
        .into_any()
}

pub(super) fn compact_episode_icon_btn(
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
    btn.style.foreground = Some(foreground);
    btn.style.background = None;
    btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
    btn.style.interaction.pressed.background = Some(SemanticColorRole::Active);
    btn.style.interaction.disabled.foreground = Some(SemanticColorRole::Faint);
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.width = Some(LengthSpec::Px(ROW_ICON_SIZE));
        l.min_width = Some(LengthSpec::Px(ROW_ICON_SIZE));
        l.height = Some(LengthSpec::Px(ROW_ICON_SIZE));
        l.min_height = Some(LengthSpec::Px(ROW_ICON_SIZE));
        l.flex_shrink = Some(0.0);
    }
    btn
}

fn episode_grid_chip(
    subject_id: u64,
    ep: &EpisodeInfo,
    state: EpisodeState,
    active: bool,
) -> view::AnyView {
    let ep_id = ep.id;
    let label = special_episode_index(ep.number).map_or_else(
        || format!("{:02}", ep.number.round() as u32),
        |n| format!("SP{n}"),
    );

    let mut btn = Button::new(label)
        .kind(if active {
            ButtonKind::Primary
        } else {
            ButtonKind::Ghost
        })
        .size(ControlSize::Small)
        .disabled(state == EpisodeState::Unaired);
    if !active {
        btn = btn.colors_from_style();
    }
    {
        let layout = Arc::make_mut(&mut btn.style.layout);
        layout.width = Some(LengthSpec::Px(CHIP_WIDTH));
        layout.height = Some(LengthSpec::Px(CHIP_HEIGHT));
        layout.min_height = Some(LengthSpec::Px(CHIP_HEIGHT));
        layout.flex_shrink = Some(0.0);
        layout.white_space = WhiteSpaceSpec::Nowrap;
        if !active {
            layout.border_width = Some(crate::design::HAIRLINE);
        }
    }
    if !active {
        match state {
            EpisodeState::Watched => {
                btn.style.foreground = Some(SemanticColorRole::Success);
                btn.style.border = Some(SemanticColorRole::Success);
                btn.style.interaction.base.background_mix =
                    Some(SemanticColorMix::alpha(SemanticColorRole::Success, 0.10));
                btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
                btn.style.interaction.pressed.background = Some(SemanticColorRole::Active);
            }
            EpisodeState::Ready => {
                btn.style.background = Some(SemanticColorRole::Selected);
                btn.style.foreground = Some(SemanticColorRole::AccentOnSoft);
                btn.style.border = Some(SemanticColorRole::Accent);
                btn.style.interaction.hovered.background = Some(SemanticColorRole::SelectedHover);
                btn.style.interaction.pressed.background = Some(SemanticColorRole::SelectedPressed);
            }
            EpisodeState::Downloading => {
                btn.style.background = Some(SemanticColorRole::WarningSoft);
                btn.style.foreground = Some(SemanticColorRole::Warning);
                btn.style.border = Some(SemanticColorRole::Warning);
                btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
                btn.style.interaction.pressed.background = Some(SemanticColorRole::Active);
            }
            EpisodeState::Waiting => {
                btn.style.background = Some(SemanticColorRole::Subtle);
                btn.style.foreground = Some(SemanticColorRole::Text);
                btn.style.border = Some(SemanticColorRole::BorderSoft);
                btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
                btn.style.interaction.pressed.background = Some(SemanticColorRole::Active);
            }
            EpisodeState::Unaired => {
                btn.style.background = Some(SemanticColorRole::Background);
                btn.style.foreground = Some(SemanticColorRole::Faint);
                btn.style.border = Some(SemanticColorRole::BorderSoft);
            }
        }
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| {
            send_action(
                cx,
                PlaybackAction::PlayEpisode {
                    subject_id,
                    episode_id: Some(ep_id),
                    source_id: None,
                },
            );
        })
        .into_any()
}
