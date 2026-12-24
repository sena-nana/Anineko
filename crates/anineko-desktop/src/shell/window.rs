//! OS window lifecycle: saved bounds, tray, fullscreen and picture-in-picture transitions.

use std::time::Instant;

use anineko_app::{AppAction, PlaybackAction, Route, ShellAction, WatchViewportMode};
use anineko_core::CloseBehavior;
use nana_ui::RuntimeProgramUpdate;
use nana_ui_platform::host::WindowCommand;
use nana_ui_platform::{FullscreenMode, FullscreenRequest, WindowEvent, WindowId};

use super::AninekoShell;
use crate::notify::ToastNavEvent;
use crate::tray::{SystemTrayHandle, TrayEvent};

const NORMAL_MIN_WINDOW_SIZE: (f64, f64) = (960.0, 640.0);
const PIP_MIN_WINDOW_SIZE: (f64, f64) = (320.0, 180.0);
const PIP_WINDOW_SIZE: (f32, f32) = (480.0, 270.0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SavedWindowBounds {
    pub position: (f32, f32),
    pub size: (f32, f32),
    pub maximized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SavedPipBounds {
    pub position: (f32, f32),
    pub size: (f32, f32),
}

impl AninekoShell {
    pub(super) fn snapshot_normal_window_bounds(&mut self) {
        if self.hidden_to_tray {
            return;
        }
        if let Some(geom) = self.last_window_geometry {
            let valid_pos = geom
                .logical_position
                .filter(|(x, y)| x.is_finite() && y.is_finite() && *x > -10000.0 && *y > -10000.0);
            let pos = valid_pos.unwrap_or((120.0, 80.0));
            let size = (
                geom.logical_size.0.max(NORMAL_MIN_WINDOW_SIZE.0 as f32),
                geom.logical_size.1.max(NORMAL_MIN_WINDOW_SIZE.1 as f32),
            );
            self.saved_normal_bounds = Some(SavedWindowBounds {
                position: pos,
                size,
                maximized: geom.maximized,
            });
            self.app.settings.window_maximized = geom.maximized;
            if !geom.maximized {
                self.app.settings.window_width = f64::from(size.0);
                self.app.settings.window_height = f64::from(size.1);
                if let Some((px, py)) = valid_pos {
                    self.app.settings.window_x = Some(f64::from(px));
                    self.app.settings.window_y = Some(f64::from(py));
                }
            }
        }
    }

    pub(super) fn persist_window_bounds_into_settings(&mut self) {
        self.snapshot_normal_window_bounds();
        if self.live_polling {
            let _ = anineko_app::save_settings(&self.app.paths, &self.app.settings);
        }
    }

    pub(super) fn minimize_to_tray_commands(&mut self) -> Vec<WindowCommand> {
        self.hidden_to_tray = true;
        vec![
            WindowCommand::SetMinimized {
                id: WindowId::PRIMARY,
                minimized: true,
            },
            WindowCommand::SetSkipTaskbar {
                id: WindowId::PRIMARY,
                skip_taskbar: true,
            },
        ]
    }

    pub(super) fn restore_from_tray_commands(&mut self) -> Vec<WindowCommand> {
        self.hidden_to_tray = false;
        vec![
            WindowCommand::SetSkipTaskbar {
                id: WindowId::PRIMARY,
                skip_taskbar: false,
            },
            WindowCommand::SetMinimized {
                id: WindowId::PRIMARY,
                minimized: false,
            },
            WindowCommand::Focus(WindowId::PRIMARY),
        ]
    }

    pub(super) fn process_system_events(&mut self) -> Option<RuntimeProgramUpdate> {
        let tray_events = self
            .tray
            .as_ref()
            .map(SystemTrayHandle::poll_events)
            .unwrap_or_default();
        let toast_events = crate::notify::drain_toast_nav_events();
        if tray_events.is_empty() && toast_events.is_empty() {
            return None;
        }

        let mut window_commands = Vec::new();
        for ev in tray_events {
            match ev {
                TrayEvent::ShowWindow => {
                    window_commands.extend(self.restore_from_tray_commands());
                }
                TrayEvent::TogglePlayPause => {
                    let _ = self.apply_action(PlaybackAction::TogglePlayback);
                }
                TrayEvent::OpenDownloads => {
                    window_commands.extend(self.restore_from_tray_commands());
                    let _ = self.apply_action(ShellAction::Navigate(Route::Cache));
                }
                TrayEvent::Quit => {
                    self.persist_window_bounds_into_settings();
                    return Some(RuntimeProgramUpdate::exit());
                }
            }
        }

        for nav in toast_events {
            window_commands.extend(self.restore_from_tray_commands());
            match nav {
                ToastNavEvent::OpenDetail(sid) => {
                    let _ = self.apply_action(ShellAction::OpenAnimeDetail(sid));
                }
                ToastNavEvent::PlayEpisode {
                    subject_id,
                    episode_id,
                } => {
                    let _ = self.apply_action(PlaybackAction::PlayEpisode {
                        subject_id,
                        episode_id: Some(episode_id),
                        source_id: None,
                    });
                }
                ToastNavEvent::OpenCache => {
                    let _ = self.apply_action(ShellAction::Navigate(Route::Cache));
                }
                ToastNavEvent::ShowApp => {}
            }
        }

        Some(RuntimeProgramUpdate {
            window_commands,
            ..RuntimeProgramUpdate::redraw_all()
        })
    }

    pub(super) fn snapshot_pip_window_bounds(&mut self) {
        if let Some(geom) = self.last_window_geometry
            && let Some(pos) = geom.logical_position
            && geom.logical_size.0 >= PIP_MIN_WINDOW_SIZE.0 as f32
            && geom.logical_size.1 >= PIP_MIN_WINDOW_SIZE.1 as f32
        {
            self.saved_pip_bounds = Some(SavedPipBounds {
                position: pos,
                size: geom.logical_size,
            });
        }
    }

    pub(super) fn take_viewport_window_commands(&mut self) -> Vec<WindowCommand> {
        let target = if matches!(self.app.nav.route, Route::Watch(_)) {
            self.app.watch.viewport_mode
        } else {
            WatchViewportMode::Normal
        };
        if target == self.applied_viewport_mode {
            return Vec::new();
        }

        let prev = self.applied_viewport_mode;
        self.applied_viewport_mode = target;
        let mut cmds = Vec::new();

        // 1. Cleanly leave the previous special OS window state.
        if prev == WatchViewportMode::MonitorFullscreen {
            cmds.push(WindowCommand::SetFullscreen {
                id: WindowId::PRIMARY,
                fullscreen: None,
            });
        }
        if prev == WatchViewportMode::Pip {
            cmds.push(WindowCommand::SetAlwaysOnTop {
                id: WindowId::PRIMARY,
                always_on_top: false,
            });
            cmds.push(WindowCommand::SetContentAspectRatio {
                id: WindowId::PRIMARY,
                ratio: None,
            });
            cmds.push(WindowCommand::SetSizeLimits {
                id: WindowId::PRIMARY,
                minimum: Some(NORMAL_MIN_WINDOW_SIZE),
                maximum: None,
            });
            if target != WatchViewportMode::MonitorFullscreen {
                let restore = self.saved_normal_bounds.unwrap_or(SavedWindowBounds {
                    position: (120.0, 80.0),
                    size: (
                        self.app.settings.window_width.max(1280.0) as f32,
                        self.app.settings.window_height.max(820.0) as f32,
                    ),
                    maximized: false,
                });
                cmds.push(WindowCommand::SetBounds {
                    id: WindowId::PRIMARY,
                    position: restore.position,
                    size: restore.size,
                });
                if restore.maximized {
                    cmds.push(WindowCommand::SetMaximized {
                        id: WindowId::PRIMARY,
                        maximized: true,
                    });
                }
            }
        }

        // 2. Enter the requested OS window state.
        match target {
            WatchViewportMode::MonitorFullscreen => {
                if matches!(
                    prev,
                    WatchViewportMode::Normal | WatchViewportMode::PageFullscreen
                ) {
                    self.snapshot_normal_window_bounds();
                }
                cmds.push(WindowCommand::SetFullscreen {
                    id: WindowId::PRIMARY,
                    fullscreen: Some(FullscreenRequest {
                        mode: FullscreenMode::Borderless,
                        display: None,
                    }),
                });
            }
            WatchViewportMode::Pip => {
                if matches!(
                    prev,
                    WatchViewportMode::Normal | WatchViewportMode::PageFullscreen
                ) {
                    self.snapshot_normal_window_bounds();
                }
                let base = self.saved_normal_bounds.unwrap_or(SavedWindowBounds {
                    position: (120.0, 80.0),
                    size: self.viewport_size,
                    maximized: false,
                });
                if base.maximized {
                    cmds.push(WindowCommand::SetMaximized {
                        id: WindowId::PRIMARY,
                        maximized: false,
                    });
                }
                let (pip_pos, pip_size) = if let Some(saved) = self.saved_pip_bounds {
                    (saved.position, saved.size)
                } else {
                    let pip_x =
                        (base.position.0 + base.size.0 - PIP_WINDOW_SIZE.0 - 28.0).max(24.0);
                    let pip_y =
                        (base.position.1 + base.size.1 - PIP_WINDOW_SIZE.1 - 28.0).max(24.0);
                    ((pip_x, pip_y), PIP_WINDOW_SIZE)
                };
                cmds.push(WindowCommand::SetSizeLimits {
                    id: WindowId::PRIMARY,
                    minimum: Some(PIP_MIN_WINDOW_SIZE),
                    maximum: None,
                });
                cmds.push(WindowCommand::SetBounds {
                    id: WindowId::PRIMARY,
                    position: pip_pos,
                    size: pip_size,
                });
                cmds.push(WindowCommand::SetContentAspectRatio {
                    id: WindowId::PRIMARY,
                    ratio: Some(16.0 / 9.0),
                });
                cmds.push(WindowCommand::SetAlwaysOnTop {
                    id: WindowId::PRIMARY,
                    always_on_top: true,
                });
            }
            WatchViewportMode::Normal | WatchViewportMode::PageFullscreen => {}
        }

        cmds
    }

    pub(crate) fn redraw_with_viewport_sync(&mut self) -> RuntimeProgramUpdate {
        let window_commands = self.take_viewport_window_commands();
        RuntimeProgramUpdate {
            window_commands,
            ..RuntimeProgramUpdate::redraw_all()
        }
    }

    pub(super) fn handle_window_event(&mut self, event: WindowEvent) -> RuntimeProgramUpdate {
        match event {
            WindowEvent::CloseRequested {
                id: WindowId::PRIMARY,
            } => {
                self.persist_window_bounds_into_settings();
                return match self.app.settings.close_behavior {
                    CloseBehavior::ExitImmediately => RuntimeProgramUpdate::exit(),
                    CloseBehavior::MinimizeToTray => RuntimeProgramUpdate {
                        window_commands: self.minimize_to_tray_commands(),
                        ..RuntimeProgramUpdate::default()
                    },
                    CloseBehavior::AskWhenActive => {
                        if self.app.has_active_tasks_for_close_prompt() {
                            let _ = self.apply_action(AppAction::Shell(
                                ShellAction::OpenCloseConfirmDialog,
                            ));
                            RuntimeProgramUpdate::redraw_all()
                        } else {
                            RuntimeProgramUpdate::exit()
                        }
                    }
                };
            }
            WindowEvent::CloseRequested { id } => {
                return RuntimeProgramUpdate {
                    window_commands: vec![WindowCommand::Close(id)],
                    ..RuntimeProgramUpdate::default()
                };
            }
            WindowEvent::Ready {
                id: WindowId::PRIMARY,
                geometry,
            } => {
                self.set_viewport_size((geometry.logical_size.0, geometry.logical_size.1));
                self.last_window_geometry = Some(geometry);
                if matches!(
                    self.applied_viewport_mode,
                    WatchViewportMode::Normal | WatchViewportMode::PageFullscreen
                ) {
                    self.snapshot_normal_window_bounds();
                }
                self.place_toast_stack();
                if self.start_minimized {
                    self.start_minimized = false;
                    return RuntimeProgramUpdate {
                        window_commands: self.minimize_to_tray_commands(),
                        ..RuntimeProgramUpdate::redraw_all()
                    };
                }
                return RuntimeProgramUpdate::redraw_all();
            }
            WindowEvent::Resized {
                id: WindowId::PRIMARY,
                geometry,
            } => {
                self.set_viewport_size((geometry.logical_size.0, geometry.logical_size.1));
                self.last_window_geometry = Some(geometry);
                if self.applied_viewport_mode == WatchViewportMode::Pip {
                    self.snapshot_pip_window_bounds();
                } else if matches!(
                    self.applied_viewport_mode,
                    WatchViewportMode::Normal | WatchViewportMode::PageFullscreen
                ) {
                    self.snapshot_normal_window_bounds();
                }
                self.place_toast_stack();
                return RuntimeProgramUpdate::redraw_all();
            }
            WindowEvent::Moved {
                id: WindowId::PRIMARY,
                geometry,
            } => {
                self.last_window_geometry = Some(geometry);
                if self.applied_viewport_mode == WatchViewportMode::Pip {
                    self.snapshot_pip_window_bounds();
                } else if matches!(
                    self.applied_viewport_mode,
                    WatchViewportMode::Normal | WatchViewportMode::PageFullscreen
                ) {
                    self.snapshot_normal_window_bounds();
                }
            }
            WindowEvent::PointerPresenceChanged {
                id: WindowId::PRIMARY,
                inside: true,
            } => {
                if self.app.is_special_watch_viewport() && self.reveal_watch_overlay(Instant::now())
                {
                    return self.redraw_with_viewport_sync();
                }
            }
            WindowEvent::PointerPresenceChanged {
                id: WindowId::PRIMARY,
                inside: false,
            } => {
                self.stage_pending_press = None;
                self.watch_control_pointer_down = false;
                if self.app.is_special_watch_viewport() {
                    if self.conceal_watch_overlay() {
                        return self.redraw_with_viewport_sync();
                    }
                } else if self.app.watch.stage_hovered {
                    if let Err(err) = self.apply_action(AppAction::Playback(
                        PlaybackAction::SetWatchStageHovered(false),
                    )) {
                        eprintln!("Anineko pointer presence reset error: {err}");
                    }
                    return self.redraw_with_viewport_sync();
                }
            }
            WindowEvent::FileDialogCompleted {
                id: WindowId::PRIMARY,
                result,
            } => {
                return self.finish_file_dialog(result);
            }
            _ => {}
        }
        RuntimeProgramUpdate::default()
    }
}
