//! Source list with filters and custom search.

use anineko_app::{
    AninekoApp, AppAction, DownloadAction, NewDownloadDraft, PlaybackAction, SourceAction,
    SourceDialogTab, WatchSourceProtocolFilter, format_bytes,
};
use anineko_core::{SourceProtocol, StorageIntent};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, callout, empty_state, signal};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ControlSize, FlexWrap, JustifySpec, LengthSpec, SemanticColorRole,
    Stack, StatusTone, TextChanged, TextInput, TextSubmitted,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

use crate::capsule::{accent_pill_badge, emerald_pill_badge, filter_pill, subtle_row};
use crate::design::{
    ALERT_TRIANGLE_ICON, FILTER_ICON, INFO_CIRCLE_ICON, LINK_ICON, REFRESH_ICON, SERVER_ICON,
    muted_text, primary_button, quiet_badge, secondary_button, styled_text,
};

use crate::views::send_action;

use super::*;

pub(crate) fn build_sources_tab(
    app: &AninekoApp,
    target_subject_id: anineko_app::SubjectId,
    target_ep_id: u64,
    target_ep_num: f32,
) -> view::AnyView {
    let pb = &app.playback;
    let subject_id = target_subject_id;
    let ep_id = target_ep_id;
    let ep_num = target_ep_num;
    let all_sources = app.sources_for_episode(subject_id, (ep_num > 0.0).then_some(ep_num));
    let sources = app.filtered_sources_for_episode(subject_id, (ep_num > 0.0).then_some(ep_num));
    let online_item_count = all_sources
        .iter()
        .filter(|s| matches!(s.protocol, SourceProtocol::Http | SourceProtocol::Hls))
        .count();
    let bt_item_count = all_sources
        .iter()
        .filter(|s| s.protocol == SourceProtocol::BitTorrent)
        .count();
    let enabled_online_count = app.enabled_online_source_count();

    let add_online_btn =
        view::widget(secondary_button("添加在线源", ControlSize::Small).icon(LINK_ICON))
            .on_cx::<Activate>(|_, _, cx| {
                send_action(
                    cx,
                    SourceAction::OpenSourceDialog(SourceDialogTab::CustomServer),
                );
            });
    let refresh_btn =
        view::widget(secondary_button("重新检索", ControlSize::Small).icon(REFRESH_ICON))
            .on_cx::<Activate>(move |_, _, cx| {
                send_action(
                    cx,
                    SourceAction::RefreshEpisodeSources {
                        subject_id,
                        episode_number: (ep_num > 0.0).then_some(ep_num),
                    },
                );
            });

    let header_actions = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .children((add_online_btn, refresh_btn));

    let header_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::SpaceBetween;
            }),
    )
    .children((
        view::widget(muted_text("多源流媒体实时检索与评分排序")),
        header_actions,
    ));

    let active_filter_count = usize::from(app.watch.source_protocol_filter.is_some())
        + usize::from(app.watch.source_resolution_filter.is_some())
        + usize::from(app.watch.source_subtitle_filter.is_some())
        + usize::from(app.watch.source_fansub_filter.is_some());
    let has_active_filter = active_filter_count > 0;

    let query_sig = signal(app.watch.source_search_query.clone());
    let search_input = view::widget(Stack::row(0.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
    }))
    .children((view::widget(
        TextInput::new("")
            .placeholder("自定义关键词 / 别名重搜…")
            .size(ControlSize::Small),
    )
    .model(query_sig)
    .on_cx::<TextChanged>(|_, ev, cx| {
        send_action(
            cx,
            SourceAction::SetWatchSourceSearchQuery(ev.value.as_str().to_owned()),
        );
    })
    .on_cx::<TextSubmitted>(|_, _, cx| {
        send_action(cx, SourceAction::TriggerWatchSourceCustomSearch);
    }),));
    let search_btn =
        view::widget(secondary_button("搜索", ControlSize::Small)).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, SourceAction::TriggerWatchSourceCustomSearch)
        });
    let filter_label = if active_filter_count > 0 {
        format!("筛选 ({active_filter_count})")
    } else {
        "筛选".to_owned()
    };
    let filter_toggle_btn = view::widget(
        Button::new(filter_label)
            .kind(if app.watch.source_filters_open || has_active_filter {
                ButtonKind::Selected
            } else {
                ButtonKind::Subtle
            })
            .size(ControlSize::Small)
            .icon(FILTER_ICON),
    )
    .on_cx::<Activate>(|_, _, cx| send_action(cx, SourceAction::ToggleWatchSourceFilters));
    let alias_btn = view::widget(secondary_button("存为别名", ControlSize::Small))
        .on_cx::<Activate>(|_, _, cx| send_action(cx, SourceAction::SaveWatchSourceAlias));
    let search_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_wrap = FlexWrap::Wrap;
            }),
    )
    .with(|row| {
        row.add(search_input);
        row.add(search_btn);
        row.add(filter_toggle_btn);
        if !app.watch.source_filters_open && has_active_filter {
            row.add(
                view::widget(secondary_button("清除筛选", ControlSize::Small)).on_cx::<Activate>(
                    |_, _, cx| {
                        send_action(cx, SourceAction::ClearWatchSourceFilters);
                    },
                ),
            );
        }
        row.add(alias_btn);
    });

    let make_chip = |label: String, active: bool, action: AppAction| -> view::AnyView {
        filter_pill(label, active, move |cx| send_action(cx, action.clone()))
    };

    let online_label = if online_item_count > 0 {
        format!("在线源 ({online_item_count})")
    } else {
        "在线源".into()
    };
    let bt_label = if bt_item_count > 0 {
        format!("BT ({bt_item_count})")
    } else {
        "BT".into()
    };

    let proto_pills = vec![
        make_chip(
            "全部".into(),
            app.watch.source_protocol_filter.is_none(),
            AppAction::Source(SourceAction::SetWatchSourceProtocolFilter(None)),
        ),
        make_chip(
            online_label,
            app.watch.source_protocol_filter == Some(WatchSourceProtocolFilter::Online),
            AppAction::Source(SourceAction::SetWatchSourceProtocolFilter(Some(
                WatchSourceProtocolFilter::Online,
            ))),
        ),
        make_chip(
            bt_label,
            app.watch.source_protocol_filter == Some(WatchSourceProtocolFilter::BitTorrent),
            AppAction::Source(SourceAction::SetWatchSourceProtocolFilter(Some(
                WatchSourceProtocolFilter::BitTorrent,
            ))),
        ),
        make_chip(
            "HLS".into(),
            app.watch.source_protocol_filter == Some(WatchSourceProtocolFilter::Hls),
            AppAction::Source(SourceAction::SetWatchSourceProtocolFilter(Some(
                WatchSourceProtocolFilter::Hls,
            ))),
        ),
        make_chip(
            "HTTP".into(),
            app.watch.source_protocol_filter == Some(WatchSourceProtocolFilter::Http),
            AppAction::Source(SourceAction::SetWatchSourceProtocolFilter(Some(
                WatchSourceProtocolFilter::Http,
            ))),
        ),
    ];

    let res_pills = vec![
        make_chip(
            "全清晰度".into(),
            app.watch.source_resolution_filter.is_none(),
            AppAction::Source(SourceAction::SetWatchSourceResolutionFilter(None)),
        ),
        make_chip(
            "1080p".into(),
            app.watch.source_resolution_filter.as_deref() == Some("1080p"),
            AppAction::Source(SourceAction::SetWatchSourceResolutionFilter(Some(
                "1080p".into(),
            ))),
        ),
        make_chip(
            "2160p".into(),
            app.watch.source_resolution_filter.as_deref() == Some("2160p"),
            AppAction::Source(SourceAction::SetWatchSourceResolutionFilter(Some(
                "2160p".into(),
            ))),
        ),
    ];

    let sub_pills = vec![
        make_chip(
            "全字幕".into(),
            app.watch.source_subtitle_filter.is_none(),
            AppAction::Source(SourceAction::SetWatchSourceSubtitleFilter(None)),
        ),
        make_chip(
            "CHS".into(),
            app.watch.source_subtitle_filter.as_deref() == Some("CHS"),
            AppAction::Source(SourceAction::SetWatchSourceSubtitleFilter(Some(
                "CHS".into(),
            ))),
        ),
        make_chip(
            "CHT".into(),
            app.watch.source_subtitle_filter.as_deref() == Some("CHT"),
            AppAction::Source(SourceAction::SetWatchSourceSubtitleFilter(Some(
                "CHT".into(),
            ))),
        ),
    ];

    let mut fansub_names: Vec<String> = Vec::new();
    for s in &all_sources {
        if let Some(fg) = s
            .fansub_group
            .as_deref()
            .map(str::trim)
            .filter(|g| !g.is_empty())
            && !fansub_names.iter().any(|x| x.eq_ignore_ascii_case(fg))
        {
            fansub_names.push(fg.to_owned());
            if fansub_names.len() >= 5 {
                break;
            }
        }
    }
    let mut fansub_pills = Vec::new();
    for fg in fansub_names {
        let active = app
            .watch
            .source_fansub_filter
            .as_deref()
            .is_some_and(|cur| cur.eq_ignore_ascii_case(&fg));
        let action = if active {
            AppAction::Source(SourceAction::SetWatchSourceFansubFilter(None))
        } else {
            AppAction::Source(SourceAction::SetWatchSourceFansubFilter(Some(fg.clone())))
        };
        fansub_pills.push(make_chip(fg, active, action));
    }

    let mut primary_filters = proto_pills;
    primary_filters.extend(res_pills);

    let mut secondary_filters = sub_pills;
    secondary_filters.extend(fansub_pills);

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_bottom = Some(LengthSpec::Px(8.0));
            }),
    )
    .with(|col| {
        col.add(header_row);
        col.add(search_row);
        if app.watch.source_filters_open {
            col.add(pill_rows(primary_filters));
            col.add(pill_rows(secondary_filters));
            if has_active_filter {
                col.add(
                    view::widget(secondary_button("重置过滤", ControlSize::Small))
                        .on_cx::<Activate>(|_, _, cx| {
                            send_action(cx, SourceAction::ClearWatchSourceFilters);
                        }),
                );
            }
        }
        if enabled_online_count == 0 && !app.has_pending_sources_queries() {
            col.add(
                callout(
                    INFO_CIRCLE_ICON,
                    StatusTone::Info,
                    "当前仅启用 BT/RSS 源，可点击右上角「添加在线源」接入 Jellyfin/Emby/Alist/WebDAV 或 JSON API。",
                )
                .into_any(),
            );
        }
        if !app.sources.last_failures.is_empty() {
            let summary = app
                .sources.last_failures
                .iter()
                .take(3)
                .map(|(pid, err)| {
                    let short_err: String = err.chars().take(36).collect();
                    format!("{pid}: {short_err}")
                })
                .collect::<Vec<_>>()
                .join(" · ");
            col.add(
                callout(
                    ALERT_TRIANGLE_ICON,
                    StatusTone::Warning,
                    format!("部分源异常：{summary}"),
                )
                .into_any(),
            );
        }
        if sources.is_empty() {
            let filtering_online = matches!(
                app.watch.source_protocol_filter,
                Some(
                    WatchSourceProtocolFilter::Online
                        | WatchSourceProtocolFilter::Http
                        | WatchSourceProtocolFilter::Hls
                )
            );
            if filtering_online && enabled_online_count == 0 && !app.has_pending_sources_queries() {
                col.add(
                    empty_state("尚未配置在线直连源")
                        .message("当前仅启用了 BT/RSS 源，可添加 Jellyfin / Emby / Alist / WebDAV 或 JSON API 实现在线直连播放")
                        .icon(LINK_ICON)
                        .action(
                            view::widget(primary_button("添加自建库 / API", ControlSize::Small))
                                .on_cx::<Activate>(|_, _, cx| {
                                    send_action(
                                        cx,
                                        SourceAction::OpenSourceDialog(
                                            SourceDialogTab::CustomServer,
                                        ),
                                    );
                                })
                                .into_any(),
                        )
                        .into_any(),
                );
                return;
            }
            let (title, empty_msg) = if app.has_pending_sources_queries() {
                ("正在检索数据源", "正在从已配置流媒体源与 RSS 检索可用资源…")
            } else if !all_sources.is_empty() {
                (
                    "当前过滤条件下无匹配数据源",
                    "可点击「重置过滤」查看全部候选",
                )
            } else {
                (
                    "暂未找到本话可用资源",
                    "可尝试自定义关键词搜索或在「设置」添加数据源",
                )
            };
            col.add(
                empty_state(title)
                    .message(empty_msg)
                    .icon(SERVER_ICON)
                    .into_any(),
            );
            return;
        }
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
            let tier_badge = src.tier.filter(|&t| t <= 1).map(|t| {
                quiet_badge(
                    format!("T{t}"),
                    SemanticColorRole::Selected,
                    SemanticColorRole::AccentOnSoft,
                )
            });

            let row = view::widget(subtle_row(
                SpacingStep::Sm,
                SpacingStep::Md,
                SpacingStep::Sm,
            ))
            .children((
                view::widget(
                    Stack::column(0.0)
                        .gap_step(SpacingStep::Xxs)
                        .with_layout(|l| {
                            l.flex_grow = Some(1.0);
                            l.min_width = Some(LengthSpec::Px(0.0));
                            l.align_items = AlignSpec::Stretch;
                        }),
                )
                .children((
                    view::widget(
                        Stack::row(0.0)
                            .gap_step(SpacingStep::Xs)
                            .with_layout(|l| l.align_items = AlignSpec::Center),
                    )
                    .with(|badge_row| {
                        badge_row.add(accent_pill_badge(
                            format!("{} 分", src.quality_score),
                            false,
                        ));
                        match src.protocol {
                            SourceProtocol::Hls => {
                                badge_row.add(emerald_pill_badge("在线 · HLS"));
                            }
                            SourceProtocol::Http => {
                                badge_row.add(emerald_pill_badge("在线 · HTTP"));
                            }
                            SourceProtocol::BitTorrent => {
                                badge_row.add(quiet_badge(
                                    "BT",
                                    SemanticColorRole::Subtle,
                                    SemanticColorRole::Muted,
                                ));
                            }
                        }
                        if let Some(tb) = tier_badge {
                            badge_row.add(tb);
                        }
                        badge_row.add(view::widget(styled_text(
                            format!(
                                "{} · {}",
                                src.fansub_group.as_deref().unwrap_or(&src.provider),
                                src.resolution.as_deref().unwrap_or("1080p")
                            ),
                            TypeRole::Meta,
                            TextWeight::Semibold,
                            None,
                            Some(1),
                        )));
                    }),
                    view::widget(muted_text(format!(
                        "{} ({proto}) · {} · {size_str} · {seeds_str}",
                        src.provider,
                        src.video_codec.as_deref().unwrap_or("HEVC")
                    ))),
                )),
                {
                    let is_active = pb.source_label == src.title || pb.source_label == sid;
                    view::widget(
                        Button::new(if is_active { "播放中" } else { "播放" })
                            .kind(if is_active {
                                ButtonKind::Selected
                            } else {
                                ButtonKind::Subtle
                            })
                            .size(ControlSize::Small),
                    )
                    .on_cx::<Activate>(move |_, _, cx| {
                        send_action(
                            cx,
                            PlaybackAction::PlayEpisode {
                                subject_id,
                                episode_id: Some(ep_id),
                                source_id: Some(sid.clone()),
                            },
                        );
                    })
                },
                view::widget(secondary_button("缓存", ControlSize::Small)).on_cx::<Activate>(
                    move |_, _, cx| {
                        send_action(
                            cx,
                            DownloadAction::EnqueueDownload(NewDownloadDraft {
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
