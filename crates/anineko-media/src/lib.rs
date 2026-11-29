//! Video playback pipeline boundary (`libmpv` session, Windows DX12/ANGLE zero-copy
//! `HostTexture` import via `nana-gpu`, CPU fallback, and WGSL post-processing hooks).

use thiserror::Error;

/// Errors produced by media playback initialization or decoding.
#[derive(Debug, Error)]
pub enum MediaError {
    #[error("media backend unavailable: {0}")]
    BackendUnavailable(String),
    #[error("failed to open media URI {uri}: {reason}")]
    OpenFailed { uri: String, reason: String },
    #[error("playback command failed: {0}")]
    CommandFailed(String),
}

/// Active video presentation path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoBackendKind {
    Dx12ZeroCopy,
    CpuFallback,
}

/// Transport state of the active playback session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackState {
    #[default]
    Idle,
    Buffering,
    Playing,
    Paused,
    Ended,
}

/// UI-facing playback telemetry snapshot.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlaybackSnapshot {
    pub state: PlaybackState,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub buffered_until_secs: f64,
    pub volume: f32,
    pub muted: bool,
    pub video_width: u32,
    pub video_height: u32,
    pub backend: Option<VideoBackendKind>,
}

/// Playback session controller contract implemented by the M3 `libmpv` backend.
pub trait PlayerController: Send + Sync {
    fn open(&mut self, uri: &str) -> Result<(), MediaError>;
    fn play(&mut self) -> Result<(), MediaError>;
    fn pause(&mut self) -> Result<(), MediaError>;
    fn seek(&mut self, position_secs: f64) -> Result<(), MediaError>;
    fn set_volume(&mut self, volume: f32) -> Result<(), MediaError>;
    fn snapshot(&self) -> PlaybackSnapshot;
}
