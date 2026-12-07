use std::time::Instant;

use anineko_app::{AppAction, PlaybackState, Route, WatchOverlayPanel, WatchViewportMode};
use nana_ui::runtime::{DocumentId, FrameworkError};
use nana_ui::{RoutedInput, RuntimeProgramUpdate};
use nana_ui_platform::host::WindowCommand;
use nana_ui_platform::{InputPayload, KeyState, PointerPhase, WindowId};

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

        let modal_open = self.app.command_palette_open
            || self.app.new_download_dialog_open
            || self.app.add_library_dialog_open
            || self.app.bangumi_dialog_open
            || self.app.delete_confirm_target.is_some()
            || self.app.source_dialog_open
            || self.app.rss_rule_dialog_open
            || self.app.pending_local_bangumi_merge.is_some()
            || self.app.home_layout_dialog_open
            || self.app.local_episodes_drawer_group.is_some()
            || self.app.bangumi_bind_dialog_group.is_some()
            || self.app.close_confirm_dialog_open;

        if matches!(self.app.route, Route::Watch(_))
            && !modal_open
            && let InputPayload::Pointer(ptr) = &input.event.payload
        {
            let stage_node = self.watch_playback_handle.map(|h| h.stage_node);
            let hit_is_stage = stage_node.is_some()
                && input.pointer_hit == stage_node
                && !input.disposition.prevent_default;
            let in_special = self.app.is_special_watch_viewport();
            let in_pip = self.app.watch_viewport_mode == WatchViewportMode::Pip;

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
                                self.apply_action(AppAction::TogglePlayback)?;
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
                                self.apply_action(AppAction::SetPlaybackPlaying(
                                    last.pre_click_playing,
                                ))?;
                            }
                            self.apply_action(AppAction::ToggleMonitorFullscreen)?;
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
                            self.apply_action(AppAction::TogglePlayback)?;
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
            if key.modifiers.control && key.logical.0.eq_ignore_ascii_case("k") {
                self.apply_action(AppAction::ToggleCommandPalette)?;
                return Ok(self.redraw_with_viewport_sync());
            }
            if key.logical.0.eq_ignore_ascii_case("escape") {
                if self.app.command_palette_open {
                    self.apply_action(AppAction::CloseCommandPalette)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if self.app.new_download_dialog_open {
                    self.apply_action(AppAction::CloseNewDownloadDialog)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if self.app.add_library_dialog_open {
                    self.apply_action(AppAction::CloseAddLibraryDialog)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if self.app.bangumi_dialog_open {
                    self.apply_action(AppAction::CloseBangumiAccountDialog)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if self.app.delete_confirm_target.is_some() {
                    self.apply_action(AppAction::CloseDeleteConfirmDialog)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if self.app.source_dialog_open {
                    self.apply_action(AppAction::CloseSourceDialog)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if self.app.rss_rule_dialog_open {
                    self.apply_action(AppAction::CloseRssRuleDialog)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if self.app.pending_local_bangumi_merge.is_some() {
                    self.apply_action(AppAction::DismissLocalBangumiMerge)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if self.app.home_layout_dialog_open {
                    self.apply_action(AppAction::CloseHomeLayoutDialog)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if self.app.local_episodes_drawer_group.is_some() {
                    self.apply_action(AppAction::CloseLocalEpisodesDrawer)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if self.app.close_confirm_dialog_open {
                    self.apply_action(AppAction::CloseCloseConfirmDialog)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if self.app.bangumi_bind_dialog_group.is_some() {
                    self.apply_action(AppAction::CloseBangumiBindDialog)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if matches!(self.app.route, Route::Watch(_))
                    && self.app.watch_overlay_panel != WatchOverlayPanel::None
                {
                    self.apply_action(AppAction::CloseWatchOverlayPanel)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if self.app.is_special_watch_viewport() {
                    self.apply_action(AppAction::ExitSpecialViewportMode)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
            }

            // Watch page playback & global keyboard shortcuts (disabled while typing or inside modals).
            let doc_id = DocumentId::new(1).expect("non-zero document id");
            let text_focused = self.document.context().focused_text_input(doc_id).is_some();
            let plain_key = !key.modifiers.control
                && !key.modifiers.alt
                && !key.modifiers.meta
                && !key.modifiers.shift;

            if !modal_open && !text_focused {
                let logical: &str = &key.logical.0;
                if key.modifiers.alt && !key.modifiers.control && !key.modifiers.meta {
                    let nav_action = match logical {
                        "1" => Some(AppAction::Navigate(Route::Tracking)),
                        "2" => Some(AppAction::Navigate(Route::Discover)),
                        "3" => Some(AppAction::Navigate(Route::Library)),
                        "4" => Some(AppAction::Navigate(Route::Cache)),
                        "5" => Some(AppAction::Navigate(Route::Settings)),
                        "ArrowLeft" => Some(AppAction::GoBack),
                        "ArrowRight" => Some(AppAction::GoForward),
                        _ => None,
                    };
                    if let Some(action) = nav_action {
                        self.apply_action(action)?;
                        return Ok(self.redraw_with_viewport_sync());
                    }
                }
                if key.modifiers.control && !key.modifiers.alt && !key.modifiers.meta {
                    let global_action = if logical == "," {
                        Some(AppAction::Navigate(Route::Settings))
                    } else if logical.eq_ignore_ascii_case("n") {
                        Some(AppAction::OpenNewDownloadDialog(None))
                    } else if logical.eq_ignore_ascii_case("t") {
                        Some(AppAction::CycleTheme)
                    } else {
                        None
                    };
                    if let Some(action) = global_action {
                        self.apply_action(action)?;
                        return Ok(self.redraw_with_viewport_sync());
                    }
                }
            }

            if matches!(self.app.route, Route::Cache)
                && !modal_open
                && !text_focused
                && plain_key
                && key.logical.0.eq_ignore_ascii_case("delete")
                && let Some(selected_id) = self.app.selected_download_id.clone()
            {
                self.apply_action(AppAction::OpenDeleteDownloadDialog(selected_id))?;
                return Ok(self.redraw_with_viewport_sync());
            }

            if matches!(self.app.route, Route::Watch(_))
                && !modal_open
                && !text_focused
                && key.modifiers.shift
                && !key.modifiers.control
                && !key.modifiers.alt
                && !key.modifiers.meta
            {
                let logical: &str = &key.logical.0;
                if logical.eq_ignore_ascii_case("n") {
                    self.apply_action(AppAction::PlayPreviousEpisode)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if logical.eq_ignore_ascii_case("s") {
                    self.apply_action(AppAction::TakeScreenshot)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
            }

            if matches!(self.app.route, Route::Watch(_))
                && !modal_open
                && !text_focused
                && plain_key
            {
                let logical: &str = &key.logical.0;
                if logical.eq_ignore_ascii_case("n") {
                    self.apply_action(AppAction::PlayNextEpisode)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if logical.eq_ignore_ascii_case("f") {
                    self.apply_action(AppAction::ToggleMonitorFullscreen)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if logical.eq_ignore_ascii_case("t") || logical.eq_ignore_ascii_case("w") {
                    self.apply_action(AppAction::TogglePageFullscreen)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if logical.eq_ignore_ascii_case("p") {
                    self.apply_action(AppAction::TogglePip)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if logical.eq_ignore_ascii_case("m") {
                    self.apply_action(AppAction::ToggleMute)?;
                    if self.app.is_special_watch_viewport() {
                        self.reveal_watch_overlay(now);
                        let _ = self.sync_watch_playback_in_place();
                        let _ = self.document.context_mut().flush_reactive();
                    }
                    return Ok(self.redraw_with_viewport_sync());
                }
                if logical == "[" {
                    self.apply_action(AppAction::CyclePlaybackSpeed(-1))?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if logical == "]" {
                    self.apply_action(AppAction::CyclePlaybackSpeed(1))?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if logical == "Backspace" {
                    self.apply_action(AppAction::SetPlaybackSpeed(1.0))?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if logical.eq_ignore_ascii_case("s") {
                    self.apply_action(AppAction::CycleSubtitleTrack)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if logical.eq_ignore_ascii_case("a") {
                    self.apply_action(AppAction::CycleAudioTrack)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if logical.eq_ignore_ascii_case("d") {
                    self.apply_action(AppAction::ToggleDanmaku)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if logical.eq_ignore_ascii_case("k") {
                    self.apply_action(AppAction::SkipOpEd)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
                if !input.disposition.prevent_default {
                    if logical == " " || logical.eq_ignore_ascii_case("space") {
                        self.apply_action(AppAction::TogglePlayback)?;
                        if self.app.is_special_watch_viewport() {
                            self.reveal_watch_overlay(now);
                            let _ = self.sync_watch_playback_in_place();
                            let _ = self.document.context_mut().flush_reactive();
                        }
                        return Ok(self.redraw_with_viewport_sync());
                    }
                    if logical == "ArrowLeft" {
                        self.apply_action(AppAction::SeekRelative(-5.0))?;
                        if self.app.is_special_watch_viewport() {
                            self.reveal_watch_overlay(now);
                            let _ = self.sync_watch_playback_in_place();
                            let _ = self.document.context_mut().flush_reactive();
                        }
                        return Ok(self.redraw_with_viewport_sync());
                    }
                    if logical == "ArrowRight" {
                        self.apply_action(AppAction::SeekRelative(5.0))?;
                        if self.app.is_special_watch_viewport() {
                            self.reveal_watch_overlay(now);
                            let _ = self.sync_watch_playback_in_place();
                            let _ = self.document.context_mut().flush_reactive();
                        }
                        return Ok(self.redraw_with_viewport_sync());
                    }
                    if logical == "ArrowUp" {
                        self.apply_action(AppAction::AdjustVolume(0.05))?;
                        if self.app.is_special_watch_viewport() {
                            self.reveal_watch_overlay(now);
                            let _ = self.sync_watch_playback_in_place();
                            let _ = self.document.context_mut().flush_reactive();
                        }
                        return Ok(self.redraw_with_viewport_sync());
                    }
                    if logical == "ArrowDown" {
                        self.apply_action(AppAction::AdjustVolume(-0.05))?;
                        if self.app.is_special_watch_viewport() {
                            self.reveal_watch_overlay(now);
                            let _ = self.sync_watch_playback_in_place();
                            let _ = self.document.context_mut().flush_reactive();
                        }
                        return Ok(self.redraw_with_viewport_sync());
                    }
                }
            }

            // Fallback media key handling when Windows SMTC is unavailable (prevents double-toggle).
            if self.smtc.is_none() {
                let logical: &str = &key.logical.0;
                let media_action = match logical {
                    "MediaPlayPause" => Some(AppAction::TogglePlayback),
                    "MediaPlay" => Some(AppAction::SetPlaybackPlaying(true)),
                    "MediaPause" => Some(AppAction::SetPlaybackPlaying(false)),
                    "MediaStop" => Some(AppAction::StopPlayback),
                    "MediaTrackNext" => Some(AppAction::PlayNextEpisode),
                    "MediaTrackPrevious" => Some(AppAction::PlayPreviousEpisode),
                    _ => None,
                };
                if let Some(action) = media_action {
                    self.apply_action(action)?;
                    return Ok(self.redraw_with_viewport_sync());
                }
            }
        }
        Ok(RuntimeProgramUpdate::default())
    }
}
