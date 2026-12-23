use crate::design::{
    FOLDER_OPEN_ICON, VIDEO_ICON, ghost_button, muted_text, primary_button, secondary_button,
};
use crate::views::{PickPurpose, UiMsg, send_action};
use anineko_app::LibraryAction;
use nana_ui::DialogSize;
use nana_ui::runtime::view::{self, IntoView, footer_bar, signal, text_input};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, Dialog, DialogToggled, JustifySpec, LengthSpec, Stack,
    TextSubmitted,
};
use nana_ui::theme::SpacingStep;

pub(crate) fn build_add_library_dialog(dialog_ref: view::EntityRef<Dialog>) -> view::AnyView {
    let path_sig = signal(String::new());

    let picker_row = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
            }),
    )
    .children((
        view::widget(secondary_button("浏览文件夹…", ControlSize::Small).icon(FOLDER_OPEN_ICON))
            .on_cx::<Activate>(|_, _, cx| {
            cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::LocalLibraryFolder));
        }),
        view::widget(ghost_button("选择单个视频文件…", ControlSize::Small).icon(VIDEO_ICON))
            .on_cx::<Activate>(|_, _, cx| {
            cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::LocalLibraryFile));
        }),
    ));

    let body = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((
        view::widget(muted_text(
            "选择或粘贴包含动画视频的本地目录（或单个视频文件）：",
        )),
        text_input()
            .placeholder(r"例如：D:\Anime\2025秋番 或 D:\Videos\葬送的芙莉莲 - 01.mkv")
            .model(path_sig)
            .on_cx::<TextSubmitted>(move |_, ev, cx| {
                let path = ev.value.trim().to_owned();
                if !path.is_empty() {
                    path_sig.set(String::new());
                    send_action(cx, LibraryAction::AddUserLibraryPath(path));
                }
            }),
        picker_row,
        view::widget(muted_text(
            "支持 .mkv / .mp4 / .webm / .avi / .mov / .m4v；自动解析番剧标题与话数，移除目录绝不删除磁盘文件。",
        )),
    ));

    let footer = view::widget(footer_bar().with_layout(|l| {
        l.justify_content = JustifySpec::End;
        l.align_items = AlignSpec::Center;
    }))
    .children((
        view::widget(secondary_button("取消", ControlSize::Small)).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, LibraryAction::CloseAddLibraryDialog);
        }),
        view::widget(primary_button("添加并扫描", ControlSize::Small)).on_cx::<Activate>(
            move |_, _, cx| {
                let path = path_sig.get_untracked();
                if !path.trim().is_empty() {
                    path_sig.set(String::new());
                }
                send_action(cx, LibraryAction::AddUserLibraryPath(path));
            },
        ),
    ));

    view::widget(Dialog::new("添加本地番剧目录").size(DialogSize::Medium))
        .entity_ref(dialog_ref)
        .body(body)
        .footer(footer)
        .on_cx::<DialogToggled>(|_, ev, cx| {
            if !ev.open {
                send_action(cx, LibraryAction::CloseAddLibraryDialog);
            }
        })
        .into_any()
}
