//! Video enhancement pipeline: NVIDIA RTX Video Super Resolution (VSR), cross-GPU
//! high-quality mpv scaling, Windows DXGI hardware/HDR display probing, and
//! Auto HDR / HDR Passthrough / SDR Tone-Mapping orchestration.

use anineko_core::{Anime4kPreset, AppPaths};

use crate::anime4k::{format_mpv_glsl_shaders_list, materialize_anime4k_shaders};

/// PCI vendor ID for NVIDIA GPUs (`0x10DE`).
pub const NVIDIA_VENDOR_ID: u32 = 0x10DE;

/// Minimum allowed NVIDIA RTX VSR quality tier.
pub const VSR_QUALITY_MIN: u8 = 1;
/// Default NVIDIA RTX VSR quality tier (balanced 2x upscale).
pub const VSR_QUALITY_DEFAULT: u8 = 2;
/// Maximum allowed NVIDIA RTX VSR quality tier.
pub const VSR_QUALITY_MAX: u8 = 4;

/// Requested video super-resolution / upscaling mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SuperResolutionMode {
    /// Standard low-overhead scaling with no super-resolution filters.
    #[default]
    Off,
    /// NVIDIA RTX Video Super Resolution via Windows `d3d11va` + `d3d11vpp` (`scaling-mode=nvidia`).
    /// Falls back gracefully to [`Self::QualityScaler`] on non-NVIDIA GPUs or unsupported `libmpv` builds.
    NvidiaVsr,
    /// Cross-GPU high-quality mpv shader scaling (`ewa_lanczossharp`, `ewa_lanczossoft`,
    /// `mitchell`, `sigmoid-upscaling=yes`).
    QualityScaler,
    /// Anime4K GLSL shaders (`glsl-shaders`) applied on GPU-backed `libmpv`.
    Anime4k(Anime4kPreset),
}

impl SuperResolutionMode {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::NvidiaVsr => "NVIDIA RTX VSR",
            Self::QualityScaler => "Quality Scaler",
            Self::Anime4k(_) => "Anime4K GLSL",
        }
    }

    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Off => "SR Off",
            Self::NvidiaVsr => "RTX VSR",
            Self::QualityScaler => "HQ Scale",
            Self::Anime4k(_) => "Anime4K",
        }
    }
}

/// Requested HDR / tone-mapping output mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HdrMode {
    /// Detects Windows display HDR state & surface capability: uses HDR passthrough/metadata
    /// when both display HDR and the video surface support HDR, otherwise applies high-quality
    /// SDR tone mapping (`bt.2446a` + `hdr-compute-peak=yes`).
    #[default]
    Auto,
    /// Explicitly requests HDR passthrough (`target-colorspace-hint=yes`, PQ / BT.2020) when
    /// supported by both display and presentation surface, with safe fallback to SDR tone mapping.
    Passthrough,
    /// Explicitly tone-maps HDR content to sRGB / BT.709 (`tone-mapping=bt.2446a`, `hdr-compute-peak=yes`).
    SdrToneMap,
    /// Legacy sRGB / BT.709 target without dynamic HDR tone-mapping overrides.
    Off,
}

impl HdrMode {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto HDR",
            Self::Passthrough => "HDR Passthrough",
            Self::SdrToneMap => "SDR Tone-Map",
            Self::Off => "Off (Legacy SDR)",
        }
    }

    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "HDR Auto",
            Self::Passthrough => "HDR PQ",
            Self::SdrToneMap => "SDR TM",
            Self::Off => "SDR",
        }
    }
}

/// User/application configuration for video upscaling and HDR processing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VideoEnhancementConfig {
    pub super_resolution: SuperResolutionMode,
    /// NVIDIA RTX VSR quality tier (`1..=4`, default `2`).
    pub vsr_quality: u8,
    pub hdr_mode: HdrMode,
}

