//! Top of the home page: the one episode to play now, then `本周更新`, everything else the user
//! follows this week.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, ContinueWatchingItem, HomeUpdateItem, LibraryAction, PlaybackAction,
    Route, ShellAction, TrackingAction, episode_label, format_mm_ss, is_synthetic_local_subject_id,
};
use anineko_core::{CollectionStatus, EpisodeState};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, ContentFit, ControlSize, IconButton, LengthSpec, RadiusTier, Stack,
    Thumbnail,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, TypeRole};

use crate::capsule::surface_card;
use crate::design::{
    CALENDAR_ICON, CHECK_ICON, DISCOVER_ICON, PLAY_ICON, media_primary_button,
    media_secondary_button, meta_text, muted_text, overlay_hit_button, primary_button,
    secondary_button, section_header, styled_text,
};
use crate::layout::{GRID_GAP, buttons, cluster, column, section};
use crate::textures::poster_slot;
use crate::views::tracking::continue_watching_card;
use crate::views::{episode_state_role, grid_filler, hero_banner_card, send_action};

const FOCUS_HEIGHT: f32 = 304.0;
/// 2:3 cover, as tall as the two text lines beside it plus their gap.
const UPDATE_THUMB_WIDTH: f32 = 40.0;
/// Rows of `本周更新` before the rest is left to `我的追番`.
const UPDATE_ROWS: usize = 4;

/// `接着看`, or what to do when there is nothing to play.
pub(super) fn focus_section(app: &AninekoApp) -> view::AnyView {
    match app.home_focus_item() {
        Some(item) => focus_card(app, &item),
        None if app
            .subjects_in_collection(CollectionStatus::Watching)
            .is_empty() =>
        {
            empty_focus()
        }
        None => caught_up(app),
    }
}

/// How many `本周更新` cards fit side by side.
pub(crate) fn update_cols(content_width: f32) -> usize {
    ((content_width / 340.0) as usize).clamp(1, 4)
}

/// `本周更新`: half-watched episodes, then the next episode of every airing show in `在看`.
pub(super) fn updates_section(app: &AninekoApp, content_width: f32) -> Option<view::AnyView> {
    let items = app.home_update_items();
    let unfollowed = app.unfollowed_airing().len();
    if items.is_empty() && unfollowed == 0 {
        return None;
    }

    let trailing = view::widget(cluster(SpacingRole::Label)).with(|row| {
        if unfollowed > 0 {
            row.add(view::widget(muted_text(format!(
                "{unfollowed} 部在看的新番还没开启更新提醒"
            ))));
            row.add(
                view::widget(secondary_button("全部开启", ControlSize::Small))
                    .on_cx::<Activate>(|_, _, cx| send_action(cx, TrackingAction::FollowAllAiring)),
            );
        }
    });

    let cols = update_cols(content_width);
    let limit = cols * UPDATE_ROWS;
    let subtitle = if items.len() > limit {
        format!("前 {limit} 部，共 {} 部", items.len())
    } else {
        String::new()
    };
    let rows: Vec<view::AnyView> = items[..items.len().min(limit)]
        .chunks(cols)
        .map(|chunk| {
            view::widget(
                Stack::row(0.0)
                    .gap_step(GRID_GAP)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Stretch;
                        l.min_width = Some(LengthSpec::Px(0.0));
                    }),
            )
            .with(|row| {
                for item in chunk {
                    row.add(update_card(item));
                }
                for _ in chunk.len()..cols {
                    row.add(grid_filler());
                }
            })
            .into_any()
        })
        .collect();

    Some(section(
        section_header("本周更新", &subtitle, trailing),
        view::widget(column(GRID_GAP)).children(rows),
    ))
}

