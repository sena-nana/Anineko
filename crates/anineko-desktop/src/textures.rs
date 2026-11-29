//! GPU `HostTexture` store managing real Bangumi cover artwork (loaded asynchronously via
//! [`crate::cover_loader::CoverImageLoader`]), a 5-texture shared placeholder pool,
//! VRAM LRU eviction, in-place `wgpu::Texture` reuse for live media playback frames,
//! and the BitTorrent Piece Map visualization.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use anineko_core::{BangumiSubject, PieceState};
use nana_ui::{GpuContext, GpuTexture, HostTexture, HostTextureAlphaMode, HostTextureRegistry};

use crate::cover_loader::CoverImageLoader;

/// Number of shared neutral placeholder textures (`placeholder:0..5`).
pub(crate) const PLACEHOLDER_POOL_SIZE: usize = 5;
const PLACEHOLDER_WIDTH: u32 = 180;
const PLACEHOLDER_HEIGHT: u32 = 270;

/// Maximum number of real Bangumi cover textures kept resident in GPU VRAM simultaneously.
pub(crate) const MAX_RESIDENT_COVER_TEXTURES: usize = 120;

/// Stable texture slot name for a 2:3 vertical anime poster.
#[must_use]
pub(crate) fn poster_slot(subject_id: u64) -> String {
    format!("poster:{subject_id}")
}

/// Maps any `subject_id` deterministically onto one of the 5 shared placeholder slots.
#[must_use]
pub(crate) const fn placeholder_slot_index(subject_id: u64) -> usize {
    (subject_id % PLACEHOLDER_POOL_SIZE as u64) as usize
}

/// Stable texture slot name for the active cinema player frame.
pub(crate) const PLAYER_FRAME_SLOT: &str = "player:frame";

/// Stable texture slot name for the BitTorrent Piece Map inspector visualization.
pub(crate) const PIECE_MAP_SLOT: &str = "piecemap:active";

struct OwnedTexture {
    texture: nana_gpu::wgpu::Texture,
    host: HostTexture,
    width: u32,
    height: u32,
    last_used_frame: u64,
}

/// Deterministic LRU tracker for resident real cover textures in VRAM.
pub(crate) struct CoverVramLru {
    max_resident: usize,
    frame_counter: u64,
    resident: HashMap<u64, u64>,
}

impl CoverVramLru {
    #[must_use]
    pub(crate) fn new(max_resident: usize) -> Self {
        Self {
            max_resident: max_resident.max(1),
            frame_counter: 0,
            resident: HashMap::new(),
        }
    }

    pub(crate) fn advance_frame(&mut self) -> u64 {
        self.frame_counter = self.frame_counter.saturating_add(1);
        self.frame_counter
    }

    #[must_use]
    pub(crate) fn current_frame(&self) -> u64 {
        self.frame_counter
    }

    #[must_use]
    pub(crate) fn contains(&self, subject_id: u64) -> bool {
        self.resident.contains_key(&subject_id)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.resident.len()
    }

    pub(crate) fn touch(&mut self, subject_id: u64) {
        if let Some(last_used) = self.resident.get_mut(&subject_id) {
            *last_used = self.frame_counter;
        }
    }

    pub(crate) fn mark_resident(&mut self, subject_id: u64) {
        self.resident.insert(subject_id, self.frame_counter);
    }

    /// Evicts least-recently-used cover subject IDs until `resident.len() <= max_resident`.
    /// Prefers evicting subjects not currently visible (`protected`).
    pub(crate) fn evict_overflow(&mut self, protected: &HashSet<u64>) -> Vec<u64> {
        let mut evicted = Vec::new();
        while self.resident.len() > self.max_resident {
            let victim = self
                .resident
                .iter()
                .filter(|(sid, _)| !protected.contains(sid))
                .min_by_key(|&(&sid, &frame)| (frame, sid))
                .or_else(|| {
                    self.resident
                        .iter()
                        .min_by_key(|&(&sid, &frame)| (frame, sid))
                })
                .map(|(&sid, _)| sid);
            let Some(sid) = victim else {
                break;
            };
            self.resident.remove(&sid);
            evicted.push(sid);
        }
        evicted
    }

    pub(crate) fn clear(&mut self) {
        self.resident.clear();
        self.frame_counter = 0;
    }
}

