use crate::design::{primary_button, secondary_button};
use crate::layout::{dialog_body, dialog_footer, field_with_hint, info_block};
use crate::views::send_action;
use anineko_app::{DownloadAction, NewDownloadDraft};
use anineko_core::StorageIntent;
use nana_ui::DialogSize;
use nana_ui::runtime::view::{self, IntoView, signal, text_input};
use nana_ui::runtime::{Activate, ControlSize, Dialog, DialogToggled};

pub(crate) fn build_new_download_dialog(dialog_ref: view::EntityRef<Dialog>) -> view::AnyView {
    let uri_sig = signal(String::new());
    let title_sig = signal(String::new());

    let body = view::widget(dialog_body()).children((
        field_with_hint(
            "下载地址",
            "支持磁力链接 (magnet:?xt=...)、HTTP(S) 与 HLS (.m3u8)",
            text_input()
                .placeholder("magnet:?xt=urn:btih:...")
                .model(uri_sig),
        ),
        field_with_hint(
            "任务显示名称",
            "留空自动按番剧标题解析",
            text_input()
                .placeholder("[LoliHouse] 葬送的芙莉莲 - 10 [1080p HEVC]")
                .model(title_sig),
        ),
        info_block(
            "存入永久媒体库",
            "下载完成后自动在同卷创建 Windows NTFS 硬链接保做种",
        ),
    ));

    let footer = dialog_footer(
        None,
        vec![
            view::widget(secondary_button("取消", ControlSize::Medium))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, DownloadAction::CloseNewDownloadDialog);
                })
                .into_any(),
            view::widget(primary_button("开始缓存", ControlSize::Medium))
                .on_cx::<Activate>(move |_, _, cx| {
                    let uri = uri_sig.get_untracked();
                    let title_hint = title_sig.get_untracked();
                    uri_sig.set(String::new());
                    title_sig.set(String::new());
                    send_action(
                        cx,
                        DownloadAction::EnqueueDownload(NewDownloadDraft {
                            uri,
                            title_hint,
                            subject_id: None,
                            episode_number: None,
                            intent: StorageIntent::PermanentLibrary,
                            start_paused: false,
                        }),
                    );
                })
                .into_any(),
        ],
    );

    view::widget(Dialog::new("新建下载任务").size(DialogSize::Medium))
        .entity_ref(dialog_ref)
        .body(body)
        .footer(footer)
        .on_cx::<DialogToggled>(|_, ev, cx| {
            if !ev.open {
                send_action(cx, DownloadAction::CloseNewDownloadDialog);
            }
        })
        .into_any()
}
