use crate::design::{muted_text, primary_button, secondary_button};
use crate::views::send_action;
use anineko_app::{DownloadAction, NewDownloadDraft};
use anineko_core::StorageIntent;
use nana_ui::DialogSize;
use nana_ui::runtime::view::{self, IntoView, footer_bar, signal, text_input};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, Dialog, DialogToggled, JustifySpec, LengthSpec, Stack,
};
use nana_ui::theme::SpacingStep;

pub(crate) fn build_new_download_dialog(dialog_ref: view::EntityRef<Dialog>) -> view::AnyView {
    let uri_sig = signal(String::new());
    let title_sig = signal(String::new());

    let body = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((
        view::widget(muted_text(
            "粘贴磁力链接 (magnet:?xt=...)、HTTP(S) 或 HLS (.m3u8) 地址：",
        )),
        text_input()
            .placeholder("magnet:?xt=urn:btih:...")
            .model(uri_sig),
        view::widget(muted_text("任务显示名称（留空自动按番剧标题解析）：")),
        text_input()
            .placeholder("[LoliHouse] 葬送的芙莉莲 - 10 [1080p HEVC]")
            .model(title_sig),
        view::widget(muted_text(
            "存储策略：永久媒体库（下载完成后自动在同卷创建 Windows NTFS 硬链接保做种）",
        )),
    ));

    let footer = view::widget(footer_bar().with_layout(|l| {
        l.justify_content = JustifySpec::End;
        l.align_items = AlignSpec::Center;
    }))
    .children((
        view::widget(secondary_button("取消", ControlSize::Small)).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, DownloadAction::CloseNewDownloadDialog);
        }),
        view::widget(primary_button("开始缓存", ControlSize::Small)).on_cx::<Activate>(
            move |_, _, cx| {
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
            },
        ),
    ));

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
