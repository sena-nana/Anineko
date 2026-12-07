use crate::design::{body_text, muted_text, primary_button, secondary_button, styled_text};
use crate::views::send_action;
use anineko_app::{AninekoApp, AppAction};
use anineko_core::{RssRuleAction, RssRuleKind};
use nana_ui::runtime::view::{self, IntoView, Signal, footer_bar, switch, text_input};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, JustifySpec, LengthSpec, SemanticColorRole, Stack,
    TextChanged,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_rss_dialog_body(
    name_sig: Signal<String>,
    name_err_sig: Signal<bool>,
    url_sig: Signal<String>,
    include_sig: Signal<String>,
    exclude_sig: Signal<String>,
    fansub_sig: Signal<String>,
    res_sig: Signal<String>,
    autodl_sig: Signal<bool>,
) -> view::AnyView {
    let name_input = text_input()
        .placeholder("例如：葬送的芙莉莲 / Mikan 首页订阅")
        .model(name_sig)
        .on_cx::<TextChanged>(move |_, ev, _| {
            if !ev.value.trim().is_empty() {
                name_err_sig.set(false);
            }
        });
    let name_err_hint = view::widget(styled_text(
        "请填写规则名称（必填）",
        TypeRole::Meta,
        TextWeight::Medium,
        Some(SemanticColorRole::Danger),
        Some(1),
    ))
    .visible(name_err_sig);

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
            .model(url_sig),
        view::widget(muted_text("包含正则（可选，大小写不敏感）：")),
        text_input()
            .placeholder("例如：1080p|HEVC")
            .model(include_sig),
        view::widget(muted_text("排除正则（可选，大小写不敏感）：")),
        text_input()
            .placeholder("例如：720p|CAM|合集")
            .model(exclude_sig),
        view::widget(muted_text("偏好字幕组 / 分辨率（可选）：")),
        view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Sm)
                .width(LengthSpec::Fill),
        )
        .children((
            text_input().placeholder("LoliHouse").model(fansub_sig),
            text_input().placeholder("1080p").model(res_sig),
        )),
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.justify_content = JustifySpec::SpaceBetween;
        }))
        .children((
            view::widget(body_text("命中后自动下载入库（关闭则仅提醒）")),
            switch("").model(autodl_sig),
        )),
    ))
    .into_any()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_rss_dialog_footer(
    app: &AninekoApp,
    name_sig: Signal<String>,
    name_err_sig: Signal<bool>,
    url_sig: Signal<String>,
    include_sig: Signal<String>,
    exclude_sig: Signal<String>,
    fansub_sig: Signal<String>,
    res_sig: Signal<String>,
    autodl_sig: Signal<bool>,
) -> view::AnyView {
    let existing = app.rss_editing_rule.clone();
    let cancel_btn =
        view::widget(secondary_button("取消", ControlSize::Small)).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AppAction::CloseRssRuleDialog);
        });
    let save_btn = view::widget(primary_button("保存规则", ControlSize::Small)).on_cx::<Activate>(
        move |_, _, cx| {
            let name = name_sig.get().trim().to_owned();
            if name.is_empty() {
                name_err_sig.set(true);
                return;
            }
            name_err_sig.set(false);
            let raw_url = url_sig.get().trim().to_owned();
            let include_regex = include_sig.get().trim().to_owned();
            let exclude_regex = exclude_sig.get().trim().to_owned();
            let fansub = fansub_sig.get().trim().to_owned();
            let res = res_sig.get().trim().to_owned();
            let autodl = autodl_sig.get();

            let mut rule = existing.clone().unwrap_or_default();
            rule.name = name;
            rule.rss_url = (!raw_url.is_empty()).then_some(raw_url);
            rule.include_regex = include_regex;
            rule.exclude_regex = exclude_regex;
            rule.preferred_fansub = (!fansub.is_empty()).then_some(fansub);
            rule.preferred_resolution = (!res.is_empty()).then_some(res);
            rule.action = if autodl {
                RssRuleAction::AutoDownload
            } else {
                RssRuleAction::NotifyOnly
            };
            if existing.is_none() && rule.rss_url.is_none() {
                rule.kind = RssRuleKind::GlobalFeed;
            }
            send_action(cx, AppAction::SaveRssRule(Box::new(rule)));
        },
    );
    view::widget(footer_bar().with_layout(|l| {
        l.justify_content = JustifySpec::End;
        l.align_items = AlignSpec::Center;
    }))
    .children((cancel_btn, save_btn))
    .into_any()
}
