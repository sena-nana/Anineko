//! High-level [`MediaPlayer`] controller bridging `libmpv`, Windows DX12/ANGLE zero-copy,
//! CPU RGBA software fallback, and deterministic simulated preview playback.

use std::sync::Arc;

use crate::enhancement::{
    DisplayCapabilities, EnhancementStatus, VideoEnhancementConfig, build_enhancement_plan,
    probe_display_capabilities,
};
use crate::ffi::{LibmpvProbeStatus, probe_libmpv};
use crate::frame::{SimulatedFrameGenerator, VideoFrameSlot};
use crate::session::{MpvSession, MpvSessionEvent, MpvSessionOptions};
use crate::{MediaError, PlaybackSnapshot, PlaybackState, PlayerController, VideoBackendKind};

/// Active video presentation pipeline selected by [`MediaPlayer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderPipelineMode {
    /// Windows primary path: ANGLE/D3D11 shared surface -> `nana-gpu::NativeImportPool` (DX12).
    Dx12AngleZeroCopy,
    /// Software render API (`API_TYPE="sw"`) RGBA8 upload into NanaUI `HostTexture`.
    CpuRgbaFallback,
    /// Deterministic RGBA preview generator when `libmpv` is missing or during visual-capture.
    #[default]
    SimulatedPreview,
}

impl RenderPipelineMode {
    #[must_use]
    pub const fn to_video_backend_kind(self) -> Option<VideoBackendKind> {
        match self {
            Self::Dx12AngleZeroCopy => Some(VideoBackendKind::Dx12ZeroCopy),
            Self::CpuRgbaFallback => Some(VideoBackendKind::CpuFallback),
            Self::SimulatedPreview => None,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dx12AngleZeroCopy => "DX12/ANGLE Zero-Copy",
            Self::CpuRgbaFallback => "CPU RGBA Fallback",
            Self::SimulatedPreview => "Simulated Preview",
        }
    }
}

/// Availability and degradation state of the underlying playback engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerBackendState {
    Ready {
        render_mode: RenderPipelineMode,
        libmpv_version: Option<String>,
    },
    DegradedSimulated {
        reason: String,
    },
    Unavailable {
        reason: String,
    },
}

impl Default for PlayerBackendState {
    fn default() -> Self {
        Self::DegradedSimulated {
            reason: "uninitialized".to_string(),
        }
    }
}

impl PlayerBackendState {
    #[must_use]
    pub fn is_unavailable(&self) -> bool {
        matches!(self, Self::Unavailable { .. })
    }
}

/// Media stream track classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrackKind {
    Video,
    Audio,
    Subtitle,
}

/// Single media track exposed in [`PlaybackSnapshot::tracks`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaTrack {
    pub id: i64,
    pub kind: TrackKind,
    pub title: Option<String>,
    pub lang: Option<String>,
    pub codec: Option<String>,
    pub selected: bool,
    pub external: bool,
}

/// Configuration for creating a [`MediaPlayer`].
#[derive(Debug, Clone)]
pub struct MediaPlayerConfig {
    /// Prefer Windows DX12/ANGLE zero-copy when both `libmpv` and ANGLE DLLs are present.
    pub prefer_dx12_zero_copy: bool,
    /// When `true` and `libmpv` is unavailable, degrade into [`RenderPipelineMode::SimulatedPreview`]
    /// so UI & visual-capture tests can still render real RGBA frames.
    /// When `false`, missing `libmpv` enters [`PlayerBackendState::Unavailable`].
    pub allow_simulated_fallback: bool,
    /// Initial normalized volume (`0.0..=1.0`).
    pub default_volume: f32,
    /// Frame dimensions used in simulated preview mode.
    pub simulated_resolution: (u32, u32),
    /// Synthetic episode duration in seconds for simulated preview mode.
    pub simulated_duration_secs: f64,
    /// Optional mpv `--ao` override (e.g. `Some("null")` for headless tests).
    pub audio_output: Option<String>,
    /// Initial video super-resolution (VSR / QualityScaler) and HDR / tone-mapping configuration.
    pub enhancement: VideoEnhancementConfig,
    /// Optional override for detected GPU & display HDR capabilities (probed via DXGI when `None`).
    pub display_capabilities_override: Option<DisplayCapabilities>,
    /// Optional explicit user-chosen `libmpv` DLL path (or directory).
    pub custom_libmpv_path: Option<String>,
}

impl Default for MediaPlayerConfig {
    fn default() -> Self {
        Self {
            prefer_dx12_zero_copy: true,
            allow_simulated_fallback: true,
            default_volume: 0.8,
            simulated_resolution: (640, 360),
            simulated_duration_secs: 1440.0,
            audio_output: None,
            enhancement: VideoEnhancementConfig::default(),
            display_capabilities_override: None,
            custom_libmpv_path: None,
        }
    }
}

enum BackendImpl {
    LiveSoftware(Box<MpvSession>),
    Simulated {
        generator: Option<SimulatedFrameGenerator>,
    },
    Unavailable(String),
}

/// High-level anime media player controller for `anineko-app` and `anineko-desktop`.
pub struct MediaPlayer {
    config: MediaPlayerConfig,
    backend: BackendImpl,
    backend_state: PlayerBackendState,
    render_mode: RenderPipelineMode,
    display_capabilities: DisplayCapabilities,
    frame_slot: Arc<VideoFrameSlot>,
    snapshot: PlaybackSnapshot,
    next_external_sub_id: i64,
    /// Forces the next render even while paused (set after `open`, `seek`, track/enhancement changes).
    force_render_next: bool,
    /// Last rendered `(position_secs, width, height)` used to skip redundant paused renders.
    last_rendered_frame: Option<(f64, u32, u32)>,
    /// Deferred seek applied once `FileLoaded` confirms the stream is ready.
    pending_initial_seek: Option<f64>,
}

