//! Video playback pipeline for Anineko:
//! - Dynamic runtime `libmpv` loader (`libmpv-2.dll` / `mpv-2.dll` via `LIBMPV_PATH`,
//!   exe dir, and `%LOCALAPPDATA%\Anineko\runtime\`) with zero build-time linking
//! - Windows DX12/ANGLE zero-copy interop ([`angle::AngleContext`] matching `nana-gpu::NativeImportPool`)
//! - Software RGBA8 fallback (`CpuRgbaFallback`) and deterministic [`RenderPipelineMode::SimulatedPreview`]
//! - Low-contention [`VideoFrameSlot`] for NanaUI `HostTexture` presentation
//! - High-level [`MediaPlayer`] controller & [`PlaybackSnapshot`] telemetry

#[cfg(windows)]
pub mod angle;
pub mod ffi;
pub mod frame;
pub mod player;
pub mod session;

use thiserror::Error;

pub use ffi::{
    LibmpvProbeStatus, LoadedLibmpvInfo, candidate_paths, managed_runtime_dir, probe_libmpv,
};
pub use frame::{
    Dx12SharedSurface, SimulatedFrameGenerator, VideoFrame, VideoFrameData, VideoFrameSlot,
};
pub use player::{
    MediaPlayer, MediaPlayerConfig, MediaTrack, PlayerBackendState, RenderPipelineMode, TrackKind,
};
pub use session::{MpvSession, MpvSessionEvent, MpvSessionOptions};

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

/// Active video presentation path (M0 compatibility enum).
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
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackSnapshot {
    pub source: Option<String>,
    pub state: PlaybackState,
    pub playing: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub buffered_until_secs: f64,
    pub buffered_secs: f64,
    pub volume: f32,
    pub muted: bool,
    pub speed: f64,
    pub video_width: u32,
    pub video_height: u32,
    pub backend: Option<VideoBackendKind>,
    pub hwdec_name: Option<String>,
    pub render_mode: RenderPipelineMode,
    pub backend_state: PlayerBackendState,
    pub tracks: Vec<MediaTrack>,
    pub active_subtitle_track: Option<i64>,
    pub error: Option<String>,
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            source: None,
            state: PlaybackState::Idle,
            playing: false,
            position_secs: 0.0,
            duration_secs: 0.0,
            buffered_until_secs: 0.0,
            buffered_secs: 0.0,
            volume: 0.8,
            muted: false,
            speed: 1.0,
            video_width: 0,
            video_height: 0,
            backend: None,
            hwdec_name: None,
            render_mode: RenderPipelineMode::SimulatedPreview,
            backend_state: PlayerBackendState::default(),
            tracks: Vec::new(),
            active_subtitle_track: None,
            error: None,
        }
    }
}