/// The action that plays a continue-watching item from wherever it lives.
pub(super) fn resume_action(item: &ContinueWatchingItem) -> Option<AppAction> {
    let subject_id = item.subject_id;
    let local_only = subject_id == 0 || is_synthetic_local_subject_id(subject_id);
    match item.file_path.as_ref().filter(|p| !p.trim().is_empty()) {
        Some(path) if local_only => Some(AppAction::Library(LibraryAction::PlayLocalFile {
            subject_id: (subject_id > 0).then_some(subject_id),
            title: item.title.clone(),
            episode_number: item.episode_number,
            path: path.clone(),
        })),
        _ => (subject_id > 0).then_some(AppAction::Playback(PlaybackAction::PlayEpisode {
            subject_id,
            episode_id: Some(item.episode_id),
            source_id: None,
        })),
    }
}

fn watched_until(item: &ContinueWatchingItem) -> String {
    format!(
        "看到 {} / {}",
        format_mm_ss(item.position_secs),
        format_mm_ss(item.duration_secs.max(item.position_secs))
    )
}

fn focus_card(app: &AninekoApp, item: &ContinueWatchingItem) -> view::AnyView {
    let Some(subject) = app.subject(item.subject_id) else {
        // Purely local files have no catalogue entry to draw a banner from.
        return view::widget(
            Stack::row(0.0)
                .width(LengthSpec::Fill)
                .with_layout(|l| l.max_width = Some(LengthSpec::Px(520.0))),
        )
        .children((continue_watching_card(item),))
        .into_any();
    };
    let subject_id = subject.id;
    let ep = episode_label(item.episode_number);
    let in_progress = item.position_secs > 1.0;
    let (eyebrow, meta, label) = if in_progress {
        (
            "接着看",
            format!("{ep} · {}", watched_until(item)),
            format!("继续播放{ep}"),
        )
    } else {
        ("下一话", ep.clone(), format!("播放{ep}"))
    };
    let resume = resume_action(item);
    let play = view::widget(media_primary_button(label, ControlSize::Medium).icon(PLAY_ICON))
        .on_cx::<Activate>(move |_, _, cx| {
        if let Some(action) = resume.clone() {
            send_action(cx, action);
        }
    });
    let detail = view::widget(media_secondary_button("详情", ControlSize::Medium))
        .on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, ShellAction::OpenAnimeDetail(subject_id));
        });
    hero_banner_card(
        subject,
        eyebrow,
        Some(meta),
        FOCUS_HEIGHT,
        vec![play.into_any(), detail.into_any()],
        None,
    )
}