impl MediaPlayer {
    /// Creates a [`MediaPlayer`] by probing `libmpv` (and ANGLE on Windows) at runtime.
    ///
    /// Never panics if DLLs are absent: degrades to [`RenderPipelineMode::SimulatedPreview`]
    /// when `config.allow_simulated_fallback` is `true`, or [`PlayerBackendState::Unavailable`]
    /// otherwise.
    #[must_use]
    pub fn new(config: MediaPlayerConfig) -> Self {
        Self::with_frame_slot(config, Arc::new(VideoFrameSlot::new()))
    }

    /// Creates a [`MediaPlayer`] using a caller-supplied [`VideoFrameSlot`] so the
    /// UI/host can hold the slot before background player probing/initialization finishes.
    #[must_use]
    pub fn with_frame_slot(config: MediaPlayerConfig, frame_slot: Arc<VideoFrameSlot>) -> Self {
        crate::ffi::set_custom_libmpv_path(config.custom_libmpv_path.clone());
        let probe = probe_libmpv();
        Self::from_probe_result_with_slot(config, probe, probe_angle_available(), frame_slot)
    }

    /// Re-probes `libmpv` (honoring an updated custom path or newly downloaded runtime DLL)
    /// and rebuilds the underlying playback backend while preserving the shared [`VideoFrameSlot`].
    pub fn reload_backend(&mut self, custom_path: Option<String>) -> PlayerBackendState {
        if let Some(ref p) = custom_path {
            self.config.custom_libmpv_path = Some(p.clone());
        } else if custom_path.is_none() {
            self.config.custom_libmpv_path = None;
        }
        crate::ffi::set_custom_libmpv_path(self.config.custom_libmpv_path.clone());
        if let BackendImpl::LiveSoftware(session) = &mut self.backend {
            let _ = session.stop();
        }
        let prev_vol = self.snapshot.volume;
        let prev_muted = self.snapshot.muted;
        let prev_speed = self.snapshot.speed;
        let probe = probe_libmpv();
        let mut next = Self::from_probe_result_with_slot(
            self.config.clone(),
            probe,
            probe_angle_available(),
            Arc::clone(&self.frame_slot),
        );
        next.snapshot.volume = prev_vol;
        next.snapshot.muted = prev_muted;
        next.snapshot.speed = prev_speed;
        *self = next;
        self.backend_state.clone()
    }

    /// Creates a deterministic simulated player regardless of whether `libmpv` is installed.
    /// Ideal for UI integration tests and `--visual-capture`.
    #[must_use]
    pub fn with_simulated_preview(config: MediaPlayerConfig) -> Self {
        Self::with_simulated_preview_and_slot(config, Arc::new(VideoFrameSlot::new()))
    }

    /// Creates a deterministic simulated player sharing a caller-supplied [`VideoFrameSlot`].
    #[must_use]
    pub fn with_simulated_preview_and_slot(
        config: MediaPlayerConfig,
        frame_slot: Arc<VideoFrameSlot>,
    ) -> Self {
        let reason = "explicit simulated preview mode".to_string();
        Self::build_simulated(config, reason, frame_slot)
    }

