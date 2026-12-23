//! Navigation, home layout, command palette, toasts and window-close confirmation.

use anineko_core::normalize_home_sections;
use anineko_media::PlaybackState;

use crate::actions::ShellAction;
use crate::persistence::save_settings;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(super) fn dispatch_shell(&mut self, action: ShellAction) {
        match action {
            ShellAction::Navigate(route) => match route {
                Route::Detail(subject_id) => {
                    self.open_anime_detail(subject_id);
                }
                Route::Watch(subject_id) => {
                    let prev_route = self.nav.route;
                    if !matches!(self.nav.route, Route::Watch(_)) {
                        self.nav.previous_route = self.nav.route;
                    }
                    self.nav.route = Route::Watch(subject_id);
                    self.push_nav_history(prev_route);
                    let opened_local_file = if self.playback.subject_id != subject_id
                        || (self.services.is_live_runtime()
                            && self.playback.state == PlaybackState::Idle)
                    {
                        self.activate_watch_subject(subject_id, None, None, false)
                    } else {
                        false
                    };
                    if self.services.is_live_runtime() {
                        if self
                            .subject(subject_id)
                            .is_some_and(|s| s.episodes.is_empty())
                            || (self.settings.bangumi.connected && !opened_local_file)
                        {
                            let _ = self.services.request_refresh_subject_detail(subject_id);
                        }
                        if !opened_local_file {
                            let ep = self.playback.episode_number;
                            let _ =
                                self.request_episode_sources(subject_id, (ep > 0.0).then_some(ep));
                        }
                    }
                }
                other => {
                    let prev_route = self.nav.route;
                    self.nav.route = other;
                    self.push_nav_history(prev_route);
                }
            },
            ShellAction::OpenAnimeDetail(subject_id) => {
                self.open_anime_detail(subject_id);
            }
            ShellAction::GoBack => {
                if let Some(target) = self.nav.back_stack.pop() {
                    if self.nav.route != target {
                        self.nav.forward_stack.push(self.nav.route);
                        if self.nav.forward_stack.len() > 50 {
                            self.nav.forward_stack.remove(0);
                        }
                    }
                    if let Route::Detail(sid) = target {
                        self.nav.detail_subject_id = sid;
                    }
                    self.nav.route = target;
                } else {
                    let target = match self.nav.route {
                        Route::Watch(_) => match self.nav.previous_route {
                            Route::Watch(_) => Route::Tracking,
                            other => other,
                        },
                        Route::Detail(_) => match self.nav.detail_return_route {
                            Route::Detail(_) | Route::Watch(_) => Route::Tracking,
                            other => other,
                        },
                        _ => match self.nav.previous_route {
                            Route::Watch(_) | Route::Detail(_) => Route::Tracking,
                            other => other,
                        },
                    };
                    self.nav.route = target;
                }
            }
            ShellAction::GoForward => {
                if let Some(target) = self.nav.forward_stack.pop() {
                    if self.nav.route != target {
                        self.nav.back_stack.push(self.nav.route);
                        if self.nav.back_stack.len() > 50 {
                            self.nav.back_stack.remove(0);
                        }
                    }
                    if let Route::Detail(sid) = target {
                        self.nav.detail_subject_id = sid;
                    }
                    self.nav.route = target;
                }
            }
            ShellAction::ToggleSidebarExpanded => {
                self.settings.sidebar_expanded = !self.settings.sidebar_expanded;
                let _ = save_settings(&self.paths, &self.settings);
            }
            ShellAction::DismissOnboarding => {
                self.settings.onboarding_completed = true;
                self.persist_settings_quiet();
            }
            ShellAction::SetSettingsSection(section) => {
                self.system.settings_section = section;
            }
            ShellAction::OpenHomeLayoutDialog => {
                self.settings.home_sections =
                    normalize_home_sections(std::mem::take(&mut self.settings.home_sections));
                self.tracking.home_layout_dialog_open = true;
            }
            ShellAction::CloseHomeLayoutDialog => {
                self.tracking.home_layout_dialog_open = false;
            }
            ShellAction::ToggleHomeSection(kind) => {
                self.settings.home_sections =
                    normalize_home_sections(std::mem::take(&mut self.settings.home_sections));
                if let Some(sec) = self
                    .settings
                    .home_sections
                    .iter_mut()
                    .find(|s| s.kind == kind)
                {
                    sec.visible = !sec.visible;
                    let _ = save_settings(&self.paths, &self.settings);
                }
            }
            ShellAction::MoveHomeSection { kind, delta } => {
                self.settings.home_sections =
                    normalize_home_sections(std::mem::take(&mut self.settings.home_sections));
                if let Some(idx) = self
                    .settings
                    .home_sections
                    .iter()
                    .position(|s| s.kind == kind)
                {
                    let len = self.settings.home_sections.len();
                    let next_idx = (idx as isize + delta as isize)
                        .clamp(0, len.saturating_sub(1) as isize)
                        as usize;
                    if next_idx != idx {
                        self.settings.home_sections.swap(idx, next_idx);
                        let _ = save_settings(&self.paths, &self.settings);
                    }
                }
            }
            ShellAction::ReorderHomeSection { kind, before } => {
                self.settings.home_sections =
                    normalize_home_sections(std::mem::take(&mut self.settings.home_sections));
                if before != Some(kind)
                    && let Some(src_idx) = self
                        .settings
                        .home_sections
                        .iter()
                        .position(|s| s.kind == kind)
                {
                    let item = self.settings.home_sections.remove(src_idx);
                    let dst_idx = before
                        .and_then(|b| self.settings.home_sections.iter().position(|s| s.kind == b))
                        .unwrap_or(self.settings.home_sections.len());
                    self.settings.home_sections.insert(dst_idx, item);
                    let _ = save_settings(&self.paths, &self.settings);
                }
            }
            ShellAction::ResetHomeSections => {
                self.settings.home_sections = anineko_core::default_home_sections();
                let _ = save_settings(&self.paths, &self.settings);
            }
            ShellAction::ToggleCommandPalette => {
                self.palette.open = !self.palette.open;
                if self.palette.open {
                    self.palette.query.clear();
                }
            }
            ShellAction::CloseCommandPalette => {
                self.palette.open = false;
            }
            ShellAction::SetCommandQuery(q) => {
                self.palette.query = q;
                let trimmed = self.palette.query.trim().to_owned();
                if self.services.is_live_runtime() && trimmed.chars().count() >= 2 {
                    self.trigger_palette_search(&trimmed);
                } else {
                    self.palette.pending_query_id = None;
                    if trimmed.is_empty() {
                        self.palette.remote_results.clear();
                    }
                }
            }
            ShellAction::ExecuteCommand(cmd_id) => {
                self.palette.open = false;
                self.execute_command(&cmd_id);
            }
            ShellAction::DismissToast(id) => {
                self.toasts.retain(|t| t.id != id);
            }
            ShellAction::ToggleSettingsShowAllSources => {
                self.sources.show_all = !self.sources.show_all;
            }
            ShellAction::ResetOnboarding => {
                self.settings.onboarding_completed = false;
                self.persist_settings_quiet();
                self.push_toast(
                    "已重置新手引导",
                    Some("返回首页即可再次看到快速上手指南".into()),
                    ToastSeverity::Info,
                );
            }
            ShellAction::OpenCloseConfirmDialog => {
                self.system.close_confirm_dialog_open = true;
            }
            ShellAction::CloseCloseConfirmDialog => {
                self.system.close_confirm_dialog_open = false;
            }
            ShellAction::ConfirmMinimizeToTray { remember } => {
                self.system.close_confirm_dialog_open = false;
                if remember {
                    self.settings.close_behavior = anineko_core::CloseBehavior::MinimizeToTray;
                    self.persist_settings_quiet();
                }
            }
            ShellAction::ConfirmExitApp { remember } => {
                self.system.close_confirm_dialog_open = false;
                if remember {
                    self.settings.close_behavior = anineko_core::CloseBehavior::ExitImmediately;
                    self.persist_settings_quiet();
                }
            }
        }
    }
}
