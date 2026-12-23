use crate::capsule::{CapsuleTabItem, capsule_tab_bar_fill};
use crate::design::{
    FOLDER_OPEN_ICON, LINK_ICON, body_text, muted_text, primary_button, secondary_button,
    styled_text,
};
use crate::dialogs::forms::{SOURCE_KINDS, SourceForm, source_kind_spec};
use crate::views::{PickPurpose, UiMsg, send_action};
use anineko_app::{AninekoApp, SourceAction, SourceDialogTab};
use nana_ui::runtime::view::{self, IntoView, footer_bar, signal, text_input};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, JustifySpec, LengthSpec, RadiusTier, SelectChanged,
    SemanticColorRole, Stack, TextChanged, TextInput,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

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
                    "输入兼容 Animeko 协议（schemaVersion: 2 · mediaSources）的远程订阅地址：",
                )),
                view::widget(muted_text(
                    "自动解析 json-api / rss / jellyfin / emby / webdav / alist / mikan / dmhy 等标准接口源。",
                )),
            ));

            let sub_url_input = text_input()
                .placeholder("https://raw.githubusercontent.com/.../sources.json")
                .model(form.sub_url)
                .on_cx::<TextChanged>(move |_, ev, _| {
                    if !ev.value.trim().is_empty() {
                        url_error.set(false);
                    }
                });
            let sub_url_err_hint = view::widget(styled_text(
                "请填写订阅 URL 地址（不能为空）",
                TypeRole::Meta,
                TextWeight::Medium,
                Some(SemanticColorRole::Danger),
                Some(1),
            ))
            .visible(url_error);

            view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Md)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .children((
                tabs,
                guide,
                view::widget(muted_text("订阅名称（可选）：")),
                text_input()
                    .placeholder("例如：自建在线源订阅")
                    .model(form.sub_name),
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
                cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::SourceJsonFile));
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
                    "粘贴 Animeko json-api / rss / mediaSources JSON 或单条数据源配置，或直接选择本地文件：",
                )),
                file_btn,
                text_input()
                    .placeholder(r#"{"schemaVersion":2,"mediaSources":[...]}"#)
                    .model(form.json),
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
                .label("数据源协议类型")
                .fit_options(true)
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

            let custom_url_err_hint = view::widget(styled_text(
                "请填写服务地址 URL（不能为空）",
                TypeRole::Meta,
                TextWeight::Medium,
                Some(SemanticColorRole::Danger),
                Some(1),
            ))
            .visible(url_error);

            let url_warn_text = styled_text(
                "地址应以 http:// 或 https:// 开头",
                TypeRole::Meta,
                TextWeight::Semibold,
                Some(SemanticColorRole::Warning),
                Some(1),
            );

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
                .model(form.key),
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
                    .model(form.user),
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
                text_input().placeholder("/Anime").model(form.root),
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
                if app.sources.editing_id.is_none() {
                    col.add(view::widget(muted_text(
                        "提示：Jellyfin、Emby、Alist、WebDAV、自定义 HTTP API 与 BT/RSS 源均可在下方直接配置；远程订阅与 JSON API 可在右侧标签页导入。",
                    )));
                }
                col.add(kind_select);
                col.add(view::widget(muted_text("显示名称：")));
                col.add(
                    text_input()
                        .placeholder("例如：我的 Jellyfin / 自建 Alist / 镜像源")
                        .model(form.name),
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

pub(crate) fn build_source_dialog_footer(app: &AninekoApp, form: SourceForm) -> view::AnyView {
    let cancel_btn =
        view::widget(secondary_button("取消", ControlSize::Small)).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, SourceAction::CloseSourceDialog);
        });

    let confirm_btn = match app.sources.dialog_tab {
        SourceDialogTab::AnimekoSubscription => {
            view::widget(primary_button("拉取并导入订阅", ControlSize::Small).icon(LINK_ICON))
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
            view::widget(primary_button("解析并导入规则", ControlSize::Small)).on_cx::<Activate>(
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
            view::widget(primary_button(save_label, ControlSize::Small)).on_cx::<Activate>(
                move |_, _, cx| {
                    if let Some(source) = form.build() {
                        send_action(cx, SourceAction::UpsertStreamingSource(source));
                    }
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