/// Owns the `HostTextureRegistry`, reuses `wgpu::Texture` allocations in-place, shares a
/// 5-texture placeholder pool, enforces cover VRAM LRU eviction, and drives asynchronous
/// Bangumi cover uploads onto the GPU.
pub(crate) struct TextureStore {
    registry: HostTextureRegistry,
    owned: HashMap<String, OwnedTexture>,
    placeholder_pool: Option<[HostTexture; PLACEHOLDER_POOL_SIZE]>,
    registered_placeholders: HashSet<u64>,
    cover_lru: CoverVramLru,
    last_visible_ids: Vec<u64>,
    last_visible_sig: Option<u64>,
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
            placeholder_pool: None,
            registered_placeholders: HashSet::new(),
            cover_lru: CoverVramLru::new(MAX_RESIDENT_COVER_TEXTURES),
            last_visible_ids: Vec::new(),
            last_visible_sig: None,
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
        self.placeholder_pool = None;
        self.registered_placeholders.clear();
        self.cover_lru.clear();
        self.last_visible_ids.clear();
        self.last_visible_sig = None;
        self.player_frame_initialized = false;
        self.last_piece_sig = 0;
        self.last_video_gen = 0;
        self.covers.reset_for_device_loss();
    }

    /// Ensures the active viewport's visible subjects have shared placeholder handles registered
    /// immediately, enqueues real Bangumi HTTP cover fetches only for visible subjects, uploads
    /// newly decoded covers, and enforces the VRAM LRU cap (`MAX_RESIDENT_COVER_TEXTURES`).
    pub(crate) fn ensure_visible_textures(
        &mut self,
        gpu: &GpuContext,
        visible_subjects: &[&BangumiSubject],
    ) {
        let sig = hash_visible_subjects(visible_subjects);
        let unchanged = self.placeholder_pool.is_some()
            && self.last_visible_sig == Some(sig)
            && self.last_visible_ids.len() == visible_subjects.len()
            && self
                .last_visible_ids
                .iter()
                .copied()
                .eq(visible_subjects.iter().map(|s| s.id));
        if unchanged && !self.covers.has_ready() {
            return;
        }

        self.ensure_placeholder_pool(gpu);
        let frame = self.cover_lru.advance_frame();

        self.last_visible_ids.clear();
        self.last_visible_ids.reserve(visible_subjects.len());
        let mut protected = HashSet::with_capacity(visible_subjects.len());

        for subject in visible_subjects {
            let sid = subject.id;
            self.last_visible_ids.push(sid);
            protected.insert(sid);

            if self.cover_lru.contains(sid) {
                self.cover_lru.touch(sid);
                if let Some(owned) = self.owned.get_mut(&poster_slot(sid)) {
                    owned.last_used_frame = frame;
                }
            } else {
                if !self.registered_placeholders.contains(&sid) {
                    self.bind_placeholder_for_subject(sid);
                }
                let url = subject.cover_url();
                if !self.covers.has_real_cover(sid)
                    && (url.starts_with("https://") || url.starts_with("http://"))
                {
                    self.covers.enqueue(sid, url);
                }
            }
        }
        self.last_visible_sig = Some(sig);

        self.poll_cover_uploads_with_protected(gpu, &protected);
    }

    /// Compatibility helper ensuring textures for an explicit slice of subjects (e.g. visual capture).
    #[allow(dead_code)]
    pub(crate) fn ensure_catalog_textures(
        &mut self,
        gpu: &GpuContext,
        subjects: &[BangumiSubject],
    ) {
        let refs: Vec<&BangumiSubject> = subjects.iter().collect();
        self.ensure_visible_textures(gpu, &refs);
        self.ensure_player_frame(gpu);
    }

    /// Ensures the Watch cinema fallback frame (`PLAYER_FRAME_SLOT`) is uploaded once.
    pub(crate) fn ensure_player_frame(&mut self, gpu: &GpuContext) {
        if !self.player_frame_initialized {
            let (fw, fh, player_rgba) = render_cinema_frame(960, 540);
            self.upload_rgba(gpu, PLAYER_FRAME_SLOT, fw, fh, &player_rgba);
            self.player_frame_initialized = true;
        }
    }

    /// Non-blocking drain of newly decoded Bangumi covers into `HostTextureRegistry`.
    /// Returns the number of real covers uploaded on this tick.
    #[allow(dead_code)]
    pub(crate) fn poll_cover_uploads(&mut self, gpu: &GpuContext) -> usize {
        let protected: HashSet<u64> = self.last_visible_ids.iter().copied().collect();
        self.poll_cover_uploads_with_protected(gpu, &protected)
    }

    fn poll_cover_uploads_with_protected(
        &mut self,
        gpu: &GpuContext,
        protected: &HashSet<u64>,
    ) -> usize {
        let ready = self.covers.drain_ready();
        let count = ready.len();
        if count == 0 {
            return 0;
        }
        self.ensure_placeholder_pool(gpu);
        for cover in ready {
            self.upload_rgba(
                gpu,
                &poster_slot(cover.subject_id),
                cover.width,
                cover.height,
                &cover.rgba,
            );
            self.cover_lru.mark_resident(cover.subject_id);
        }
        self.evict_cover_overflow(protected);
        count
    }

    fn evict_cover_overflow(&mut self, protected: &HashSet<u64>) {
        let evicted = self.cover_lru.evict_overflow(protected);
        for sid in evicted {
            self.owned.remove(&poster_slot(sid));
            self.bind_placeholder_for_subject(sid);
            self.covers.evict_subject(sid);
        }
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
        self.ensure_placeholder_pool(gpu);
        self.cover_lru.advance_frame();
        let mut protected = HashSet::new();
        for subject in subjects.iter().take(max_covers) {
            let sid = subject.id;
            protected.insert(sid);
            if !self.registered_placeholders.contains(&sid) && !self.cover_lru.contains(sid) {
                self.bind_placeholder_for_subject(sid);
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
            self.cover_lru.mark_resident(cover.subject_id);
        }
        self.evict_cover_overflow(&protected);
        count
    }

    /// Returns true if newly decoded covers are queued and ready to upload onto the GPU.
    #[must_use]
    pub(crate) fn has_ready_covers(&self) -> bool {
        self.covers.has_ready()
    }

    /// Returns true if cover downloads are still in flight (used to keep wake cadence responsive).
    #[must_use]
    pub(crate) fn has_pending_covers(&self) -> bool {
        self.covers.pending_count() > 0
    }

    /// Cheap lock-free check whether `slot` has published a video frame newer than the last upload.
    #[must_use]
    pub(crate) fn has_new_video_frame(&self, slot: &anineko_app::VideoFrameSlot) -> bool {
        let current = slot.generation();
        current > 0 && current != self.last_video_gen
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
    /// `PLAYER_FRAME_SLOT` (`HostTexture`) without blocking playback, and recycles the
    /// consumed RGBA buffer back into the slot's spare pool.
    /// Returns `true` when a new frame was uploaded.
    pub(crate) fn sync_video_frame(
        &mut self,
        gpu: &GpuContext,
        slot: &anineko_app::VideoFrameSlot,
    ) -> bool {
        if !self.has_new_video_frame(slot) {
            return false;
        }
        if let Some(frame) = slot.take_if_newer(&mut self.last_video_gen) {
            let mut uploaded = false;
            if frame.width > 0 && frame.height > 0 {
                let row_bytes = (frame.width as usize).saturating_mul(4);
                let tight_len = row_bytes.saturating_mul(frame.height as usize);
                if frame.stride() == Some(row_bytes)
                    && let Some(pixels) = frame.rgba_pixels()
                    && pixels.len() >= tight_len
                {
                    self.upload_rgba(
                        gpu,
                        PLAYER_FRAME_SLOT,
                        frame.width,
                        frame.height,
                        &pixels[..tight_len],
                    );
                    uploaded = true;
                } else if let Some(rgba) = frame.to_tightly_packed_rgba() {
                    self.upload_rgba(gpu, PLAYER_FRAME_SLOT, frame.width, frame.height, &rgba);
                    uploaded = true;
                }
            }
            let _ = slot.recycle_frame(frame);
            return uploaded;
        }
        false
    }

    fn ensure_placeholder_pool(&mut self, gpu: &GpuContext) {
        if self.placeholder_pool.is_some() {
            return;
        }
        let pool: [HostTexture; PLACEHOLDER_POOL_SIZE] = std::array::from_fn(|idx| {
            let slot = format!("placeholder:{idx}");
            let (pw, ph, rgba) =
                render_subtle_placeholder(PLACEHOLDER_WIDTH, PLACEHOLDER_HEIGHT, idx as u64);
            self.upload_rgba(gpu, &slot, pw, ph, &rgba);
            self.owned
                .get(&slot)
                .expect("shared placeholder texture just uploaded")
                .host
                .clone()
        });
        self.placeholder_pool = Some(pool);
    }

    fn bind_placeholder_for_subject(&mut self, subject_id: u64) {
        if let Some(pool) = &self.placeholder_pool {
            let idx = placeholder_slot_index(subject_id);
            self.registry.register(
                poster_slot(subject_id),
                pool[idx].clone(),
                PLACEHOLDER_WIDTH,
                PLACEHOLDER_HEIGHT,
                HostTextureAlphaMode::Opaque,
            );
            self.registered_placeholders.insert(subject_id);
        }
    }

    fn upload_rgba(&mut self, gpu: &GpuContext, slot: &str, width: u32, height: u32, rgba: &[u8]) {
        let frame = self.cover_lru.current_frame();

        // Fast path: reuse existing wgpu::Texture in-place when dimensions match
        // (zero device.create_texture() and zero HostTextureRegistry::register()!).
        if let Some(existing) = self.owned.get_mut(slot)
            && existing.width == width
            && existing.height == height
        {
            gpu.wgpu().queue().write_texture(
                nana_gpu::wgpu::TexelCopyTextureInfo {
                    texture: &existing.texture,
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
            existing.host.invalidate();
            existing.last_used_frame = frame;
            return;
        }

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
        let host = HostTexture::new(&wrapped);
        self.registry.register(
            slot,
            host.clone(),
            width,
            height,
            HostTextureAlphaMode::Opaque,
        );
        self.owned.insert(
            slot.to_owned(),
            OwnedTexture {
                texture,
                host,
                width,
                height,
                last_used_frame: frame,
            },
        );
    }
}

/// Clean, calm neutral placeholder shown only while a real Bangumi cover is downloading or offline.
fn render_subtle_placeholder(width: u32, height: u32, variant: u64) -> (u32, u32, Vec<u8>) {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let tint = (variant % PLACEHOLDER_POOL_SIZE as u64) as f32;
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
                [92.0, 178.0, 255.0],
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
    let bg = [24u8, 28, 36, 255];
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
            PieceState::Downloaded => [16, 185, 129, 255],
            PieceState::StreamWindow => [92, 168, 255, 255],
            PieceState::Requested => [245, 158, 11, 255],
            PieceState::Missing => [43, 52, 66, 255],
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

fn hash_visible_subjects(subjects: &[&BangumiSubject]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for s in subjects {
        h ^= s.id;
        h = h.wrapping_mul(0x0100_0000_01b3);
        for b in s.cover_url().as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_placeholder_pool_maps_subjects_into_five_reusable_variants() {
        let mut seen = HashSet::new();
        for sid in 0..250u64 {
            let idx = placeholder_slot_index(sid);
            assert!(idx < PLACEHOLDER_POOL_SIZE);
            seen.insert(idx);
        }
        assert_eq!(seen.len(), PLACEHOLDER_POOL_SIZE);

        // Two subjects congruent mod 5 share the exact same placeholder slot & pixel output.
        assert_eq!(placeholder_slot_index(400_602), placeholder_slot_index(2));
        let (_, _, a) = render_subtle_placeholder(18, 27, 400_602);
        let (_, _, b) = render_subtle_placeholder(18, 27, 2);
        assert_eq!(a, b);
    }

    #[test]
    fn cover_vram_lru_evicts_least_recently_used_and_respects_visible_protection() {
        let mut lru = CoverVramLru::new(3);
        let empty = HashSet::new();

        lru.advance_frame(); // frame 1
        lru.mark_resident(101);
        lru.advance_frame(); // frame 2
        lru.mark_resident(102);
        lru.advance_frame(); // frame 3
        lru.mark_resident(103);
        assert_eq!(lru.len(), 3);
        assert!(lru.evict_overflow(&empty).is_empty());

        // Touch 101 so 102 becomes the oldest unused resident cover.
        lru.advance_frame(); // frame 4
        lru.touch(101);
        lru.mark_resident(104);

        let evicted = lru.evict_overflow(&empty);
        assert_eq!(evicted, vec![102]);
        assert!(!lru.contains(102));
        assert!(lru.contains(101));
        assert!(lru.contains(103));
        assert!(lru.contains(104));

        // If the oldest cover (103) is currently visible (protected), evict the next-oldest (101).
        lru.advance_frame(); // frame 5
        lru.mark_resident(105);
        let protected = HashSet::from([103]);
        let evicted2 = lru.evict_overflow(&protected);
        assert_eq!(evicted2, vec![101]);
        assert!(lru.contains(103));
        assert!(!lru.contains(101));
    }

    #[test]
    fn texture_store_has_new_video_frame_checks_generation_without_locking() {
        let store = TextureStore::new();
        let empty_slot = anineko_app::VideoFrameSlot::new();
        assert!(!store.has_new_video_frame(&empty_slot));

        let paths = anineko_core::AppPaths::resolve();
        let live = anineko_app::LiveServiceHooks::start(anineko_app::LiveRuntimeConfig {
            paths: paths.clone(),
            settings: anineko_core::AppSettings::default(),
            offline_mode: true,
            enable_librqbit: false,
            force_simulated_player: true,
        })
        .expect("start offline simulated live hooks");
        let mut app = anineko_app::AninekoApp::new(paths, live.clone());
        let first_sid = app.catalog.subjects[0].id;
        app.set_watch_surface_active(true);
        app.dispatch(anineko_app::AppAction::PlayEpisode {
            subject_id: first_sid,
            episode_id: None,
            source_id: None,
        });
        let slot = app.video_frame_slot().expect("video frame slot");
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !store.has_new_video_frame(&slot) && std::time::Instant::now() < deadline {
            let _ = app.tick_live_services_detailed();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            store.has_new_video_frame(&slot),
            "published video frame generation must be detected via lock-free atomic check"
        );
        live.shutdown();
    }
}
