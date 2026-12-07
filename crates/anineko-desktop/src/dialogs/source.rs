use crate::capsule::{CapsuleTabItem, capsule_tab_bar_fill};
use crate::design::{
    FOLDER_OPEN_ICON, LINK_ICON, body_text, muted_text, primary_button, secondary_button,
    styled_text,
};
use crate::views::{UiMsg, send_action};
use anineko_app::{AninekoApp, AppAction, RECOMMENDED_ONLINE_SUBSCRIPTIONS, SourceDialogTab};
use anineko_core::{StreamingSourceConfig, StreamingSourceKind};
use nana_ui::runtime::view::{self, IntoView, Signal, footer_bar, signal, text_input};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, JustifySpec, LengthSpec, RadiusTier, SelectChanged,
    SemanticColorRole, Stack, TextChanged, TextInput,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};
use std::sync::Arc;

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_source_dialog_body(
    app: &AninekoApp,
    sub_name_sig: Signal<String>,
    sub_url_sig: Signal<String>,
    url_err_sig: Signal<bool>,
    json_sig: Signal<String>,
    custom_kind_sig: Signal<Option<Arc<str>>>,
    custom_name_sig: Signal<String>,
    custom_url_sig: Signal<String>,
    custom_key_sig: Signal<String>,
    custom_user_sig: Signal<String>,
    custom_root_sig: Signal<String>,
) -> view::AnyView {
    let tabs = capsule_tab_bar_fill(
        SourceDialogTab::all()
            .into_iter()
            .map(|tab| CapsuleTabItem {
                label: tab.label_zh().into(),
                icon: None,
                active: app.source_dialog_tab == tab,
                on_select: Box::new(move |cx| {
                    send_action(cx, AppAction::SetSourceDialogTab(tab));
                }),
            })
            .collect(),
    );

    match app.source_dialog_tab {
        SourceDialogTab::AnimekoSubscription => {
            let guide = view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Xs)
                    .padding_step(SpacingStep::Md, SpacingStep::Md)
                    .width(LengthSpec::Fill)
                    .surface(SemanticColorRole::Subtle)
                    .radius(RadiusTier::Md)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Stretch;
                    }),
            )
            .children((
                view::widget(body_text(
                    "输入遵守 Animeko 协议（schemaVersion: 2 · mediaSources）或 Kazumi 仓库 index.json 的远程订阅地址：",
                )),
                view::widget(muted_text(
                    "自动解析 web-selector / json-api / rss / jellyfin / emby / mikan / dmhy 与 Kazumi 规则。",
                )),
            ));

            let presets_card = view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Xs)
                    .padding_step(SpacingStep::Md, SpacingStep::Md)
                    .width(LengthSpec::Fill)
                    .surface(SemanticColorRole::Subtle)
                    .radius(RadiusTier::Md)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Stretch;
                    }),
            )
            .with(|col| {
                col.add(view::widget(styled_text(
                    "推荐社区在线源（点击立即导入）",
                    TypeRole::Meta,
                    TextWeight::Semibold,
                    None,
                    Some(1),
                )));
                for preset in RECOMMENDED_ONLINE_SUBSCRIPTIONS {
                    let preset_name = preset.name.to_owned();
                    let preset_url = preset.url.to_owned();
                    let row = view::widget(
                        Stack::row(0.0)
                            .gap_step(SpacingStep::Sm)
                            .width(LengthSpec::Fill)
                            .with_layout(|l| {
                                l.align_items = AlignSpec::Center;
                                l.justify_content = JustifySpec::SpaceBetween;
                            }),
                    )
                    .children((
                        view::widget(Stack::column(0.0).gap_step(SpacingStep::Xxs).with_layout(
                            |l| {
                                l.flex_grow = Some(1.0);
                                l.min_width = Some(LengthSpec::Px(0.0));
                            },
                        ))
                        .children((
                            view::widget(body_text(preset.name)),
                            view::widget(muted_text(preset.description)),
                        )),
                        view::widget(
                            secondary_button("一键导入", ControlSize::Small).icon(LINK_ICON),
                        )
                        .on_cx::<Activate>(move |_, _, cx| {
                            send_action(
                                cx,
                                AppAction::AddSourceSubscription {
                                    name: preset_name.clone(),
                                    url: preset_url.clone(),
                                },
                            );
                        }),
                    ));
                    col.add(row);
                }
            });

            let sub_url_input = text_input()
                .placeholder("https://raw.githubusercontent.com/.../sources.json")
                .model(sub_url_sig)
                .on_cx::<TextChanged>(move |_, ev, _| {
                    if !ev.value.trim().is_empty() {
                        url_err_sig.set(false);
                    }
                });
            let sub_url_err_hint = view::widget(styled_text(
                "请填写订阅 URL 地址（不能为空）",
                TypeRole::Meta,
                TextWeight::Medium,
                Some(SemanticColorRole::Danger),
                Some(1),
            ))
            .visible(url_err_sig);

            view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Md)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .children((
                tabs,
                presets_card,
                guide,
                view::widget(muted_text("订阅名称（可选）：")),
                text_input()
                    .placeholder("例如：Animeko 社区精选源")
                    .model(sub_name_sig),
                view::widget(muted_text("订阅 JSON URL（必填）：")),
                sub_url_input,
                sub_url_err_hint,
            ))
            .into_any()
        }
        SourceDialogTab::RuleJson => {
            let file_btn = view::widget(
                secondary_button("选择本地 .json 文件导入", ControlSize::Small)
                    .icon(FOLDER_OPEN_ICON),
            )
            .on_cx::<Activate>(|_, _, cx| {
                cx.dispatch_program_all(UiMsg::PickSourceJsonFile);
            });

            view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Md)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .children((
                tabs,
                view::widget(muted_text(
                    "粘贴 Animeko mediaSources JSON、单条数据源 JSON 或 Kazumi 规则 JSON，或直接选择本地文件：",
                )),
                file_btn,
                text_input()
                    .placeholder(r#"{"schemaVersion":2,"mediaSources":[...]} 或 Kazumi JSON"#)
                    .model(json_sig),
            ))
            .into_any()
        }
        SourceDialogTab::CustomServer => {
            let init_kind = custom_kind_sig
                .get()
                .unwrap_or_else(|| Arc::<str>::from("jellyfin"));
            let show_key_sig = signal(matches!(
                init_kind.as_ref(),
                "jellyfin" | "emby" | "webdav" | "alist" | "custom_api"
            ));
            let show_user_sig =
                signal(matches!(init_kind.as_ref(), "jellyfin" | "emby" | "webdav"));
            let show_root_sig = signal(matches!(init_kind.as_ref(), "webdav" | "alist"));
            let url_warning_sig = signal({
                let u = custom_url_sig.get();
                let t = u.trim();
                !t.is_empty() && !t.starts_with("http://") && !t.starts_with("https://")
            });

            let kind_select = nana_ui::runtime::view::select()
                .label("数据源协议类型")
                .fit_options(true)
                .options(vec![
                    nana_ui::runtime::SelectOption::new("jellyfin", "Jellyfin 媒体库"),
                    nana_ui::runtime::SelectOption::new("emby", "Emby 媒体库"),
                    nana_ui::runtime::SelectOption::new("webdav", "WebDAV 网盘"),
                    nana_ui::runtime::SelectOption::new("alist", "Alist 挂载网盘"),
                    nana_ui::runtime::SelectOption::new("custom_api", "自定义 HTTP 接口"),
                    nana_ui::runtime::SelectOption::new("rss", "通用 RSS / Atom 订阅"),
                    nana_ui::runtime::SelectOption::new("mikan", "Mikan 镜像站"),
                    nana_ui::runtime::SelectOption::new("dmhy", "DMHY 镜像站"),
                    nana_ui::runtime::SelectOption::new("animes_garden", "Animes.Garden 镜像源"),
                    nana_ui::runtime::SelectOption::new("acg_rip", "ACG.RIP BT 源"),
                    nana_ui::runtime::SelectOption::new("nyaa", "Nyaa BT 源"),
                    nana_ui::runtime::SelectOption::new("bangumi_moe", "萌番组 Bangumi.moe"),
                    nana_ui::runtime::SelectOption::new("kisssub", "爱恋 / 漫猫 RSS 源"),
                ])
                .model(custom_kind_sig)
                .on_cx::<SelectChanged>(move |_, ev, _| {
                    let k = ev.value.as_ref();
                    show_key_sig.set(matches!(
                        k,
                        "jellyfin" | "emby" | "webdav" | "alist" | "custom_api"
                    ));
                    show_user_sig.set(matches!(k, "jellyfin" | "emby" | "webdav"));
                    show_root_sig.set(matches!(k, "webdav" | "alist"));
                });

            let url_input = text_input()
                .placeholder("https://nas.example:8096 或 https://api.example/search?q={keyword}&ep={episode}")
                .model(custom_url_sig)
                .on_cx::<TextChanged>(move |_, ev, _| {
                    let t = ev.value.trim();
                    if !t.is_empty() {
                        url_err_sig.set(false);
                    }
                    url_warning_sig.set(
                        !t.is_empty() && !t.starts_with("http://") && !t.starts_with("https://"),
                    );
                });

            let custom_url_err_hint = view::widget(styled_text(
                "请填写服务地址 URL（不能为空）",
                TypeRole::Meta,
                TextWeight::Medium,
                Some(SemanticColorRole::Danger),
                Some(1),
            ))
            .visible(url_err_sig);

            let mut url_warn_text = styled_text(
                "地址应以 http:// 或 https:// 开头",
                TypeRole::Meta,
                TextWeight::Semibold,
                Some(SemanticColorRole::Warning),
                Some(1),
            );
            let _ = &mut url_warn_text;

            let key_section = view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Xs)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .children((
                view::widget(muted_text("API Key / Token / 密码（可选）：")),
                view::widget(
                    TextInput::new("")
                        .secure(true)
                        .placeholder("Jellyfin/Emby API Key、Alist Token 或 WebDAV 密码"),
                )
                .model(custom_key_sig),
            ))
            .visible(show_key_sig);

            let user_section = view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Xs)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .children((
                view::widget(muted_text(
                    "用户名 / User ID（WebDAV 用户名或 Jellyfin UserId，可选）：",
                )),
                text_input()
                    .placeholder("WebDAV 用户名 / Jellyfin UserId")
                    .model(custom_user_sig),
            ))
            .visible(show_user_sig);

            let root_section = view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Xs)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .children((
                view::widget(muted_text("根目录路径（WebDAV / Alist 可选，默认 /）：")),
                text_input().placeholder("/Anime").model(custom_root_sig),
            ))
            .visible(show_root_sig);

            view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Sm)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .with(|col| {
                col.add(tabs);
                if app.source_editing_id.is_none() {
                    col.add(view::widget(muted_text(
                        "提示：Animeko 规则与 Kazumi 订阅可在前两个标签页导入；以下配置仅展示当前协议所需字段。",
                    )));
                }
                col.add(kind_select);
                col.add(view::widget(muted_text("显示名称：")));
                col.add(
                    text_input()
                        .placeholder("例如：我的 Jellyfin / 自建 Alist / 镜像源")
                        .model(custom_name_sig),
                );
                col.add(view::widget(muted_text(
                    "服务地址 / 接口模板 URL（支持 {keyword} / {episode}）：",
                )));
                col.add(url_input);
                col.add(view::widget(url_warn_text).visible(url_warning_sig));
                col.add(custom_url_err_hint);
                col.add(key_section);
                col.add(user_section);
                col.add(root_section);
            })
            .into_any()
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_source_dialog_footer(
    app: &AninekoApp,
    sub_name_sig: Signal<String>,
    sub_url_sig: Signal<String>,
    url_err_sig: Signal<bool>,
    json_sig: Signal<String>,
    custom_kind_sig: Signal<Option<Arc<str>>>,
    custom_name_sig: Signal<String>,
    custom_url_sig: Signal<String>,
    custom_key_sig: Signal<String>,
    custom_user_sig: Signal<String>,
    custom_root_sig: Signal<String>,
) -> view::AnyView {
    let cancel_btn =
        view::widget(secondary_button("取消", ControlSize::Small)).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AppAction::CloseSourceDialog);
        });

    let confirm_btn = match app.source_dialog_tab {
        SourceDialogTab::AnimekoSubscription => {
            view::widget(primary_button("拉取并导入订阅", ControlSize::Small).icon(LINK_ICON))
                .on_cx::<Activate>(move |_, _, cx| {
                let name = sub_name_sig.get();
                let url = sub_url_sig.get();
                if url.trim().is_empty() {
                    url_err_sig.set(true);
                    return;
                }
                url_err_sig.set(false);
                send_action(cx, AppAction::AddSourceSubscription { name, url });
            })
        }
        SourceDialogTab::RuleJson => {
            view::widget(primary_button("解析并导入规则", ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    let raw = json_sig.get();
                    send_action(cx, AppAction::ImportSourcesFromJson(raw));
                },
            )
        }
        SourceDialogTab::CustomServer => {
            let save_label = if app.source_editing_id.is_some() {
                "保存修改"
            } else {
                "添加并立即启用"
            };
            view::widget(primary_button(save_label, ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    let kind_code = custom_kind_sig
                        .get()
                        .unwrap_or_else(|| Arc::<str>::from("jellyfin"));
                    let raw_url = custom_url_sig.get().trim().to_owned();
                    if raw_url.is_empty() {
                        url_err_sig.set(true);
                        return;
                    }
                    url_err_sig.set(false);
                    let raw_name = custom_name_sig.get().trim().to_owned();
                    let key_val = {
                        let k = custom_key_sig.get();
                        let t = k.trim().to_owned();
                        (!t.is_empty()).then_some(t)
                    };
                    let user_val = {
                        let u = custom_user_sig.get();
                        let t = u.trim().to_owned();
                        (!t.is_empty()).then_some(t)
                    };
                    let root_val = {
                        let r = custom_root_sig.get();
                        let t = r.trim().to_owned();
                        if t.is_empty() { "/".into() } else { t }
                    };

                    let (default_name, tier, kind) = match kind_code.as_ref() {
                        "emby" => (
                            "Emby 媒体库",
                            0,
                            StreamingSourceKind::Emby {
                                server_url: raw_url.clone(),
                                api_key: key_val.unwrap_or_default(),
                                user_id: user_val,
                            },
                        ),
                        "webdav" => (
                            "WebDAV 网盘",
                            0,
                            StreamingSourceKind::WebDav {
                                base_url: raw_url.clone(),
                                username: user_val,
                                password: key_val,
                                root_path: root_val,
                            },
                        ),
                        "alist" => (
                            "Alist 网盘",
                            0,
                            StreamingSourceKind::Alist {
                                server_url: raw_url.clone(),
                                token: key_val,
                                root_path: root_val,
                            },
                        ),
                        "custom_api" => (
                            "自定义 HTTP API",
                            1,
                            StreamingSourceKind::CustomHttpApi {
                                endpoint_url: raw_url.clone(),
                                api_key: key_val,
                                headers: Vec::new(),
                            },
                        ),
                        "rss" => (
                            "自定义 RSS 源",
                            2,
                            StreamingSourceKind::GenericRss {
                                feed_url: raw_url.clone(),
                            },
                        ),
                        "mikan" => (
                            "Mikan 镜像站",
                            2,
                            StreamingSourceKind::Mikan {
                                base_url: raw_url.clone(),
                            },
                        ),
                        "dmhy" => (
                            "DMHY 镜像站",
                            2,
                            StreamingSourceKind::Dmhy {
                                base_url: raw_url.clone(),
                            },
                        ),
                        "animes_garden" => (
                            "Animes.Garden 镜像 API",
                            2,
                            StreamingSourceKind::AnimesGarden {
                                base_url: raw_url.clone(),
                            },
                        ),
                        "acg_rip" => (
                            "ACG.RIP",
                            2,
                            StreamingSourceKind::AcgRip {
                                base_url: raw_url.clone(),
                            },
                        ),
                        "nyaa" => (
                            "Nyaa",
                            2,
                            StreamingSourceKind::Nyaa {
                                base_url: raw_url.clone(),
                            },
                        ),
                        "bangumi_moe" => (
                            "萌番组 (Bangumi.moe)",
                            2,
                            StreamingSourceKind::BangumiMoe {
                                base_url: raw_url.clone(),
                            },
                        ),
                        "kisssub" => (
                            "爱恋/漫猫 RSS",
                            2,
                            StreamingSourceKind::Kisssub {
                                base_url: raw_url.clone(),
                            },
                        ),
                        _ => (
                            "Jellyfin 媒体库",
                            0,
                            StreamingSourceKind::Jellyfin {
                                server_url: raw_url.clone(),
                                api_key: key_val.unwrap_or_default(),
                                user_id: user_val,
                            },
                        ),
                    };

                    let final_name = if raw_name.is_empty() {
                        default_name.to_owned()
                    } else {
                        raw_name
                    };
                    let ts = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or(0);
                    let id = format!("custom-{kind_code}-{ts}");

                    send_action(
                        cx,
                        AppAction::UpsertStreamingSource(StreamingSourceConfig {
                            id,
                            name: final_name,
                            enabled: true,
                            tier,
                            tags: Vec::new(),
                            subscription_url: None,
                            kind,
                        }),
                    );
                },
            )
        }
    };

    view::widget(footer_bar().with_layout(|l| {
        l.justify_content = JustifySpec::End;
        l.align_items = AlignSpec::Center;
    }))
    .children((cancel_btn, confirm_btn))
    .into_any()
}
