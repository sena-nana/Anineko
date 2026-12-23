use crate::design::{body_text, muted_text, primary_button, secondary_button, styled_text};
use crate::dialogs::forms::RssForm;
use crate::views::send_action;
use anineko_app::{AninekoApp, RssAction};
use nana_ui::runtime::view::{self, IntoView, footer_bar, switch, text_input};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, JustifySpec, LengthSpec, SemanticColorRole, Stack,
    TextChanged,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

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
    let name_err_hint = view::widget(styled_text(
        "请填写规则名称（必填）",
        TypeRole::Meta,
        TextWeight::Medium,
        Some(SemanticColorRole::Danger),
        Some(1),
    ))
    .visible(name_error);

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((
        view::widget(muted_text("规则名称（必填）：")),
        name_input,
        name_err_hint,
        view::widget(muted_text(
            "自定义 RSS / Atom URL（留空则仅匹配单番 BT 聚合）：",
        )),
        text_input()
            .placeholder("https://mikanani.me/RSS/Bangumi?bangumiId=...")
            .model(form.url),
        view::widget(muted_text("包含正则（可选，大小写不敏感）：")),
        text_input()
            .placeholder("例如：1080p|HEVC")
            .model(form.include),
        view::widget(muted_text("排除正则（可选，大小写不敏感）：")),
        text_input()
            .placeholder("例如：720p|CAM|合集")
            .model(form.exclude),
        view::widget(muted_text("偏好字幕组 / 分辨率（可选）：")),
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Sm)
                .width(LengthSpec::Fill),
        )
        .children((
            text_input().placeholder("LoliHouse").model(form.fansub),
            text_input().placeholder("1080p").model(form.resolution),
        )),
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.justify_content = JustifySpec::SpaceBetween;
        }))
        .children((
            view::widget(body_text("命中后自动下载入库（关闭则仅提醒）")),
            switch("").model(form.auto_download),
        )),
    ))
    .into_any()
}

pub(crate) fn build_rss_dialog_footer(app: &AninekoApp, form: RssForm) -> view::AnyView {
    let existing = app.rss.editing_rule.clone();
    let cancel_btn =
        view::widget(secondary_button("取消", ControlSize::Small)).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, RssAction::CloseRssRuleDialog);
        });
    let save_btn = view::widget(primary_button("保存规则", ControlSize::Small)).on_cx::<Activate>(
        move |_, _, cx| {
            if let Some(rule) = form.build(existing.clone()) {
                send_action(cx, RssAction::SaveRssRule(Box::new(rule)));
            }
        },
    );
    view::widget(footer_bar().with_layout(|l| {
        l.justify_content = JustifySpec::End;
        l.align_items = AlignSpec::Center;
    }))
    .children((cancel_btn, save_btn))
    .into_any()
}
