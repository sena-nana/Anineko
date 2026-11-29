//! Procedural anime artwork & BT Piece Map GPU textures uploaded via `nana_ui::HostTexture`.
//!
//! Ensures offline runs and `--visual-capture` snapshots display vivid, editorial-grade
//! 2:3 vertical posters, 16:9 continue-watching thumbnails, full-bleed Hero backdrops,
//! an atmospheric cinema playback frame, and a crisp BitTorrent Piece Map without
//! needing external network fetches.

use std::collections::HashMap;

use anineko_core::{BangumiSubject, PieceState};
use nana_ui::{GpuContext, GpuTexture, HostTexture, HostTextureAlphaMode, HostTextureRegistry};

/// Stable texture slot name for a 2:3 vertical anime poster.
#[must_use]
pub(crate) fn poster_slot(subject_id: u64) -> String {
    format!("poster:{subject_id}")
}

/// Stable texture slot name for a full-bleed widescreen Hero / Detail backdrop.
#[must_use]
pub(crate) fn hero_slot(subject_id: u64) -> String {
    format!("hero:{subject_id}")
}

/// Stable texture slot name for a 16:9 continue-watching episode thumbnail.
#[must_use]
pub(crate) fn thumb_slot(subject_id: u64) -> String {
    format!("thumb:{subject_id}")
}

/// Stable texture slot name for the active cinema player frame.
pub(crate) const PLAYER_FRAME_SLOT: &str = "player:frame";

/// Stable texture slot name for the BitTorrent Piece Map inspector visualization.
pub(crate) const PIECE_MAP_SLOT: &str = "piecemap:active";

/// Owns the `HostTextureRegistry` and keeps underlying `wgpu::Texture` allocations alive.
pub(crate) struct TextureStore {
    registry: HostTextureRegistry,
    owned: HashMap<String, nana_gpu::wgpu::Texture>,
    uploaded_catalog: bool,
    last_piece_sig: u64,
    last_video_gen: u64,
}

impl Default for TextureStore {
    fn default() -> Self {
        Self::new()
    }
}

