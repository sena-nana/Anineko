//! Asked once, the first time an airing show is followed: what to do with its new episodes.

use anineko_app::{AninekoApp, FollowTarget, TrackingAction};
use anineko_core::RssRuleAction;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{Activate, ControlSize};

use crate::design::{primary_button, prose_text, secondary_button};
use crate::layout::{dialog_body, dialog_footer, info_block};
use crate::views::send_action;

pub(crate) fn build_follow_dialog_body(app: &AninekoApp) -> view::AnyView {
    let what = match app.tracking.follow_prompt {
        Some(FollowTarget::Subject(id)) => app.subject(id).map_or_else(
            || "这部番有新一话时怎么做？".to_owned(),
            |s| format!("《{}》有新一话时怎么做？", s.display_title()),
        ),
        _ => format!(
            "{} 部在看的番剧有新一话时怎么做？",
            app.unfollowed_airing().len()
        ),
    };
    view::widget(dialog_body())
        .children((
            view::widget(prose_text(what)),
            info_block("自动下载", "有资源就下载，下完通知你，点通知直接播放。"),
            info_block("仅提醒", "有资源就通知你，点通知边下边播，不占硬盘。"),
            view::widget(prose_text(
                "只问这一次，之后追的番都按这个来。可以在设置里改默认，也可以在详情页单独改某一部。看完、搁置或抛弃后自动停下。",
            )),
        ))
        .into_any()
}

pub(crate) fn build_follow_dialog_footer() -> view::AnyView {
    let choose = |mode| {
        move |_: &mut nana_ui::runtime::Button,
              _: &Activate,
              cx: &mut nana_ui::runtime::ViewContext<'_, nana_ui::runtime::Button>| {
            send_action(cx, TrackingAction::SetFollowMode(mode));
        }
    };
    let later = view::widget(secondary_button("先不用", ControlSize::Medium))
        .on_cx::<Activate>(|_, _, cx| send_action(cx, TrackingAction::CloseFollowPrompt));
    let notify = view::widget(secondary_button("仅提醒", ControlSize::Medium))
        .on_cx::<Activate>(choose(RssRuleAction::NotifyOnly));
    let download = view::widget(primary_button("自动下载", ControlSize::Medium))
        .on_cx::<Activate>(choose(RssRuleAction::AutoDownload));
    dialog_footer(
        Some(later.into_any()),
        vec![notify.into_any(), download.into_any()],
    )
}