    /// Creates a player explicitly configured as unavailable (for testing missing-DLL handling).
    #[must_use]
    pub fn unavailable(config: MediaPlayerConfig, reason: impl Into<String>) -> Self {
        let reason = reason.into();
        Self::build_unavailable(config, reason, Arc::new(VideoFrameSlot::new()))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn from_probe_result(
        config: MediaPlayerConfig,
        probe: LibmpvProbeStatus,
        angle_available: bool,
    ) -> Self {
        Self::from_probe_result_with_slot(
            config,
            probe,
            angle_available,
            Arc::new(VideoFrameSlot::new()),
        )
    }

    pub(crate) fn from_probe_result_with_slot(
        config: MediaPlayerConfig,
        probe: LibmpvProbeStatus,
        _angle_available: bool,
        frame_slot: Arc<VideoFrameSlot>,
    ) -> Self {
        let display_capabilities = config
            .display_capabilities_override
            .clone()
            .unwrap_or_else(probe_display_capabilities);
        match probe {
            LibmpvProbeStatus::Available(info) => {
                // `MediaPlayer::from_probe_result_with_slot` opens `MpvSession::try_new_software`,
                // so report `CpuRgbaFallback` honestly until a dedicated DX12/ANGLE zero-copy
                // session (`try_new_opengl`) is actually attached.
                let actual_mode = RenderPipelineMode::CpuRgbaFallback;

                let session_opts = MpvSessionOptions {
                    audio_output: config.audio_output.clone(),
                    render_pacing: false,
                    enhancement: config.enhancement,
                    display_capabilities: Some(display_capabilities.clone()),
                };
                match MpvSession::try_new_software(session_opts) {
                    Ok(mut session) => {
                        let vol = config.default_volume.clamp(0.0, 1.0);
                        let _ = session.set_volume_percent(f64::from(vol) * 100.0);
                        let backend_state = PlayerBackendState::Ready {
                            render_mode: actual_mode,
                            libmpv_version: Some(info.version_string()),
                        };
                        let enhancement_status = session.enhancement_status().clone();
                        let snapshot = PlaybackSnapshot {
                            state: PlaybackState::Idle,
                            volume: vol,
                            speed: 1.0,
                            backend: actual_mode.to_video_backend_kind(),
                            render_mode: actual_mode,
                            backend_state: backend_state.clone(),
                            display_capabilities: display_capabilities.clone(),
                            enhancement_status,
                            ..PlaybackSnapshot::default()
                        };
                        Self {
                            config,
                            backend: BackendImpl::LiveSoftware(Box::new(session)),
                            backend_state,
                            render_mode: actual_mode,
                            display_capabilities,
                            frame_slot,
                            snapshot,
                            next_external_sub_id: 100,
                            force_render_next: true,
                            last_rendered_frame: None,
                            pending_initial_seek: None,
                        }
                    }
                    Err(err) => {
                        let reason = err.to_string();
                        if config.allow_simulated_fallback {
                            Self::build_simulated(config, reason, frame_slot)
                        } else {
                            Self::build_unavailable(config, reason, frame_slot)
                        }
                    }
                }
            }
            LibmpvProbeStatus::Unavailable { reason, .. } => {
                if config.allow_simulated_fallback {
                    Self::build_simulated(config, reason, frame_slot)
                } else {
                    Self::build_unavailable(config, reason, frame_slot)
                }
            }
        }
    }

    fn build_simulated(
        config: MediaPlayerConfig,
        reason: String,
        frame_slot: Arc<VideoFrameSlot>,
    ) -> Self {
        let vol = config.default_volume.clamp(0.0, 1.0);
        let backend_state = PlayerBackendState::DegradedSimulated { reason };
        let display_capabilities = config
            .display_capabilities_override
            .clone()
            .unwrap_or_else(probe_display_capabilities);
        let enhancement_status =
            build_enhancement_plan(config.enhancement, &display_capabilities, false).status;
        let snapshot = PlaybackSnapshot {
            state: PlaybackState::Idle,
            volume: vol,
            speed: 1.0,
            render_mode: RenderPipelineMode::SimulatedPreview,
            backend_state: backend_state.clone(),
            display_capabilities: display_capabilities.clone(),
            enhancement_status,
            ..PlaybackSnapshot::default()
        };
        Self {
            config,
            backend: BackendImpl::Simulated { generator: None },
            backend_state,
            render_mode: RenderPipelineMode::SimulatedPreview,
            display_capabilities,
            frame_slot,
            snapshot,
            next_external_sub_id: 100,
            force_render_next: true,
            last_rendered_frame: None,
            pending_initial_seek: None,
        }
    }

    fn build_unavailable(
        config: MediaPlayerConfig,
        reason: String,
        frame_slot: Arc<VideoFrameSlot>,
    ) -> Self {
        let vol = config.default_volume.clamp(0.0, 1.0);
        let backend_state = PlayerBackendState::Unavailable {
            reason: reason.clone(),
        };
        let display_capabilities = config
            .display_capabilities_override
            .clone()
            .unwrap_or_else(probe_display_capabilities);
        let enhancement_status =
            build_enhancement_plan(config.enhancement, &display_capabilities, false).status;
        let snapshot = PlaybackSnapshot {
            state: PlaybackState::Idle,
            volume: vol,
            speed: 1.0,
            render_mode: RenderPipelineMode::CpuRgbaFallback,
            backend_state: backend_state.clone(),
            display_capabilities: display_capabilities.clone(),
            enhancement_status,
            error: Some(reason.clone()),
            ..PlaybackSnapshot::default()
        };
        Self {
            config,
            backend: BackendImpl::Unavailable(reason),
            backend_state,
            render_mode: RenderPipelineMode::CpuRgbaFallback,
            display_capabilities,
            frame_slot,
            snapshot,
            next_external_sub_id: 100,
            force_render_next: true,
            last_rendered_frame: None,
            pending_initial_seek: None,
        }
    }

    /// Shared frame slot ready to be polled by the NanaUI renderer for `HostTexture` uploads.
    #[must_use]
    pub fn frame_slot(&self) -> Arc<VideoFrameSlot> {
        Arc::clone(&self.frame_slot)
    }

    #[must_use]
    pub fn backend_state(&self) -> &PlayerBackendState {
        &self.backend_state
    }

    #[must_use]
    pub fn render_mode(&self) -> RenderPipelineMode {
        self.render_mode
    }

    /// Returns the detected (or overridden) GPU and display HDR capabilities.
    #[must_use]
    pub fn display_capabilities(&self) -> &DisplayCapabilities {
        &self.display_capabilities
    }

    /// Returns the currently requested [`VideoEnhancementConfig`].
    #[must_use]
    pub const fn enhancement_config(&self) -> VideoEnhancementConfig {
        self.config.enhancement
    }

    /// Returns the latest resolved [`EnhancementStatus`].
    #[must_use]
    pub fn enhancement_status(&self) -> &EnhancementStatus {
        &self.snapshot.enhancement_status
    }

    /// Updates video super-resolution (VSR / QualityScaler) and HDR / tone-mapping settings live.
    ///
    /// Applies immediately to a running `libmpv` session (with graceful fallback on rejected filters)
    /// and updates [`PlaybackSnapshot::enhancement_status`].
    pub fn set_enhancement_config(&mut self, config: VideoEnhancementConfig) -> EnhancementStatus {
        self.config.enhancement = config;
        let status = match &mut self.backend {
            BackendImpl::LiveSoftware(session) => session.apply_enhancement(config),
            BackendImpl::Simulated { .. } | BackendImpl::Unavailable(_) => {
                let opengl = self.render_mode == RenderPipelineMode::Dx12AngleZeroCopy;
                build_enhancement_plan(config, &self.display_capabilities, opengl).status
            }
        };
        self.snapshot.enhancement_status = status.clone();
        self.force_render_next = true;
        status
    }

    /// Re-probes Windows DXGI adapter & display HDR state (preserving `surface_hdr_capable`)
    /// and re-applies the active [`VideoEnhancementConfig`].
    pub fn refresh_display_capabilities(&mut self) -> DisplayCapabilities {
        let surface_hdr = self.display_capabilities.surface_hdr_capable;
        let fresh = crate::enhancement::probe_display_capabilities_with_surface_hdr(surface_hdr);
        self.set_display_capabilities(fresh.clone());
        fresh
    }

    /// Replaces cached [`DisplayCapabilities`] (for runtime display changes or deterministic tests)
    /// and re-applies the active [`VideoEnhancementConfig`].
    pub fn set_display_capabilities(
        &mut self,
        capabilities: DisplayCapabilities,
    ) -> EnhancementStatus {
        self.display_capabilities = capabilities.clone();
        self.snapshot.display_capabilities = capabilities.clone();
        let status = match &mut self.backend {
            BackendImpl::LiveSoftware(session) => session.set_display_capabilities(capabilities),
            BackendImpl::Simulated { .. } | BackendImpl::Unavailable(_) => {
                let opengl = self.render_mode == RenderPipelineMode::Dx12AngleZeroCopy;
                build_enhancement_plan(self.config.enhancement, &self.display_capabilities, opengl)
                    .status
            }
        };
        self.snapshot.enhancement_status = status.clone();
        self.force_render_next = true;
        status
    }

    /// Opens a local file path or streaming URL (including local HTTP Range bridge URLs).
    pub fn open(&mut self, source_url_or_path: &str) -> Result<(), MediaError> {
        self.open_at(
            source_url_or_path,
            &crate::MediaPlaybackHeaders::default(),
            None,
        )
    }

    /// Opens a local file path or streaming URL with explicit HTTP `Referer`, `User-Agent`,
    /// and custom headers applied to `libmpv`.
    pub fn open_with_headers(
        &mut self,
        source_url_or_path: &str,
        headers: &crate::MediaPlaybackHeaders,
    ) -> Result<(), MediaError> {
        self.open_at(source_url_or_path, headers, None)
    }

    /// Opens a media source and seeks to `start_position_secs` once `FileLoaded` completes.
    pub fn open_at(
        &mut self,
        source_url_or_path: &str,
        headers: &crate::MediaPlaybackHeaders,
        start_position_secs: Option<f64>,
    ) -> Result<(), MediaError> {
        let trimmed = source_url_or_path.trim();
        if trimmed.is_empty() {
            return Err(MediaError::OpenFailed {
                uri: source_url_or_path.to_string(),
                reason: "source URL or path must not be empty".into(),
            });
        }
        let initial_seek = start_position_secs.filter(|pos| pos.is_finite() && *pos > 0.5);

        match &mut self.backend {
            BackendImpl::Unavailable(reason) => {
                let err = MediaError::BackendUnavailable(reason.clone());
                self.snapshot.error = Some(err.to_string());
                Err(err)
            }
            BackendImpl::LiveSoftware(session) => {
                self.frame_slot.clear();
                session.load_with_headers(trimmed, headers)?;
                let _ = session.play();
                self.snapshot.source = Some(trimmed.to_string());
                self.snapshot.state = PlaybackState::Buffering;
                self.snapshot.playing = true;
                self.snapshot.position_secs = initial_seek.unwrap_or(0.0);
                self.snapshot.buffered_until_secs = 0.0;
                self.snapshot.buffered_secs = 0.0;
                self.snapshot.chapters.clear();
                self.snapshot.error = None;
                self.force_render_next = true;
                self.last_rendered_frame = None;
                self.pending_initial_seek = initial_seek;
                Ok(())
            }
            BackendImpl::Simulated { generator } => {
                let (w, h) = self.config.simulated_resolution;
                let duration = self.config.simulated_duration_secs.max(1.0);
                let pos = initial_seek.unwrap_or(0.0).clamp(0.0, duration);
                let frame_gen = SimulatedFrameGenerator::from_source(trimmed);
                let needed = (w.max(1) as usize) * (h.max(1) as usize) * 4;
                let mut pixels = self.frame_slot.take_reusable_buffer(needed);
                frame_gen.generate_rgba_into(w, h, pos, &mut pixels);
                self.frame_slot.publish_rgba(
                    w,
                    h,
                    w as usize * 4,
                    pos,
                    pixels,
                    RenderPipelineMode::SimulatedPreview,
                );
                *generator = Some(frame_gen);

                self.snapshot.source = Some(trimmed.to_string());
                self.snapshot.state = PlaybackState::Playing;
                self.snapshot.playing = true;
                self.snapshot.position_secs = pos;
                self.snapshot.duration_secs = duration;
                self.snapshot.buffered_until_secs = (pos + 180.0).min(duration);
                self.snapshot.buffered_secs = (self.snapshot.buffered_until_secs - pos).max(0.0);
                self.snapshot.video_width = w;
                self.snapshot.video_height = h;
                self.snapshot.hwdec_name = Some("simulated".to_string());
                self.snapshot.tracks = default_simulated_tracks();
                self.snapshot.active_audio_track = Some(1);
                self.snapshot.active_subtitle_track = Some(1);
                self.snapshot.chapters = default_simulated_chapters(duration);
                self.snapshot.error = None;
                self.last_rendered_frame = Some((pos, w, h));
                self.force_render_next = false;
                self.pending_initial_seek = None;
                Ok(())
            }
        }
    }

    pub fn play(&mut self) -> Result<(), MediaError> {
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => {
                session.play()?;
                self.snapshot.playing = true;
                if self.snapshot.source.is_some() {
                    self.snapshot.state = PlaybackState::Playing;
                }
                Ok(())
            }
            BackendImpl::Simulated { .. } => {
                if self.snapshot.source.is_none() {
                    return Err(MediaError::CommandFailed("no media loaded".into()));
                }
                if self.snapshot.state == PlaybackState::Ended {
                    self.snapshot.position_secs = 0.0;
                }
                self.snapshot.playing = true;
                self.snapshot.state = PlaybackState::Playing;
                Ok(())
            }
        }
    }

