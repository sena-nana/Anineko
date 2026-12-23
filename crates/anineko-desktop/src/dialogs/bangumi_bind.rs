use std::collections::HashSet;
use std::sync::Arc;

use anineko_app::{AninekoApp, LibraryAction, is_synthetic_local_subject_id};
use nana_ui::runtime::view::{self, IntoView, empty_state, signal};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, LengthSpec, SemanticColorRole, Stack, TextInput,
    TextSubmitted, WhiteSpaceSpec,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

use crate::capsule::plain_row;
use crate::design::{
    CHECK_ICON, LINK_ICON, SEARCH_ICON, TRASH_ICON, muted_text, primary_button, quiet_badge,
    secondary_button, styled_text,
};
use crate::layout::{LIST_GAP, TITLE_GAP, capped_scroll, cluster, column, dialog_footer};
use crate::views::send_action;

const RESULTS_MAX_HEIGHT: f32 = 340.0;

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
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Center),
    )
    .children((
        view::widget(search_input)
            .model(query_sig)
            .on_cx::<TextSubmitted>(|_, ev, cx| {
                send_action(cx, LibraryAction::SetBangumiBindQuery(ev.value.to_string()));
            }),
        view::widget(primary_button("检索", ControlSize::Medium).icon(SEARCH_ICON))
            .on_cx::<Activate>(move |_, _, cx| {
                send_action(cx, LibraryAction::SetBangumiBindQuery(query_sig.get()));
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

    let rows = view::widget(column(LIST_GAP)).with(|col| {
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

            let mut bind_btn = secondary_button("关联", ControlSize::Small).icon(CHECK_ICON);
            Arc::make_mut(&mut bind_btn.style.layout).white_space = WhiteSpaceSpec::Nowrap;
            let right = view::widget(cluster(SpacingStep::Md)).children((
                quiet_badge(
                    format!("#{sid}"),
                    SemanticColorRole::Surface,
                    SemanticColorRole::Muted,
                ),
                view::widget(bind_btn).on_cx::<Activate>(move |_, _, cx| {
                    send_action(
                        cx,
                        LibraryAction::BindLocalGroupToBangumi {
                            group_key: key_for_bind.clone(),
                            subject_id: sid,
                        },
                    );
                }),
            ));

            col.add(view::widget(plain_row(SpacingStep::Xl)).children((left, right)));
        }
    });

    let hint = app
        .find_local_library_group(&group_key)
        .map(|g| format!("正在为「{}」匹配 Bangumi 番剧元数据与封面", g.title))
        .unwrap_or_else(|| "手动指定对应 Bangumi 条目".to_owned());

    view::widget(column(TITLE_GAP))
        .children((
            view::widget(muted_text(hint)),
            search_bar,
            capped_scroll("Bangumi 条目检索", RESULTS_MAX_HEIGHT, rows),
        ))
        .into_any()
}

pub(crate) fn build_bangumi_bind_dialog_footer(app: &AninekoApp) -> view::AnyView {
    let unbind_group = app.bangumi_bind_dialog_group.clone().filter(|gk| {
        app.find_local_library_group(gk)
            .and_then(|g| g.subject_id)
            .is_some()
    });
    let unbind = unbind_group.map(|group_key| {
        view::widget(secondary_button("解除手动关联", ControlSize::Medium).icon(TRASH_ICON))
            .on_cx::<Activate>(move |_, _, cx| {
                send_action(cx, LibraryAction::UnbindLocalGroup(group_key.clone()));
            })
            .into_any()
    });
    let cancel = view::widget(secondary_button("取消", ControlSize::Medium))
        .on_cx::<Activate>(|_, _, cx| {
            send_action(cx, LibraryAction::CloseBangumiBindDialog);
        })
        .into_any();
    dialog_footer(unbind, vec![cancel])
}
