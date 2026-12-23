use std::sync::Arc;

use anineko_app::{
    AninekoApp, DownloadAction, LibraryAction, compact_display_path, format_bytes, format_ep,
    local_group_binding_key,
};
use nana_ui::runtime::view::{self, IntoView, empty_state, footer_bar};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, JustifySpec, LengthSpec, ScrollAxes, ScrollView,
    SemanticColorRole, Stack, WhiteSpaceSpec,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

use crate::capsule::{accent_pill_badge, subtle_row};
use crate::design::{
    FOLDER_OPEN_ICON, LINK_ICON, PLAY_ICON, TRASH_ICON, VIDEO_ICON, muted_text, quiet_badge,
    secondary_button, styled_text,
};
use crate::views::{UiMsg, send_action};

pub(crate) fn build_local_episodes_dialog_body(app: &AninekoApp) -> view::AnyView {
    let Some(group_key) = app.local_episodes_drawer_group.as_deref() else {
        return empty_state("未选择本地目录分组")
            .icon(VIDEO_ICON)
            .into_any();
    };
    let Some(group) = app.find_local_library_group(group_key) else {
        return empty_state("未找到该本地媒体分组或文件已被移除")
            .icon(VIDEO_ICON)
            .into_any();
    };

    let sid = group.subject_id;
    let group_title = group.title.clone();
    let dir_for_open = group.directory.clone();
    let bind_key = local_group_binding_key(&group.title, &group.directory);

    let header_bar = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
            }),
    )
    .children((
        view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Xxs)
                .with_layout(|l| {
                    l.flex_grow = Some(1.0);
                    l.min_width = Some(LengthSpec::Px(0.0));
                }),
        )
        .children((
            view::widget(styled_text(
                format!("{} ({} 话)", group.title, group.episode_count),
                TypeRole::Section,
                TextWeight::Semibold,
                None,
                Some(1),
            )),
            view::widget(muted_text(compact_display_path(&group.directory, 56))),
        )),
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs)).children((
            view::widget(
                secondary_button("在文件夹中显示", ControlSize::Small).icon(FOLDER_OPEN_ICON),
            )
            .on_cx::<Activate>(move |_, _, cx| {
                cx.dispatch_program_all(UiMsg::OpenLocalPath(dir_for_open.clone()));
            }),
            view::widget(
                secondary_button(
                    if sid.is_some() {
                        "更改关联"
                    } else {
                        "关联 Bangumi"
                    },
                    ControlSize::Small,
                )
                .icon(LINK_ICON),
            )
            .on_cx::<Activate>(move |_, _, cx| {
                let query = group_title.clone();
                let key = bind_key.clone();
                send_action(cx, LibraryAction::CloseLocalEpisodesDrawer);
                send_action(
                    cx,
                    LibraryAction::OpenBangumiBindDialog {
                        group_key: key,
                        initial_query: query,
                    },
                );
            }),
        )),
    ));

    let rows = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        for ep in &group.episodes {
            let play_path = ep.path.clone();
            let reveal_path = ep.path.clone();
            let del_path = ep.path.clone();
            let ep_num = ep.episode_number;
            let ep_title = group.title.clone();

            let mut tech = Vec::new();
            if let Some(res) = &ep.resolution {
                tech.push(res.clone());
            }
            if let Some(codec) = &ep.codec {
                tech.push(codec.clone());
            }
            if let Some(fg) = &ep.fansub_group {
                tech.push(fg.clone());
            }
            let tech_str = if tech.is_empty() {
                compact_display_path(&ep.path, 42)
            } else {
                tech.join(" · ")
            };

            let left = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
            }))
            .children((
                accent_pill_badge(format!("第 {} 话", format_ep(ep_num)), false),
                view::widget(muted_text(tech_str)),
                quiet_badge(
                    format_bytes(ep.size_bytes),
                    SemanticColorRole::Surface,
                    SemanticColorRole::Muted,
                ),
            ));

            let mut play_btn = secondary_button("播放", ControlSize::Small).icon(PLAY_ICON);
            Arc::make_mut(&mut play_btn.style.layout).white_space = WhiteSpaceSpec::Nowrap;
            let right = view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs).with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }))
            .children((
                view::widget(play_btn).on_cx::<Activate>(move |_, _, cx| {
                    send_action(cx, LibraryAction::CloseLocalEpisodesDrawer);
                    send_action(
                        cx,
                        LibraryAction::PlayLocalFile {
                            subject_id: sid,
                            title: ep_title.clone(),
                            episode_number: ep_num,
                            path: play_path.clone(),
                        },
                    );
                }),
                view::widget(secondary_button("定位", ControlSize::Small).icon(FOLDER_OPEN_ICON))
                    .on_cx::<Activate>(move |_, _, cx| {
                    cx.dispatch_program_all(UiMsg::OpenLocalPath(reveal_path.clone()));
                }),
                view::widget(secondary_button("删除", ControlSize::Small).icon(TRASH_ICON))
                    .on_cx::<Activate>(move |_, _, cx| {
                        send_action(
                            cx,
                            DownloadAction::OpenDeleteLibraryEntryDialog(del_path.clone()),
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

    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label("本地剧集列表");
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.max_height = Some(LengthSpec::Px(420.0));
    }

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((header_bar, view::widget(scroll).children((rows,))))
    .into_any()
}

pub(crate) fn build_local_episodes_dialog_footer() -> view::AnyView {
    let close_btn = view::widget(secondary_button("关闭", ControlSize::Small))
        .on_cx::<Activate>(|_, _, cx| send_action(cx, LibraryAction::CloseLocalEpisodesDrawer));
    view::widget(footer_bar().with_layout(|l| {
        l.justify_content = JustifySpec::End;
        l.align_items = AlignSpec::Center;
    }))
    .children((close_btn,))
    .into_any()
}
