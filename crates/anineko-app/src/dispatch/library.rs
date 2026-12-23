//! Local library folders, grouping and Bangumi binding.

use anineko_core::LocalLibraryFilter;

use crate::actions::LibraryAction;
use crate::formatters::*;
use crate::library;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(super) fn dispatch_library(&mut self, action: LibraryAction) {
        match action {
            LibraryAction::RemoveLibraryEntry {
                file_path,
                delete_file,
            } => {
                if delete_file {
                    match std::fs::remove_file(&file_path) {
                        Ok(()) => {}
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                        Err(err) => {
                            self.push_toast(
                                "删除本地文件失败",
                                Some(err.to_string()),
                                ToastSeverity::Error,
                            );
                            return;
                        }
                    }
                }
                let before_lib = self.catalog.library.len();
                let target_key = library::normalize_path_key(&file_path);
                self.catalog
                    .library
                    .retain(|e| library::normalize_path_key(&e.file_path) != target_key);
                let before_items = self.library.items.len();
                self.library
                    .items
                    .retain(|i| library::normalize_path_key(&i.path) != target_key);
                if self.catalog.library.len() < before_lib
                    || self.library.items.len() < before_items
                    || delete_file
                {
                    self.push_toast(
                        if delete_file {
                            "已删除本地媒体文件"
                        } else {
                            "已从列表移除（保留本地文件）"
                        },
                        Some(compact_display_path(&file_path, 48)),
                        ToastSeverity::Info,
                    );
                }
                if delete_file {
                    self.request_local_library_rescan(false);
                }
            }
            LibraryAction::SetLibraryFilter(filter) => {
                self.library.filter = filter;
            }
            LibraryAction::SetLibraryViewMode(mode) => {
                self.library.view_mode = mode;
            }
            LibraryAction::OpenAddLibraryDialog => {
                self.library.add_dialog_open = true;
            }
            LibraryAction::CloseAddLibraryDialog => {
                self.library.add_dialog_open = false;
            }
            LibraryAction::AddUserLibraryPath(raw_path) => {
                self.add_user_library_path(&raw_path);
            }
            LibraryAction::RemoveUserLibraryPath(path_to_remove) => {
                self.remove_user_library_path(&path_to_remove);
            }
            LibraryAction::RescanLocalLibrary => {
                if self.request_local_library_rescan(true) {
                    self.push_toast(
                        "正在后台扫描本地媒体库",
                        Some("扫描完成后将自动更新列表".into()),
                        ToastSeverity::Info,
                    );
                } else {
                    let groups = self.local_library_group_count(LocalLibraryFilter::All);
                    let files = self.library.items.len();
                    self.push_toast(
                        "本地库重新扫描完成",
                        Some(format!("共索引 {groups} 部番剧 · {files} 个视频文件")),
                        ToastSeverity::Success,
                    );
                }
            }
            LibraryAction::SetLocalLibrarySearch(q) => {
                self.library.search = q;
            }
            LibraryAction::SetLocalLibrarySort(sort) => {
                self.library.sort = sort;
            }
            LibraryAction::OpenLocalEpisodesDrawer(group_key) => {
                self.library.drawer_group = Some(group_key);
            }
            LibraryAction::CloseLocalEpisodesDrawer => {
                self.library.drawer_group = None;
            }
            LibraryAction::OpenBangumiBindDialog {
                group_key,
                initial_query,
            } => {
                let q = initial_query.trim().to_owned();
                self.library.bind_dialog_group = Some(group_key);
                self.library.bind_query = q.clone();
                if self.services.is_live_runtime() && q.chars().count() >= 2 {
                    self.trigger_palette_search(&q);
                }
            }
            LibraryAction::CloseBangumiBindDialog => {
                self.library.bind_dialog_group = None;
            }
            LibraryAction::SetBangumiBindQuery(q) => {
                self.library.bind_query = q;
                let trimmed = self.library.bind_query.trim().to_owned();
                if self.services.is_live_runtime() && trimmed.chars().count() >= 2 {
                    self.trigger_palette_search(&trimmed);
                }
            }
            LibraryAction::BindLocalGroupToBangumi {
                group_key,
                subject_id,
            } => {
                if !group_key.trim().is_empty() && subject_id > 0 {
                    self.library
                        .bindings
                        .bindings
                        .insert(group_key.clone(), subject_id);
                    if let Some(group) = self.find_local_library_group(&group_key) {
                        let title_key =
                            format!("title:{}", library::normalize_title_key(&group.title));
                        let dir_key =
                            format!("dir:{}", library::normalize_path_key(&group.directory));
                        if title_key != "title:" {
                            self.library.bindings.bindings.insert(title_key, subject_id);
                        }
                        if dir_key != "dir:" {
                            self.library.bindings.bindings.insert(dir_key, subject_id);
                        }
                    }
                    let _ = crate::persistence::save_local_bindings(
                        &self.paths,
                        &self.library.bindings,
                    );
                    library::resolve_subject_matches_with_bindings(
                        &mut self.library.items,
                        &self.catalog.subjects,
                        &self.library.bindings,
                    );
                    library::resolve_library_entry_matches_with_bindings(
                        &mut self.catalog.library,
                        &self.catalog.subjects,
                        &self.library.bindings,
                    );
                    self.library.bind_dialog_group = None;
                    let target_title = self
                        .subject(subject_id)
                        .map(|s| s.display_title().to_owned())
                        .unwrap_or_else(|| format!("条目 #{subject_id}"));
                    self.push_toast(
                        "已手动关联 Bangumi 作品",
                        Some(target_title),
                        ToastSeverity::Success,
                    );
                }
            }
            LibraryAction::UnbindLocalGroup(group_key) => {
                let mut removed = self.library.bindings.bindings.remove(&group_key).is_some();
                if let Some(group) = self.find_local_library_group(&group_key) {
                    let title_key = format!("title:{}", library::normalize_title_key(&group.title));
                    let dir_key = format!("dir:{}", library::normalize_path_key(&group.directory));
                    removed |= self.library.bindings.bindings.remove(&title_key).is_some();
                    removed |= self.library.bindings.bindings.remove(&dir_key).is_some();
                }
                if removed {
                    let _ = crate::persistence::save_local_bindings(
                        &self.paths,
                        &self.library.bindings,
                    );
                    self.rescan_local_library();
                    self.library.bind_dialog_group = None;
                    self.push_toast("已解除本地目录关联", None, ToastSeverity::Info);
                }
            }
            LibraryAction::PlayLocalFile {
                subject_id,
                title,
                episode_number,
                path,
            } => {
                self.play_local_file(subject_id, &title, episode_number, &path);
            }
        }
    }
}