/// Playback session controller contract implemented by [`MediaPlayer`].
pub trait PlayerController: Send {
    fn open(&mut self, uri: &str) -> Result<(), MediaError>;
    fn play(&mut self) -> Result<(), MediaError>;
    fn pause(&mut self) -> Result<(), MediaError>;
    fn seek(&mut self, position_secs: f64) -> Result<(), MediaError>;
    fn set_volume(&mut self, volume: f32) -> Result<(), MediaError>;
    fn snapshot(&self) -> PlaybackSnapshot;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_slot_generation_is_monotonic_and_handoff_is_deduplicated() {
        let slot = VideoFrameSlot::new();
        assert_eq!(slot.generation(), 0);
        assert!(slot.latest().is_none());

        let mut last_seen = 0;
        assert!(slot.take_if_newer(&mut last_seen).is_none());

        let g1 = slot.publish_rgba(
            4,
            2,
            16,
            1.25,
            vec![255u8; 32],
            RenderPipelineMode::CpuRgbaFallback,
        );
        assert_eq!(g1, 1);
        assert_eq!(slot.generation(), 1);

        let frame1 = slot
            .take_if_newer(&mut last_seen)
            .expect("first frame must be delivered");
        assert_eq!(last_seen, 1);
        assert_eq!(frame1.generation, 1);
        assert_eq!(frame1.width, 4);
        assert_eq!(frame1.height, 2);
        assert!((frame1.pts_secs - 1.25).abs() < 1e-6);
        assert_eq!(
            frame1.to_tightly_packed_rgba().expect("packed rgba").len(),
            32
        );

        // Polling again without a new publish returns None without advancing generation.
        assert!(slot.take_if_newer(&mut last_seen).is_none());

        // Publish a DX12 zero-copy handle as generation 2.
        let g2 = slot.publish_dx12_handle(
            1920,
            1080,
            2.5,
            Dx12SharedSurface {
                texture_handle: 0x1234,
                fence_handle: 0x5678,
                ready_value: 7,
                adapter_luid: 42,
            },
        );
        assert_eq!(g2, 2);
        let frame2 = slot
            .take_if_newer(&mut last_seen)
            .expect("second frame must be delivered");
        assert_eq!(last_seen, 2);
        assert_eq!(frame2.render_mode, RenderPipelineMode::Dx12AngleZeroCopy);
        assert_eq!(frame2.dx12_surface().expect("dx12 surface").ready_value, 7);
        assert!(frame2.rgba_pixels().is_none());

        // Clearing keeps generation monotonic so subsequent frames get generation 3.
        slot.clear();
        assert!(slot.latest().is_none());
        let g3 = slot.publish_rgba(
            2,
            2,
            8,
            3.0,
            vec![128u8; 16],
            RenderPipelineMode::SimulatedPreview,
        );
        assert_eq!(g3, 3);
    }

