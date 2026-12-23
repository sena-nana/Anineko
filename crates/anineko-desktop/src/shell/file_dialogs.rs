//! Native file pickers: what each one asks for and which action its result triggers.

use std::collections::HashMap;
use std::path::Path;

use anineko_app::{
    AppAction, DanmakuAction, DownloadAction, LibraryAction, PlaybackAction, SettingsAction,
    SourceAction, ToastSeverity,
};
use nana_ui::{
    FileDialogKind, FileDialogRequest, FileDialogResult, FileFilter, RuntimeProgramUpdate,
};
use nana_ui_platform::WindowId;
use nana_ui_platform::host::WindowCommand;

use super::AninekoShell;
use crate::views::PickPurpose;

/// In-flight file dialogs, keyed by the request id the platform echoes back.
#[derive(Default)]
pub(super) struct FileDialogs {
    last_id: u64,
    pending: HashMap<u64, PickPurpose>,
}

impl FileDialogs {
    fn begin(&mut self, purpose: PickPurpose) -> u64 {
        self.last_id = self.last_id.saturating_add(1);
        self.pending.insert(self.last_id, purpose);
        self.last_id
    }

    #[cfg(test)]
    pub(super) const fn last_id(&self) -> u64 {
        self.last_id
    }
}

struct PickerSpec {
    kind: FileDialogKind,
    title: &'static str,
    filter: Option<(&'static str, &'static [&'static str])>,
}

const fn picker_spec(purpose: PickPurpose) -> PickerSpec {
    let (kind, title, filter): (_, _, Option<(&str, &[&str])>) = match purpose {
        PickPurpose::LocalLibraryFolder => (FileDialogKind::PickFolder, "选择本地番剧目录", None),
        PickPurpose::StreamCacheDir => (FileDialogKind::PickFolder, "选择临时流缓存文件夹", None),
        PickPurpose::PermanentLibraryDir => {
            (FileDialogKind::PickFolder, "选择永久媒体库根目录", None)
        }
        PickPurpose::LocalLibraryFile => (
            FileDialogKind::OpenFile,
            "选择本地动画视频文件",
            Some(("视频文件", &["mkv", "mp4", "webm", "avi", "mov", "m4v"])),
        ),
        PickPurpose::SourceJsonFile => (
            FileDialogKind::OpenFile,
            "选择数据源 JSON 文件",
            Some(("JSON 配置文件", &["json"])),
        ),
        PickPurpose::ExternalSubtitle => (
            FileDialogKind::OpenFile,
            "选择外挂字幕文件",
            Some((
                "字幕文件 (ASS / SSA / SRT / VTT)",
                &["ass", "ssa", "srt", "vtt"],
            )),
        ),
        PickPurpose::LocalDanmakuFile => (
            FileDialogKind::OpenFile,
            "导入本地弹幕文件",
            Some(("弹幕文件 (XML / JSON)", &["xml", "json"])),
        ),
        PickPurpose::CustomLibmpvDll => (
            FileDialogKind::OpenFile,
            "选择 libmpv-2.dll",
            Some(("Windows 动态链接库", &["dll"])),
        ),
        PickPurpose::ExportBackup => (
            FileDialogKind::SaveFile,
            "导出备份",
            Some(("Anineko 备份", &["json"])),
        ),
        PickPurpose::ImportBackup => (
            FileDialogKind::OpenFile,
            "选择要恢复的备份",
            Some(("Anineko 备份", &["json"])),
        ),
    };
    PickerSpec {
        kind,
        title,
        filter,
    }
}

impl AninekoShell {
    pub(super) fn open_file_dialog(&mut self, purpose: PickPurpose) -> RuntimeProgramUpdate {
        let spec = picker_spec(purpose);
        let mut request =
            FileDialogRequest::new(self.file_dialogs.begin(purpose), spec.kind).title(spec.title);
        if let Some((label, extensions)) = spec.filter {
            request = request.filters([FileFilter::new(label, extensions.iter().copied())]);
        }
        if purpose == PickPurpose::ExportBackup {
            request = request
                .file_name("anineko-backup.json")
                .enforce_extension(true);
        }
        let start_dir = match purpose {
            PickPurpose::StreamCacheDir => Some(&self.app.settings.download.stream_cache_dir),
            PickPurpose::PermanentLibraryDir => {
                Some(&self.app.settings.download.permanent_library_dir)
            }
            _ => None,
        };
        if let Some(dir) = start_dir.map(Path::new).filter(|dir| dir.is_dir()) {
            request = request.directory(dir);
        }
        RuntimeProgramUpdate {
            window_commands: vec![WindowCommand::OpenFileDialog {
                id: WindowId::PRIMARY,
                request,
            }],
            ..Default::default()
        }
    }

    pub(super) fn finish_file_dialog(&mut self, result: FileDialogResult) -> RuntimeProgramUpdate {
        let purpose = self.file_dialogs.pending.remove(&result.id);
        let (Some(purpose), Some(picked)) = (purpose, result.paths.into_iter().next()) else {
            return RuntimeProgramUpdate::default();
        };
        let path = picked.to_string_lossy().into_owned();
        let action = match purpose {
            PickPurpose::SourceJsonFile => match std::fs::read_to_string(&picked) {
                Ok(contents) => AppAction::Source(SourceAction::ImportSourcesFromJson(contents)),
                Err(err) => {
                    self.app.push_toast(
                        "读取本地 JSON 规则文件失败",
                        Some(err.to_string()),
                        ToastSeverity::Error,
                    );
                    let _ = self.sync_toasts();
                    let _ = self.document.context_mut().flush_reactive();
                    return self.redraw_with_viewport_sync();
                }
            },
            PickPurpose::StreamCacheDir => {
                AppAction::Download(DownloadAction::SetStreamCacheDir(path))
            }
            PickPurpose::PermanentLibraryDir => {
                AppAction::Download(DownloadAction::SetPermanentLibraryDir(path))
            }
            PickPurpose::ExternalSubtitle => {
                AppAction::Playback(PlaybackAction::AddExternalSubtitle(path))
            }
            PickPurpose::LocalDanmakuFile => {
                AppAction::Danmaku(DanmakuAction::ImportLocalDanmakuFile(path))
            }
            PickPurpose::CustomLibmpvDll => {
                AppAction::Playback(PlaybackAction::SetCustomLibmpvPath(Some(path)))
            }
            PickPurpose::ExportBackup => AppAction::Settings(SettingsAction::ExportBackup(path)),
            PickPurpose::ImportBackup => AppAction::Settings(SettingsAction::ImportBackup(path)),
            PickPurpose::LocalLibraryFolder | PickPurpose::LocalLibraryFile => {
                AppAction::Library(LibraryAction::AddUserLibraryPath(path))
            }
        };
        if let Err(err) = self.apply_action(action) {
            eprintln!("Anineko file pick error: {err}");
        }
        self.redraw_with_viewport_sync()
    }
}