    pub fn pause(&mut self) -> Result<(), MediaError> {
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => {
                session.pause()?;
                self.snapshot.playing = false;
                if self.snapshot.source.is_some() {
                    self.snapshot.state = PlaybackState::Paused;
                }
                Ok(())
            }
            BackendImpl::Simulated { .. } => {
                if self.snapshot.source.is_none() {
                    return Err(MediaError::CommandFailed("no media loaded".into()));
                }
                self.snapshot.playing = false;
                self.snapshot.state = PlaybackState::Paused;
                Ok(())
            }
        }
    }

    /// Toggles between playing and paused, returning the new `playing` state.
    pub fn toggle_play(&mut self) -> Result<bool, MediaError> {
        if self.snapshot.playing {
            self.pause()?;
            Ok(false)
        } else {
            self.play()?;
            Ok(true)
        }
    }

    pub fn stop(&mut self) -> Result<(), MediaError> {
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => {
                session.stop()?;
                self.frame_slot.clear();
                self.snapshot.state = PlaybackState::Idle;
                self.snapshot.playing = false;
                self.snapshot.position_secs = 0.0;
                self.snapshot.source = None;
                self.snapshot.chapters.clear();
                self.force_render_next = false;
                self.last_rendered_frame = None;
                self.pending_initial_seek = None;
                Ok(())
            }
            BackendImpl::Simulated { generator } => {
                *generator = None;
                self.frame_slot.clear();
                self.snapshot.state = PlaybackState::Idle;
                self.snapshot.playing = false;
                self.snapshot.position_secs = 0.0;
                self.snapshot.buffered_until_secs = 0.0;
                self.snapshot.buffered_secs = 0.0;
                self.snapshot.source = None;
                self.snapshot.chapters.clear();
                self.force_render_next = false;
                self.last_rendered_frame = None;
                self.pending_initial_seek = None;
                Ok(())
            }
        }
    }

    pub fn seek(&mut self, secs: f64) -> Result<(), MediaError> {
        if !secs.is_finite() || secs < 0.0 {
            return Err(MediaError::CommandFailed(
                "seek position must be a non-negative finite number".into(),
            ));
        }
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => {
                session.seek(secs)?;
                self.snapshot.position_secs = secs;
                self.force_render_next = true;
                Ok(())
            }
            BackendImpl::Simulated { generator } => {
                if self.snapshot.source.is_none() {
                    return Err(MediaError::CommandFailed("no media loaded".into()));
                }
                let clamped = secs.min(self.snapshot.duration_secs);
                self.snapshot.position_secs = clamped;
                self.snapshot.buffered_until_secs =
                    (clamped + 180.0).min(self.snapshot.duration_secs);
                self.snapshot.buffered_secs =
                    (self.snapshot.buffered_until_secs - clamped).max(0.0);
                if clamped >= self.snapshot.duration_secs {
                    self.snapshot.state = PlaybackState::Ended;
                    self.snapshot.playing = false;
                } else if self.snapshot.state == PlaybackState::Ended {
                    self.snapshot.state = PlaybackState::Paused;
                }
                if let Some(frame_gen) = generator.as_ref() {
                    let (w, h) = self.config.simulated_resolution;
                    let needed = (w.max(1) as usize) * (h.max(1) as usize) * 4;
                    let mut pixels = self.frame_slot.take_reusable_buffer(needed);
                    frame_gen.generate_rgba_into(w, h, clamped, &mut pixels);
                    self.frame_slot.publish_rgba(
                        w,
                        h,
                        w as usize * 4,
                        clamped,
                        pixels,
                        RenderPipelineMode::SimulatedPreview,
                    );
                    self.last_rendered_frame = Some((clamped, w, h));
                    self.force_render_next = false;
                }
                Ok(())
            }
        }
    }

    /// Sets normalized volume in `0.0..=1.0`.
    pub fn set_volume(&mut self, volume: f32) -> Result<(), MediaError> {
        if !volume.is_finite() {
            return Err(MediaError::CommandFailed("volume must be finite".into()));
        }
        let clamped = volume.clamp(0.0, 1.0);
        if let BackendImpl::LiveSoftware(session) = &mut self.backend {
            session.set_volume_percent(f64::from(clamped) * 100.0)?;
        }
        self.snapshot.volume = clamped;
        Ok(())
    }

    pub fn set_muted(&mut self, muted: bool) -> Result<(), MediaError> {
        if let BackendImpl::LiveSoftware(session) = &mut self.backend {
            session.set_muted(muted)?;
        }
        self.snapshot.muted = muted;
        Ok(())
    }

    /// Sets playback rate multiplier (clamped to `0.25..=4.0`).
    pub fn set_speed(&mut self, speed: f64) -> Result<(), MediaError> {
        if !speed.is_finite() || speed <= 0.0 {
            return Err(MediaError::CommandFailed(
                "speed must be a positive finite number".into(),
            ));
        }
        let clamped = speed.clamp(0.25, 4.0);
        if let BackendImpl::LiveSoftware(session) = &mut self.backend {
            session.set_speed(clamped)?;
        }
        self.snapshot.speed = clamped;
        Ok(())
    }

    /// Selects an audio track by ID, or disables audio with `None`.
    pub fn set_audio_track(&mut self, track_id: Option<i64>) -> Result<(), MediaError> {
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => {
                session.set_audio_track(track_id)?;
                self.snapshot.active_audio_track = track_id;
                update_selected_track(&mut self.snapshot.tracks, TrackKind::Audio, track_id);
                Ok(())
            }
            BackendImpl::Simulated { .. } => {
                if let Some(id) = track_id
                    && !self
                        .snapshot
                        .tracks
                        .iter()
                        .any(|t| t.kind == TrackKind::Audio && t.id == id)
                {
                    return Err(MediaError::CommandFailed(format!(
                        "audio track {id} does not exist"
                    )));
                }
                self.snapshot.active_audio_track = track_id;
                update_selected_track(&mut self.snapshot.tracks, TrackKind::Audio, track_id);
                Ok(())
            }
        }
    }

    /// Selects a subtitle track by ID, or disables subtitles with `None`.
    pub fn set_subtitle_track(&mut self, track_id: Option<i64>) -> Result<(), MediaError> {
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => {
                session.set_subtitle_track(track_id)?;
                self.snapshot.active_subtitle_track = track_id;
                update_selected_subtitle(&mut self.snapshot.tracks, track_id);
                self.force_render_next = true;
                Ok(())
            }
            BackendImpl::Simulated { .. } => {
                if let Some(id) = track_id
                    && !self
                        .snapshot
                        .tracks
                        .iter()
                        .any(|t| t.kind == TrackKind::Subtitle && t.id == id)
                {
                    return Err(MediaError::CommandFailed(format!(
                        "subtitle track {id} does not exist"
                    )));
                }
                self.snapshot.active_subtitle_track = track_id;
                update_selected_subtitle(&mut self.snapshot.tracks, track_id);
                self.force_render_next = true;
                Ok(())
            }
        }
    }

    /// Loads and selects an external subtitle file (`.ass`, `.srt`, `.vtt`).
    pub fn add_external_subtitle(&mut self, path_or_url: &str) -> Result<i64, MediaError> {
        let trimmed = path_or_url.trim();
        if trimmed.is_empty() {
            return Err(MediaError::CommandFailed(
                "external subtitle path must not be empty".into(),
            ));
        }
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => {
                let id = session.add_external_subtitle(trimmed)?;
                self.snapshot.active_subtitle_track = Some(id);
                self.snapshot.tracks = session.tracks();
                self.force_render_next = true;
                Ok(id)
            }
            BackendImpl::Simulated { .. } => {
                let id = self.next_external_sub_id;
                self.next_external_sub_id += 1;
                let file_name = std::path::Path::new(trimmed)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(trimmed)
                    .to_string();
                self.snapshot.tracks.push(MediaTrack {
                    id,
                    kind: TrackKind::Subtitle,
                    title: Some(file_name),
                    lang: Some("und".into()),
                    codec: Some("ass".into()),
                    selected: true,
                    external: true,
                });
                update_selected_subtitle(&mut self.snapshot.tracks, Some(id));
                self.snapshot.active_subtitle_track = Some(id);
                self.force_render_next = true;
                Ok(id)
            }
        }
    }

    /// Applies video display aspect ratio override and keep-aspect flag.
    pub fn set_aspect_ratio(
        &mut self,
        aspect_override: &str,
        keepaspect: bool,
    ) -> Result<(), MediaError> {
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => {
                session.set_aspect_ratio(aspect_override, keepaspect)?;
                self.force_render_next = true;
                Ok(())
            }
            BackendImpl::Simulated { .. } => {
                self.force_render_next = true;
                Ok(())
            }
        }
    }

    /// Captures the current video frame (with subtitles) to `output_path`.
    pub fn take_screenshot(&mut self, output_path: &std::path::Path) -> Result<(), MediaError> {
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => session.take_screenshot(output_path),
            BackendImpl::Simulated { .. } => Err(MediaError::CommandFailed(
                "simulated preview does not support frame screenshots".into(),
            )),
        }
    }

    /// Adjusts `sub-delay` in seconds (`-60.0..=60.0`).
    pub fn set_subtitle_delay(&mut self, secs: f64) -> Result<(), MediaError> {
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => {
                session.set_subtitle_delay(secs)?;
                self.force_render_next = true;
                Ok(())
            }
            BackendImpl::Simulated { .. } => Ok(()),
        }
    }

    /// Adjusts `sub-scale` multiplier (`0.3..=3.0`).
    pub fn set_subtitle_scale(&mut self, scale: f64) -> Result<(), MediaError> {
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => {
                session.set_subtitle_scale(scale)?;
                self.force_render_next = true;
                Ok(())
            }
            BackendImpl::Simulated { .. } => Ok(()),
        }
    }

    /// Stores the DX12/ANGLE zero-copy preference on the player configuration.
    pub fn set_dx12_zero_copy(&mut self, enabled: bool) {
        self.config.prefer_dx12_zero_copy = enabled;
    }

    /// Pushes an ASS event overlay (`osd-overlay`, `id = 1`) for non-destructive danmaku rendering.
    pub fn set_ass_overlay(
        &mut self,
        id: i64,
        res_x: i64,
        res_y: i64,
        ass_events: &str,
    ) -> Result<(), MediaError> {
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => {
                session.set_ass_overlay(id, res_x, res_y, ass_events)?;
                self.force_render_next = true;
                Ok(())
            }
            BackendImpl::Simulated { .. } => Ok(()),
        }
    }

    /// Clears a previously uploaded ASS overlay (`osd-overlay`, `format = "none"`).
    pub fn clear_ass_overlay(&mut self, id: i64) -> Result<(), MediaError> {
        match &mut self.backend {
            BackendImpl::Unavailable(reason) => Err(MediaError::BackendUnavailable(reason.clone())),
            BackendImpl::LiveSoftware(session) => {
                session.clear_ass_overlay(id)?;
                self.force_render_next = true;
                Ok(())
            }
            BackendImpl::Simulated { .. } => Ok(()),
        }
    }

    /// Advances playback time (for simulated mode) or pumps events & renders at most one
    /// frame into [`VideoFrameSlot`] at the media's natural resolution.
    pub fn tick(&mut self, delta_secs: f64) {
        let _ = self.tick_and_render(delta_secs, 0, 0);
    }

    /// Advances playback and renders AT MOST ONCE into [`VideoFrameSlot`], returning the
    /// newly published frame generation when a frame was rendered.
    ///
    /// - When `target_width == 0` or `target_height == 0`, renders at the media's natural
    ///   `video_width` × `video_height` (falling back to `640×360` until dimensions are known).
    /// - Otherwise clamps the render dimensions (preserving aspect ratio) to fit within
    ///   `(target_width, target_height)` without upscaling past native video dimensions.
    /// - Skips expensive `mpv_render_context_render` (and simulated pixel synthesis) when
    ///   playback is paused/ended and a frame has already been rendered for the current
    ///   position and resolution (unless forced after `open`, `seek`, or track/enhancement changes).
    pub fn tick_and_render(
        &mut self,
        delta_secs: f64,
        target_width: u32,
        target_height: u32,
    ) -> Option<u64> {
        let dt = if delta_secs.is_finite() && delta_secs > 0.0 {
            delta_secs
        } else {
            0.0
        };
        match &mut self.backend {
            BackendImpl::Unavailable(_) => None,
            BackendImpl::LiveSoftware(_) => {
                let _ = self.poll_snapshot();
                let allow_upscale = (target_width > 0 && target_height > 0)
                    || self.config.enhancement.super_resolution
                        != crate::enhancement::SuperResolutionMode::Off;
                let (w, h) = resolve_render_dimensions(
                    self.snapshot.video_width,
                    self.snapshot.video_height,
                    target_width,
                    target_height,
                    allow_upscale,
                );
                self.render_frame_to_slot_inner(w, h, true)
            }
            BackendImpl::Simulated { .. } => {
                if self.snapshot.playing && self.snapshot.state == PlaybackState::Playing {
                    let next_pos = self.snapshot.position_secs + dt * self.snapshot.speed;
                    if next_pos >= self.snapshot.duration_secs {
                        self.snapshot.position_secs = self.snapshot.duration_secs;
                        self.snapshot.playing = false;
                        self.snapshot.state = PlaybackState::Ended;
                    } else {
                        self.snapshot.position_secs = next_pos;
                        self.snapshot.buffered_until_secs =
                            (next_pos + 180.0).min(self.snapshot.duration_secs);
                        self.snapshot.buffered_secs =
                            (self.snapshot.buffered_until_secs - next_pos).max(0.0);
                    }
                }
                self.snapshot.source.as_ref()?;
                let (src_w, src_h) =
                    if self.snapshot.video_width > 0 && self.snapshot.video_height > 0 {
                        (self.snapshot.video_width, self.snapshot.video_height)
                    } else {
                        self.config.simulated_resolution
                    };
                let (w, h) =
                    resolve_render_dimensions(src_w, src_h, target_width, target_height, false);
                self.render_frame_to_slot_inner(w, h, true)
            }
        }
    }

    /// Renders a frame at `(width, height)` into [`VideoFrameSlot`], returning the new generation.
    ///
    /// For live `libmpv` software rendering, skips redundant `mpv_render_context_render`
    /// calls when paused and a frame has already been rendered for the current position and
    /// dimensions (unless forced after `open`, `seek`, or track/enhancement changes).
    pub fn render_frame_to_slot(&mut self, width: u32, height: u32) -> Option<u64> {
        let skip_paused = matches!(self.backend, BackendImpl::LiveSoftware(_));
        self.render_frame_to_slot_inner(width, height, skip_paused)
    }

    fn should_skip_paused_render(&self, width: u32, height: u32) -> bool {
        if self.snapshot.source.is_none() || self.snapshot.state == PlaybackState::Idle {
            return true;
        }
        if self.force_render_next || self.snapshot.playing {
            return false;
        }
        matches!(
            self.last_rendered_frame,
            Some((last_pos, last_w, last_h))
                if last_w == width
                    && last_h == height
                    && (last_pos - self.snapshot.position_secs).abs() < 1e-4
        )
    }

    fn render_frame_to_slot_inner(
        &mut self,
        width: u32,
        height: u32,
        skip_when_paused_unchanged: bool,
    ) -> Option<u64> {
        if width == 0 || height == 0 {
            return None;
        }
        if skip_when_paused_unchanged && self.should_skip_paused_render(width, height) {
            return None;
        }
        match &mut self.backend {
            BackendImpl::Unavailable(_) => None,
            BackendImpl::LiveSoftware(session) => {
                let slot = &self.frame_slot;
                let (pixels, offset, stride, pts) =
                    session.render_software_rgba_with_buffer(width, height, |needed| {
                        slot.take_reusable_buffer(needed)
                    })?;
                let generation = self.frame_slot.publish_rgba_with_offset(
                    width,
                    height,
                    stride,
                    offset,
                    pts,
                    pixels,
                    RenderPipelineMode::CpuRgbaFallback,
                );
                self.last_rendered_frame = Some((self.snapshot.position_secs, width, height));
                self.force_render_next = false;
                Some(generation)
            }
            BackendImpl::Simulated { generator } => {
                let frame_gen = generator.as_ref()?;
                let needed = (width as usize)
                    .checked_mul(height as usize)?
                    .checked_mul(4)?;
                let mut pixels = self.frame_slot.take_reusable_buffer(needed);
                frame_gen.generate_rgba_into(
                    width,
                    height,
                    self.snapshot.position_secs,
                    &mut pixels,
                );
                let generation = self.frame_slot.publish_rgba(
                    width,
                    height,
                    width as usize * 4,
                    self.snapshot.position_secs,
                    pixels,
                    RenderPipelineMode::SimulatedPreview,
                );
                self.last_rendered_frame = Some((self.snapshot.position_secs, width, height));
                self.force_render_next = false;
                Some(generation)
            }
        }
    }

    /// Refreshes and returns the latest UI-facing [`PlaybackSnapshot`].
    #[must_use]
    pub fn poll_snapshot(&mut self) -> PlaybackSnapshot {
        if let BackendImpl::LiveSoftware(session) = &mut self.backend {
            while let Some(ev) = session.poll_event() {
                match ev {
                    MpvSessionEvent::FileLoaded | MpvSessionEvent::PlaybackRestart => {
                        if let Some(seek_pos) = self.pending_initial_seek.take() {
                            let _ = session.seek(seek_pos);
                            self.snapshot.position_secs = seek_pos;
                        }
                        self.snapshot.state = if session.paused() {
                            PlaybackState::Paused
                        } else {
                            PlaybackState::Playing
                        };
                        self.snapshot.playing = !session.paused();
                        self.snapshot.error = None;
                        self.snapshot.chapters = session.chapters();
                        self.force_render_next = true;
                    }
                    MpvSessionEvent::Ended => {
                        self.snapshot.state = PlaybackState::Ended;
                        self.snapshot.playing = false;
                    }
                    MpvSessionEvent::Stopped => {
                        self.snapshot.state = PlaybackState::Idle;
                        self.snapshot.playing = false;
                    }
                    MpvSessionEvent::Error(msg) => {
                        self.snapshot.error = Some(msg);
                        self.snapshot.state = PlaybackState::Idle;
                        self.snapshot.playing = false;
                    }
                    MpvSessionEvent::Shutdown => {
                        self.snapshot.state = PlaybackState::Idle;
                        self.snapshot.playing = false;
                        self.snapshot.error = Some("mpv core shut down".into());
                    }
                }
            }

            if let Some(pos) = session.time_pos() {
                self.snapshot.position_secs = pos.max(0.0);
            }
            if let Some(dur) = session.duration() {
                self.snapshot.duration_secs = dur.max(0.0);
            }
            if let Some(cache_time) = session.buffered_until_secs() {
                self.snapshot.buffered_until_secs = cache_time.max(self.snapshot.position_secs);
                self.snapshot.buffered_secs =
                    (self.snapshot.buffered_until_secs - self.snapshot.position_secs).max(0.0);
            }
            if let Some(vol) = session.volume_percent() {
                self.snapshot.volume = (vol / 100.0).clamp(0.0, 1.0) as f32;
            }
            self.snapshot.muted = session.muted();
            if let Some(speed) = session.speed() {
                self.snapshot.speed = speed;
            }
            if let Some((w, h)) = session.video_dimensions() {
                self.snapshot.video_width = w;
                self.snapshot.video_height = h;
            }
            self.snapshot.hwdec_name = session.hwdec_current();
            self.snapshot.tracks = session.tracks();
            self.snapshot.active_audio_track = self
                .snapshot
                .tracks
                .iter()
                .find(|t| t.kind == TrackKind::Audio && t.selected)
                .map(|t| t.id);
            self.snapshot.active_subtitle_track = self
                .snapshot
                .tracks
                .iter()
                .find(|t| t.kind == TrackKind::Subtitle && t.selected)
                .map(|t| t.id);
            if self.snapshot.chapters.is_empty() && self.snapshot.duration_secs > 0.0 {
                self.snapshot.chapters = session.chapters();
            }
            self.snapshot.display_capabilities = session.display_capabilities().clone();
            self.snapshot.enhancement_status = session.enhancement_status().clone();
        }

        self.snapshot.clone()
    }
}

