use crate::capsule::{CapsuleTabItem, capsule_tab_bar_fill};
use crate::design::{FOLDER_OPEN_ICON, LINK_ICON, primary_button, prose_text, secondary_button};
use crate::dialogs::forms::{SOURCE_KINDS, SourceForm, source_kind_spec};
use crate::layout::{
    buttons, column, dialog_body, dialog_footer, field, field_checked, field_with_hint, info_block,
};
use crate::views::{PickPurpose, UiMsg, send_action};
use anineko_app::{AninekoApp, SourceAction, SourceDialogTab};
use nana_ui::runtime::view::{self, IntoView, Signal, signal, text_input};
use nana_ui::runtime::{Activate, ControlSize, SelectChanged, TextChanged, TextInput};
use nana_ui::theme::SpacingRole;

pub(crate) fn build_source_dialog_body(app: &AninekoApp, form: SourceForm) -> view::AnyView {
    let url_error = form.url_error;
    let tabs = capsule_tab_bar_fill(
        SourceDialogTab::all()
            .into_iter()
            .map(|tab| CapsuleTabItem {
                label: tab.label_zh().into(),
                icon: None,
                active: app.sources.dialog_tab == tab,
                on_select: Box::new(move |cx| {
                    send_action(cx, SourceAction::SetSourceDialogTab(tab));
                }),
            })
            .collect(),
    );

    match app.sources.dialog_tab {
        SourceDialogTab::AnimekoSubscription => {
            let guide = info_block(
                "兼容 Animeko 协议的远程订阅（schemaVersion: 2 · mediaSources）",
                "自动解析 json-api / rss / jellyfin / emby / webdav / alist / mikan / dmhy 等标准接口源。",
            );

            let sub_url_input = text_input()
                .placeholder("https://raw.githubusercontent.com/.../sources.json")
                .model(form.sub_url)
                .on_cx::<TextChanged>(move |_, ev, _| {
                    if !ev.value.trim().is_empty() {
                        url_error.set(false);
                    }
                });

            view::widget(dialog_body())
                .children((
                    tabs,
                    guide,
                    field(
                        "订阅名称（可选）",
                        text_input()
                            .placeholder("例如：自建在线源订阅")
                            .model(form.sub_name),
                    ),
                    field_checked(
                        "订阅 JSON URL（必填）",
                        move || url_error.get().then_some("请填写订阅 URL 地址"),
                        sub_url_input,
                    ),
                ))
                .into_any()
        }
        SourceDialogTab::RuleJson => {
            let file_btn = view::widget(
                secondary_button("选择本地 .json 文件导入", ControlSize::Small)
                    .icon(FOLDER_OPEN_ICON),
            )
            .on_cx::<Activate>(|_, _, cx| {
                cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::SourceJsonFile));
            });

            view::widget(dialog_body())
                .children((
                    tabs,
                    field_with_hint(
                        "数据源 JSON",
                        "Animeko json-api / rss / mediaSources JSON，或单条数据源配置",
                        text_input()
                            .placeholder(r#"{"schemaVersion":2,"mediaSources":[...]}"#)
                            .model(form.json),
                    ),
                    view::widget(buttons()).children((file_btn,)),
                ))
                .into_any()
        }
        SourceDialogTab::CustomServer => {
            let fields = form.kind_spec().fields;
            let show_key_sig = signal(fields.key);
            let show_user_sig = signal(fields.user);
            let show_root_sig = signal(fields.root);
            let url_warning_sig = signal({
                let u = form.url.get();
                let t = u.trim();
                !t.is_empty() && !t.starts_with("http://") && !t.starts_with("https://")
            });

            let kind_select = nana_ui::runtime::view::select()
                .options(
                    SOURCE_KINDS
                        .iter()
                        .map(|spec| {
                            nana_ui::runtime::SelectOption::new(spec.code, spec.option_label)
                        })
                        .collect::<Vec<_>>(),
                )
                .model(form.kind)
                .on_cx::<SelectChanged>(move |_, ev, _| {
                    let fields = source_kind_spec(ev.value.as_ref()).fields;
                    show_key_sig.set(fields.key);
                    show_user_sig.set(fields.user);
                    show_root_sig.set(fields.root);
                });

            let url_input = text_input()
                .placeholder("https://nas.example:8096 或 https://api.example/search?q={keyword}&ep={episode}")
                .model(form.url)
                .on_cx::<TextChanged>(move |_, ev, _| {
                    let t = ev.value.trim();
                    if !t.is_empty() {
                        url_error.set(false);
                    }
                    url_warning_sig.set(
                        !t.is_empty() && !t.starts_with("http://") && !t.starts_with("https://"),
                    );
                });

            let optional = |shown: Signal<bool>, field: view::AnyView| {
                view::widget(column(SpacingRole::Label))
                    .children((field,))
                    .visible(shown)
            };
            let key_section = optional(
                show_key_sig,
                field(
                    "API Key / Token / 密码（可选）",
                    view::widget(
                        TextInput::new("")
                            .secure(true)
                            .placeholder("Jellyfin/Emby API Key、Alist Token 或 WebDAV 密码"),
                    )
                    .model(form.key),
                ),
            );
            let user_section = optional(
                show_user_sig,
                field(
                    "用户名 / User ID（可选）",
                    text_input()
                        .placeholder("WebDAV 用户名 / Jellyfin UserId")
                        .model(form.user),
                ),
            );
            let root_section = optional(
                show_root_sig,
                field_with_hint(
                    "根目录路径（可选）",
                    "默认 /",
                    text_input().placeholder("/Anime").model(form.root),
                ),
            );

            view::widget(dialog_body())
                .with(|col| {
                    col.add(tabs);
                    if app.sources.editing_id.is_none() {
                        col.add(view::widget(prose_text(
                            "Jellyfin、Emby、Alist、WebDAV、自定义 HTTP API 与 BT/RSS 源均可在此直接配置；远程订阅与 JSON API 见另外两个标签页。",
                        )));
                    }
                    col.add(field("数据源协议类型", kind_select));
                    col.add(field(
                        "显示名称",
                        text_input()
                            .placeholder("例如：我的 Jellyfin / 自建 Alist / 镜像源")
                            .model(form.name),
                    ));
                    col.add(field_checked(
                        "服务地址 / 接口模板 URL（支持 {keyword} / {episode}）",
                        move || {
                            if url_error.get() {
                                Some("请填写服务地址 URL")
                            } else if url_warning_sig.get() {
                                Some("地址应以 http:// 或 https:// 开头")
                            } else {
                                None
                            }
                        },
                        url_input,
                    ));
                    col.add(key_section);
                    col.add(user_section);
                    col.add(root_section);
                })
                .into_any()
        }
    }
}

