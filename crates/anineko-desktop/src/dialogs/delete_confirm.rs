use crate::design::{muted_text, styled_text};
use crate::views::send_action;
use anineko_app::{AninekoApp, DeleteConfirmTarget, DownloadAction, compact_display_path};
use anineko_core::StorageIntent;
use nana_ui::runtime::view::{self, IntoView, Signal, switch};
use nana_ui::runtime::{AlignSpec, LengthSpec, RadiusTier, SemanticColorRole, Stack};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

pub(crate) fn build_delete_dialog_body(
    app: &AninekoApp,
    delete_files_sig: Signal<bool>,
) -> view::AnyView {
    let Some(target) = &app.downloads.delete_confirm_target else {
        return view::widget(Stack::column(0.0)).into_any();
    };
    let (heading, detail_line, extra_note, show_file_toggle) = match target {
        DeleteConfirmTarget::Download {
            name,
            intent,
            save_dir,
            ..
        } => {
            let domain = match intent {
                StorageIntent::StreamCache => "临时缓存任务",
                StorageIntent::PermanentLibrary => "永久媒体库任务",
            };
            (
                format!("移除{domain}：{name}"),
                format!("路径：{}", compact_display_path(save_dir, 52)),
                "若不勾选删除磁盘文件，已下载的视频与文件夹将保留在硬盘中。",
                true,
            )
        }
        DeleteConfirmTarget::Downloads(ids) => (
            format!("移除选中的 {} 个任务", ids.len()),
            "包含未完成与已完成的任务".to_owned(),
            "若不勾选删除磁盘文件，已下载的视频与文件夹将保留在硬盘中。",
            true,
        ),
        DeleteConfirmTarget::ArchivedFile {
            title,
            file_path,
            intent,
        } => {
            let domain = match intent {
                StorageIntent::StreamCache => "临时缓存文件",
                StorageIntent::PermanentLibrary => "本地媒体文件",
            };
            (
                format!("移除{domain}：{title}"),
                format!("路径：{}", compact_display_path(file_path, 52)),
                "若不勾选删除磁盘文件，仅从当前列表移除显示（下次扫描目录时会自动重新索引）。",
                true,
            )
        }
        DeleteConfirmTarget::UserLibraryDir { path } => (
            "移除已监听的本地文件夹".to_owned(),
            format!("目录：{}", compact_display_path(path, 52)),
            "此操作仅从 Anineko 索引中取消监听该目录，绝不会删除硬盘中的任何视频文件。",
            false,
        ),
        DeleteConfirmTarget::RssRule { name, .. } => (
            format!("删除自动追新规则：{name}"),
            "自动订阅匹配".to_owned(),
            "删除后将不再按该规则自动创建新的追番下载任务；已下载剧集不受影响。",
            false,
        ),
        DeleteConfirmTarget::StreamingSource { name, .. } => (
            format!("移除数据源：{name}"),
            "在线 / 订阅解析源".to_owned(),
            "移除后选集与搜源将不再查询该数据源，你可随时在设置中重新添加。",
            false,
        ),
        DeleteConfirmTarget::SourceSubscription { name, .. } => (
            format!("移除远程订阅：{name}"),
            "同时清理该订阅导入的所有数据源".to_owned(),
            "此操作仅移除订阅配置和关联数据源，不影响本地缓存或追番记录。",
            false,
        ),
    };

    let info_card = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .padding_step(SpacingStep::Md, SpacingStep::Md)
            .width(LengthSpec::Fill)
            .surface(SemanticColorRole::Subtle)
            .radius(RadiusTier::Md)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
            }),
    )
    .children((
        view::widget(styled_text(
            heading,
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(2),
        )),
        view::widget(muted_text(detail_line)),
    ));

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .with(|col| {
        col.add(info_card);
        if show_file_toggle {
            let delete_toggle = switch("同时删除本地磁盘文件（不可恢复）")
                .model(delete_files_sig)
                .on_cx::<nana_ui::runtime::ToggleChanged>(|_, ev, cx| {
                    send_action(cx, DownloadAction::SetDeleteConfirmRemoveFiles(ev.checked));
                });
            col.add(delete_toggle);
        }
        col.add(view::widget(muted_text(extra_note)));
    })
    .into_any()
}
