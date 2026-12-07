//! Video playback pipeline for Anineko:
//! - Dynamic runtime `libmpv` loader (`libmpv-2.dll` / `mpv-2.dll` via `LIBMPV_PATH`,
//!   exe dir, and `%LOCALAPPDATA%\Anineko\runtime\`) with zero build-time linking
//! - Windows DX12/ANGLE zero-copy interop ([`angle::AngleContext`] matching `nana-gpu::NativeImportPool`)
//! - Software RGBA8 fallback (`CpuRgbaFallback`) and deterministic [`RenderPipelineMode::SimulatedPreview`]
//! - Low-contention [`VideoFrameSlot`] for NanaUI `HostTexture` presentation
//! - High-level [`MediaPlayer`] controller & [`PlaybackSnapshot`] telemetry

#[cfg(windows)]
pub mod angle;
pub mod anime4k;
pub mod enhancement;
pub mod ffi;
pub mod frame;
pub mod player;
pub mod session;

use thiserror::Error;

pub use anime4k::{format_mpv_glsl_shaders_list, materialize_anime4k_shaders};
pub use enhancement::{
    DisplayCapabilities, EnhancementStatus, HdrMode, MpvEnhancementPlan, NVIDIA_VENDOR_ID,
    SuperResolutionMode, VSR_QUALITY_DEFAULT, VSR_QUALITY_MAX, VSR_QUALITY_MIN,
    VideoEnhancementConfig, build_enhancement_plan, nvidia_vsr_vf_string,
    probe_display_capabilities, probe_display_capabilities_with_surface_hdr,
};
pub use ffi::{
    LibmpvProbeStatus, LoadedLibmpvInfo, candidate_paths, custom_libmpv_path, loaded_libmpv_dir,
    loaded_libmpv_info, managed_runtime_dir, probe_libmpv, set_custom_libmpv_path,
};
pub use frame::{
    Dx12SharedSurface, SimulatedFrameGenerator, VideoFrame, VideoFrameData, VideoFrameSlot,
};
pub use player::{
    MediaPlayer, MediaPlayerConfig, MediaTrack, PlayerBackendState, RenderPipelineMode, TrackKind,
};
pub use session::{MediaPlaybackHeaders, MpvSession, MpvSessionEvent, MpvSessionOptions};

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

