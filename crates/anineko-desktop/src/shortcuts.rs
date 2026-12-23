use std::time::Instant;

use anineko_app::{
    AppAction, DownloadAction, PlaybackAction, PlaybackState, Route, ShellAction,
    WatchOverlayPanel, WatchViewportMode, keymap,
};
use nana_ui::runtime::{DocumentId, FrameworkError};
use nana_ui::{RoutedInput, RuntimeProgramUpdate};
use nana_ui_platform::host::WindowCommand;
use nana_ui_platform::{InputPayload, KeyInput, KeyState, PointerPhase, WindowId};

use crate::shell::{
    AninekoShell, DOUBLE_CLICK_MAX_DISTANCE_PX, DOUBLE_CLICK_MAX_INTERVAL, PIP_DRAG_THRESHOLD_PX,
    POINTER_MOVE_EPSILON_PX, StageClick, StagePress,
};

impl AninekoShell {
    pub(crate) fn handle_routed_input(
        &mut self,
        id: WindowId,
        input: RoutedInput<'_>,
        now: Instant,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        if id != WindowId::PRIMARY {
            return Ok(RuntimeProgramUpdate::default());
        }

        let modal_open = self.app.blocks_shortcuts();

        if matches!(self.app.nav.route, Route::Watch(_))
            && !modal_open
            && let InputPayload::Pointer(ptr) = &input.event.payload
        {
            let stage_node = self.watch_playback_handle.map(|h| h.stage_node);
            let hit_is_stage = stage_node.is_some()
                && input.pointer_hit == stage_node
                && !input.disposition.prevent_default;
            let in_special = self.app.is_special_watch_viewport();
            let in_pip = self.app.watch.viewport_mode == WatchViewportMode::Pip;

            match ptr.phase {
                PointerPhase::Move => {
                    let moved = self.watch_last_pointer_pos.is_none_or(|(px, py)| {
                        (ptr.x - px).hypot(ptr.y - py) >= POINTER_MOVE_EPSILON_PX
                    });
                    if moved {
                        self.watch_last_pointer_pos = Some((ptr.x, ptr.y));
                    }

                    if let Some(press) = &mut self.stage_pending_press
                        && press.in_pip
                        && !press.drag_started
                        && (ptr.x - press.down_pos.0).hypot(ptr.y - press.down_pos.1)
                            >= PIP_DRAG_THRESHOLD_PX
                    {
                        press.drag_started = true;
                        self.stage_pending_press = None;
                        self.stage_last_click = None;
                        return Ok(RuntimeProgramUpdate {
                            window_commands: vec![WindowCommand::Drag(WindowId::PRIMARY)],
                            ..Default::default()
                        });
                    }

                    if moved && self.reveal_watch_overlay(now) {
                        return Ok(self.redraw_with_viewport_sync());
                    }
                }
                PointerPhase::Down if ptr.button == 0 => {
                    if hit_is_stage {
                        self.watch_control_pointer_down = false;
                        self.stage_pending_press = Some(StagePress {
                            down_pos: (ptr.x, ptr.y),
                            in_pip,
                            drag_started: false,
                        });
                        if self.reveal_watch_overlay(now) {
                            return Ok(self.redraw_with_viewport_sync());
                        }
                    } else if in_special || input.pointer_hit.is_some() {
                        self.watch_control_pointer_down = true;
                        self.stage_pending_press = None;
                        if self.reveal_watch_overlay(now) {
                            return Ok(self.redraw_with_viewport_sync());
                        }
                    }
                }
                PointerPhase::Up if ptr.button == 0 => {
                    let was_control_down = self.watch_control_pointer_down;
                    self.watch_control_pointer_down = false;
                    if was_control_down {
                        let _ = self.reveal_watch_overlay(now);
                    }

                    if let Some(press) = self.stage_pending_press.take()
                        && !press.drag_started
                        && hit_is_stage
                        && (ptr.x - press.down_pos.0).hypot(ptr.y - press.down_pos.1)
                            < PIP_DRAG_THRESHOLD_PX
                    {
                        let is_double_click = self.stage_last_click.is_some_and(|last| {
                            last.in_pip == press.in_pip
                                && now.saturating_duration_since(last.at)
                                    <= DOUBLE_CLICK_MAX_INTERVAL
                                && (ptr.x - last.pos.0).hypot(ptr.y - last.pos.1)
                                    <= DOUBLE_CLICK_MAX_DISTANCE_PX
                        });

                        if press.in_pip {
                            if is_double_click {
                                self.stage_last_click = None;
                                self.apply_action(AppAction::Playback(
                                    PlaybackAction::TogglePlayback,
                                ))?;
                                self.reveal_watch_overlay(now);
                                return Ok(self.redraw_with_viewport_sync());
                            } else {
                                self.stage_last_click = Some(StageClick {
                                    at: now,
                                    pos: (ptr.x, ptr.y),
                                    in_pip: true,
                                    pre_click_playing: self.app.playback.state
                                        == PlaybackState::Playing,
                                });
                            }
                        } else if is_double_click {
                            if let Some(last) = self.stage_last_click.take() {
                                self.apply_action(AppAction::Playback(
                                    PlaybackAction::SetPlaybackPlaying(last.pre_click_playing),
                                ))?;
                            }
                            self.apply_action(AppAction::Playback(
                                PlaybackAction::ToggleMonitorFullscreen,
                            ))?;
                            return Ok(self.redraw_with_viewport_sync());
                        } else {
                            let pre_click_playing =
                                self.app.playback.state == PlaybackState::Playing;
                            self.stage_last_click = Some(StageClick {
                                at: now,
                                pos: (ptr.x, ptr.y),
                                in_pip: false,
                                pre_click_playing,
                            });
                            self.apply_action(PlaybackAction::TogglePlayback)?;
                            if in_special {
                                self.reveal_watch_overlay(now);
                            }
                            return Ok(self.redraw_with_viewport_sync());
                        }
                    }
                }
                PointerPhase::Cancel => {
                    self.stage_pending_press = None;
                    self.watch_control_pointer_down = false;
                }
                _ => {}
            }
        }

        if let InputPayload::Key(key) = &input.event.payload
            && key.state == KeyState::Pressed
        {
            return self.handle_key_press(key, input.disposition.prevent_default, now);
        }
        Ok(RuntimeProgramUpdate::default())
    }

