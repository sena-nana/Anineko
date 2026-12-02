//! MIT-licensed Anime4K-compatible mpv GLSL shader hooks materialized to `cache/shaders/`
//! for real-time anime line-art sharpening and upscaling inside GPU-backed `libmpv`.

use std::path::{Path, PathBuf};

use anineko_core::Anime4kPreset;

const SHADER_CLAMP_HIGHLIGHTS: &str = r#"// Anime4K-compatible Clamp Highlights hook (MIT License)
//!DESC Anineko Anime4K Clamp Highlights
//!HOOK MAIN
//!BIND HOOKED

vec4 hook() {
    vec4 c = HOOKED_texOff(0.0);
    float luma = dot(c.rgb, vec3(0.299, 0.587, 0.114));
    vec3 clamped = clamp(c.rgb, vec3(0.0), vec3(1.0));
    if (luma > 0.98) {
        clamped = mix(c.rgb, clamped, 0.65);
    }
    return vec4(clamped, c.a);
}
"#;

const SHADER_RESTORE: &str = r#"// Anime4K-compatible Line-Art Restore & De-ringing hook (MIT License)
//!DESC Anineko Anime4K Restore Line Art
//!HOOK MAIN
//!BIND HOOKED

vec4 hook() {
    vec4 c = HOOKED_texOff(0.0);
    vec3 n = HOOKED_texOff(vec2(0.0, -1.0)).rgb;
    vec3 s = HOOKED_texOff(vec2(0.0, 1.0)).rgb;
    vec3 w = HOOKED_texOff(vec2(-1.0, 0.0)).rgb;
    vec3 e = HOOKED_texOff(vec2(1.0, 0.0)).rgb;
    vec3 blur = 0.25 * (n + s + w + e);
    vec3 detail = c.rgb - blur;
    vec3 restored = clamp(c.rgb + detail * 0.42, min(min(n, s), min(w, e)), max(max(n, s), max(w, e)));
    return vec4(restored, c.a);
}
"#;

const SHADER_UPSCALE_SHARPEN: &str = r#"// Anime4K-compatible Edge-Directed Contrast Sharpen hook (MIT License)
//!DESC Anineko Anime4K Upscale Edge Sharpen
//!HOOK MAIN
//!BIND HOOKED

vec4 hook() {
    vec4 c = HOOKED_texOff(0.0);
    vec3 tl = HOOKED_texOff(vec2(-1.0, -1.0)).rgb;
    vec3 tr = HOOKED_texOff(vec2(1.0, -1.0)).rgb;
    vec3 bl = HOOKED_texOff(vec2(-1.0, 1.0)).rgb;
    vec3 br = HOOKED_texOff(vec2(1.0, 1.0)).rgb;
    vec3 min_c = min(min(tl, tr), min(bl, br));
    vec3 max_c = max(max(tl, tr), max(bl, br));
    vec3 avg = 0.25 * (tl + tr + bl + br);
    vec3 edge = clamp(c.rgb + (c.rgb - avg) * 0.55, min_c, max_c);
    return vec4(mix(c.rgb, edge, 0.72), c.a);
}
"#;

const SHADER_DEBAND_PRE: &str = r#"// Anime4K-compatible Smooth Pre-filter hook (MIT License)
//!DESC Anineko Anime4K Smooth Pre-filter
//!HOOK MAIN
//!BIND HOOKED

vec4 hook() {
    vec4 c = HOOKED_texOff(0.0);
    vec3 avg = 0.2 * (
        c.rgb
        + HOOKED_texOff(vec2(-0.5, 0.0)).rgb
        + HOOKED_texOff(vec2(0.5, 0.0)).rgb
        + HOOKED_texOff(vec2(0.0, -0.5)).rgb
        + HOOKED_texOff(vec2(0.0, 0.5)).rgb
    );
    vec3 diff = abs(c.rgb - avg);
    float flat_mask = 1.0 - smoothstep(0.008, 0.035, max(diff.r, max(diff.g, diff.b)));
    return vec4(mix(c.rgb, avg, flat_mask * 0.35), c.a);
}
"#;

fn ensure_shader_file(
    dir: &Path,
    filename: &str,
    contents: &str,
) -> Result<PathBuf, std::io::Error> {
    let path = dir.join(filename);
    if let Ok(existing) = std::fs::read_to_string(&path)
        && existing == contents
    {
        return Ok(path);
    }
    std::fs::write(&path, contents)?;
    Ok(path)
}

/// Ensures bundled Anime4K GLSL files exist inside `shaders_dir` and returns the ordered hook list
/// for `preset`.
pub fn materialize_anime4k_shaders(
    shaders_dir: &Path,
    preset: Anime4kPreset,
) -> Result<Vec<PathBuf>, std::io::Error> {
    std::fs::create_dir_all(shaders_dir)?;
    let clamp = ensure_shader_file(
        shaders_dir,
        "Anineko_Clamp_Highlights.glsl",
        SHADER_CLAMP_HIGHLIGHTS,
    )?;
    let restore = ensure_shader_file(shaders_dir, "Anineko_Restore.glsl", SHADER_RESTORE)?;
    let sharpen = ensure_shader_file(
        shaders_dir,
        "Anineko_Upscale_Sharpen.glsl",
        SHADER_UPSCALE_SHARPEN,
    )?;
    let pre = ensure_shader_file(shaders_dir, "Anineko_Smooth_Pre.glsl", SHADER_DEBAND_PRE)?;

    let ordered = match preset {
        Anime4kPreset::ModeA => vec![clamp, restore, sharpen],
        Anime4kPreset::ModeB => vec![clamp, restore, pre],
        Anime4kPreset::ModeC => vec![clamp, sharpen, pre],
        Anime4kPreset::ModeAA => vec![clamp, restore.clone(), sharpen, restore, pre],
    };
    Ok(ordered)
}

/// Formats shader file paths into the `mpv` `glsl-shaders` property list (`;` on Windows, `:` on Unix).
#[must_use]
pub fn format_mpv_glsl_shaders_list(paths: &[PathBuf]) -> String {
    let sep = if cfg!(windows) { ";" } else { ":" };
    paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(sep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn materializes_and_formats_anime4k_shader_presets() {
        let dir = std::env::temp_dir().join(format!("anineko-anime4k-{}", std::process::id()));
        let mode_b = materialize_anime4k_shaders(&dir, Anime4kPreset::ModeB).unwrap();
        assert_eq!(mode_b.len(), 3);

        let mode_a = materialize_anime4k_shaders(&dir, Anime4kPreset::ModeA).unwrap();
        assert_eq!(mode_a.len(), 3);
        assert!(mode_a.iter().all(|p| p.is_file()));

        let mode_aa = materialize_anime4k_shaders(&dir, Anime4kPreset::ModeAA).unwrap();
        assert_eq!(mode_aa.len(), 5);

        let joined = format_mpv_glsl_shaders_list(&mode_a);
        if cfg!(windows) {
            assert!(joined.contains(';'));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
