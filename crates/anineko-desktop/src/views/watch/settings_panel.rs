//! Player settings: tracks, subtitles, aspect ratio and picture enhancement.

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, PlaybackAction, TrackKind};
use anineko_core::{Anime4kPreset, AspectRatioMode, SuperResolutionPreference};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, Button, ControlSize, FlexWrap, LengthSpec, ScrollAxes, ScrollView, Stack,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, TypeRole};

use crate::design::{
    CHECK_ICON, CLOSE_ICON, FOLDER_OPEN_ICON, HDR_ICON, VSR_ICON, hairline_divider, muted_text,
    secondary_button, styled_text,
};

use crate::views::{PickPurpose, UiMsg, send_action};

use super::*;

pub(super) fn settings_panel(app: &AninekoApp) -> (&'static str, view::AnyView) {
    let audio_tracks: Vec<_> = app
        .playback
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .cloned()
        .collect();
    let sub_tracks: Vec<_> = app
        .playback
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Subtitle)
        .cloned()
        .collect();

    let mut audio_btns = Vec::new();
    if audio_tracks.is_empty() {
        audio_btns.push(view::widget(muted_text("暂无可选音轨")).into_any());
    } else {
        for t in audio_tracks {
            let active = app.playback.active_audio_track == Some(t.id) || t.selected;
            let mut label = t
                .title
                .clone()
                .or_else(|| t.lang.clone())
                .unwrap_or_else(|| format!("音轨 #{}", t.id));
            if let Some(lang) = &t.lang
                && !label.contains(lang)
            {
                label = format!("{label} ({lang})");
            }
            let id = t.id;
            let btn = if active {
                Button::new(label)
                    .kind(ButtonKind::Selected)
                    .size(ControlSize::Small)
                    .icon(CHECK_ICON)
            } else {
                secondary_button(label, ControlSize::Small)
            };
            audio_btns.push(
                view::widget(btn)
                    .on_cx::<Activate>(move |_, _, cx| {
                        send_action(cx, PlaybackAction::SelectAudioTrack(Some(id)))
                    })
                    .into_any(),
            );
        }
    }

    let mut sub_btns = Vec::new();
    let off_active = app.playback.active_subtitle_track.is_none();
    let off_btn = if off_active {
        Button::new("关闭字幕")
            .kind(ButtonKind::Selected)
            .size(ControlSize::Small)
            .icon(CLOSE_ICON)
    } else {
        secondary_button("关闭字幕", ControlSize::Small)
    };
    sub_btns.push(
        view::widget(off_btn)
            .on_cx::<Activate>(|_, _, cx| {
                send_action(cx, PlaybackAction::SelectSubtitleTrack(None))
            })
            .into_any(),
    );
    for t in sub_tracks {
        let active = app.playback.active_subtitle_track == Some(t.id) || t.selected;
        let mut label = t
            .title
            .clone()
            .or_else(|| t.lang.clone())
            .unwrap_or_else(|| format!("字幕 #{}", t.id));
        if t.external {
            label = format!("[外挂] {label}");
        }
        let id = t.id;
        let btn = if active {
            Button::new(label)
                .kind(ButtonKind::Selected)
                .size(ControlSize::Small)
                .icon(CHECK_ICON)
        } else {
            secondary_button(label, ControlSize::Small)
        };
        sub_btns.push(
            view::widget(btn)
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, PlaybackAction::SelectSubtitleTrack(Some(id)))
                })
                .into_any(),
        );
    }
    sub_btns.push(
        view::widget(
            secondary_button("加载外挂字幕...", ControlSize::Small).icon(FOLDER_OPEN_ICON),
        )
        .on_cx::<Activate>(|_, _, cx| {
            cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::ExternalSubtitle));
        })
        .into_any(),
    );

    let enh = &app.playback.enhancement;
    let vsr_pref = app.settings.player.super_resolution;
    let hdr_pref = app.settings.player.hdr_mode;

    let vsr_btn = view::widget(
        secondary_button(
            format!("超分策略：{}", vsr_pref.label_zh()),
            ControlSize::Small,
        )
        .icon(VSR_ICON),
    )
    .on_cx::<Activate>(|_, _, cx| send_action(cx, PlaybackAction::CycleSuperResolution));
    let hdr_btn = view::widget(
        secondary_button(
            format!("HDR 模式：{}", hdr_pref.label_zh()),
            ControlSize::Small,
        )
        .icon(HDR_ICON),
    )
    .on_cx::<Activate>(|_, _, cx| send_action(cx, PlaybackAction::CycleHdrMode));
    let detail_pills = match vsr_pref {
        SuperResolutionPreference::Anime4k => {
            let mut preset_pills = Vec::new();
            for preset in Anime4kPreset::all() {
                let active = app.settings.player.anime4k_preset == preset;
                let btn = if active {
                    Button::new(preset.short_label_zh())
                        .kind(ButtonKind::Selected)
                        .size(ControlSize::Small)
                } else {
                    secondary_button(preset.short_label_zh(), ControlSize::Small)
                };
                preset_pills.push(
                    view::widget(btn)
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(cx, PlaybackAction::SetAnime4kPreset(preset))
                        })
                        .into_any(),
                );
            }
            Some(pill_rows(preset_pills))
        }
        SuperResolutionPreference::NvidiaVsr => {
            let mut quality_pills = Vec::new();
            for q in 1..=4 {
                let active = app.settings.player.vsr_quality == q;
                let label = format!("VSR L{q}");
                let btn = if active {
                    Button::new(label)
                        .kind(ButtonKind::Selected)
                        .size(ControlSize::Small)
                } else {
                    secondary_button(label, ControlSize::Small)
                };
                quality_pills.push(
                    view::widget(btn)
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(cx, PlaybackAction::SetVsrQuality(q))
                        })
                        .into_any(),
                );
            }
            Some(pill_rows(quality_pills))
        }
        SuperResolutionPreference::Off | SuperResolutionPreference::QualityScaler => None,
    };
    let status_note = if let Some(reason) = &enh.fallback_reason {
        muted_text(reason.clone())
    } else {
        muted_text(format!(
            "当前生效：{} · {} · GPU：{}",
            enh.vsr_effective_label, enh.hdr_effective_label, enh.gpu_name
        ))
    };
    let content = view::widget(Stack::column(0.0).gap_step(SpacingStep::Sm)).with(|col| {
        col.add(view::widget(styled_text(
            "音轨 (快捷键 A)",
            TypeRole::Meta,
            TextWeight::Semibold,
            None,
            None,
        )));
        col.add(pill_rows(audio_btns));
        col.add(view::widget(styled_text(
            "字幕 (快捷键 S)",
            TypeRole::Meta,
            TextWeight::Semibold,
            None,
            None,
        )));
        col.add(pill_rows(sub_btns));
        if app.playback.active_subtitle_track.is_some() {
            let delay = app.playback.subtitle_delay_secs;
            let scale = app.playback.subtitle_scale;
            col.add(stepper_row(
                "字幕延迟",
                format!("{delay:+.1} 秒"),
                delay.abs() < 0.05,
                [
                    AppAction::Playback(PlaybackAction::SetSubtitleDelay(delay - 0.5)),
                    AppAction::Playback(PlaybackAction::SetSubtitleDelay(0.0)),
                    AppAction::Playback(PlaybackAction::SetSubtitleDelay(delay + 0.5)),
                ],
            ));
            col.add(stepper_row(
                "字幕大小",
                format!("{:.0}%", scale * 100.0),
                (scale - 1.0).abs() < 0.01,
                [
                    AppAction::Playback(PlaybackAction::SetSubtitleScale(scale - 0.1)),
                    AppAction::Playback(PlaybackAction::SetSubtitleScale(1.0)),
                    AppAction::Playback(PlaybackAction::SetSubtitleScale(scale + 0.1)),
                ],
            ));
        }
        col.add(hairline_divider());
        col.add(view::widget(styled_text(
            "画面比例",
            TypeRole::Meta,
            TextWeight::Semibold,
            None,
            None,
        )));
        col.add(pill_rows(
            AspectRatioMode::all()
                .into_iter()
                .map(|mode| {
                    choice_pill(
                        mode.short_label_zh(),
                        app.playback.aspect_ratio == mode,
                        AppAction::Playback(PlaybackAction::SetAspectRatio(mode)),
                    )
                })
                .collect(),
        ));
        col.add(hairline_divider());
        col.add(view::widget(styled_text(
            "画质增强",
            TypeRole::Meta,
            TextWeight::Semibold,
            None,
            None,
        )));
        col.add(
            view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingRole::Buttons)
                    .with_layout(|l| l.flex_wrap = FlexWrap::Wrap),
            )
            .children((vsr_btn, hdr_btn)),
        );
        if let Some(pills) = detail_pills {
            col.add(pills);
        }
        col.add(view::widget(status_note));
    });
    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("播放设置");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.max_height = Some(LengthSpec::Px(400.0));
    }
    (
        "播放设置",
        view::widget(scroll).children((content,)).into_any(),
    )
}
