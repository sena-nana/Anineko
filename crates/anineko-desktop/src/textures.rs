//! GPU `HostTexture` store managing real Bangumi cover artwork (loaded asynchronously via
//! [`crate::cover_loader::CoverImageLoader`]), subtle loading/offline poster placeholders,
//! live media playback frames, and the BitTorrent Piece Map visualization.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use anineko_core::{BangumiSubject, PieceState};
use nana_ui::{GpuContext, GpuTexture, HostTexture, HostTextureAlphaMode, HostTextureRegistry};

use crate::cover_loader::CoverImageLoader;

/// Stable texture slot name for a 2:3 vertical anime poster.
#[must_use]
pub(crate) fn poster_slot(subject_id: u64) -> String {
    format!("poster:{subject_id}")
}

/// Stable texture slot name for the active cinema player frame.
pub(crate) const PLAYER_FRAME_SLOT: &str = "player:frame";

/// Stable texture slot name for the BitTorrent Piece Map inspector visualization.
pub(crate) const PIECE_MAP_SLOT: &str = "piecemap:active";

/// Owns the `HostTextureRegistry`, keeps `wgpu::Texture` allocations alive, and drives
/// asynchronous Bangumi cover uploads onto the GPU.
pub(crate) struct TextureStore {
    registry: HostTextureRegistry,
    owned: HashMap<String, nana_gpu::wgpu::Texture>,
    registered_placeholders: HashSet<u64>,
    player_frame_initialized: bool,
    last_piece_sig: u64,
    last_video_gen: u64,
    covers: CoverImageLoader,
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
            registered_placeholders: HashSet::new(),
            player_frame_initialized: false,
            last_piece_sig: 0,
            last_video_gen: 0,
            covers: CoverImageLoader::new(),
        }
    }

    #[must_use]
    pub(crate) fn registry(&self) -> HostTextureRegistry {
        self.registry.clone()
    }

    /// Invalidates owned GPU textures on device loss so the next frame re-uploads cleanly.
    pub(crate) fn reset_for_device_loss(&mut self) {
        self.owned.clear();
        self.registered_placeholders.clear();
        self.player_frame_initialized = false;
        self.last_piece_sig = 0;
        self.last_video_gen = 0;
        self.covers.reset_for_device_loss();
    }

    /// Ensures every subject has a clean subtle poster placeholder registered immediately,
    /// enqueues real Bangumi HTTP cover fetches asynchronously, and uploads any newly decoded covers.
    pub(crate) fn ensure_catalog_textures(
        &mut self,
        gpu: &GpuContext,
        subjects: &[BangumiSubject],
    ) {
        for subject in subjects {
            let sid = subject.id;
            if self.registered_placeholders.insert(sid) {
                let (pw, ph, placeholder_rgba) = render_subtle_placeholder(180, 270, sid);
                self.upload_rgba(gpu, &poster_slot(sid), pw, ph, &placeholder_rgba);
            }
            let url = subject.cover_url();
            if !self.covers.has_real_cover(sid)
                && (url.starts_with("https://") || url.starts_with("http://"))
            {
                self.covers.enqueue(sid, url);
            }
        }

        if !self.player_frame_initialized {
            let (fw, fh, player_rgba) = render_cinema_frame(960, 540);
            self.upload_rgba(gpu, PLAYER_FRAME_SLOT, fw, fh, &player_rgba);
            self.player_frame_initialized = true;
        }

        self.poll_cover_uploads(gpu);
    }

    /// Non-blocking drain of newly decoded Bangumi covers into `HostTextureRegistry`.
    /// Returns the number of real covers uploaded on this tick.
    pub(crate) fn poll_cover_uploads(&mut self, gpu: &GpuContext) -> usize {
        let ready = self.covers.drain_ready();
        let count = ready.len();
        for cover in ready {
            self.upload_rgba(
                gpu,
                &poster_slot(cover.subject_id),
                cover.width,
                cover.height,
                &cover.rgba,
            );
        }
        count
    }

    /// Enqueues covers for `subjects` (capped to `max_covers` prioritized items), waits up to
    /// `timeout` for background downloads to finish, and uploads all decoded real Bangumi covers.
    #[cfg_attr(not(feature = "visual-capture"), allow(dead_code))]
    pub(crate) fn preload_covers_blocking(
        &mut self,
        gpu: &GpuContext,
        subjects: &[BangumiSubject],
        max_covers: usize,
        timeout: Duration,
    ) -> usize {
        for subject in subjects.iter().take(max_covers) {
            let sid = subject.id;
            if self.registered_placeholders.insert(sid) {
                let (pw, ph, placeholder_rgba) = render_subtle_placeholder(180, 270, sid);
                self.upload_rgba(gpu, &poster_slot(sid), pw, ph, &placeholder_rgba);
            }
            let url = subject.cover_url();
            if url.starts_with("https://") || url.starts_with("http://") {
                self.covers.enqueue(sid, url);
            }
        }
        let decoded = self.covers.wait_until_idle(timeout);
        let count = decoded.len();
        for cover in decoded {
            self.upload_rgba(
                gpu,
                &poster_slot(cover.subject_id),
                cover.width,
                cover.height,
                &cover.rgba,
            );
        }
        count
    }

    /// Returns true if cover downloads are still in flight (used to keep wake timer active).
    #[must_use]
    pub(crate) fn has_pending_covers(&self) -> bool {
        self.covers.pending_count() > 0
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

/// Clean, calm neutral placeholder shown only while a real Bangumi cover is downloading or offline.
fn render_subtle_placeholder(width: u32, height: u32, subject_id: u64) -> (u32, u32, Vec<u8>) {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let tint = (subject_id % 5) as f32;
    let top = [28.0 + tint * 2.0, 31.0 + tint * 1.5, 38.0 + tint * 2.5];
    let bot = [20.0 + tint * 1.5, 22.0 + tint, 28.0 + tint * 2.0];
    let wf = width as f32;
    let hf = height as f32;

    for y in 0..height {
        let ny = y as f32 / hf;
        for x in 0..width {
            let nx = x as f32 / wf;
            let mut col = lerp3(top, bot, ny);
            // Subtle diagonal sheen
            let sheen = (-((nx - 0.5) * 0.8 + (ny - 0.35)).powi(2) * 8.0).exp() * 0.08;
            col = lerp3(col, [96.0, 108.0, 130.0], sheen);
            let idx = ((y * width + x) * 4) as usize;
            pixels[idx] = col[0].clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = col[1].clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = col[2].clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = 255;
        }
    }
    (width, height, pixels)
}

/// Renders a clean atmospheric 16:9 anime scene for the Watch viewport before `libmpv` pushes frames.
fn render_cinema_frame(width: u32, height: u32) -> (u32, u32, Vec<u8>) {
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

            let dx = (nx - 0.62) * (wf / hf);
            let dy = ny - 0.30;
            let dist = (dx * dx + dy * dy).sqrt();
            col = lerp3(
                col,
                [175.0, 232.0, 255.0],
                (-dist * dist * 11.0).exp() * 0.55,
            );
            if dist < 0.105 {
                col = lerp3(
                    col,
                    [252.0, 253.0, 255.0],
                    smoothstep(0.105, 0.08, dist) * 0.94,
                );
            }

            let gx = x / 22;
            let gy = y / 22;
            let h = hash_u32((gx * 73856093) ^ (gy * 19349663) ^ 400_602);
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

            let mountain = 0.68 + 0.06 * (nx * 4.8 + 0.7).sin() + 0.025 * (nx * 12.0).cos();
            let cliff = 0.78 + 0.04 * (nx * 3.2 - 0.6).cos();
            if ny > mountain && ny <= cliff {
                col = lerp3(col, [18.0, 30.0, 52.0], 0.80);
            }
            if ny > cliff {
                let rim = smoothstep(cliff + 0.03, cliff, ny) * 0.28;
                col = lerp3([12.0, 18.0, 32.0], [112.0, 186.0, 224.0], rim);
            }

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

/// Renders a crisp multi-row BitTorrent Piece Map grid texture for the `缓存` Inspector.
fn render_piece_map(width: u32, height: u32, pieces: &[PieceState]) -> (u32, u32, Vec<u8>) {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let bg = [20u8, 24, 32, 255];
    for px in pixels.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&bg);
    }

    let count = pieces.len().max(1);
    let cols: u32 = 32;
    let rows: u32 = (count as u32).div_ceil(cols).max(4);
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
            PieceState::Downloaded => [52, 211, 153, 255],
            PieceState::StreamWindow => [56, 189, 248, 255],
            PieceState::Requested => [251, 191, 36, 255],
            PieceState::Missing => [45, 52, 66, 255],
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