impl PlayerController for MediaPlayer {
    fn open(&mut self, uri: &str) -> Result<(), MediaError> {
        MediaPlayer::open(self, uri)
    }

    fn play(&mut self) -> Result<(), MediaError> {
        MediaPlayer::play(self)
    }

    fn pause(&mut self) -> Result<(), MediaError> {
        MediaPlayer::pause(self)
    }

    fn seek(&mut self, position_secs: f64) -> Result<(), MediaError> {
        MediaPlayer::seek(self, position_secs)
    }

    fn set_volume(&mut self, volume: f32) -> Result<(), MediaError> {
        MediaPlayer::set_volume(self, volume)
    }

    fn snapshot(&self) -> PlaybackSnapshot {
        self.snapshot.clone()
    }
}

const MAX_RENDER_WIDTH: u32 = 3840;
const MAX_RENDER_HEIGHT: u32 = 2160;

fn clamp_render_bounds(width: u32, height: u32) -> (u32, u32) {
    if width <= MAX_RENDER_WIDTH && height <= MAX_RENDER_HEIGHT {
        return (width.max(1), height.max(1));
    }
    let scale = (f64::from(MAX_RENDER_WIDTH) / f64::from(width))
        .min(f64::from(MAX_RENDER_HEIGHT) / f64::from(height));
    let w = ((f64::from(width) * scale).round() as u32).clamp(1, MAX_RENDER_WIDTH);
    let h = ((f64::from(height) * scale).round() as u32).clamp(1, MAX_RENDER_HEIGHT);
    (w, h)
}

