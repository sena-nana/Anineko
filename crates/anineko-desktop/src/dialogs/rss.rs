use crate::design::{body_text, primary_button, secondary_button};
use crate::dialogs::forms::RssForm;
use crate::layout::{dialog_body, dialog_footer, field, field_checked, field_with_hint, split_row};
use crate::views::send_action;
use anineko_app::{AninekoApp, RssAction};
use nana_ui::runtime::view::{self, IntoView, switch, text_input};
use nana_ui::runtime::{Activate, ControlSize, LengthSpec, Stack, TextChanged};
use nana_ui::theme::SpacingRole;

pub(crate) fn build_rss_dialog_body(form: RssForm) -> view::AnyView {
    let name_error = form.name_error;
    let name_input = text_input()
        .placeholder("例如：葬送的芙莉莲 / Mikan 首页订阅")
        .model(form.name)
        .on_cx::<TextChanged>(move |_, ev, _| {
            if !ev.value.trim().is_empty() {
                name_error.set(false);
            }
        });
    let pair = |input: view::AnyView| {
        view::widget(Stack::row(0.0).with_layout(|l| {
            l.flex_grow = Some(1.0);
            l.flex_basis = Some(LengthSpec::Px(0.0));
            l.min_width = Some(LengthSpec::Px(0.0));
        }))
        .children((input,))
    };
    view::widget(dialog_body())
        .children((
            field_checked(
                "规则名称（必填）",
                move || name_error.get().then_some("请填写规则名称"),
                name_input,
            ),
            field_with_hint(
                "自定义 RSS / Atom URL",
                "留空则仅匹配单番 BT 聚合",
                text_input()
                    .placeholder("https://mikanani.me/RSS/Bangumi?bangumiId=...")
                    .model(form.url),
            ),
            field_with_hint(
                "包含正则",
                "可选，大小写不敏感",
                text_input()
                    .placeholder("例如：1080p|HEVC")
                    .model(form.include),
            ),
            field_with_hint(
                "排除正则",
                "可选，大小写不敏感",
                text_input()
                    .placeholder("例如：720p|CAM|合集")
                    .model(form.exclude),
            ),
            view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingRole::GroupInCard)
                    .width(LengthSpec::Fill),
            )
            .children((
                pair(field(
                    "偏好字幕组（可选）",
                    text_input().placeholder("LoliHouse").model(form.fansub),
                )),
                pair(field(
                    "偏好分辨率（可选）",
                    text_input().placeholder("1080p").model(form.resolution),
                )),
            )),
            split_row(
                view::widget(body_text("命中后自动下载入库（关闭则仅提醒）")),
                switch("").model(form.auto_download),
            ),
        ))
        .into_any()
}

pub(crate) fn build_rss_dialog_footer(app: &AninekoApp, form: RssForm) -> view::AnyView {
    let existing = app.rss.editing_rule.clone();
    let cancel_btn = view::widget(secondary_button("取消", ControlSize::Medium)).on_cx::<Activate>(
        |_, _, cx| {
            send_action(cx, RssAction::CloseRssRuleDialog);
        },
    );
    let save_btn = view::widget(primary_button("保存规则", ControlSize::Medium)).on_cx::<Activate>(
        move |_, _, cx| {
            if let Some(rule) = form.build(existing.clone()) {
                send_action(cx, RssAction::SaveRssRule(Box::new(rule)));
            }
        },
    );
    dialog_footer(None, vec![cancel_btn.into_any(), save_btn.into_any()])
}