impl TextureStore {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            registry: HostTextureRegistry::new(),
            owned: HashMap::new(),
            uploaded_catalog: false,
            last_piece_sig: 0,
            last_video_gen: 0,
        }
    }

    #[must_use]
    pub(crate) fn registry(&self) -> HostTextureRegistry {
        self.registry.clone()
    }

    /// Invalidates owned GPU textures on device loss so the next frame re-uploads cleanly.
    pub(crate) fn reset_for_device_loss(&mut self) {
        self.owned.clear();
        self.uploaded_catalog = false;
        self.last_piece_sig = 0;
        self.last_video_gen = 0;
    }

    /// Uploads all procedural anime posters, 16:9 thumbnails, Hero backdrops, and the player frame
    /// once per GPU device lifecycle.
    pub(crate) fn ensure_catalog_textures(
        &mut self,
        gpu: &GpuContext,
        subjects: &[BangumiSubject],
    ) {
        if self.uploaded_catalog {
            return;
        }
        for subject in subjects {
            let palette = palette_for_subject(subject.id);

            let (pw, ph, poster_rgba) = render_poster_art(240, 360, subject.id, palette);
            self.upload_rgba(gpu, &poster_slot(subject.id), pw, ph, &poster_rgba);

            let (hw, hh, hero_rgba) = render_hero_backdrop(960, 360, subject.id, palette);
            self.upload_rgba(gpu, &hero_slot(subject.id), hw, hh, &hero_rgba);

            let (tw, th, thumb_rgba) = render_episode_thumb(480, 270, subject.id, palette);
            self.upload_rgba(gpu, &thumb_slot(subject.id), tw, th, &thumb_rgba);
        }

        let (fw, fh, player_rgba) = render_cinema_frame(960, 540);
        self.upload_rgba(gpu, PLAYER_FRAME_SLOT, fw, fh, &player_rgba);

        self.uploaded_catalog = true;
    }

    /// Uploads or updates the BitTorrent Piece Map texture whenever `piece_states` changes.
    pub(crate) fn sync_piece_map(&mut self, gpu: &GpuContext, pieces: &[PieceState]) {
        let sig = hash_pieces(pieces);
        if sig == self.last_piece_sig && self.owned.contains_key(PIECE_MAP_SLOT) {
            return;
        }
        let (w, h, rgba) = render_piece_map(512, 104, pieces);
        self.upload_rgba(gpu, PIECE_MAP_SLOT, w, h, &rgba);
        self.last_piece_sig = sig;
    }

    /// Uploads any newly published frame from `anineko-media`'s [`VideoFrameSlot`] onto
    /// `PLAYER_FRAME_SLOT` (`HostTexture`) without blocking playback.
    pub(crate) fn sync_video_frame(
        &mut self,
        gpu: &GpuContext,
        slot: &anineko_app::VideoFrameSlot,
    ) {
        if let Some(frame) = slot.take_if_newer(&mut self.last_video_gen)
            && frame.width > 0
            && frame.height > 0
            && let Some(rgba) = frame.to_tightly_packed_rgba()
        {
            self.upload_rgba(gpu, PLAYER_FRAME_SLOT, frame.width, frame.height, &rgba);
        }
    }

    fn upload_rgba(&mut self, gpu: &GpuContext, slot: &str, width: u32, height: u32, rgba: &[u8]) {
        let texture = gpu
            .wgpu()
            .device()
            .create_texture(&nana_gpu::wgpu::TextureDescriptor {
                label: Some(slot),
                size: nana_gpu::wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: nana_gpu::wgpu::TextureDimension::D2,
                format: nana_gpu::wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: nana_gpu::wgpu::TextureUsages::TEXTURE_BINDING
                    | nana_gpu::wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
        gpu.wgpu().queue().write_texture(
            nana_gpu::wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: nana_gpu::wgpu::Origin3d::ZERO,
                aspect: nana_gpu::wgpu::TextureAspect::All,
            },
            rgba,
            nana_gpu::wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            nana_gpu::wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let wrapped = GpuTexture::from_wgpu(gpu, texture.clone());
        self.registry.register(
            slot,
            HostTexture::new(&wrapped),
            width,
            height,
            HostTextureAlphaMode::Opaque,
        );
        self.owned.insert(slot.to_owned(), texture);
    }
}

#[derive(Clone, Copy)]
struct ArtPalette {
    sky_top: [f32; 3],
    sky_mid: [f32; 3],
    horizon: [f32; 3],
    glow: [f32; 3],
    accent: [f32; 3],
    silhouette: [f32; 3],
    seed: u32,
}

fn palette_for_subject(subject_id: u64) -> ArtPalette {
    match subject_id {
        // 葬送的芙莉莲 — Moonlit silver-indigo sky, pale cyan magic glow, emerald horizon
        400_602 => ArtPalette {
            sky_top: [14.0, 22.0, 48.0],
            sky_mid: [30.0, 56.0, 98.0],
            horizon: [74.0, 128.0, 168.0],
            glow: [175.0, 232.0, 255.0],
            accent: [120.0, 212.0, 198.0],
            silhouette: [15.0, 24.0, 40.0],
            seed: 11,
        },
        // 迷宫饭 — Warm torchlit dungeon amber, copper & deep chestnut stone
        395_490 => ArtPalette {
            sky_top: [36.0, 18.0, 16.0],
            sky_mid: [94.0, 46.0, 26.0],
            horizon: [194.0, 118.0, 46.0],
            glow: [255.0, 214.0, 122.0],
            accent: [236.0, 148.0, 62.0],
            silhouette: [26.0, 14.0, 12.0],
            seed: 23,
        },
        // 败犬女主太多了！ — Coastal Toyohashi summer sky cyan & golden sunset clouds
        464_376 => ArtPalette {
            sky_top: [22.0, 88.0, 166.0],
            sky_mid: [62.0, 152.0, 214.0],
            horizon: [248.0, 184.0, 126.0],
            glow: [255.0, 238.0, 196.0],
            accent: [252.0, 124.0, 114.0],
            silhouette: [24.0, 46.0, 74.0],
            seed: 37,
        },
        // 胆大党 — Electric magenta & violet occult neon night
        467_461 => ArtPalette {
            sky_top: [20.0, 10.0, 42.0],
            sky_mid: [82.0, 22.0, 118.0],
            horizon: [212.0, 46.0, 134.0],
            glow: [255.0, 128.0, 218.0],
            accent: [64.0, 226.0, 255.0],
            silhouette: [14.0, 8.0, 26.0],
            seed: 53,
        },
        // 药屋少女的呢喃 — Imperial vermilion, jade lantern light & palace dusk
        425_998 => ArtPalette {
            sky_top: [32.0, 14.0, 24.0],
            sky_mid: [112.0, 32.0, 46.0],
            horizon: [198.0, 84.0, 68.0],
            glow: [255.0, 218.0, 150.0],
            accent: [82.0, 196.0, 146.0],
            silhouette: [24.0, 12.0, 18.0],
            seed: 71,
        },
        // 孤独摇滚！ — Starry livehouse pink & deep indigo spotlights
        328_609 => ArtPalette {
            sky_top: [26.0, 18.0, 56.0],
            sky_mid: [88.0, 38.0, 116.0],
            horizon: [232.0, 108.0, 168.0],
            glow: [255.0, 192.0, 228.0],
            accent: [252.0, 214.0, 92.0],
            silhouette: [18.0, 14.0, 38.0],
            seed: 89,
        },
        // 哭泣少女乐队 — Kawasaki neon dusk electric blue & crimson bridge glow
        431_767 => ArtPalette {
            sky_top: [12.0, 22.0, 46.0],
            sky_mid: [36.0, 54.0, 104.0],
            horizon: [194.0, 54.0, 78.0],
            glow: [255.0, 138.0, 152.0],
            accent: [98.0, 186.0, 255.0],
            silhouette: [12.0, 14.0, 24.0],
            seed: 103,
        },
        // 地。-关于地球的运动- — Medieval starfield observatory navy & celestial gold
        _ => ArtPalette {
            sky_top: [10.0, 14.0, 34.0],
            sky_mid: [24.0, 36.0, 74.0],
            horizon: [112.0, 88.0, 64.0],
            glow: [252.0, 222.0, 146.0],
            accent: [152.0, 186.0, 255.0],
            silhouette: [10.0, 12.0, 22.0],
            seed: 127,
        },
    }
}

/// Renders a crisp 2:3 vertical anime poster artwork (cinematic sky gradient, celestial orb,
/// glowing atmospheric ribbon, soft bokeh light motes, and layered mountain/city horizon).
fn render_poster_art(
    width: u32,
    height: u32,
    subject_id: u64,
    p: ArtPalette,
) -> (u32, u32, Vec<u8>) {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let wf = width as f32;
    let hf = height as f32;
    let phase = (subject_id % 17) as f32 * 0.37;
    let orb_x = 0.28 + ((p.seed % 45) as f32 / 100.0);
    let orb_y = 0.24 + ((p.seed % 18) as f32 / 100.0);

    for y in 0..height {
        let ny = y as f32 / hf;
        for x in 0..width {
            let nx = x as f32 / wf;

            // Smooth 3-stop sky gradient
            let base = if ny < 0.56 {
                lerp3(p.sky_top, p.sky_mid, ny / 0.56)
            } else {
                lerp3(p.sky_mid, p.horizon, ((ny - 0.56) / 0.44).clamp(0.0, 1.0))
            };

            let mut col = base;

            // Soft diagonal atmospheric light ribbon (aurora / cloud band)
            let ribbon_y = 0.44 + 0.08 * (nx * 4.2 + phase).sin() - nx * 0.12;
            let ribbon_dist = (ny - ribbon_y).abs();
            let ribbon = (-ribbon_dist * ribbon_dist * 62.0).exp() * 0.42;
            col = lerp3(col, p.accent, ribbon);

            // Celestial moon / sun halo
            let dx = (nx - orb_x) * (wf / hf);
            let dy = ny - orb_y;
            let dist = (dx * dx + dy * dy).sqrt();
            let halo = (-dist * dist * 24.0).exp() * 0.55;
            col = lerp3(col, p.glow, halo);
            if dist < 0.085 {
                let core = smoothstep(0.085, 0.055, dist);
                col = lerp3(col, [255.0, 252.0, 245.0], core * 0.88);
            }

            // Starfield / bokeh motes in upper two-thirds
            if ny < 0.72 {
                let gx = x / 18;
                let gy = y / 18;
                let h = hash_u32((gx * 73856093) ^ (gy * 19349663) ^ p.seed);
                if h.is_multiple_of(7) {
                    let cx = gx as f32 * 18.0 + ((h >> 4) % 12 + 3) as f32;
                    let cy = gy as f32 * 18.0 + ((h >> 10) % 12 + 3) as f32;
                    let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                    let radius = if h.is_multiple_of(21) { 4.2 } else { 1.6 };
                    if d < radius {
                        let glow_k = (1.0 - d / radius).powi(2) * 0.75;
                        col = lerp3(col, p.glow, glow_k);
                    }
                }
            }

            // Two layered atmospheric mountain / skyline silhouettes near the bottom
            let ridge_far =
                0.70 + 0.055 * (nx * 5.2 + phase).sin() + 0.03 * (nx * 11.4 + phase * 1.7).cos();
            let ridge_near =
                0.79 + 0.045 * (nx * 4.0 + phase + 2.1).cos() + 0.025 * (nx * 14.0).sin();

            if ny > ridge_far {
                let mid_sil = lerp3(p.silhouette, p.sky_mid, 0.35);
                col = lerp3(col, mid_sil, 0.78);
            }
            if ny > ridge_near {
                col = lerp3(col, p.silhouette, 0.94);
            }

            // Subtle bottom cinema vignette for crisp editorial edge
            let vignette = smoothstep(0.68, 1.0, ny) * 0.42;
            col = lerp3(col, [8.0, 10.0, 16.0], vignette);

            // Hairline accent light flare near top-right corner
            let corner_d = ((nx - 0.88).powi(2) + (ny - 0.12).powi(2)).sqrt();
            col = lerp3(col, p.glow, (-corner_d * corner_d * 18.0).exp() * 0.16);

            let idx = ((y * width + x) * 4) as usize;
            pixels[idx] = col[0].clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = col[1].clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = col[2].clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = 255;
        }
    }
    (width, height, pixels)
}

/// Renders a widescreen edge-to-edge Hero / Detail backdrop with rich anime atmospheric scenery
/// on the right and a smooth cinematic dark-left / dark-bottom fade so floating white text
/// remains ultra-readable across both Dark and Light themes.
fn render_hero_backdrop(
    width: u32,
    height: u32,
    subject_id: u64,
    p: ArtPalette,
) -> (u32, u32, Vec<u8>) {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let wf = width as f32;
    let hf = height as f32;
    let phase = (subject_id % 19) as f32 * 0.41;
    let orb_x = 0.76;
    let orb_y = 0.32;

    for y in 0..height {
        let ny = y as f32 / hf;
        for x in 0..width {
            let nx = x as f32 / wf;

            let mut col = if ny < 0.60 {
                lerp3(p.sky_top, p.sky_mid, ny / 0.60)
            } else {
                lerp3(p.sky_mid, p.horizon, ((ny - 0.60) / 0.40).clamp(0.0, 1.0))
            };

            // Sweeping glowing aurora / cloud stream across the right visual stage
            let wave = 0.42 + 0.12 * (nx * 4.8 + phase).sin() - (nx - 0.5) * 0.18;
            let band = (-(ny - wave).powi(2) * 34.0).exp() * 0.52;
            col = lerp3(col, p.accent, band);

            // Second warm accent ribbon
            let wave2 = 0.62 + 0.08 * (nx * 6.5 - phase).cos();
            let band2 = (-(ny - wave2).powi(2) * 52.0).exp() * 0.32;
            col = lerp3(col, p.glow, band2);

            // Celestial moon/sun on right third
            let dx = (nx - orb_x) * (wf / hf);
            let dy = ny - orb_y;
            let dist = (dx * dx + dy * dy).sqrt();
            col = lerp3(col, p.glow, (-dist * dist * 9.0).exp() * 0.62);
            if dist < 0.16 {
                col = lerp3(
                    col,
                    [255.0, 253.0, 246.0],
                    smoothstep(0.16, 0.11, dist) * 0.85,
                );
            }

            // Starfield sparkles
            if ny < 0.76 {
                let gx = x / 24;
                let gy = y / 24;
                let h = hash_u32((gx * 73856093) ^ (gy * 19349663) ^ (p.seed + 5));
                if h.is_multiple_of(6) {
                    let cx = gx as f32 * 24.0 + ((h >> 5) % 16 + 4) as f32;
                    let cy = gy as f32 * 24.0 + ((h >> 11) % 16 + 4) as f32;
                    let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                    let radius = if h.is_multiple_of(18) { 5.0 } else { 1.8 };
                    if d < radius {
                        col = lerp3(col, p.glow, (1.0 - d / radius).powi(2) * 0.78);
                    }
                }
            }

            // Layered panoramic horizon ridges
            let far = 0.70 + 0.07 * (nx * 4.4 + phase).sin() + 0.03 * (nx * 9.3).cos();
            let near = 0.82 + 0.05 * (nx * 3.1 + phase + 1.5).cos();
            if ny > far {
                col = lerp3(col, lerp3(p.silhouette, p.sky_mid, 0.25), 0.76);
            }
            if ny > near {
                col = lerp3(col, p.silhouette, 0.94);
            }

            // Editorial left-side & bottom-edge dark scrim for crisp floating Hero typography
            let left_scrim = smoothstep(0.68, 0.02, nx) * 0.76;
            let bottom_scrim = smoothstep(0.55, 1.0, ny) * 0.62;
            let scrim = left_scrim.max(bottom_scrim).min(0.84);
            col = lerp3(col, [12.0, 14.0, 22.0], scrim);

            let idx = ((y * width + x) * 4) as usize;
            pixels[idx] = col[0].clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = col[1].clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = col[2].clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = 255;
        }
    }
    (width, height, pixels)
}

/// Renders a borderless 16:9 continue-watching episode still thumbnail.
fn render_episode_thumb(
    width: u32,
    height: u32,
    subject_id: u64,
    p: ArtPalette,
) -> (u32, u32, Vec<u8>) {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let wf = width as f32;
    let hf = height as f32;
    let phase = (subject_id % 13) as f32 * 0.55 + 1.2;

    for y in 0..height {
        let ny = y as f32 / hf;
        for x in 0..width {
            let nx = x as f32 / wf;
            let mut col = if ny < 0.52 {
                lerp3(p.sky_top, p.sky_mid, ny / 0.52)
            } else {
                lerp3(p.sky_mid, p.horizon, ((ny - 0.52) / 0.48).clamp(0.0, 1.0))
            };

            let dx = (nx - 0.66) * (wf / hf);
            let dy = ny - 0.36;
            let d = (dx * dx + dy * dy).sqrt();
            col = lerp3(col, p.glow, (-d * d * 12.0).exp() * 0.58);
            if d < 0.14 {
                col = lerp3(col, [255.0, 252.0, 246.0], smoothstep(0.14, 0.09, d) * 0.8);
            }

            let band_y = 0.50 + 0.08 * (nx * 5.0 + phase).sin();
            col = lerp3(col, p.accent, (-(ny - band_y).powi(2) * 45.0).exp() * 0.42);

            let hill = 0.72 + 0.06 * (nx * 4.5 + phase).sin();
            if ny > hill {
                col = lerp3(col, p.silhouette, 0.90);
            }

            let scrim = smoothstep(0.58, 1.0, ny) * 0.52;
            col = lerp3(col, [10.0, 12.0, 18.0], scrim);

            let idx = ((y * width + x) * 4) as usize;
            pixels[idx] = col[0].clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = col[1].clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = col[2].clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = 255;
        }
    }
    (width, height, pixels)
}

/// Renders an atmospheric 16:9 anime fantasy episode scene for the Immersive Cinema Player.
fn render_cinema_frame(width: u32, height: u32) -> (u32, u32, Vec<u8>) {
    let p = palette_for_subject(400_602);
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let wf = width as f32;
    let hf = height as f32;

    for y in 0..height {
        let ny = y as f32 / hf;
        for x in 0..width {
            let nx = x as f32 / wf;

            let mut col = if ny < 0.58 {
                lerp3([10.0, 16.0, 38.0], [26.0, 52.0, 96.0], ny / 0.58)
            } else {
                lerp3([26.0, 52.0, 96.0], [66.0, 122.0, 162.0], (ny - 0.58) / 0.42)
            };

            // Dual glowing aurora ribbons across the night sky
            let a1 = 0.34 + 0.09 * (nx * 5.4).sin() + 0.04 * (nx * 11.0).cos();
            col = lerp3(
                col,
                [110.0, 224.0, 212.0],
                (-(ny - a1).powi(2) * 36.0).exp() * 0.48,
            );
            let a2 = 0.48 + 0.06 * (nx * 4.2 + 1.8).cos();
            col = lerp3(
                col,
                [164.0, 198.0, 255.0],
                (-(ny - a2).powi(2) * 48.0).exp() * 0.35,
            );

            // Bright full moon & luminous atmospheric bloom
            let dx = (nx - 0.62) * (wf / hf);
            let dy = ny - 0.30;
            let dist = (dx * dx + dy * dy).sqrt();
            col = lerp3(col, p.glow, (-dist * dist * 11.0).exp() * 0.55);
            if dist < 0.105 {
                col = lerp3(
                    col,
                    [252.0, 253.0, 255.0],
                    smoothstep(0.105, 0.08, dist) * 0.94,
                );
            }

            // Luminous magic flower field / starfield particles
            let gx = x / 22;
            let gy = y / 22;
            let h = hash_u32((gx * 73856093) ^ (gy * 19349663) ^ 400602);
            if h.is_multiple_of(5) {
                let cx = gx as f32 * 22.0 + ((h >> 4) % 14 + 4) as f32;
                let cy = gy as f32 * 22.0 + ((h >> 10) % 14 + 4) as f32;
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                let r = if ny > 0.72 { 3.5 } else { 2.0 };
                if d < r {
                    let particle = if ny > 0.72 {
                        [142.0, 218.0, 255.0]
                    } else {
                        [240.0, 248.0, 255.0]
                    };
                    col = lerp3(col, particle, (1.0 - d / r).powi(2) * 0.85);
                }
            }

            // Silhouette cliff & starry horizon lake reflection
            let mountain = 0.68 + 0.06 * (nx * 4.8 + 0.7).sin() + 0.025 * (nx * 12.0).cos();
            let cliff = 0.78 + 0.04 * (nx * 3.2 - 0.6).cos();
            if ny > mountain && ny <= cliff {
                col = lerp3(col, [18.0, 30.0, 52.0], 0.80);
            }
            if ny > cliff {
                // Dark meadow with subtle moonlit rim glow
                let rim = smoothstep(cliff + 0.03, cliff, ny) * 0.28;
                col = lerp3([12.0, 18.0, 32.0], [112.0, 186.0, 224.0], rim);
            }

            // Gentle top & bottom cinema shading so danmaku and transport controls pop cleanly
            let top_fade = smoothstep(0.22, 0.0, ny) * 0.25;
            let bottom_fade = smoothstep(0.80, 1.0, ny) * 0.45;
            col = lerp3(col, [6.0, 8.0, 14.0], top_fade.max(bottom_fade));

            let idx = ((y * width + x) * 4) as usize;
            pixels[idx] = col[0].clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = col[1].clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = col[2].clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = 255;
        }
    }
    (width, height, pixels)
}

/// Renders a crisp multi-row BitTorrent Piece Map grid texture for the Download Inspector.
fn render_piece_map(width: u32, height: u32, pieces: &[PieceState]) -> (u32, u32, Vec<u8>) {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let bg = [20u8, 24, 32, 255];
    for px in pixels.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&bg);
    }

    let count = pieces.len().max(1);
    let cols: u32 = 32;
    let rows: u32 = (count as u32).div_ceil(cols);
    let rows = rows.max(4);
    let pad = 4u32;
    let gap = 2u32;
    let cell_w = ((width.saturating_sub(pad * 2 + gap * (cols - 1))) / cols).max(2);
    let cell_h = ((height.saturating_sub(pad * 2 + gap * (rows - 1))) / rows).max(4);

    for (idx, state) in pieces.iter().enumerate() {
        let col = (idx as u32) % cols;
        let row = (idx as u32) / cols;
        if row >= rows {
            break;
        }
        let color: [u8; 4] = match state {
            PieceState::Downloaded => [52, 211, 153, 255], // Emerald green
            PieceState::StreamWindow => [56, 189, 248, 255], // Bright cyan-blue sequential window
            PieceState::Requested => [251, 191, 36, 255],  // Warm amber requested/verifying
            PieceState::Missing => [45, 52, 66, 255],      // Muted slate
        };
        let x0 = pad + col * (cell_w + gap);
        let y0 = pad + row * (cell_h + gap);
        for dy in 0..cell_h {
            let py = y0 + dy;
            if py >= height {
                break;
            }
            for dx in 0..cell_w {
                let px = x0 + dx;
                if px >= width {
                    break;
                }
                let offset = ((py * width + px) * 4) as usize;
                pixels[offset..offset + 4].copy_from_slice(&color);
            }
        }
    }

    (width, height, pixels)
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < f32::EPSILON {
        return 0.0;
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

fn hash_pieces(pieces: &[PieceState]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &p in pieces {
        h ^= p as u64 + 1;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}
