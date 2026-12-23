//! Top of the home page: one episode to resume, next to the inbox of aired-but-unwatched episodes.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, ContinueWatchingItem, LibraryAction, PendingUpdateItem, PlaybackAction,
    Route, ShellAction, TrackingAction, format_ep, format_mm_ss, is_synthetic_local_subject_id,
};
use anineko_core::EpisodeStatus;
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, ContentFit, ControlSize, IconButton, JustifySpec, LengthSpec, RadiusTier,
    SemanticColorRole, Stack, Thumbnail,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, TypeRole};

use crate::capsule::framed_surface_card;
use crate::design::{
    CALENDAR_ICON, CHECK_ICON, DISCOVER_ICON, PLAY_ICON, media_primary_button,
    media_secondary_button, meta_text, muted_text, overlay_hit_button, primary_button,
    secondary_button, section_title, styled_text,
};
use crate::layout::{GRID_GAP, LIST_GAP, TITLE_GAP, buttons, cluster, column};
use crate::textures::poster_slot;
use crate::views::tracking::continue_watching_card;
use crate::views::{hero_banner_card, send_action};

/// Both panels share this height so the row reads as one block.
const PANEL_HEIGHT: f32 = 304.0;
const INBOX_WIDTH: f32 = 372.0;
/// Rows that fit `PANEL_HEIGHT` below the inbox title.
const INBOX_ROWS: usize = 4;
/// 2:3 cover; four rows plus title and insets add up to `PANEL_HEIGHT`.
const INBOX_THUMB_WIDTH: f32 = 36.0;
/// Below this content width the inbox moves under the focus card.
const STACK_BELOW_WIDTH: f32 = 900.0;

/// `接着看 + 待看更新`, or a first-run prompt when there is nothing to resume or catch up on.
pub(super) fn section(app: &AninekoApp, content_width: f32) -> view::AnyView {
    let focus = app.home_focus_item();
    let focus_id = focus.as_ref().map(|item| item.subject_id);
    // The focused episode is already one click away; listing it twice would waste a row.
    let updates: Vec<PendingUpdateItem> = app
        .pending_update_items()
        .into_iter()
        .filter(|item| Some(item.subject_id) != focus_id)
        .collect();

    let Some(focus) = focus else {
        return empty_focus();
    };
    let focus = focus_card(app, &focus);
    let inbox = inbox(&updates);
    if content_width < STACK_BELOW_WIDTH {
        return view::widget(column(GRID_GAP))
            .children((focus, inbox))
            .into_any();
    }

    let focus = view::widget(Stack::column(0.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
        l.min_width = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Stretch;
    }))
    .children((focus,));
    let inbox = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Px(INBOX_WIDTH))
            .with_layout(|l| {
                l.flex_shrink = Some(0.0);
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((inbox,));
    view::widget(
        Stack::row(0.0)
            .gap_step(GRID_GAP)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Start;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((focus, inbox))
    .into_any()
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
    let ep = format_ep(item.episode_number);
    let in_progress = item.position_secs > 1.0;
    let progress = if in_progress {
        format!(
            "第 {ep} 话 · 看到 {} / {}",
            format_mm_ss(item.position_secs),
            format_mm_ss(item.duration_secs.max(item.position_secs))
        )
    } else {
        format!("第 {ep} 话")
    };
    let label = if in_progress {
        format!("继续播放第 {ep} 话")
    } else {
        format!("播放第 {ep} 话")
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
        if in_progress {
            "接着看"
        } else {
            "下一话"
        },
        Some(progress),
        PANEL_HEIGHT,
        vec![play.into_any(), detail.into_any()],
        None,
    )
}

fn inbox(updates: &[PendingUpdateItem]) -> view::AnyView {
    let count = updates.len();
    let heading = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::SpaceBetween;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        view::widget(section_title("待看更新")),
        view::widget(muted_text(if count > INBOX_ROWS {
            format!("前 {INBOX_ROWS} 部，共 {count} 部")
        } else if count > 0 {
            format!("还有 {count} 部")
        } else {
            String::new()
        })),
    ));

    let mut card = framed_surface_card(TITLE_GAP.step());
    card.style = std::mem::take(&mut card.style).padding_step(SpacingStep::Xxxl, SpacingStep::Xxxl);
    Arc::make_mut(&mut card.style.layout).min_height = Some(LengthSpec::Px(PANEL_HEIGHT));
    view::widget(card)
        .with(|list| {
            list.add(heading);
            if updates.is_empty() {
                list.add(
                    view::empty_state("追到最新了")
                        .message("在看的番剧有新一话放送后会出现在这里")
                        .icon(CHECK_ICON)
                        .action(
                            view::widget(
                                secondary_button("看看放送日历", ControlSize::Small)
                                    .icon(CALENDAR_ICON),
                            )
                            .on_cx::<Activate>(|_, _, cx| {
                                send_action(cx, ShellAction::Navigate(Route::Schedule));
                            }),
                        ),
                );
            }
            if !updates.is_empty() {
                list.add(
                    view::widget(column(LIST_GAP)).children(
                        updates
                            .iter()
                            .take(INBOX_ROWS)
                            .map(inbox_row)
                            .collect::<Vec<_>>(),
                    ),
                );
            }
        })
        .into_any()
}