    /// Resolves a key press through the shared shortcut table (`anineko_app::keymap`).
    ///
    /// `claimed` is whether the focused control already used the key.
    fn handle_key_press(
        &mut self,
        key: &KeyInput,
        claimed: bool,
        now: Instant,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        let logical: &str = &key.logical.0;
        if logical == "Escape" {
            return match self.escape_action() {
                Some(action) => self.apply_shortcut(action),
                None => Ok(RuntimeProgramUpdate::default()),
            };
        }

        if !key.modifiers.meta {
            let modifiers = keymap::Modifiers {
                ctrl: key.modifiers.control,
                alt: key.modifiers.alt,
                shift: key.modifiers.shift,
            };
            let shortcut = keymap::resolve(self.app.nav.route, modifiers, logical);
            let action = shortcut.and_then(|row| match row.action {
                Some(make) => Some(make()),
                None if logical.eq_ignore_ascii_case("delete") => {
                    self.app.downloads.selected_id.clone().map(|value| {
                        AppAction::Download(DownloadAction::OpenDeleteDownloadDialog(value))
                    })
                }
                None => None,
            });
            if let (Some(row), Some(action)) = (shortcut, action) {
                let doc_id = DocumentId::new(1).expect("non-zero document id");
                let typing = self.document.context().focused_text_input(doc_id).is_some();
                // Search toggles from anywhere; everything else stays inert while typing or in a modal.
                let allowed = matches!(action, AppAction::Shell(ShellAction::ToggleCommandPalette))
                    || (!self.app.blocks_shortcuts() && !typing);
                if allowed && !(row.yields_to_focus && claimed) {
                    let shows_controls = row.yields_to_focus
                        || action == AppAction::Playback(PlaybackAction::ToggleMute);
                    let update = self.apply_shortcut(action)?;
                    if shows_controls && self.app.is_special_watch_viewport() {
                        self.reveal_watch_overlay(now);
                        self.sync_watch_playback_in_place()?;
                        self.document.context_mut().flush_reactive()?;
                    }
                    return Ok(update);
                }
            }
        }

        // Media keys arrive here only when Windows SMTC is unavailable (prevents double-toggle).
        if self.smtc.is_none() {
            let action = match logical {
                "MediaPlayPause" => Some(AppAction::Playback(PlaybackAction::TogglePlayback)),
                "MediaPlay" => Some(AppAction::Playback(PlaybackAction::SetPlaybackPlaying(
                    true,
                ))),
                "MediaPause" => Some(AppAction::Playback(PlaybackAction::SetPlaybackPlaying(
                    false,
                ))),
                "MediaStop" => Some(AppAction::Playback(PlaybackAction::StopPlayback)),
                "MediaTrackNext" => Some(AppAction::Playback(PlaybackAction::PlayNextEpisode)),
                "MediaTrackPrevious" => {
                    Some(AppAction::Playback(PlaybackAction::PlayPreviousEpisode))
                }
                _ => None,
            };
            if let Some(action) = action {
                return self.apply_shortcut(action);
            }
        }
        Ok(RuntimeProgramUpdate::default())
    }

    /// What Esc dismisses next, topmost surface first.
    fn escape_action(&self) -> Option<AppAction> {
        let app = &self.app;
        if app.palette.open {
            Some(AppAction::Shell(ShellAction::CloseCommandPalette))
        } else if let Some(modal) = app.active_modal() {
            Some(modal.close_action())
        } else if matches!(app.nav.route, Route::Watch(_))
            && app.watch.overlay_panel != WatchOverlayPanel::None
        {
            Some(AppAction::Playback(PlaybackAction::CloseWatchOverlayPanel))
        } else {
            app.is_special_watch_viewport()
                .then_some(AppAction::Playback(PlaybackAction::ExitSpecialViewportMode))
        }
    }

    fn apply_shortcut(
        &mut self,
        action: AppAction,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        self.apply_action(action)?;
        Ok(self.redraw_with_viewport_sync())
    }
}