impl Default for VideoEnhancementConfig {
    fn default() -> Self {
        Self {
            super_resolution: SuperResolutionMode::Off,
            vsr_quality: VSR_QUALITY_DEFAULT,
            hdr_mode: HdrMode::Auto,
        }
    }
}

impl VideoEnhancementConfig {
    /// Returns [`Self::vsr_quality`] clamped to the valid `1..=4` range.
    #[must_use]
    pub const fn clamped_vsr_quality(&self) -> u8 {
        if self.vsr_quality < VSR_QUALITY_MIN {
            VSR_QUALITY_MIN
        } else if self.vsr_quality > VSR_QUALITY_MAX {
            VSR_QUALITY_MAX
        } else {
            self.vsr_quality
        }
    }
}

/// Hardware GPU and display HDR capability probe result.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DisplayCapabilities {
    pub adapter_name: Option<String>,
    pub vendor_id: u32,
    pub is_nvidia_gpu: bool,
    pub display_hdr_supported: bool,
    pub display_hdr_enabled: bool,
    pub max_luminance_nits: Option<f32>,
    /// Whether the active video presentation surface can carry HDR pixel values
    /// (e.g. FP16 / 10-bit PQ). Note: `nana-gpu::NativeImportPool` and `CpuRgbaFallback`
    /// currently transport 8-bit `BGRA8`/`RGBA8` frames, so this defaults to `false`
    /// unless a wide/HDR video surface is explicitly attached.
    pub surface_hdr_capable: bool,
}

impl DisplayCapabilities {
    /// Returns `true` only when the display supports HDR, Windows HDR is enabled on the
    /// output, AND the video presentation surface can carry HDR signal values.
    #[must_use]
    pub const fn can_hdr_passthrough(&self) -> bool {
        self.display_hdr_supported && self.display_hdr_enabled && self.surface_hdr_capable
    }
}

/// Active vs requested enhancement telemetry exposed on [`crate::PlaybackSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnhancementStatus {
    pub requested_super_resolution: SuperResolutionMode,
    pub active_super_resolution: SuperResolutionMode,
    pub vsr_quality: u8,
    pub requested_hdr_mode: HdrMode,
    pub active_hdr_mode: HdrMode,
    pub active_filter_summary: String,
    pub active_hdr_summary: String,
    pub fallback_reason: Option<String>,
}

impl Default for EnhancementStatus {
    fn default() -> Self {
        Self {
            requested_super_resolution: SuperResolutionMode::Off,
            active_super_resolution: SuperResolutionMode::Off,
            vsr_quality: VSR_QUALITY_DEFAULT,
            requested_hdr_mode: HdrMode::Auto,
            active_hdr_mode: HdrMode::SdrToneMap,
            active_filter_summary: "Standard (bilinear)".to_string(),
            active_hdr_summary: "SDR Tone-Map (bt.2446a)".to_string(),
            fallback_reason: None,
        }
    }
}

impl EnhancementStatus {
    /// Returns `true` when either Super Resolution or HDR fell back from the requested mode.
    #[must_use]
    pub fn is_fallback(&self) -> bool {
        self.fallback_reason.is_some()
    }

    /// Returns `true` when NVIDIA RTX Video Super Resolution is actively engaged.
    #[must_use]
    pub const fn is_vsr_active(&self) -> bool {
        matches!(self.active_super_resolution, SuperResolutionMode::NvidiaVsr)
    }

    /// Returns `true` when native HDR passthrough is actively engaged.
    #[must_use]
    pub const fn is_hdr_passthrough_active(&self) -> bool {
        matches!(self.active_hdr_mode, HdrMode::Passthrough)
    }
}

/// Deterministic `libmpv` option & filter plan computed from [`VideoEnhancementConfig`]
/// and [`DisplayCapabilities`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MpvEnhancementPlan {
    /// Desired `hwdec` value for this mode (`d3d11va` / `d3d11va-copy` for VSR, else `auto` / `auto-copy`).
    pub hwdec: &'static str,
    /// Video filter graph string for mpv's `vf` option/property (`""` clears active video filters).
    pub vf: String,
    /// Ordered `(option_name, option_value)` pairs for scaler and HDR/color-management properties.
    pub options: Vec<(&'static str, String)>,
    /// Resolved status prior to any runtime `libmpv` rejection.
    pub status: EnhancementStatus,
}