fn inbox_row(item: &PendingUpdateItem) -> view::AnyView {
    let subject_id = item.subject_id;
    let episode_id = item.episode_id;
    let ep = format_ep(item.episode_number);

    let mut thumb = Thumbnail::new(poster_slot(subject_id))
        .fit(ContentFit::Cover)
        .label(item.title.as_str());
    thumb.style.radius = Some(RadiusTier::Sm);
    {
        let l = Arc::make_mut(&mut thumb.style.layout);
        l.width = Some(LengthSpec::Px(INBOX_THUMB_WIDTH));
        l.height = Some(LengthSpec::Px(INBOX_THUMB_WIDTH * 1.5));
        l.flex_shrink = Some(0.0);
    }

    let mut state = vec![format!("第 {ep} 话")];
    match item.status {
        EpisodeStatus::Cached => state.push("已下载".into()),
        EpisodeStatus::Downloading => state.push("下载中".into()),
        _ => {}
    }
    if item.backlog > 1 {
        state.push(format!("攒了 {} 话", item.backlog));
    }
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
        view::widget(meta_text(state.join(" · "), SemanticColorRole::Muted)),
        view::widget(detail_hit).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, ShellAction::OpenAnimeDetail(subject_id));
        }),
    ));

    let icon_action = |icon, tip: String, kind, action: AppAction| {
        view::widget(
            IconButton::new(icon, tip.clone())
                .kind(kind)
                .size(ControlSize::Small)
                .with_tooltip(tip),
        )
        .on_cx::<Activate>(move |_, _, cx| send_action(cx, action.clone()))
        .into_any()
    };
    let play = icon_action(
        PLAY_ICON,
        format!("播放第 {ep} 话"),
        ButtonKind::Subtle,
        AppAction::Playback(PlaybackAction::PlayEpisode {
            subject_id,
            episode_id,
            source_id: None,
        }),
    );
    let check_in = icon_action(
        CHECK_ICON,
        format!("标记第 {ep} 话已看"),
        ButtonKind::Ghost,
        AppAction::Tracking(TrackingAction::QuickCheckInNext(subject_id)),
    );

    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((
        view::widget(thumb),
        info,
        view::widget(cluster(SpacingRole::IconTools)).children((play, check_in)),
    ))
    .into_any()
}

fn empty_focus() -> view::AnyView {
    view::empty_state("还没有在追的番剧")
        .message("去找番挑一部加入「在看」，或添加本地目录直接播放")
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