pub(crate) fn build_source_dialog_footer(app: &AninekoApp, form: SourceForm) -> view::AnyView {
    let cancel_btn = view::widget(secondary_button("取消", ControlSize::Medium)).on_cx::<Activate>(
        |_, _, cx| {
            send_action(cx, SourceAction::CloseSourceDialog);
        },
    );

    let confirm_btn = match app.sources.dialog_tab {
        SourceDialogTab::AnimekoSubscription => {
            view::widget(primary_button("拉取并导入订阅", ControlSize::Medium).icon(LINK_ICON))
                .on_cx::<Activate>(move |_, _, cx| {
                let name = form.sub_name.get();
                let url = form.sub_url.get();
                if url.trim().is_empty() {
                    form.url_error.set(true);
                    return;
                }
                form.url_error.set(false);
                send_action(cx, SourceAction::AddSourceSubscription { name, url });
            })
        }
        SourceDialogTab::RuleJson => {
            view::widget(primary_button("解析并导入规则", ControlSize::Medium)).on_cx::<Activate>(
                move |_, _, cx| {
                    let raw = form.json.get();
                    send_action(cx, SourceAction::ImportSourcesFromJson(raw));
                },
            )
        }
        SourceDialogTab::CustomServer => {
            let save_label = if app.sources.editing_id.is_some() {
                "保存修改"
            } else {
                "添加并立即启用"
            };
            view::widget(primary_button(save_label, ControlSize::Medium)).on_cx::<Activate>(
                move |_, _, cx| {
                    if let Some(source) = form.build() {
                        send_action(cx, SourceAction::UpsertStreamingSource(source));
                    }
                },
            )
        }
    };

    dialog_footer(None, vec![cancel_btn.into_any(), confirm_btn.into_any()])
}