fn update_card(item: &HomeUpdateItem) -> view::AnyView {
    let subject_id = item.subject_id;
    let ep = item.episode_number.map(episode_label);

    let mut thumb = Thumbnail::new(poster_slot(subject_id))
        .fit(ContentFit::Cover)
        .label(item.title.as_str());
    thumb.style.radius = Some(RadiusTier::Sm);
    {
        let l = Arc::make_mut(&mut thumb.style.layout);
        l.width = Some(LengthSpec::Px(UPDATE_THUMB_WIDTH));
        l.height = Some(LengthSpec::Px(UPDATE_THUMB_WIDTH * 1.5));
        l.flex_shrink = Some(0.0);
    }

    let mut line: Vec<String> = ep.iter().cloned().collect();
    match (&item.resume, &item.air_label) {
        (Some(resume), _) => line.push(watched_until(resume)),
        (None, Some(when)) => line.push(format!("{when} 放送")),
        (None, None) => line.push(item.state.label_zh().to_owned()),
    }
    if item.backlog > 1 {
        line.push(format!("攒了 {} 话", item.backlog));
    }

    let resume = item.resume.as_ref().and_then(resume_action);
    let play_action = match item.state {
        EpisodeState::Ready | EpisodeState::Watched => resume.or_else(|| {
            (subject_id > 0).then_some(AppAction::Playback(PlaybackAction::PlayEpisode {
                subject_id,
                episode_id: item.episode_id,
                source_id: None,
            }))
        }),
        EpisodeState::Unaired | EpisodeState::Waiting | EpisodeState::Downloading => None,
    };

    let detail_hit = overlay_hit_button(
        format!("查看 {} 详情", item.title),
        Some(RadiusTier::Sm),
        |_| {},
    );
    let info = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingRole::Copy)
            .with_layout(|l| {
                l.position = nana_ui::runtime::PositionSpec::Relative;
                l.flex_grow = Some(1.0);
                l.flex_basis = Some(LengthSpec::Px(0.0));
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((
        view::widget(styled_text(
            item.title.clone(),
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(1),
        )),
        view::widget(meta_text(line.join(" · "), episode_state_role(item.state))),
        view::widget(detail_hit).on_cx::<Activate>(move |_, _, cx| {
            if subject_id > 0 && !is_synthetic_local_subject_id(subject_id) {
                send_action(cx, ShellAction::OpenAnimeDetail(subject_id));
            }
        }),
    ));

    let icon_action = |icon, tip: String, kind, action: AppAction| {
        view::widget(
            IconButton::new(icon, format!("{} · {tip}", item.title))
                .kind(kind)
                .size(ControlSize::Small)
                .with_tooltip(tip),
        )
        .on_cx::<Activate>(move |_, _, cx| send_action(cx, action.clone()))
        .into_any()
    };
    let ep_name = ep.unwrap_or_default();
    let can_check_in = item.resume.is_none() && item.state != EpisodeState::Unaired;

    let mut card = surface_card(SpacingStep::Md);
    card.style = std::mem::take(&mut card.style).padding_step(SpacingStep::Xl, SpacingStep::Lg);
    {
        let l = Arc::make_mut(&mut card.style.layout);
        l.direction = Some(nana_ui::runtime::FlexDirection::Row);
        l.align_items = AlignSpec::Center;
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
    }
    view::widget(card)
        .children((
            view::widget(thumb),
            info,
            view::widget(cluster(SpacingRole::IconTools)).with(|tools| {
                if can_check_in {
                    tools.add(icon_action(
                        CHECK_ICON,
                        format!("标记{ep_name}已看"),
                        ButtonKind::Ghost,
                        AppAction::Tracking(TrackingAction::QuickCheckInNext(subject_id)),
                    ));
                }
                if let Some(action) = play_action {
                    tools.add(icon_action(
                        PLAY_ICON,
                        format!("播放{ep_name}"),
                        ButtonKind::Subtle,
                        action,
                    ));
                }
            }),
        ))
        .into_any()
}

fn caught_up(app: &AninekoApp) -> view::AnyView {
    let next = app
        .home_update_items()
        .into_iter()
        .find_map(|item| {
            let ep = item.episode_number.map(episode_label)?;
            Some(match item.air_label {
                Some(when) => format!("下一次更新：《{}》{ep}，{when}", item.title),
                None => format!("《{}》{ep}{}", item.title, item.state.label_zh()),
            })
        })
        .unwrap_or_else(|| "在看的番剧有新一话可以看时会出现在这里".to_owned());
    view::empty_state("追到最新了")
        .message(next)
        .icon(CHECK_ICON)
        .action(
            view::widget(secondary_button("看看放送日历", ControlSize::Small).icon(CALENDAR_ICON))
                .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, ShellAction::Navigate(Route::Schedule));
            }),
        )
        .into_any()
}

fn empty_focus() -> view::AnyView {
    view::empty_state("还没有在追的番剧")
        .message("去找番挑一部，点「追这部」就会留意它的每一话；也可以添加本地目录直接播放")
        .icon(DISCOVER_ICON)
        .action(view::widget(buttons()).children((
            view::widget(primary_button("去找番", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| send_action(cx, ShellAction::Navigate(Route::Discover)),
            ),
            view::widget(secondary_button("添加本地目录", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| {
                    send_action(cx, LibraryAction::OpenAddLibraryDialog);
                },
            ),
        )))
        .into_any()
}