fn resolve_render_dimensions(
    video_width: u32,
    video_height: u32,
    target_width: u32,
    target_height: u32,
    allow_upscale: bool,
) -> (u32, u32) {
    let has_video = video_width > 0 && video_height > 0;
    let has_target = target_width > 0 && target_height > 0;

    match (has_video, has_target) {
        (true, false) => clamp_render_bounds(video_width, video_height),
        (false, true) => clamp_render_bounds(target_width, target_height),
        (false, false) => (640, 360),
        (true, true) => {
            let (eff_w, eff_h) = clamp_render_bounds(target_width, target_height);
            if !allow_upscale && video_width <= eff_w && video_height <= eff_h {
                clamp_render_bounds(video_width, video_height)
            } else {
                let scale = (f64::from(eff_w) / f64::from(video_width))
                    .min(f64::from(eff_h) / f64::from(video_height));
                let w = ((f64::from(video_width) * scale).round() as u32).clamp(1, eff_w);
                let h = ((f64::from(video_height) * scale).round() as u32).clamp(1, eff_h);
                (w, h)
            }
        }
    }
}

fn probe_angle_available() -> bool {
    #[cfg(windows)]
    {
        crate::angle::probe_angle_runtime().is_ok()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn update_selected_subtitle(tracks: &mut [MediaTrack], active: Option<i64>) {
    update_selected_track(tracks, TrackKind::Subtitle, active);
}

fn update_selected_track(tracks: &mut [MediaTrack], kind: TrackKind, active: Option<i64>) {
    for track in tracks.iter_mut() {
        if track.kind == kind {
            track.selected = active == Some(track.id);
        }
    }
}

fn default_simulated_chapters(duration_secs: f64) -> Vec<crate::MediaChapter> {
    if duration_secs < 240.0 {
        return Vec::new();
    }
    vec![
        crate::MediaChapter {
            title: "Prologue".into(),
            start_secs: 0.0,
            end_secs: Some(30.0),
        },
        crate::MediaChapter {
            title: "Opening".into(),
            start_secs: 30.0,
            end_secs: Some(120.0),
        },
        crate::MediaChapter {
            title: "Part A".into(),
            start_secs: 120.0,
            end_secs: Some((duration_secs - 110.0).max(120.0)),
        },
        crate::MediaChapter {
            title: "Ending".into(),
            start_secs: (duration_secs - 110.0).max(120.0),
            end_secs: Some((duration_secs - 20.0).max(120.0)),
        },
    ]
}

fn default_simulated_tracks() -> Vec<MediaTrack> {
    vec![
        MediaTrack {
            id: 1,
            kind: TrackKind::Video,
            title: Some("HEVC 10-bit 1080p".into()),
            lang: Some("jpn".into()),
            codec: Some("hevc".into()),
            selected: true,
            external: false,
        },
        MediaTrack {
            id: 1,
            kind: TrackKind::Audio,
            title: Some("Japanese AAC 2.0".into()),
            lang: Some("jpn".into()),
            codec: Some("aac".into()),
            selected: true,
            external: false,
        },
        MediaTrack {
            id: 1,
            kind: TrackKind::Subtitle,
            title: Some("简日双语 (ASS)".into()),
            lang: Some("chs".into()),
            codec: Some("ass".into()),
            selected: true,
            external: false,
        },
        MediaTrack {
            id: 2,
            kind: TrackKind::Subtitle,
            title: Some("繁日雙語 (ASS)".into()),
            lang: Some("cht".into()),
            codec: Some("ass".into()),
            selected: false,
            external: false,
        },
    ]
}
