//! View 2: 番剧详情枢纽页 (Magazine Editorial Layout).

use std::sync::Arc;

use anineko_app::{
    AninekoApp, AppAction, DetailTab, NewDownloadDraft, Route, format_bytes, format_ep,
};
use anineko_core::{CollectionStatus, EpisodeInfo, EpisodeStatus, SourceProtocol, StorageIntent};
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, segmented_option};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ContentFit, ControlSize, GpuTextureView, JustifySpec, LengthSpec,
    OverflowSpec, PositionSpec, RadiusTier, ScrollAxes, ScrollView, SegmentedControl,
    SegmentedOptionChosen, SemanticColorRole, Stack, TabOption, Tabs, TabsEvent, Thumbnail,
};
use nana_ui::theme::{BorderWidth, TextWeight, ThemeExpr, ThemeToken, TypeRole};

use crate::design::{
    BACK_ICON, CHECK_ICON, DOWNLOAD_ICON, HAIRLINE, PLAY_ICON, body_text, flat_hairline_row,
    ghost_button, hairline_divider, meta_text, muted_text, on_media_text, primary_button,
    quiet_badge, secondary_button, section_header, styled_text,
};
use crate::textures::{hero_slot, poster_slot};
use crate::views::send_action;

pub(crate) fn view(app: &AninekoApp) -> view::AnyView {
    let subject = app.active_detail_subject();
    let subject_id = subject.id;

    let backdrop_header = build_editorial_header(app);

    let current_collection = subject.collection;
    let collection_bar = view::widget(
        SegmentedControl::new()
            .label("Bangumi 收藏状态")
            .size(ControlSize::Small),
    )
    .children((
        collection_opt(subject_id, CollectionStatus::Wish, current_collection),
        collection_opt(subject_id, CollectionStatus::Watching, current_collection),
        collection_opt(subject_id, CollectionStatus::Done, current_collection),
        collection_opt(subject_id, CollectionStatus::OnHold, current_collection),
        collection_opt(subject_id, CollectionStatus::Dropped, current_collection),
    ));

    let active_tab_key = match app.detail_tab {
        DetailTab::EpisodesAndSources => "episodes",
        DetailTab::Overview => "overview",
    };
    let tabs = view::widget(
        Tabs::new(active_tab_key)
            .label("详情页签")
            .size(ControlSize::Small)
            .options([
                TabOption::new("episodes", "选集点格子与双源择优"),
                TabOption::new("overview", "番剧简介与元数据"),
            ]),
    )
    .on_cx::<TabsEvent>(|_, ev, cx| {
        if let TabsEvent::Select(val) = ev {
            let tab = if val.as_ref() == "overview" {
                DetailTab::Overview
            } else {
                DetailTab::EpisodesAndSources
            };
            send_action(cx, AppAction::SelectDetailTab(tab));
        }
    });

    let control_strip = view::widget(
        Stack::row(16.0)
            .width(LengthSpec::Fill)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.padding_bottom = Some(LengthSpec::Px(12.0));
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.theme.border_bottom_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((tabs, collection_bar));

    let tab_body: view::AnyView = match app.detail_tab {
        DetailTab::EpisodesAndSources => build_episodes_and_sources(app),
        DetailTab::Overview => build_overview_section(app),
    };

    let body = view::widget(
        Stack::column(20.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(32.0));
                l.padding_right = Some(LengthSpec::Px(32.0));
                l.padding_top = Some(LengthSpec::Px(20.0));
                l.padding_bottom = Some(LengthSpec::Px(36.0));
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((control_strip, tab_body));

    let root = view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .surface(SemanticColorRole::Background)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((backdrop_header, body));

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("番剧详情");
    {
        let layout = Arc::make_mut(&mut scroll.style.layout);
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(LengthSpec::Fill);
        layout.min_width = Some(LengthSpec::Px(0.0));
        layout.min_height = Some(LengthSpec::Px(0.0));
    }
    view::widget(scroll).children((root,)).into_any()
}

fn collection_opt(
    subject_id: u64,
    status: CollectionStatus,
    current: Option<CollectionStatus>,
) -> view::AnyView {
    segmented_option(status.label_zh())
        .selected(current == Some(status))
        .on_cx::<SegmentedOptionChosen>(move |_, _, cx| {
            send_action(cx, AppAction::SetSubjectCollection { subject_id, status });
        })
        .into_any()
}

fn build_editorial_header(app: &AninekoApp) -> view::AnyView {
    let subject = app.active_detail_subject();
    let subject_id = subject.id;
    let next_ep = subject
        .episodes
        .iter()
        .find(|e| e.status != EpisodeStatus::Watched && e.status != EpisodeStatus::Unaired)
        .or_else(|| subject.episodes.first());
    let next_ep_id = next_ep.map(|e| e.id);
    let next_ep_num = next_ep.map_or(1.0, |e| e.number);
    let unwatched = subject.unwatched_aired_count();

    let mut bg = GpuTextureView::new(hero_slot(subject.id));
    {
        let layout = Arc::make_mut(&mut bg.style.layout);
        layout.position = PositionSpec::Absolute;
        layout.offset_left = Some(LengthSpec::Px(0.0));
        layout.offset_top = Some(LengthSpec::Px(0.0));
        layout.width = Some(LengthSpec::Percent(100.0));
        layout.height = Some(LengthSpec::Percent(100.0));
    }

    let mut poster = Thumbnail::new(poster_slot(subject.id))
        .fit(ContentFit::Cover)
        .label(subject.display_title());
    {
        let layout = Arc::make_mut(&mut poster.style.layout);
        layout.width = Some(LengthSpec::Px(134.0));
        layout.height = Some(LengthSpec::Px(200.0));
        layout.flex_shrink = Some(0.0);
        poster.style.radius = Some(RadiusTier::Md);
    }

    let rank_text = subject
        .rank
        .map_or_else(String::new, |r| format!("  ·  Bangumi #{r}"));
    let meta = format!(
        "★ {:.1}{rank_text}  ·  {}  ·  首播 {}  ·  进度 {}/{} 话",
        subject.score,
        subject.studio.as_deref().unwrap_or("TV 动画"),
        subject.air_date,
        subject.watched_episodes,
        subject.total_episodes
    );

    let tags_row = view::widget(Stack::row(6.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .with(|r| {
            for tag in &subject.tags {
                r.add(quiet_badge(
                    tag,
                    SemanticColorRole::ModalScrim,
                    SemanticColorRole::OnMedia,
                ));
            }
        });

    let ctas = view::widget(Stack::row(10.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .children((
            view::widget(
                primary_button(
                    format!("续播第 {} 话（边下边播）", format_ep(next_ep_num)),
                    ControlSize::Medium,
                )
                .icon(PLAY_ICON),
            )
            .on_cx::<Activate>(move |_, _, cx| {
                send_action(
                    cx,
                    AppAction::PlayEpisode {
                        subject_id,
                        episode_id: next_ep_id,
                        source_id: None,
                    },
                );
            }),
            view::widget(
                secondary_button(format!("批量缓存未看集 ({unwatched})"), ControlSize::Medium)
                    .icon(DOWNLOAD_ICON),
            )
            .on_cx::<Activate>(move |_, _, cx| {
                send_action(cx, AppAction::BatchCacheUnwatched(subject_id));
            }),
            view::widget(secondary_button("返回首页", ControlSize::Small).icon(BACK_ICON))
                .on_cx::<Activate>(|_, _, cx| send_action(cx, AppAction::Navigate(Route::Home))),
        ));

    let info_col = view::widget(Stack::column(8.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.align_items = AlignSpec::Start;
    }))
    .children((
        view::widget(on_media_text(
            meta,
            TypeRole::Meta,
            TextWeight::Medium,
            Some(1),
        )),
        view::widget(on_media_text(
            subject.display_title(),
            TypeRole::Title,
            TextWeight::Bold,
            Some(1),
        )),
        view::widget(on_media_text(
            &subject.name,
            TypeRole::Meta,
            TextWeight::Regular,
            Some(1),
        )),
        tags_row,
        view::widget(on_media_text(
            &subject.summary,
            TypeRole::Body,
            TextWeight::Regular,
            Some(2),
        )),
        ctas,
    ));

    let content = view::widget(
        Stack::row(24.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(32.0));
                l.padding_right = Some(LengthSpec::Px(32.0));
                l.padding_top = Some(LengthSpec::Px(20.0));
                l.padding_bottom = Some(LengthSpec::Px(20.0));
            }),
    )
    .children((view::widget(poster), info_col));

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(250.0))
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.overflow_x = OverflowSpec::Hidden;
                l.overflow_y = OverflowSpec::Hidden;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((view::widget(bg), content))
    .into_any()
}

fn build_episodes_and_sources(app: &AninekoApp) -> view::AnyView {
    let subject = app.active_detail_subject();
    let subject_id = subject.id;
    let selected_ep = app.active_detail_episode();
    let selected_ep_id = selected_ep.map(|e| e.id);

    let legend = view::widget(Stack::row(8.0).with_layout(|l| l.align_items = AlignSpec::Center))
        .children((
            quiet_badge(
                "已看过",
                SemanticColorRole::Subtle,
                SemanticColorRole::Success,
            ),
            quiet_badge(
                "已缓存",
                SemanticColorRole::AccentSoft,
                SemanticColorRole::Accent,
            ),
            quiet_badge(
                "下载中",
                SemanticColorRole::WarningSoft,
                SemanticColorRole::Warning,
            ),
            quiet_badge("未看", SemanticColorRole::Subtle, SemanticColorRole::Text),
            quiet_badge(
                "未放送",
                SemanticColorRole::Subtle,
                SemanticColorRole::Faint,
            ),
        ));

    let ep_header = section_header(
        "五态点格子选集矩阵",
        "点击任意集数展开单集双源择优与点格子操作",
        legend,
    );

    let matrix = view::widget(
        Stack::column(8.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for chunk in subject.episodes.chunks(12) {
            let row =
                view::widget(Stack::row(8.0).with_layout(|l| l.align_items = AlignSpec::Center))
                    .with(|r| {
                        for ep in chunk {
                            r.add(episode_chip(ep, selected_ep_id == Some(ep.id)));
                        }
                    });
            col.add(row);
        }
    });

    let sources_panel: view::AnyView = if let Some(ep) = selected_ep {
        let ep_id = ep.id;
        let ep_num = ep.number;
        let ep_num_str = format_ep(ep_num);
        let is_watched = ep.status == EpisodeStatus::Watched;
        let next_status = if is_watched {
            EpisodeStatus::Unwatched
        } else {
            EpisodeStatus::Watched
        };
        let toggle_label = if is_watched {
            "取消已看过"
        } else {
            "标为已看过"
        };

        let ep_actions =
            view::widget(Stack::row(8.0).with_layout(|l| l.align_items = AlignSpec::Center))
                .children((
                    view::widget(
                        primary_button("边下边播（最优源）", ControlSize::Small).icon(PLAY_ICON),
                    )
                    .on_cx::<Activate>(move |_, _, cx| {
                        send_action(
                            cx,
                            AppAction::PlayEpisode {
                                subject_id,
                                episode_id: Some(ep_id),
                                source_id: None,
                            },
                        );
                    }),
                    view::widget(
                        secondary_button(toggle_label, ControlSize::Small).icon(CHECK_ICON),
                    )
                    .on_cx::<Activate>(move |_, _, cx| {
                        send_action(
                            cx,
                            AppAction::SetEpisodeStatus {
                                subject_id,
                                episode_id: ep_id,
                                status: next_status,
                            },
                        );
                    }),
                ));

        let src_header = section_header(
            &format!("第 {ep_num_str} 话 · {}", ep.display_title()),
            &format!(
                "当前状态：{} · 放送日 {} · 按偏好字幕组与清晰度综合打分排序",
                ep.status.label_zh(),
                ep.air_date.as_deref().unwrap_or("待定")
            ),
            ep_actions,
        );

        let ranked_sources = app.sources_for_episode(subject_id, Some(ep_num));
        let source_rows =
            view::widget(Stack::column(0.0).width(LengthSpec::Fill).with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }))
            .with(|list| {
                for src in ranked_sources {
                    let src_id = src.id.clone();
                    let src_uri = src.uri.clone();
                    let src_title = src.title.clone();
                    let proto_label = match src.protocol {
                        SourceProtocol::BitTorrent => "BT",
                        SourceProtocol::Http => "HTTP",
                        SourceProtocol::Hls => "HLS",
                    };
                    let size_str = src
                        .file_size_bytes
                        .map_or_else(|| "流媒体".into(), format_bytes);
                    let seeds_str = src
                        .seeders
                        .map_or_else(|| "直连秒播".into(), |s| format!("S:{s}"));
                    let reasons = src.score_reasons.join(" · ");

                    let row = view::widget(flat_hairline_row(12.0, 10.0)).children((
                        quiet_badge(
                            format!("{} 分", src.quality_score),
                            SemanticColorRole::AccentSoft,
                            SemanticColorRole::Accent,
                        ),
                        quiet_badge(
                            format!("{} · {proto_label}", src.provider),
                            SemanticColorRole::Subtle,
                            SemanticColorRole::Text,
                        ),
                        view::widget(Stack::column(2.0).with_layout(|l| {
                            l.flex_grow = Some(1.0);
                            l.min_width = Some(LengthSpec::Px(0.0));
                            l.align_items = AlignSpec::Stretch;
                        }))
                        .children((
                            view::widget(styled_text(
                                &src.title,
                                TypeRole::Body,
                                TextWeight::Medium,
                                None,
                                Some(1),
                            )),
                            view::widget(muted_text(format!(
                                "{size_str} · {seeds_str} · {reasons}"
                            ))),
                        )),
                        view::widget(primary_button("边下边播", ControlSize::Small))
                            .on_cx::<Activate>(move |_, _, cx| {
                                send_action(
                                    cx,
                                    AppAction::PlayEpisode {
                                        subject_id,
                                        episode_id: Some(ep_id),
                                        source_id: Some(src_id.clone()),
                                    },
                                );
                            }),
                        view::widget(ghost_button("加入下载", ControlSize::Small))
                            .on_cx::<Activate>(move |_, _, cx| {
                                send_action(
                                    cx,
                                    AppAction::EnqueueDownload(NewDownloadDraft {
                                        uri: src_uri.clone(),
                                        title_hint: src_title.clone(),
                                        subject_id: Some(subject_id),
                                        episode_number: Some(ep_num.round() as u32),
                                        intent: StorageIntent::PermanentLibrary,
                                        start_paused: false,
                                    }),
                                );
                            }),
                    ));
                    list.add(row);
                }
            });

        view::widget(Stack::column(8.0).width(LengthSpec::Fill).with_layout(|l| {
            l.align_items = AlignSpec::Stretch;
            l.min_width = Some(LengthSpec::Px(0.0));
        }))
        .children((src_header, source_rows))
        .into_any()
    } else {
        view::widget(Stack::column(0.0))
            .children((view::widget(muted_text("暂无选集信息")),))
            .into_any()
    };

    view::widget(
        Stack::column(18.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((ep_header, matrix, hairline_divider(), sources_panel))
    .into_any()
}

fn episode_chip(ep: &EpisodeInfo, selected: bool) -> view::AnyView {
    let ep_id = ep.id;
    let label = format!("{:02}", ep.number.round() as u32);
    let mut btn = Button::new(label)
        .kind(if selected {
            ButtonKind::Primary
        } else {
            ButtonKind::Subtle
        })
        .size(ControlSize::Small);
    let mut style = std::mem::take(&mut btn.style);
    {
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Px(46.0));
        layout.flex_shrink = Some(0.0);
    }
    if selected {
        style.background = Some(SemanticColorRole::Accent);
        style.foreground = Some(SemanticColorRole::OnMedia);
        style.border = Some(SemanticColorRole::Accent);
    } else {
        match ep.status {
            EpisodeStatus::Watched => {
                style.background = Some(SemanticColorRole::Subtle);
                style.foreground = Some(SemanticColorRole::Success);
                style.border = Some(SemanticColorRole::Success);
            }
            EpisodeStatus::Cached => {
                style.background = Some(SemanticColorRole::AccentSoft);
                style.foreground = Some(SemanticColorRole::Accent);
                style.border = Some(SemanticColorRole::Accent);
            }
            EpisodeStatus::Downloading => {
                style.background = Some(SemanticColorRole::WarningSoft);
                style.foreground = Some(SemanticColorRole::Warning);
                style.border = Some(SemanticColorRole::Warning);
            }
            EpisodeStatus::Unwatched => {
                style.background = Some(SemanticColorRole::Subtle);
                style.foreground = Some(SemanticColorRole::Text);
                style.border = Some(SemanticColorRole::BorderSoft);
            }
            EpisodeStatus::Unaired => {
                style.background = Some(SemanticColorRole::Background);
                style.foreground = Some(SemanticColorRole::Faint);
                style.border = Some(SemanticColorRole::BorderSoft);
                btn.disabled = true;
            }
        }
    }
    btn = btn.style(style);
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::SelectDetailEpisode(ep_id));
        })
        .into_any()
}

fn build_overview_section(app: &AninekoApp) -> view::AnyView {
    let subject = app.active_detail_subject();
    view::widget(
        Stack::column(14.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.max_width = Some(LengthSpec::Px(780.0));
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((
        section_header(
            "作品简介",
            "来自 Bangumi 番组计划",
            view::widget(Stack::row(0.0)),
        ),
        view::widget(body_text(&subject.summary)),
        hairline_divider(),
        view::widget(flat_hairline_row(16.0, 8.0)).children((
            view::widget(meta_text("动画制作", SemanticColorRole::Muted)),
            view::widget(body_text(subject.studio.as_deref().unwrap_or("未知"))),
        )),
        view::widget(flat_hairline_row(16.0, 8.0)).children((
            view::widget(meta_text("首播日期", SemanticColorRole::Muted)),
            view::widget(body_text(&subject.air_date)),
        )),
        view::widget(flat_hairline_row(16.0, 8.0)).children((
            view::widget(meta_text("Bangumi 评分", SemanticColorRole::Muted)),
            view::widget(body_text(format!(
                "★ {:.1}（排名 #{}）",
                subject.score,
                subject.rank.unwrap_or(0)
            ))),
        )),
    ))
    .into_any()
}
