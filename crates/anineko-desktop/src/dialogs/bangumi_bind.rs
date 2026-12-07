use std::collections::HashSet;
use std::sync::Arc;

use anineko_app::{AninekoApp, AppAction, is_synthetic_local_subject_id};
use nana_ui::runtime::view::{self, IntoView, empty_state, footer_bar, signal};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, JustifySpec, LengthSpec, ScrollAxes, ScrollView,
    SemanticColorRole, Stack, TextChanged, TextInput, WhiteSpaceSpec,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

use crate::capsule::subtle_row;
use crate::design::{
    CHECK_ICON, LINK_ICON, SEARCH_ICON, TRASH_ICON, muted_text, primary_button, quiet_badge,
    secondary_button, styled_text,
};
use crate::views::send_action;

pub(crate) fn build_bangumi_bind_dialog_body(app: &AninekoApp) -> view::AnyView {
    let Some(group_key) = app.bangumi_bind_dialog_group.clone() else {
        return empty_state("未选择待关联的本地番剧分组")
            .icon(LINK_ICON)
            .into_any();
    };

    let query_sig = signal(app.bangumi_bind_query.clone());
    let mut search_input = TextInput::new("")
        .placeholder("输入番剧名称检索 Bangumi 条目…")
        .size(ControlSize::Medium);
    Arc::make_mut(&mut search_input.style.layout).flex_grow = Some(1.0);

    let search_bar = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .children((
        view::widget(search_input)
            .model(query_sig)
            .on_cx::<TextChanged>(|_, ev, cx| {
                send_action(cx, AppAction::SetBangumiBindQuery(ev.value.to_string()));
            }),
        view::widget(primary_button("检索", ControlSize::Small).icon(SEARCH_ICON))
            .on_cx::<Activate>(move |_, _, cx| {
                send_action(cx, AppAction::SetBangumiBindQuery(query_sig.get()));
            }),
    ));

    let needle = app.bangumi_bind_query.trim().to_lowercase();
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for &sid in &app.command_palette_remote_results {
        if !is_synthetic_local_subject_id(sid)
            && seen.insert(sid)
            && let Some(sub) = app.subject(sid)
        {
            candidates.push(sub);
        }
    }
    for sub in &app.catalog.subjects {
        if is_synthetic_local_subject_id(sub.id) || seen.contains(&sub.id) {
            continue;
        }
        let matches = needle.is_empty()
            || sub.name.to_lowercase().contains(&needle)
            || sub.name_cn.to_lowercase().contains(&needle)
            || sub.tags.iter().any(|t| t.to_lowercase().contains(&needle));
        if matches && seen.insert(sub.id) {
            candidates.push(sub);
            if candidates.len() >= 20 {
                break;
            }
        }
    }

    let rows = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        if candidates.is_empty() {
            col.add(
                empty_state("暂无匹配的 Bangumi 条目，可修改关键词搜索")
                    .icon(SEARCH_ICON)
                    .into_any(),
            );
            return;
        }
        for sub in candidates {
            let sid = sub.id;
            let key_for_bind = group_key.clone();
            let meta = format!(
                "{} · ★ {:.1} · {} 话",
                if sub.air_date.is_empty() {
                    "未知年份"
                } else {
                    &sub.air_date
                },
                sub.score,
                sub.total_episodes
            );
            let left = view::widget(Stack::column(0.0).gap_step(SpacingStep::Xxs).with_layout(
                |l| {
                    l.flex_grow = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                },
            ))
            .children((
                view::widget(styled_text(
                    sub.display_title(),
                    TypeRole::Body,
                    TextWeight::Semibold,
                    None,
                    Some(1),
                )),
                view::widget(muted_text(meta)),
            ));

            let mut bind_btn = primary_button("关联", ControlSize::Small).icon(CHECK_ICON);
            Arc::make_mut(&mut bind_btn.style.layout).white_space = WhiteSpaceSpec::Nowrap;
            let right = view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }))
            .children((
                quiet_badge(
                    format!("#{sid}"),
                    SemanticColorRole::Surface,
                    SemanticColorRole::Muted,
                ),
                view::widget(bind_btn).on_cx::<Activate>(move |_, _, cx| {
                    send_action(
                        cx,
                        AppAction::BindLocalGroupToBangumi {
                            group_key: key_for_bind.clone(),
                            subject_id: sid,
                        },
                    );
                }),
            ));

            col.add(
                view::widget(subtle_row(
                    SpacingStep::Md,
                    SpacingStep::Sm,
                    SpacingStep::Xs,
                ))
                .children((left, right)),
            );
        }
    });

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("Bangumi 条目检索");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.max_height = Some(LengthSpec::Px(340.0));
    }

    let hint = app
        .find_local_library_group(&group_key)
        .map(|g| format!("正在为「{}」匹配 Bangumi 番剧元数据与封面", g.title))
        .unwrap_or_else(|| "手动指定对应 Bangumi 条目".to_owned());

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((
        view::widget(muted_text(hint)),
        search_bar,
        view::widget(scroll).children((rows,)),
    ))
    .into_any()
}

pub(crate) fn build_bangumi_bind_dialog_footer(app: &AninekoApp) -> view::AnyView {
    let unbind_group = app.bangumi_bind_dialog_group.clone().filter(|gk| {
        app.find_local_library_group(gk)
            .and_then(|g| g.subject_id)
            .is_some()
    });
    let has_unbind = unbind_group.is_some();
    let cancel_btn = view::widget(secondary_button("取消", ControlSize::Medium)).on_cx::<Activate>(
        |_, _, cx| {
            send_action(cx, AppAction::CloseBangumiBindDialog);
        },
    );
    view::widget(footer_bar().with_layout(move |l| {
        l.justify_content = if has_unbind {
            JustifySpec::SpaceBetween
        } else {
            JustifySpec::End
        };
        l.align_items = AlignSpec::Center;
    }))
    .with(|bar| {
        if let Some(group_key) = unbind_group {
            bar.add(
                view::widget(
                    secondary_button("解除手动关联", ControlSize::Medium).icon(TRASH_ICON),
                )
                .on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, AppAction::UnbindLocalGroup(group_key.clone()));
                }),
            );
        }
        bar.add(cancel_btn);
    })
    .into_any()
}