impl MpvEnhancementPlan {
    /// Looks up the planned value of a named mpv option.
    #[must_use]
    pub fn option(&self, key: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value.as_str())
    }
}

/// Formats the mpv `d3d11vpp` NVIDIA VSR filter string for a `1..=4` quality tier.
#[must_use]
pub fn nvidia_vsr_vf_string(vsr_quality: u8) -> String {
    let scale = match vsr_quality.clamp(VSR_QUALITY_MIN, VSR_QUALITY_MAX) {
        1 => "1.5",
        2 => "2",
        3 => "2.5",
        _ => "3",
    };
    format!("d3d11vpp=scale={scale}:scaling-mode=nvidia")
}

/// Builds a deterministic [`MpvEnhancementPlan`] for a given [`VideoEnhancementConfig`],
/// [`DisplayCapabilities`], and rendering mode (`opengl = true` for DX12/ANGLE zero-copy,
/// `false` for software RGBA rendering).
#[must_use]
pub fn build_enhancement_plan(
    config: VideoEnhancementConfig,
    caps: &DisplayCapabilities,
    opengl: bool,
) -> MpvEnhancementPlan {
    let vsr_quality = config.clamped_vsr_quality();
    let mut options: Vec<(&'static str, String)> = Vec::with_capacity(10);
    let mut fallbacks: Vec<String> = Vec::new();

    // 1. Resolve Super Resolution & Scaler options.
    let (active_sr, hwdec, vf, active_filter_summary) = match config.super_resolution {
        SuperResolutionMode::Off => {
            options.push(("scale", "bilinear".to_string()));
            options.push(("cscale", "bilinear".to_string()));
            options.push(("dscale", "mitchell".to_string()));
            options.push(("sigmoid-upscaling", "no".to_string()));
            options.push(("glsl-shaders", String::new()));
            (
                SuperResolutionMode::Off,
                if opengl { "auto" } else { "auto-copy" },
                String::new(),
                "Standard (bilinear)".to_string(),
            )
        }
        SuperResolutionMode::QualityScaler => {
            push_quality_scaler_options(&mut options);
            options.push(("glsl-shaders", String::new()));
            (
                SuperResolutionMode::QualityScaler,
                if opengl { "auto" } else { "auto-copy" },
                String::new(),
                "QualityScaler (ewa_lanczossharp + sigmoid)".to_string(),
            )
        }
        SuperResolutionMode::NvidiaVsr => {
            options.push(("glsl-shaders", String::new()));
            if caps.is_nvidia_gpu {
                let vf_str = nvidia_vsr_vf_string(vsr_quality);
                // Keep high-quality residual viewport scaling alongside d3d11vpp.
                push_quality_scaler_options(&mut options);
                let summary = format!("NVIDIA RTX VSR Q{vsr_quality} ({vf_str})");
                (
                    SuperResolutionMode::NvidiaVsr,
                    if opengl { "d3d11va" } else { "d3d11va-copy" },
                    vf_str,
                    summary,
                )
            } else {
                push_quality_scaler_options(&mut options);
                let adapter_desc = caps.adapter_name.as_deref().unwrap_or("non-NVIDIA GPU");
                fallbacks.push(format!(
                    "NVIDIA RTX VSR unavailable on {adapter_desc}; using QualityScaler"
                ));
                (
                    SuperResolutionMode::QualityScaler,
                    if opengl { "auto" } else { "auto-copy" },
                    String::new(),
                    "QualityScaler (ewa_lanczossharp, VSR fallback)".to_string(),
                )
            }
        }
        SuperResolutionMode::Anime4k(preset) => {
            push_quality_scaler_options(&mut options);
            if !opengl {
                options.push(("glsl-shaders", String::new()));
                fallbacks.push(
                    "Anime4K GLSL shaders require GPU/OpenGL rendering; falling back to QualityScaler"
                        .to_string(),
                );
                (
                    SuperResolutionMode::QualityScaler,
                    "auto-copy",
                    String::new(),
                    "QualityScaler (CPU render Anime4K fallback)".to_string(),
                )
            } else {
                let shaders_dir = AppPaths::resolve().shaders_dir();
                match materialize_anime4k_shaders(&shaders_dir, preset) {
                    Ok(paths) => {
                        let joined = format_mpv_glsl_shaders_list(&paths);
                        options.push(("glsl-shaders", joined));
                        (
                            SuperResolutionMode::Anime4k(preset),
                            "auto",
                            String::new(),
                            format!("Anime4K {}", preset.label_zh()),
                        )
                    }
                    Err(err) => {
                        options.push(("glsl-shaders", String::new()));
                        fallbacks.push(format!(
                            "Failed to materialize Anime4K shaders ({err}); using QualityScaler"
                        ));
                        (
                            SuperResolutionMode::QualityScaler,
                            "auto",
                            String::new(),
                            "QualityScaler (Anime4K shader IO fallback)".to_string(),
                        )
                    }
                }
            }
        }
    };

    // 2. Resolve HDR / Tone Mapping options.
    let (active_hdr, active_hdr_summary) = match config.hdr_mode {
        HdrMode::Auto => {
            if caps.can_hdr_passthrough() {
                push_hdr_passthrough_options(&mut options, caps.max_luminance_nits);
                (HdrMode::Passthrough, hdr_passthrough_summary(caps))
            } else {
                push_sdr_tonemap_options(&mut options);
                if caps.display_hdr_enabled && !caps.surface_hdr_capable {
                    fallbacks.push(
                        "Display HDR is enabled but active video surface is 8-bit SDR; using SDR tone mapping"
                            .to_string(),
                    );
                }
                (HdrMode::SdrToneMap, "SDR Tone-Map (bt.2446a)".to_string())
            }
        }
        HdrMode::Passthrough => {
            if caps.can_hdr_passthrough() {
                push_hdr_passthrough_options(&mut options, caps.max_luminance_nits);
                (HdrMode::Passthrough, hdr_passthrough_summary(caps))
            } else {
                push_sdr_tonemap_options(&mut options);
                fallbacks.push(hdr_passthrough_fallback_reason(caps));
                (
                    HdrMode::SdrToneMap,
                    "SDR Tone-Map (bt.2446a, HDR fallback)".to_string(),
                )
            }
        }
        HdrMode::SdrToneMap => {
            push_sdr_tonemap_options(&mut options);
            (HdrMode::SdrToneMap, "SDR Tone-Map (bt.2446a)".to_string())
        }
        HdrMode::Off => {
            push_legacy_sdr_options(&mut options);
            (HdrMode::Off, "Legacy SDR (srgb / bt.709)".to_string())
        }
    };

    let fallback_reason = (!fallbacks.is_empty()).then(|| fallbacks.join("; "));

    MpvEnhancementPlan {
        hwdec,
        vf,
        options,
        status: EnhancementStatus {
            requested_super_resolution: config.super_resolution,
            active_super_resolution: active_sr,
            vsr_quality,
            requested_hdr_mode: config.hdr_mode,
            active_hdr_mode: active_hdr,
            active_filter_summary,
            active_hdr_summary,
            fallback_reason,
        },
    }
}

fn push_quality_scaler_options(options: &mut Vec<(&'static str, String)>) {
    options.push(("scale", "ewa_lanczossharp".to_string()));
    options.push(("cscale", "ewa_lanczossoft".to_string()));
    options.push(("dscale", "mitchell".to_string()));
    options.push(("sigmoid-upscaling", "yes".to_string()));
}

fn push_hdr_passthrough_options(
    options: &mut Vec<(&'static str, String)>,
    max_luminance_nits: Option<f32>,
) {
    options.push(("target-colorspace-hint", "yes".to_string()));
    options.push(("target-trc", "pq".to_string()));
    options.push(("target-prim", "bt.2020".to_string()));
    options.push(("tone-mapping", "auto".to_string()));
    options.push(("hdr-compute-peak", "yes".to_string()));
    let peak = match max_luminance_nits {
        Some(nits) if nits.is_finite() && nits >= 100.0 => {
            format!("{:.0}", nits.clamp(100.0, 10_000.0))
        }
        _ => "auto".to_string(),
    };
    options.push(("target-peak", peak));
}

pub(crate) fn push_sdr_tonemap_options(options: &mut Vec<(&'static str, String)>) {
    options.push(("target-colorspace-hint", "no".to_string()));
    options.push(("target-trc", "srgb".to_string()));
    options.push(("target-prim", "bt.709".to_string()));
    options.push(("tone-mapping", "bt.2446a".to_string()));
    options.push(("hdr-compute-peak", "yes".to_string()));
    options.push(("target-peak", "auto".to_string()));
}

fn push_legacy_sdr_options(options: &mut Vec<(&'static str, String)>) {
    options.push(("target-colorspace-hint", "no".to_string()));
    options.push(("target-trc", "srgb".to_string()));
    options.push(("target-prim", "bt.709".to_string()));
    options.push(("tone-mapping", "auto".to_string()));
    options.push(("hdr-compute-peak", "no".to_string()));
    options.push(("target-peak", "auto".to_string()));
}

fn hdr_passthrough_summary(caps: &DisplayCapabilities) -> String {
    match caps.max_luminance_nits {
        Some(nits) if nits.is_finite() && nits >= 100.0 => {
            format!("HDR Passthrough (PQ / BT.2020, {:.0} nits)", nits)
        }
        _ => "HDR Passthrough (PQ / BT.2020)".to_string(),
    }
}

fn hdr_passthrough_fallback_reason(caps: &DisplayCapabilities) -> String {
    if !caps.display_hdr_supported {
        "HDR passthrough unavailable: display does not report HDR support; using SDR tone mapping"
            .to_string()
    } else if !caps.display_hdr_enabled {
        "HDR passthrough unavailable: Windows HDR is disabled on the active display; using SDR tone mapping"
            .to_string()
    } else {
        "HDR passthrough unavailable: active video surface is 8-bit SDR (BGRA8); using SDR tone mapping"
            .to_string()
    }
}

/// Probes the active GPU adapter and primary display HDR capabilities.
///
/// On Windows, queries DXGI (`IDXGIFactory6` / `IDXGIFactory1` + `IDXGIOutput6::GetDesc1`).
/// On headless or non-Windows environments, never panics and returns safe defaults.
///
/// Because `nana-gpu::NativeImportPool` and `CpuRgbaFallback` currently transport 8-bit
/// `BGRA8`/`RGBA8` frames, `surface_hdr_capable` defaults to `false`.
#[must_use]
pub fn probe_display_capabilities() -> DisplayCapabilities {
    probe_display_capabilities_with_surface_hdr(default_surface_hdr_capable())
}

/// Same as [`probe_display_capabilities`], allowing the caller to declare whether the
/// attached presentation surface supports HDR (e.g. FP16 / 10-bit PQ swapchain & texture).
#[must_use]
pub fn probe_display_capabilities_with_surface_hdr(
    surface_hdr_capable: bool,
) -> DisplayCapabilities {
    #[cfg(windows)]
    {
        let mut caps = windows_dxgi::probe().unwrap_or_default();
        caps.surface_hdr_capable = surface_hdr_capable;
        caps
    }
    #[cfg(not(windows))]
    {
        DisplayCapabilities {
            surface_hdr_capable,
            ..DisplayCapabilities::default()
        }
    }
}

const fn default_surface_hdr_capable() -> bool {
    #[cfg(windows)]
    {
        crate::angle::AngleContext::supports_hdr_surface()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
mod windows_dxgi {
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE,
        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
        IDXGIOutput, IDXGIOutput6,
    };
    use windows::core::Interface;

    use super::{DisplayCapabilities, NVIDIA_VENDOR_ID};

    fn decode_utf16_nul(buf: &[u16]) -> Option<String> {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let text = String::from_utf16_lossy(&buf[..len]).trim().to_string();
        (!text.is_empty()).then_some(text)
    }

    fn is_software_adapter(desc: &DXGI_ADAPTER_DESC1) -> bool {
        (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0
    }

    fn pick_primary_adapter(
        factory: &IDXGIFactory1,
    ) -> Option<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)> {
        // Prefer the high-performance hardware adapter via IDXGIFactory6 so hybrid/Optimus
        // systems report their discrete NVIDIA GPU accurately.
        let mut fallback_software: Option<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)> = None;

        if let Ok(factory6) = factory.cast::<IDXGIFactory6>() {
            let mut idx = 0u32;
            while let Ok(adapter) = unsafe {
                factory6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                    idx,
                    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                )
            } {
                idx = idx.saturating_add(1);
                if let Ok(desc) = unsafe { adapter.GetDesc1() } {
                    if !is_software_adapter(&desc) {
                        return Some((adapter, desc));
                    }
                    if fallback_software.is_none() {
                        fallback_software = Some((adapter, desc));
                    }
                }
            }
        }

        let mut idx = 0u32;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
            idx = idx.saturating_add(1);
            if let Ok(desc) = unsafe { adapter.GetDesc1() } {
                if !is_software_adapter(&desc) {
                    return Some((adapter, desc));
                }
                if fallback_software.is_none() {
                    fallback_software = Some((adapter, desc));
                }
            }
        }

        fallback_software
    }

    fn find_primary_output(
        factory: &IDXGIFactory1,
        primary_adapter: &IDXGIAdapter1,
    ) -> Option<IDXGIOutput> {
        if let Ok(output) = unsafe { primary_adapter.EnumOutputs(0) } {
            return Some(output);
        }
        // On MUX-less hybrid laptops, displays are attached to the iGPU rather than the dGPU.
        let mut idx = 0u32;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
            idx = idx.saturating_add(1);
            if let Ok(output) = unsafe { adapter.EnumOutputs(0) } {
                return Some(output);
            }
        }
        None
    }

    pub(super) fn probe() -> Option<DisplayCapabilities> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
        let (adapter, adapter_desc) = pick_primary_adapter(&factory)?;

        let adapter_name = decode_utf16_nul(&adapter_desc.Description);
        let vendor_id = adapter_desc.VendorId;
        let is_nvidia_gpu = vendor_id == NVIDIA_VENDOR_ID;

        let mut display_hdr_supported = false;
        let mut display_hdr_enabled = false;
        let mut max_luminance_nits = None;

        if let Some(output) = find_primary_output(&factory, &adapter)
            && let Ok(output6) = output.cast::<IDXGIOutput6>()
            && let Ok(desc1) = unsafe { output6.GetDesc1() }
        {
            let color_space = desc1.ColorSpace;
            let hdr_active = color_space == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
                || color_space == DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709;
            let max_lum = desc1.MaxLuminance;
            if max_lum.is_finite() && max_lum > 0.0 {
                max_luminance_nits = Some(max_lum);
            }
            display_hdr_enabled = hdr_active;
            display_hdr_supported = hdr_active || (desc1.BitsPerColor >= 10 && max_lum > 300.0);
        }

        Some(DisplayCapabilities {
            adapter_name,
            vendor_id,
            is_nvidia_gpu,
            display_hdr_supported,
            display_hdr_enabled,
            max_luminance_nits,
            surface_hdr_capable: false,
        })
    }
}
