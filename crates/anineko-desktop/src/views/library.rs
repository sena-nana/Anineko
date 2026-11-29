//! View 7: 本地媒体库 (Dual-Domain Storage: Permanent NTFS Hardlink Library vs LRU Stream Cache).

use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, Route, format_bytes, format_ep};
use anineko_core::StorageIntent;
use nana_ui::runtime::view::{self, IntoView, progress};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, LengthSpec, ScrollAxes, ScrollView, SemanticColorRole, Stack,
};
use nana_ui::theme::{TextWeight, TypeRole};

use crate::design::{
    PLAY_ICON, TRASH_ICON, flat_hairline_row, ghost_button, hairline_divider, meta_text,
    muted_text, quiet_badge, secondary_button, section_header, styled_text,
};
use crate::views::send_action;

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let (perm_bytes, cache_bytes) = app.library_storage_usage();
    let quota_bytes = u64::from(app.settings.download.stream_cache_quota_gib) * 1024 * 1024 * 1024;
    let cache_ratio = (cache_bytes as f64 / quota_bytes.max(1) as f64).clamp(0.0, 1.0);

    let storage_strip = view::widget(Stack::row(32.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::End;
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((
        view::widget(Stack::column(6.0).with_layout(|l| {
            l.flex_grow = Some(1.0);
            l.flex_basis = Some(LengthSpec::Px(0.0));
            l.align_items = AlignSpec::Stretch;
        }))
        .children((
            view::widget(muted_text("永久媒体库 (Windows NTFS Hardlink)")),
            view::widget(styled_text(
                format!("{} · 同卷零冗余保做种", format_bytes(perm_bytes)),
                TypeRole::Section,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            progress(1.0)
                .value(0.58)
                .thickness(5.0)
                .track(SemanticColorRole::Subtle)
                .fill(SemanticColorRole::Success),
        )),
        view::widget(Stack::column(6.0).with_layout(|l| {
            l.flex_grow = Some(1.0);
            l.flex_basis = Some(LengthSpec::Px(0.0));
            l.align_items = AlignSpec::Stretch;
        }))
        .children((
            view::widget(muted_text(format!(
                "边下边播临时缓存 (LRU 配额 {} GiB)",
                app.settings.download.stream_cache_quota_gib
            ))),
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
                .value(cache_ratio.max(0.06))
                .thickness(5.0)
                .track(SemanticColorRole::Subtle)
                .fill(SemanticColorRole::Warning),
        )),
        view::widget(Stack::row(8.0).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
        .children((view::widget(
            secondary_button("清理边下边播缓存", ControlSize::Small).icon(TRASH_ICON),
        )
        .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::ClearStreamCache)),)),
    ));

    let list_header = section_header(
        "本地归档与缓存索引",
        "永久媒体库文件采用 Jellyfin / Plex 规范命名，支持直达播放",
        view::widget(muted_text(format!(
            "共 {} 个媒体文件",
            app.catalog.library.len()
        ))),
    );

    let rows = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for entry in &app.catalog.library {
            let sid = entry.subject_id;
            let ep_label = entry.episode.map_or_else(
                || "合集".into(),
                |e| format!("S{:02}E{}", entry.season, format_ep(e)),
            );
            let mode_badge = if entry.is_hardlinked {
                quiet_badge(
                    "NTFS 硬链接",
                    SemanticColorRole::Subtle,
                    SemanticColorRole::Success,
                )
            } else if entry.intent == StorageIntent::StreamCache {
                quiet_badge(
                    "流缓存 (LRU)",
                    SemanticColorRole::WarningSoft,
                    SemanticColorRole::Warning,
                )
            } else {
                quiet_badge(
                    "本地文件",
                    SemanticColorRole::Subtle,
                    SemanticColorRole::Muted,
                )
            };

            let row = view::widget(flat_hairline_row(14.0, 10.0)).children((
                view::widget(Stack::column(2.0).with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                    l.align_items = AlignSpec::Stretch;
                }))
                .children((
                    view::widget(
                        Stack::row(8.0).with_layout(|l| l.align_items = AlignSpec::Center),
                    )
                    .children((
                        view::widget(styled_text(
                            format!("{} · {ep_label}", entry.subject_title),
                            TypeRole::Body,
                            TextWeight::Semibold,
                            None,
                            Some(1),
                        )),
                        view::widget(muted_text(
                            entry.fansub_group.as_deref().unwrap_or("未标注字幕组"),
                        )),
                    )),
                    view::widget(muted_text(&entry.file_path)),
                )),
                mode_badge,
                view::widget(meta_text(
                    format_bytes(entry.size_bytes),
                    SemanticColorRole::Muted,
                )),
                view::widget(ghost_button("播放", ControlSize::Small).icon(PLAY_ICON))
                    .on_cx::<Activate>(move |_, _, cx| {
                        if let Some(subject_id) = sid {
                            send_action(
                                cx,
                                AppAction::PlayEpisode {
                                    subject_id,
                                    episode_id: None,
                                    source_id: None,
                                },
                            );
                        }
                    }),
                view::widget(ghost_button("详情", ControlSize::Small)).on_cx::<Activate>(
                    move |_, _, cx| {
                        if let Some(subject_id) = sid {
                            send_action(cx, AppAction::Navigate(Route::Detail(subject_id)));
                        }
                    },
                ),
            ));
            col.add(row);
        }
    });

    let body = view::widget(
        Stack::column(22.0)
            .width(LengthSpec::Fill)
            .surface(SemanticColorRole::Background)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(32.0));
                l.padding_right = Some(LengthSpec::Px(32.0));
                l.padding_top = Some(LengthSpec::Px(24.0));
                l.padding_bottom = Some(LengthSpec::Px(36.0));
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((storage_strip, hairline_divider(), list_header, rows));

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("本地媒体库");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }
    view::widget(scroll).children((body,)).into_any()
}