    #[test]
    fn frame_slot_packs_padded_stride_into_tight_rgba() {
        let slot = VideoFrameSlot::new();
        // width=2 (8 bytes/row), padded stride=16 bytes, height=2
        let mut padded = vec![0u8; 32];
        padded[0..8].copy_from_slice(&[1, 2, 3, 255, 4, 5, 6, 255]);
        padded[16..24].copy_from_slice(&[7, 8, 9, 255, 10, 11, 12, 255]);

        slot.publish_rgba(2, 2, 16, 0.5, padded, RenderPipelineMode::CpuRgbaFallback);
        let frame = slot.latest().expect("frame present");
        let packed = frame.to_tightly_packed_rgba().expect("tightly packed");
        assert_eq!(
            packed,
            vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]
        );
    }

    #[test]
    fn missing_dll_degrades_gracefully_to_unavailable_or_simulated() {
        let missing_probe = LibmpvProbeStatus::Unavailable {
            reason: "libmpv-2.dll not found".to_string(),
            searched_paths: vec!["libmpv-2.dll".to_string()],
        };

        // Strict mode: allow_simulated_fallback = false -> PlayerBackendState::Unavailable
        let strict_cfg = MediaPlayerConfig {
            allow_simulated_fallback: false,
            ..MediaPlayerConfig::default()
        };
        let mut strict_player =
            MediaPlayer::from_probe_result(strict_cfg, missing_probe.clone(), false);
        assert!(strict_player.backend_state().is_unavailable());
        let err = strict_player
            .open("http://127.0.0.1:18920/stream/ep09/0")
            .expect_err("strict unavailable player must return BackendUnavailable");
        assert!(matches!(err, MediaError::BackendUnavailable(_)));
        let snap = strict_player.poll_snapshot();
        assert!(snap.error.is_some());
        assert!(!snap.playing);

        // Graceful fallback mode: allow_simulated_fallback = true -> SimulatedPreview
        let fallback_cfg = MediaPlayerConfig {
            allow_simulated_fallback: true,
            simulated_resolution: (160, 90),
            ..MediaPlayerConfig::default()
        };
        let mut sim_player = MediaPlayer::from_probe_result(fallback_cfg, missing_probe, false);
        assert_eq!(
            sim_player.render_mode(),
            RenderPipelineMode::SimulatedPreview
        );
        assert!(matches!(
            sim_player.backend_state(),
            PlayerBackendState::DegradedSimulated { .. }
        ));
        sim_player
            .open("D:\\Anime\\Frieren\\S01E08.mkv")
            .expect("simulated fallback opens cleanly");
        assert!(sim_player.frame_slot().generation() >= 1);
    }

    #[test]
    fn playback_state_transitions_and_track_controls_work() {
        let cfg = MediaPlayerConfig {
            simulated_resolution: (128, 72),
            simulated_duration_secs: 120.0,
            ..MediaPlayerConfig::default()
        };
        let mut player = MediaPlayer::with_simulated_preview(cfg);
        assert_eq!(player.poll_snapshot().state, PlaybackState::Idle);

        player
            .open("http://127.0.0.1:18920/stream/dl-frieren-ep09/0")
            .expect("open succeeds");
        let snap = player.poll_snapshot();
        assert_eq!(snap.state, PlaybackState::Playing);
        assert!(snap.playing);
        assert_eq!(snap.video_width, 128);
        assert_eq!(snap.video_height, 72);
        assert_eq!(snap.active_subtitle_track, Some(1));

        // Pause -> toggle -> play
        assert!(!player.toggle_play().expect("toggle to pause"));
        assert_eq!(player.poll_snapshot().state, PlaybackState::Paused);
        assert!(player.toggle_play().expect("toggle to play"));
        assert_eq!(player.poll_snapshot().state, PlaybackState::Playing);

        // Speed & volume clamping
        player.set_speed(1.5).expect("set speed");
        player.set_volume(1.5).expect("volume clamps to 1.0");
        player.tick(10.0);
        let snap = player.poll_snapshot();
        assert!((snap.position_secs - 15.0).abs() < 1e-6);
        assert!((snap.volume - 1.0).abs() < 1e-6);
        assert!((snap.speed - 1.5).abs() < 1e-6);

        // Seek & subtitle controls
        player.seek(60.0).expect("seek to 60s");
        assert!((player.poll_snapshot().position_secs - 60.0).abs() < 1e-6);
        player
            .set_subtitle_track(Some(2))
            .expect("switch to subtitle 2");
        assert_eq!(player.poll_snapshot().active_subtitle_track, Some(2));
        let ext_id = player
            .add_external_subtitle(r"D:\Subs\Frieren_09.ass")
            .expect("add external sub");
        assert_eq!(player.poll_snapshot().active_subtitle_track, Some(ext_id));
        assert!(
            player
                .poll_snapshot()
                .tracks
                .iter()
                .any(|t| t.id == ext_id && t.external && t.selected)
        );

        // Reaching end transitions to Ended
        player.tick(100.0);
        let ended = player.poll_snapshot();
        assert_eq!(ended.state, PlaybackState::Ended);
        assert!(!ended.playing);
        assert!((ended.position_secs - 120.0).abs() < 1e-6);
    }

    #[test]
    fn simulated_frame_output_is_deterministic_and_animated() {
        let gen_a = SimulatedFrameGenerator::from_source("frieren-ep08.mkv");
        let gen_b = SimulatedFrameGenerator::from_source("frieren-ep08.mkv");

        let frame_t0_a = gen_a.generate_rgba(64, 36, 0.0);
        let frame_t0_b = gen_b.generate_rgba(64, 36, 0.0);
        assert_eq!(frame_t0_a.len(), 64 * 36 * 4);
        assert_eq!(frame_t0_a, frame_t0_b, "identical source + pts must match");
        assert!(
            frame_t0_a.as_chunks::<4>().0.iter().all(|px| px[3] == 255),
            "every pixel must have opaque straight alpha"
        );

        let frame_t5 = gen_a.generate_rgba(64, 36, 5.0);
        assert_ne!(
            frame_t0_a, frame_t5,
            "animated preview frame must evolve over playback time"
        );
    }
}