/// Single media chapter parsed from `libmpv` `chapter-list`.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaChapter {
    pub title: String,
    pub start_secs: f64,
    pub end_secs: Option<f64>,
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
    pub active_audio_track: Option<i64>,
    pub active_subtitle_track: Option<i64>,
    pub chapters: Vec<MediaChapter>,
    pub display_capabilities: DisplayCapabilities,
    pub enhancement_status: EnhancementStatus,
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
            active_audio_track: None,
            active_subtitle_track: None,
            chapters: Vec::new(),
            display_capabilities: DisplayCapabilities::default(),
            enhancement_status: EnhancementStatus::default(),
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

    fn caps_nvidia_hdr(surface_hdr_capable: bool) -> DisplayCapabilities {
        DisplayCapabilities {
            adapter_name: Some("NVIDIA GeForce RTX 4080".to_string()),
            vendor_id: NVIDIA_VENDOR_ID,
            is_nvidia_gpu: true,
            display_hdr_supported: true,
            display_hdr_enabled: true,
            max_luminance_nits: Some(1000.0),
            surface_hdr_capable,
        }
    }

    fn caps_nvidia_sdr() -> DisplayCapabilities {
        DisplayCapabilities {
            adapter_name: Some("NVIDIA GeForce RTX 4070".to_string()),
            vendor_id: NVIDIA_VENDOR_ID,
            is_nvidia_gpu: true,
            display_hdr_supported: false,
            display_hdr_enabled: false,
            max_luminance_nits: Some(250.0),
            surface_hdr_capable: false,
        }
    }

    fn caps_amd_hdr(surface_hdr_capable: bool) -> DisplayCapabilities {
        DisplayCapabilities {
            adapter_name: Some("AMD Radeon RX 7900 XTX".to_string()),
            vendor_id: 0x1002,
            is_nvidia_gpu: false,
            display_hdr_supported: true,
            display_hdr_enabled: true,
            max_luminance_nits: Some(600.0),
            surface_hdr_capable,
        }
    }

    fn caps_intel_sdr() -> DisplayCapabilities {
        DisplayCapabilities {
            adapter_name: Some("Intel Arc A770".to_string()),
            vendor_id: 0x8086,
            is_nvidia_gpu: false,
            display_hdr_supported: true,
            display_hdr_enabled: false,
            max_luminance_nits: Some(400.0),
            surface_hdr_capable: true,
        }
    }

    #[test]
    fn enhancement_plan_matrix_covers_all_sr_hdr_and_capability_combinations() {
        let sr_modes = [
            SuperResolutionMode::Off,
            SuperResolutionMode::NvidiaVsr,
            SuperResolutionMode::QualityScaler,
            SuperResolutionMode::Anime4k(anineko_core::Anime4kPreset::ModeA),
        ];
        let hdr_modes = [
            HdrMode::Auto,
            HdrMode::Passthrough,
            HdrMode::SdrToneMap,
            HdrMode::Off,
        ];
        let profiles = [
            ("nvidia_hdr_surface", caps_nvidia_hdr(true)),
            ("nvidia_hdr_sdr_surface", caps_nvidia_hdr(false)),
            ("nvidia_sdr", caps_nvidia_sdr()),
            ("amd_hdr_surface", caps_amd_hdr(true)),
            ("amd_hdr_sdr_surface", caps_amd_hdr(false)),
            ("intel_hdr_disabled", caps_intel_sdr()),
        ];

        for (label, caps) in &profiles {
            for &sr in &sr_modes {
                for &hdr in &hdr_modes {
                    let cfg = VideoEnhancementConfig {
                        super_resolution: sr,
                        vsr_quality: 2,
                        hdr_mode: hdr,
                    };
                    let plan = build_enhancement_plan(cfg, caps, true);

                    assert_eq!(plan.status.requested_super_resolution, sr, "{label}");
                    assert_eq!(plan.status.requested_hdr_mode, hdr, "{label}");

                    // Verify Super Resolution expectations.
                    match sr {
                        SuperResolutionMode::Off => {
                            assert_eq!(
                                plan.status.active_super_resolution,
                                SuperResolutionMode::Off
                            );
                            assert_eq!(plan.hwdec, "auto");
                            assert!(plan.vf.is_empty());
                            assert_eq!(plan.option("scale"), Some("bilinear"));
                            assert_eq!(plan.option("sigmoid-upscaling"), Some("no"));
                        }
                        SuperResolutionMode::QualityScaler => {
                            assert_eq!(
                                plan.status.active_super_resolution,
                                SuperResolutionMode::QualityScaler
                            );
                            assert_eq!(plan.hwdec, "auto");
                            assert!(plan.vf.is_empty());
                            assert_eq!(plan.option("scale"), Some("ewa_lanczossharp"));
                            assert_eq!(plan.option("cscale"), Some("ewa_lanczossoft"));
                            assert_eq!(plan.option("dscale"), Some("mitchell"));
                            assert_eq!(plan.option("sigmoid-upscaling"), Some("yes"));
                        }
                        SuperResolutionMode::NvidiaVsr => {
                            if caps.is_nvidia_gpu {
                                assert_eq!(
                                    plan.status.active_super_resolution,
                                    SuperResolutionMode::NvidiaVsr
                                );
                                assert_eq!(plan.hwdec, "d3d11va");
                                assert_eq!(plan.vf, "d3d11vpp=scale=2:scaling-mode=nvidia");
                                assert!(plan.status.is_vsr_active());
                            } else {
                                assert_eq!(
                                    plan.status.active_super_resolution,
                                    SuperResolutionMode::QualityScaler
                                );
                                assert_eq!(plan.hwdec, "auto");
                                assert!(plan.vf.is_empty());
                                assert_eq!(plan.option("scale"), Some("ewa_lanczossharp"));
                                assert!(
                                    plan.status
                                        .fallback_reason
                                        .as_deref()
                                        .is_some_and(|r| r.contains("NVIDIA RTX VSR unavailable")),
                                    "non-NVIDIA VSR must record fallback reason for {label}"
                                );
                            }
                        }
                        SuperResolutionMode::Anime4k(preset) => {
                            assert_eq!(
                                plan.status.active_super_resolution,
                                SuperResolutionMode::Anime4k(preset)
                            );
                            assert_eq!(plan.hwdec, "auto");
                            assert!(plan.vf.is_empty());
                            assert!(plan.option("glsl-shaders").is_some_and(|v| !v.is_empty()));
                            // Software render (opengl = false) must degrade gracefully without panicking.
                            let sw_plan = build_enhancement_plan(cfg, caps, false);
                            assert_eq!(
                                sw_plan.status.active_super_resolution,
                                SuperResolutionMode::QualityScaler
                            );
                            assert!(sw_plan.status.fallback_reason.is_some());
                        }
                    }

                    // Verify HDR / Tone-Mapping expectations.
                    match hdr {
                        HdrMode::Auto => {
                            if caps.can_hdr_passthrough() {
                                assert_eq!(plan.status.active_hdr_mode, HdrMode::Passthrough);
                                assert_eq!(plan.option("target-colorspace-hint"), Some("yes"));
                                assert_eq!(plan.option("target-trc"), Some("pq"));
                                assert_eq!(plan.option("target-prim"), Some("bt.2020"));
                                assert!(plan.status.is_hdr_passthrough_active());
                            } else {
                                assert_eq!(plan.status.active_hdr_mode, HdrMode::SdrToneMap);
                                assert_eq!(plan.option("target-colorspace-hint"), Some("no"));
                                assert_eq!(plan.option("target-trc"), Some("srgb"));
                                assert_eq!(plan.option("target-prim"), Some("bt.709"));
                                assert_eq!(plan.option("tone-mapping"), Some("bt.2446a"));
                                assert_eq!(plan.option("hdr-compute-peak"), Some("yes"));
                            }
                        }
                        HdrMode::Passthrough => {
                            if caps.can_hdr_passthrough() {
                                assert_eq!(plan.status.active_hdr_mode, HdrMode::Passthrough);
                                assert_eq!(plan.option("target-colorspace-hint"), Some("yes"));
                                assert_eq!(plan.option("target-trc"), Some("pq"));
                                assert_eq!(plan.option("target-prim"), Some("bt.2020"));
                            } else {
                                assert_eq!(plan.status.active_hdr_mode, HdrMode::SdrToneMap);
                                assert_eq!(plan.option("target-colorspace-hint"), Some("no"));
                                assert_eq!(plan.option("target-trc"), Some("srgb"));
                                assert_eq!(plan.option("target-prim"), Some("bt.709"));
                                assert_eq!(plan.option("tone-mapping"), Some("bt.2446a"));
                                assert!(
                                    plan.status
                                        .fallback_reason
                                        .as_deref()
                                        .is_some_and(|r| r.contains("HDR passthrough unavailable")),
                                    "Passthrough fallback must record reason for {label}"
                                );
                            }
                        }
                        HdrMode::SdrToneMap => {
                            assert_eq!(plan.status.active_hdr_mode, HdrMode::SdrToneMap);
                            assert_eq!(plan.option("target-trc"), Some("srgb"));
                            assert_eq!(plan.option("target-prim"), Some("bt.709"));
                            assert_eq!(plan.option("tone-mapping"), Some("bt.2446a"));
                            assert_eq!(plan.option("hdr-compute-peak"), Some("yes"));
                        }
                        HdrMode::Off => {
                            assert_eq!(plan.status.active_hdr_mode, HdrMode::Off);
                            assert_eq!(plan.option("target-trc"), Some("srgb"));
                            assert_eq!(plan.option("target-prim"), Some("bt.709"));
                            assert_eq!(plan.option("hdr-compute-peak"), Some("no"));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn vsr_quality_levels_clamp_and_map_deterministically() {
        assert_eq!(
            nvidia_vsr_vf_string(0),
            "d3d11vpp=scale=1.5:scaling-mode=nvidia"
        );
        assert_eq!(
            nvidia_vsr_vf_string(1),
            "d3d11vpp=scale=1.5:scaling-mode=nvidia"
        );
        assert_eq!(
            nvidia_vsr_vf_string(2),
            "d3d11vpp=scale=2:scaling-mode=nvidia"
        );
        assert_eq!(
            nvidia_vsr_vf_string(3),
            "d3d11vpp=scale=2.5:scaling-mode=nvidia"
        );
        assert_eq!(
            nvidia_vsr_vf_string(4),
            "d3d11vpp=scale=3:scaling-mode=nvidia"
        );
        assert_eq!(
            nvidia_vsr_vf_string(99),
            "d3d11vpp=scale=3:scaling-mode=nvidia"
        );

        let caps = caps_nvidia_sdr();
        let sw_plan = build_enhancement_plan(
            VideoEnhancementConfig {
                super_resolution: SuperResolutionMode::NvidiaVsr,
                vsr_quality: 4,
                hdr_mode: HdrMode::SdrToneMap,
            },
            &caps,
            false,
        );
        assert_eq!(sw_plan.hwdec, "d3d11va-copy");
        assert_eq!(sw_plan.vf, "d3d11vpp=scale=3:scaling-mode=nvidia");
        assert_eq!(sw_plan.status.vsr_quality, 4);
    }

    #[test]
    fn runtime_mpv_rejection_falls_back_gracefully_for_vsr_and_hdr() {
        let caps = caps_nvidia_hdr(true);
        let plan = build_enhancement_plan(
            VideoEnhancementConfig {
                super_resolution: SuperResolutionMode::NvidiaVsr,
                vsr_quality: 3,
                hdr_mode: HdrMode::Passthrough,
            },
            &caps,
            true,
        );

        let mut applied: Vec<(String, String)> = Vec::new();
        let status = session::apply_plan_with_setter(&plan, true, |name, val| {
            applied.push((name.to_string(), val.to_string()));
            if name == "vf" && val.contains("d3d11vpp") {
                return Err("option error (-5)".to_string());
            }
            if name == "target-colorspace-hint" && val == "yes" {
                return Err("property unavailable (-10)".to_string());
            }
            if name == "tone-mapping" && val == "bt.2446a" {
                return Err("unsupported tonemap (-4)".to_string());
            }
            Ok(())
        });

        assert_eq!(
            status.requested_super_resolution,
            SuperResolutionMode::NvidiaVsr
        );
        assert_eq!(
            status.active_super_resolution,
            SuperResolutionMode::QualityScaler
        );
        assert_eq!(status.requested_hdr_mode, HdrMode::Passthrough);
        assert_eq!(status.active_hdr_mode, HdrMode::SdrToneMap);
        let reason = status
            .fallback_reason
            .as_deref()
            .expect("runtime rejection must record fallback reason");
        assert!(reason.contains("d3d11vpp"));
        assert!(reason.contains("HDR passthrough"));
        assert!(
            applied.iter().any(|(k, v)| k == "vf" && v.is_empty()),
            "rejected d3d11vpp filter must be cleared"
        );
        assert!(
            applied
                .iter()
                .any(|(k, v)| k == "tone-mapping" && v == "spline"),
            "rejected bt.2446a must fall back to spline"
        );
    }

    #[test]
    fn simulated_player_supports_live_enhancement_switching_and_snapshot_telemetry() {
        let cfg = MediaPlayerConfig {
            simulated_resolution: (128, 72),
            enhancement: VideoEnhancementConfig {
                super_resolution: SuperResolutionMode::NvidiaVsr,
                vsr_quality: 2,
                hdr_mode: HdrMode::Auto,
            },
            display_capabilities_override: Some(caps_nvidia_hdr(true)),
            ..MediaPlayerConfig::default()
        };
        let mut player = MediaPlayer::with_simulated_preview(cfg);

        // Initial snapshot reflects init-time config & NVIDIA+HDR capabilities.
        let snap = player.poll_snapshot();
        assert!(snap.display_capabilities.is_nvidia_gpu);
        assert!(snap.display_capabilities.can_hdr_passthrough());
        assert_eq!(
            snap.enhancement_status.active_super_resolution,
            SuperResolutionMode::NvidiaVsr
        );
        assert_eq!(
            snap.enhancement_status.active_hdr_mode,
            HdrMode::Passthrough
        );
        assert!(snap.enhancement_status.fallback_reason.is_none());

        // Switch live to QualityScaler + SdrToneMap.
        let status = player.set_enhancement_config(VideoEnhancementConfig {
            super_resolution: SuperResolutionMode::QualityScaler,
            vsr_quality: 2,
            hdr_mode: HdrMode::SdrToneMap,
        });
        assert_eq!(
            status.active_super_resolution,
            SuperResolutionMode::QualityScaler
        );
        assert_eq!(status.active_hdr_mode, HdrMode::SdrToneMap);
        assert_eq!(player.poll_snapshot().enhancement_status, status);

        // Switch display capabilities to non-NVIDIA SDR and request VSR + Passthrough -> both fall back cleanly.
        player.set_display_capabilities(caps_intel_sdr());
        let fallback = player.set_enhancement_config(VideoEnhancementConfig {
            super_resolution: SuperResolutionMode::NvidiaVsr,
            vsr_quality: 4,
            hdr_mode: HdrMode::Passthrough,
        });
        assert_eq!(
            fallback.active_super_resolution,
            SuperResolutionMode::QualityScaler
        );
        assert_eq!(fallback.active_hdr_mode, HdrMode::SdrToneMap);
        assert!(fallback.is_fallback());
        let snap2 = player.poll_snapshot();
        assert!(!snap2.display_capabilities.is_nvidia_gpu);
        assert_eq!(snap2.enhancement_status, fallback);

        // Switch back to Off + Off -> clears fallback reason.
        let off = player.set_enhancement_config(VideoEnhancementConfig {
            super_resolution: SuperResolutionMode::Off,
            vsr_quality: 2,
            hdr_mode: HdrMode::Off,
        });
        assert_eq!(off.active_super_resolution, SuperResolutionMode::Off);
        assert_eq!(off.active_hdr_mode, HdrMode::Off);
        assert!(!off.is_fallback());
    }

    #[test]
    fn windows_dxgi_probe_smoke_test_never_panics() {
        let caps_default = probe_display_capabilities();
        assert_eq!(
            caps_default.is_nvidia_gpu,
            caps_default.vendor_id == NVIDIA_VENDOR_ID
        );
        assert!(
            !caps_default.display_hdr_enabled || caps_default.display_hdr_supported,
            "enabled HDR implies display HDR support"
        );
        assert!(
            !caps_default.surface_hdr_capable,
            "default 8-bit BGRA8/RGBA8 pipeline must report surface_hdr_capable = false"
        );
        if let Some(nits) = caps_default.max_luminance_nits {
            assert!(nits.is_finite() && nits > 0.0);
        }

        let caps_hdr_surface = probe_display_capabilities_with_surface_hdr(true);
        assert!(caps_hdr_surface.surface_hdr_capable);
        assert_eq!(caps_hdr_surface.vendor_id, caps_default.vendor_id);
        assert_eq!(caps_hdr_surface.adapter_name, caps_default.adapter_name);
    }

    #[test]
    fn frame_slot_recycles_rgba_buffers_and_preserves_monotonic_generation() {
        use std::sync::Arc;

        let slot = VideoFrameSlot::new();
        assert_eq!(slot.generation(), 0);

        // 1. Explicit recycle_buffer -> take_reusable_buffer reuses the exact heap allocation.
        let mut buf = slot.take_reusable_buffer(64 * 36 * 4);
        assert_eq!(buf.len(), 64 * 36 * 4);
        let original_ptr = buf.as_ptr();
        buf[0] = 42;
        slot.recycle_buffer(buf);

        let reused = slot.take_reusable_buffer(64 * 36 * 4);
        assert_eq!(reused.len(), 64 * 36 * 4);
        assert_eq!(
            reused.as_ptr(),
            original_ptr,
            "spare buffer pool must reuse heap allocation without reallocating"
        );

        // 2. Publishing a replacement frame automatically reclaims the previous RGBA buffer
        //    when no consumer still holds a reference to it.
        let g1 = slot.publish_rgba(
            64,
            36,
            64 * 4,
            0.0,
            reused,
            RenderPipelineMode::SimulatedPreview,
        );
        assert_eq!(g1, 1);
        assert_eq!(slot.generation(), 1);

        let buf2 = slot.take_reusable_buffer(64 * 36 * 4);
        let ptr2 = buf2.as_ptr();
        assert_ne!(ptr2, original_ptr, "first buffer is currently held by slot");

        let g2 = slot.publish_rgba(
            64,
            36,
            64 * 4,
            0.5,
            buf2,
            RenderPipelineMode::SimulatedPreview,
        );
        assert_eq!(g2, 2);
        assert_eq!(slot.generation(), 2);

        // Previous frame's buffer (original_ptr) was automatically reclaimed into spare!
        let reclaimed = slot.take_reusable_buffer(64 * 36 * 4);
        assert_eq!(
            reclaimed.as_ptr(),
            original_ptr,
            "replacing an unshared frame must recycle its RGBA buffer"
        );

        // 3. Explicit recycle_frame reclaims the consumer's last Arc<VideoFrame>.
        let mut last_seen = 0;
        let held = slot.take_if_newer(&mut last_seen).expect("latest frame");
        assert_eq!(last_seen, 2);
        assert!(
            !slot.recycle_frame(Arc::clone(&held)),
            "shared Arc cannot be reclaimed yet"
        );
        slot.clear();
        assert!(
            slot.recycle_frame(held),
            "last strong reference to RGBA frame must reclaim cleanly"
        );
        let after_clear = slot.take_reusable_buffer(64 * 36 * 4);
        assert_eq!(after_clear.as_ptr(), ptr2);

        // Generation remains strictly monotonic after clear.
        let g3 = slot.publish_rgba(
            64,
            36,
            64 * 4,
            1.0,
            after_clear,
            RenderPipelineMode::SimulatedPreview,
        );
        assert_eq!(g3, 3);
        assert_eq!(slot.generation(), 3);
    }

    #[test]
    fn tick_and_render_renders_at_most_once_clamps_dimensions_and_skips_when_paused() {
        let cfg = MediaPlayerConfig {
            simulated_resolution: (320, 180),
            simulated_duration_secs: 60.0,
            ..MediaPlayerConfig::default()
        };
        let mut player = MediaPlayer::with_simulated_preview(cfg);
        let slot = player.frame_slot();

        // Idle player never renders.
        assert_eq!(player.tick_and_render(0.016, 0, 0), None);
        assert_eq!(slot.generation(), 0);

        // Open publishes initial frame (gen 1).
        player.open("frieren-ep01.mkv").expect("open");
        assert_eq!(slot.generation(), 1);

        // Playing: each tick_and_render advances generation by EXACTLY 1 (no double render!).
        let g2 = player
            .tick_and_render(0.5, 0, 0)
            .expect("playing tick renders once");
        assert_eq!(g2, 2);
        assert_eq!(slot.generation(), 2);
        let f2 = slot.latest().expect("frame 2");
        assert_eq!((f2.width, f2.height), (320, 180));

        // Clamping to smaller target preserves aspect ratio and fits inside target.
        let g3 = player
            .tick_and_render(0.5, 160, 120)
            .expect("clamped render");
        assert_eq!(g3, 3);
        assert_eq!(slot.generation(), 3);
        let f3 = slot.latest().expect("frame 3");
        assert_eq!((f3.width, f3.height), (160, 90));

        // Target larger than native video does NOT upscale unnecessarily.
        let g4 = player
            .tick_and_render(0.5, 960, 540)
            .expect("native bounded render");
        assert_eq!(g4, 4);
        let f4 = slot.latest().expect("frame 4");
        assert_eq!((f4.width, f4.height), (320, 180));

        // Pause: repeated tick_and_render at the same position & size skips redundant renders!
        player.pause().expect("pause");
        assert_eq!(player.tick_and_render(0.5, 960, 540), None);
        assert_eq!(player.tick_and_render(0.5, 0, 0), None);
        assert_eq!(slot.generation(), 4);

        // Changing target resolution while paused renders once, then skips again.
        let g5 = player
            .tick_and_render(0.5, 160, 90)
            .expect("resize while paused renders once");
        assert_eq!(g5, 5);
        assert_eq!(player.tick_and_render(0.5, 160, 90), None);
        assert_eq!(slot.generation(), 5);

        // Changing subtitle track while paused forces a single re-render on next tick.
        player.set_subtitle_track(Some(2)).expect("switch sub");
        let g6 = player
            .tick_and_render(0.5, 160, 90)
            .expect("forced re-render after subtitle change");
        assert_eq!(g6, 6);
        assert_eq!(player.tick_and_render(0.5, 160, 90), None);

        // Seek while paused updates frame immediately and subsequent paused ticks skip.
        player.seek(20.0).expect("seek");
        assert_eq!(slot.generation(), 7);
        assert_eq!(player.tick_and_render(0.5, 0, 0), None);
        assert_eq!(slot.generation(), 7);
    }

    #[test]
    fn frame_slot_handles_nonzero_offset_and_padded_stride_without_extra_copy() {
        let slot = VideoFrameSlot::new();
        // Leading alignment offset = 16 bytes, width = 2 (8B/row), padded stride = 16 bytes, height = 2.
        let mut backing = vec![0xAAu8; 16 + 32];
        backing[16..24].copy_from_slice(&[10, 20, 30, 255, 40, 50, 60, 255]);
        backing[32..40].copy_from_slice(&[70, 80, 90, 255, 100, 110, 120, 255]);
        let backing_ptr = backing.as_ptr();

        let frame_gen = slot.publish_rgba_with_offset(
            2,
            2,
            16,
            16,
            1.5,
            backing,
            RenderPipelineMode::CpuRgbaFallback,
        );
        assert_eq!(frame_gen, 1);
        let mut seen = 0;
        let frame = slot.take_if_newer(&mut seen).expect("frame present");
        let pixels = frame.rgba_pixels().expect("rgba slice starts at offset");
        assert_eq!(pixels.len(), 32);
        assert_eq!(&pixels[0..8], &[10, 20, 30, 255, 40, 50, 60, 255]);
        assert_eq!(&pixels[16..24], &[70, 80, 90, 255, 100, 110, 120, 255]);
        let packed = frame.to_tightly_packed_rgba().expect("tightly packed");
        assert_eq!(
            packed,
            vec![
                10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255
            ]
        );

        slot.clear();
        assert!(slot.recycle_frame(frame));
        let recycled = slot.take_reusable_buffer(48);
        assert_eq!(recycled.as_ptr(), backing_ptr);
    }

    #[test]
    fn simulated_player_uses_honest_render_mode_and_enhancement_plan() {
        let cfg = MediaPlayerConfig {
            prefer_dx12_zero_copy: true,
            display_capabilities_override: Some(caps_nvidia_hdr(false)),
            ..MediaPlayerConfig::default()
        };
        let mut player = MediaPlayer::with_simulated_preview(cfg);
        assert_eq!(player.render_mode(), RenderPipelineMode::SimulatedPreview);
        let mut snap = player.poll_snapshot();
        assert_eq!(snap.render_mode, RenderPipelineMode::SimulatedPreview);
        assert_eq!(snap.enhancement_status.active_hdr_mode, HdrMode::SdrToneMap);
        let updated = player.set_enhancement_config(VideoEnhancementConfig {
            super_resolution: SuperResolutionMode::NvidiaVsr,
            vsr_quality: 2,
            hdr_mode: HdrMode::Passthrough,
        });
        assert_eq!(updated.active_hdr_mode, HdrMode::SdrToneMap);
        let promoted = player.set_display_capabilities(caps_nvidia_hdr(true));
        assert_eq!(promoted.active_hdr_mode, HdrMode::Passthrough);
        snap = player.poll_snapshot();
        assert_eq!(snap.render_mode, RenderPipelineMode::SimulatedPreview);
    }
}
