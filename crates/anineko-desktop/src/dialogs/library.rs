use crate::design::{FOLDER_OPEN_ICON, VIDEO_ICON, primary_button, prose_text, secondary_button};
use crate::layout::{buttons, column, dialog_body, dialog_footer, field_with_hint};
use crate::views::{PickPurpose, UiMsg, send_action};
use anineko_app::LibraryAction;
use nana_ui::DialogSize;
use nana_ui::runtime::view::{self, IntoView, signal, text_input};
use nana_ui::runtime::{Activate, ControlSize, Dialog, DialogToggled, TextSubmitted};
use nana_ui::theme::SpacingRole;

pub(crate) fn build_add_library_dialog(dialog_ref: view::EntityRef<Dialog>) -> view::AnyView {
    let path_sig = signal(String::new());

    let picker_row = view::widget(buttons()).children((
        view::widget(secondary_button("浏览文件夹…", ControlSize::Small).icon(FOLDER_OPEN_ICON))
            .on_cx::<Activate>(|_, _, cx| {
            cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::LocalLibraryFolder));
        }),
        view::widget(secondary_button("选择单个视频文件…", ControlSize::Small).icon(VIDEO_ICON))
            .on_cx::<Activate>(|_, _, cx| {
            cx.dispatch_program_all(UiMsg::PickFile(PickPurpose::LocalLibraryFile));
        }),
    ));

    let body = view::widget(dialog_body()).children((
        view::widget(column(SpacingRole::Label)).children((
            field_with_hint(
                "本地目录或视频文件",
                "支持 .mkv / .mp4 / .webm / .avi / .mov / .m4v，自动解析番剧标题与话数",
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
            ),
            picker_row,
        )),
        view::widget(prose_text("移除目录绝不删除磁盘文件。")),
    ));

    let footer = dialog_footer(
        None,
        vec![
            view::widget(secondary_button("取消", ControlSize::Medium))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, LibraryAction::CloseAddLibraryDialog);
                })
                .into_any(),
            view::widget(primary_button("添加并扫描", ControlSize::Medium))
                .on_cx::<Activate>(move |_, _, cx| {
                    let path = path_sig.get_untracked();
                    if !path.trim().is_empty() {
                        path_sig.set(String::new());
                    }
                    send_action(cx, LibraryAction::AddUserLibraryPath(path));
                })
                .into_any(),
        ],
    );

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
