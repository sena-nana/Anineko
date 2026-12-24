//! What is playing now and one button to try something else. The full list, filters and custom
//! search stay behind `高级`.

use anineko_app::{AninekoApp, PlaybackAction, SourceAction};
use anineko_core::MediaSourceItem;
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{Activate, Button, ControlSize, SemanticColorRole};
use nana_ui::theme::{SpacingRole, TextWeight, TypeRole};

use crate::design::{ADJUSTMENTS_ICON, REFRESH_ICON, meta_text, secondary_button, styled_text};
use crate::layout::{TITLE_GAP, buttons, column, soft_block};
use crate::views::send_action;

use super::*;

/// `LoliHouse · 1080p · 简体` for a release, in the words a viewer uses to tell them apart.
fn describe(source: &MediaSourceItem) -> String {
    let mut parts = vec![
        source
            .fansub_group
            .clone()
            .filter(|g| !g.trim().is_empty())
            .unwrap_or_else(|| source.provider.clone()),
    ];
    parts.extend(source.resolution.clone());
    for tag in &source.subtitle_tags {
        parts.push(
            match tag.as_str() {
                "CHS" => "简体",
                "CHT" => "繁体",
                "JPN" => "日文",
                other => other,
            }
            .to_owned(),
        );
    }
    parts.join(" · ")
}

pub(super) fn build_current_source_panel(app: &AninekoApp) -> view::AnyView {
    let subject_id = app.active_watch_subject().id;
    let episode = app.playback.episode_number;
    let current = app.current_source();
    let others = app
        .sources_for_episode(subject_id, Some(episode))
        .iter()
        .filter(|s| current.is_none_or(|c| c.id != s.id))
        .count();
    let searching = app.has_pending_sources_queries();
    let label = app.playback.source_label.trim();

    let (title, note) = match current {
        Some(source) => (describe(source), source.title.clone()),
        None if !label.is_empty() => (label.to_owned(), String::new()),
        None if searching => ("正在找资源…".to_owned(), String::new()),
        None => ("还没有找到这一话的资源".to_owned(), String::new()),
    };
    let rest = if searching {
        "还在找更多片源".to_owned()
    } else if others > 0 {
        format!("还有 {others} 个片源可以换，卡顿或画质不满意时试试")
    } else {
        "没有别的片源了，可以重新找一次".to_owned()
    };

    let current_block = view::widget(soft_block(SpacingRole::Copy)).with(|block| {
        block.add(view::widget(styled_text(
            title,
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(2),
        )));
        if !note.is_empty() {
            block.add(view::widget(meta_text(note, SemanticColorRole::Faint)));
        }
        block.add(view::widget(meta_text(rest, SemanticColorRole::Muted)));
    });

    let advanced = app.watch.source_advanced_open;
    let actions = view::widget(buttons()).with(|row| {
        if others > 0 {
            row.add(
                view::widget(
                    Button::new("换一个")
                        .kind(ButtonKind::Primary)
                        .size(ControlSize::Small)
                        .icon(REFRESH_ICON),
                )
                .on_cx::<Activate>(|_, _, cx| send_action(cx, PlaybackAction::PlayNextSource)),
            );
        } else {
            row.add(
                view::widget(
                    secondary_button("重新找", ControlSize::Small)
                        .icon(REFRESH_ICON)
                        .disabled(searching),
                )
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(
                        cx,
                        SourceAction::RefreshEpisodeSources {
                            subject_id,
                            episode_number: (episode > 0.0).then_some(episode),
                        },
                    );
                }),
            );
        }
        row.add(
            view::widget(
                Button::new("高级")
                    .kind(if advanced {
                        ButtonKind::Selected
                    } else {
                        ButtonKind::Subtle
                    })
                    .size(ControlSize::Small)
                    .icon(ADJUSTMENTS_ICON),
            )
            .on_cx::<Activate>(|_, _, cx| send_action(cx, SourceAction::ToggleWatchSourceAdvanced)),
        );
    });

    view::widget(column(TITLE_GAP))
        .with(|col| {
            col.add(current_block);
            col.add(actions);
            if advanced {
                col.add(build_sources_tab(
                    app,
                    subject_id,
                    app.playback.episode_id,
                    episode,
                ));
            }
        })
        .into_any()
}
