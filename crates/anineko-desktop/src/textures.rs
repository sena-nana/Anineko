//! GPU `HostTexture` store managing real Bangumi cover artwork (loaded asynchronously via
//! [`crate::cover_loader::CoverImageLoader`]), a 5-texture shared placeholder pool,
//! VRAM LRU eviction, in-place `wgpu::Texture` reuse for live media playback frames,
//! and the BitTorrent Piece Map visualization.

use anineko_app::services::PlaybackHooks;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use anineko_core::{BangumiSubject, PieceState};
use nana_ui::{GpuContext, GpuTexture, HostTexture, HostTextureAlphaMode, HostTextureRegistry};

use crate::cover_loader::{BannerImageLoader, CoverImageLoader, DecodedBanner};

/// Number of shared neutral placeholder textures (`placeholder:0..5`).
pub(crate) const PLACEHOLDER_POOL_SIZE: usize = 5;
const PLACEHOLDER_WIDTH: u32 = 180;
const PLACEHOLDER_HEIGHT: u32 = 270;
pub(crate) const BACKDROP_WIDTH: u32 = 640;
pub(crate) const BACKDROP_HEIGHT: u32 = 360;
const MAX_COVER_UPLOADS_PER_FRAME: usize = 4;
const MAX_BANNER_UPLOADS_PER_FRAME: usize = 2;

/// Maximum number of real Bangumi cover textures kept resident in GPU VRAM simultaneously.
pub(crate) const MAX_RESIDENT_COVER_TEXTURES: usize = 240;

/// Stable texture slot name for a 2:3 vertical anime poster.
#[must_use]
pub(crate) fn poster_slot(subject_id: u64) -> String {
    format!("poster:{subject_id}")
}

/// Stable texture slot name for a locally synthesized 16:9 blurred atmospheric Hero backdrop.
#[must_use]
pub(crate) fn backdrop_slot(subject_id: u64) -> String {
    format!("backdrop:{subject_id}")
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

/// Stable texture slot name for the Anineko brand emblem shown in the title bar.
pub(crate) const APP_BRAND_SLOT: &str = "app:brand";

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
    /// Never evicts currently visible (`protected`) subjects, preventing infinite eviction/reload
    /// thrashing when a collection tab displays more than `max_resident` posters.
    pub(crate) fn evict_overflow(&mut self, protected: &HashSet<u64>) -> Vec<u64> {
        let mut evicted = Vec::new();
        while self.resident.len() > self.max_resident {
            let victim = self
                .resident
                .iter()
                .filter(|(sid, _)| !protected.contains(sid))
                .min_by_key(|&(&sid, &frame)| (frame, sid))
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
    backdrop_placeholder_pool: Option<[HostTexture; PLACEHOLDER_POOL_SIZE]>,
    registered_placeholders: HashSet<u64>,
    cover_lru: CoverVramLru,
    last_visible_ids: Vec<u64>,
    last_visible_sig: Option<u64>,
    brand_icon_initialized: bool,
    player_frame_initialized: bool,
    last_piece_sig: u64,
    last_video_gen: u64,
    appearance: nana_ui::ThemeAppearance,
    covers: CoverImageLoader,
    banners: BannerImageLoader,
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
            backdrop_placeholder_pool: None,
            registered_placeholders: HashSet::new(),
            cover_lru: CoverVramLru::new(MAX_RESIDENT_COVER_TEXTURES),
            last_visible_ids: Vec::new(),
            last_visible_sig: None,
            brand_icon_initialized: false,
            player_frame_initialized: false,
            last_piece_sig: 0,
            last_video_gen: 0,
            appearance: nana_ui::ThemeAppearance::Dark,
            covers: CoverImageLoader::new(),
            banners: BannerImageLoader::new(),
        }
    }

    pub(crate) fn set_appearance(&mut self, appearance: nana_ui::ThemeAppearance) {
        if self.appearance == appearance {
            return;
        }
        self.appearance = appearance;
        self.placeholder_pool = None;
        self.backdrop_placeholder_pool = None;
        self.last_visible_sig = None;
        self.last_piece_sig = 0;
        self.registered_placeholders.clear();
    }

    #[must_use]
    pub(crate) fn registry(&self) -> HostTextureRegistry {
        self.registry.clone()
    }

    /// Invalidates owned GPU textures on device loss so the next frame re-uploads cleanly.
    pub(crate) fn reset_for_device_loss(&mut self) {
        self.owned.clear();
        self.placeholder_pool = None;
        self.backdrop_placeholder_pool = None;
        self.registered_placeholders.clear();
        self.cover_lru.clear();
        self.last_visible_ids.clear();
        self.last_visible_sig = None;
        self.brand_icon_initialized = false;
        self.player_frame_initialized = false;
        self.last_piece_sig = 0;
        self.last_video_gen = 0;
        self.covers.reset_for_device_loss();
        self.banners.reset_for_device_loss();
    }

    pub(crate) fn set_cover_wake_callback(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.covers.set_wake_callback(Arc::clone(&wake));
        self.banners.set_wake_callback(wake);
    }

    pub(crate) fn set_cover_proxy(&mut self, proxy_url: Option<&str>) {
        self.covers.set_proxy(proxy_url);
        self.banners.set_proxy(proxy_url);
        self.last_visible_sig = None;
    }

    #[cfg_attr(not(feature = "visual-capture"), allow(dead_code))]
    pub(crate) fn set_offline_mode(&mut self, offline: bool) {
        self.covers.set_offline_mode(offline);
        self.banners.set_offline_mode(offline);
        if !offline {
            self.last_visible_sig = None;
        }
    }

    pub(crate) fn clear_failed_cover_cooldowns(&mut self) {
        self.covers.clear_failed_cooldowns();
        self.banners.clear_failed_cooldowns();
        self.last_visible_sig = None;
    }

    /// Ensures the active viewport's visible subjects have shared placeholder handles registered
    /// immediately, enqueues real Bangumi HTTP cover fetches only for visible subjects, uploads
    /// newly decoded covers within a per-frame budget, and enforces the VRAM LRU cap.
    ///
    /// Only subjects in `backdrop_subjects` trigger off-thread 16:9 backdrop synthesis and AniList
    /// banner lookups; poster-grid tiles never synthesize backdrops or query AniList.
    pub(crate) fn ensure_visible_textures(
        &mut self,
        gpu: &GpuContext,
        poster_subjects: &[&BangumiSubject],
        backdrop_subjects: &[&BangumiSubject],
    ) {
        let sig = hash_visible_subjects(poster_subjects, backdrop_subjects);
        let unchanged = self.placeholder_pool.is_some() && self.last_visible_sig == Some(sig);
        if unchanged && !self.has_ready_covers() {
            return;
        }

        self.ensure_placeholder_pool(gpu);
        let frame = self.cover_lru.advance_frame();

        let backdrop_ids: HashSet<u64> = backdrop_subjects.iter().map(|s| s.id).collect();
        let mut protected = HashSet::with_capacity(poster_subjects.len() + backdrop_subjects.len());
        self.last_visible_ids.clear();
        self.last_visible_ids
            .reserve(poster_subjects.len() + backdrop_subjects.len());
        for subject in poster_subjects.iter().chain(backdrop_subjects.iter()) {
            if protected.insert(subject.id) {
                self.last_visible_ids.push(subject.id);
            }
        }

        if !unchanged {
            self.covers.prioritize_visible(&protected);
            self.banners.prioritize_visible(&backdrop_ids);
        }

        let mut handled_covers = HashSet::with_capacity(protected.len());
        let mut enqueued_covers = 0usize;
        const MAX_ENQUEUED_COVERS_PER_PLAN: usize = 48;
        for subject in poster_subjects.iter().chain(backdrop_subjects.iter()) {
            let sid = subject.id;
            if !handled_covers.insert(sid) {
                continue;
            }
            let need_backdrop = backdrop_ids.contains(&sid);
            let url = subject.cover_url();
            let has_http_cover = url.starts_with("https://") || url.starts_with("http://");
            if self.cover_lru.contains(sid) {
                self.cover_lru.touch(sid);
                if let Some(owned) = self.owned.get_mut(&poster_slot(sid)) {
                    owned.last_used_frame = frame;
                }
                if let Some(owned) = self.owned.get_mut(&backdrop_slot(sid)) {
                    owned.last_used_frame = frame;
                }
                if need_backdrop
                    && has_http_cover
                    && !self.owned.contains_key(&backdrop_slot(sid))
                    && !self.banners.has_real_banner(sid)
                    && enqueued_covers < MAX_ENQUEUED_COVERS_PER_PLAN
                {
                    self.covers.enqueue(sid, url, true);
                    enqueued_covers += 1;
                }
            } else {
                if !self.registered_placeholders.contains(&sid) {
                    self.bind_placeholder_for_subject(sid);
                }
                if !self.covers.has_real_cover(sid)
                    && has_http_cover
                    && enqueued_covers < MAX_ENQUEUED_COVERS_PER_PLAN
                {
                    self.covers.enqueue(sid, url, need_backdrop);
                    enqueued_covers += 1;
                }
            }
        }

        for subject in backdrop_subjects {
            let sid = subject.id;
            if !self.banners.has_real_banner(sid) {
                let mut titles = Vec::new();
                if !subject.name.trim().is_empty() {
                    titles.push(subject.name.clone());
                }
                if !subject.name_cn.trim().is_empty() && subject.name_cn != subject.name {
                    titles.push(subject.name_cn.clone());
                }
                self.banners
                    .enqueue(sid, titles, subject.images.backdrop_url.clone());
            }
        }
        self.last_visible_sig = Some(sig);

        self.poll_cover_uploads_with_protected(gpu, &protected);
    }

    /// Drains up to the per-frame budget of already-decoded covers/banners without re-scanning
    /// the catalog when the active route's visible texture plan has not changed.
    pub(crate) fn poll_ready_uploads_only(&mut self, gpu: &GpuContext) -> usize {
        if !self.has_ready_covers() {
            return 0;
        }
        let protected: HashSet<u64> = self.last_visible_ids.iter().copied().collect();
        self.poll_cover_uploads_with_protected(gpu, &protected)
    }

    /// Compatibility helper ensuring textures for an explicit slice of subjects (e.g. visual capture).
    #[allow(dead_code)]
    pub(crate) fn ensure_catalog_textures(
        &mut self,
        gpu: &GpuContext,
        subjects: &[BangumiSubject],
    ) {
        let refs: Vec<&BangumiSubject> = subjects.iter().collect();
        self.ensure_visible_textures(gpu, &refs, &refs);
        self.ensure_player_frame(gpu);
    }

    /// Ensures the title bar brand emblem (`APP_BRAND_SLOT`) is uploaded once with premultiplied alpha.
    pub(crate) fn ensure_brand_icon(&mut self, gpu: &GpuContext) {
        if self.brand_icon_initialized {
            return;
        }
        if let Ok(decoded) = image::load_from_memory(crate::startup::SPLASH_LOGO_PNG) {
            let rgba_img = decoded.to_rgba8();
            let (width, height) = rgba_img.dimensions();
            let mut pixels = rgba_img.into_raw();
            premultiply_rgba_bytes(&mut pixels);
            self.upload_rgba_with_alpha(
                gpu,
                APP_BRAND_SLOT,
                width,
                height,
                &pixels,
                HostTextureAlphaMode::Premultiplied,
            );
        }
        self.brand_icon_initialized = true;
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

    /// Returns the pre-resized disk cache path for `(subject_id, url)` if available.
    #[must_use]
    pub(crate) fn cached_cover_path(
        &self,
        subject_id: u64,
        url: &str,
    ) -> Option<std::path::PathBuf> {
        self.covers.cached_cover_path(subject_id, url)
    }

    fn upload_cover_and_backdrop(
        &mut self,
        gpu: &GpuContext,
        cover: &crate::cover_loader::DecodedCover,
    ) {
        self.upload_rgba(
            gpu,
            &poster_slot(cover.subject_id),
            cover.width,
            cover.height,
            &cover.rgba,
        );
        if let Some((bw, bh, ref backdrop_rgba)) = cover.backdrop
            && !self.banners.has_real_banner(cover.subject_id)
        {
            self.upload_rgba(gpu, &backdrop_slot(cover.subject_id), bw, bh, backdrop_rgba);
        }
        self.cover_lru.mark_resident(cover.subject_id);
    }

    fn upload_banner(&mut self, gpu: &GpuContext, banner: &DecodedBanner) {
        self.upload_rgba(
            gpu,
            &backdrop_slot(banner.subject_id),
            banner.width,
            banner.height,
            &banner.rgba,
        );
        self.cover_lru.mark_resident(banner.subject_id);
    }

    fn poll_cover_uploads_with_protected(
        &mut self,
        gpu: &GpuContext,
        protected: &HashSet<u64>,
    ) -> usize {
        let ready = self.covers.drain_ready_up_to(MAX_COVER_UPLOADS_PER_FRAME);
        let ready_banners = self.banners.drain_ready_up_to(MAX_BANNER_UPLOADS_PER_FRAME);
        let count = ready.len() + ready_banners.len();
        if count == 0 {
            return 0;
        }
        self.ensure_placeholder_pool(gpu);
        for cover in ready {
            self.upload_cover_and_backdrop(gpu, &cover);
        }
        for banner in ready_banners {
            self.upload_banner(gpu, &banner);
        }
        self.evict_cover_overflow(protected);
        count
    }

    fn evict_cover_overflow(&mut self, protected: &HashSet<u64>) {
        let evicted = self.cover_lru.evict_overflow(protected);
        for sid in evicted {
            self.owned.remove(&poster_slot(sid));
            self.owned.remove(&backdrop_slot(sid));
            self.bind_placeholder_for_subject(sid);
            self.covers.evict_subject(sid);
            self.banners.evict_subject(sid);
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
                self.covers.enqueue(sid, url, true);
            }
        }
        let decoded = self.covers.wait_until_idle(timeout);
        let count = decoded.len();
        for cover in decoded {
            self.upload_cover_and_backdrop(gpu, &cover);
        }
        self.evict_cover_overflow(&protected);
        count
    }

    /// Returns true if newly decoded covers or banners are queued and ready to upload onto the GPU.
    #[must_use]
    pub(crate) fn has_ready_covers(&self) -> bool {
        self.covers.has_ready() || self.banners.has_ready()
    }

    /// Returns true if cover or banner downloads are still in flight (used to keep wake cadence responsive).
    #[must_use]
    pub(crate) fn has_pending_covers(&self) -> bool {
        self.covers.pending_count() > 0 || self.banners.pending_count() > 0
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
        let light = self.appearance == nana_ui::ThemeAppearance::Light;
        let (w, h, rgba) = render_piece_map(512, 104, pieces, light);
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
                let height = frame.height as usize;
                if let Some(stride) = frame.stride()
                    && stride >= row_bytes
                    && stride.is_multiple_of(4)
                    && let Ok(stride_u32) = u32::try_from(stride)
                    && let Some(strided_len) = stride.checked_mul(height)
                    && let Some(pixels) = frame.rgba_pixels()
                    && pixels.len() >= strided_len
                {
                    self.upload_rgba_strided(
                        gpu,
                        PLAYER_FRAME_SLOT,
                        frame.width,
                        frame.height,
                        stride_u32,
                        &pixels[..strided_len],
                        HostTextureAlphaMode::Opaque,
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
        if self.placeholder_pool.is_some() && self.backdrop_placeholder_pool.is_some() {
            return;
        }
        let light = self.appearance == nana_ui::ThemeAppearance::Light;
        let pool: [HostTexture; PLACEHOLDER_POOL_SIZE] = std::array::from_fn(|idx| {
            let slot = format!("placeholder:{idx}");
            let (pw, ph, rgba) =
                render_subtle_placeholder(PLACEHOLDER_WIDTH, PLACEHOLDER_HEIGHT, idx as u64, light);
            self.upload_rgba(gpu, &slot, pw, ph, &rgba);
            self.owned
                .get(&slot)
                .expect("shared placeholder texture just uploaded")
                .host
                .clone()
        });
        let bd_pool: [HostTexture; PLACEHOLDER_POOL_SIZE] = std::array::from_fn(|idx| {
            let slot = format!("backdrop-placeholder:{idx}");
            // Keep Hero / media card backdrop placeholders dark so `OnMedia` text stays legible.
            let (pw, ph, dark_src) =
                render_subtle_placeholder(PLACEHOLDER_WIDTH, PLACEHOLDER_HEIGHT, idx as u64, false);
            let bd_rgba =
                render_atmospheric_backdrop(&dark_src, pw, ph, BACKDROP_WIDTH, BACKDROP_HEIGHT);
            self.upload_rgba(gpu, &slot, BACKDROP_WIDTH, BACKDROP_HEIGHT, &bd_rgba);
            self.owned
                .get(&slot)
                .expect("shared backdrop placeholder texture just uploaded")
                .host
                .clone()
        });
        self.placeholder_pool = Some(pool);
        self.backdrop_placeholder_pool = Some(bd_pool);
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
            if let Some(bd_pool) = &self.backdrop_placeholder_pool {
                self.registry.register(
                    backdrop_slot(subject_id),
                    bd_pool[idx].clone(),
                    BACKDROP_WIDTH,
                    BACKDROP_HEIGHT,
                    HostTextureAlphaMode::Opaque,
                );
            }
            self.registered_placeholders.insert(subject_id);
        }
    }

    fn upload_rgba(&mut self, gpu: &GpuContext, slot: &str, width: u32, height: u32, rgba: &[u8]) {
        self.upload_rgba_with_alpha(gpu, slot, width, height, rgba, HostTextureAlphaMode::Opaque);
    }

    fn upload_rgba_with_alpha(
        &mut self,
        gpu: &GpuContext,
        slot: &str,
        width: u32,
        height: u32,
        rgba: &[u8],
        alpha_mode: HostTextureAlphaMode,
    ) {
        self.upload_rgba_strided(gpu, slot, width, height, width * 4, rgba, alpha_mode);
    }

    #[allow(clippy::too_many_arguments)]
    fn upload_rgba_strided(
        &mut self,
        gpu: &GpuContext,
        slot: &str,
        width: u32,
        height: u32,
        stride: u32,
        rgba: &[u8],
        alpha_mode: HostTextureAlphaMode,
    ) {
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
                    bytes_per_row: Some(stride),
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
                bytes_per_row: Some(stride),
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
        self.registry
            .register(slot, host.clone(), width, height, alpha_mode);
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
fn render_subtle_placeholder(
    width: u32,
    height: u32,
    variant: u64,
    light: bool,
) -> (u32, u32, Vec<u8>) {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let tint = (variant % PLACEHOLDER_POOL_SIZE as u64) as f32;
    let (top, bot, sheen_target) = if light {
        (
            [232.0 + tint * 1.5, 235.0 + tint * 1.5, 240.0 + tint * 1.5],
            [218.0 + tint * 1.5, 222.0 + tint * 1.5, 229.0 + tint * 1.5],
            [248.0, 250.0, 253.0],
        )
    } else {
        (
            [28.0 + tint * 2.0, 31.0 + tint * 1.5, 38.0 + tint * 2.5],
            [20.0 + tint * 1.5, 22.0 + tint, 28.0 + tint * 2.0],
            [96.0, 108.0, 130.0],
        )
    };
    let wf = width as f32;
    let hf = height as f32;

    for y in 0..height {
        let ny = y as f32 / hf;
        for x in 0..width {
            let nx = x as f32 / wf;
            let mut col = lerp3(top, bot, ny);
            // Subtle diagonal sheen
            let sheen = (-((nx - 0.5) * 0.8 + (ny - 0.35)).powi(2) * 8.0).exp() * 0.08;
            col = lerp3(col, sheen_target, sheen);
            let idx = ((y * width + x) * 4) as usize;
            pixels[idx] = col[0].clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = col[1].clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = col[2].clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = 255;
        }
    }
    (width, height, pixels)
}

/// Renders a clean, neutral dark cinema backdrop when no video frame has been pushed yet.
fn render_cinema_frame(width: u32, height: u32) -> (u32, u32, Vec<u8>) {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let wf = width.max(1) as f32;
    let hf = height.max(1) as f32;

    for y in 0..height {
        let ny = y as f32 / hf;
        for x in 0..width {
            let nx = x as f32 / wf;
            let dx = nx - 0.5;
            let dy = ny - 0.5;
            let radial = (dx * dx + dy * dy).sqrt().clamp(0.0, 0.8);
            let vignette = 1.0 - radial * 0.45;
            let r = (14.0 * vignette).clamp(0.0, 255.0) as u8;
            let g = (18.0 * vignette).clamp(0.0, 255.0) as u8;
            let b = (26.0 * vignette).clamp(0.0, 255.0) as u8;
            let idx = ((y * width + x) * 4) as usize;
            pixels[idx] = r;
            pixels[idx + 1] = g;
            pixels[idx + 2] = b;
            pixels[idx + 3] = 255;
        }
    }
    (width, height, pixels)
}

/// Renders a crisp multi-row BitTorrent Piece Map grid texture for the `缓存` Inspector.
fn render_piece_map(
    width: u32,
    height: u32,
    pieces: &[PieceState],
    light: bool,
) -> (u32, u32, Vec<u8>) {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let bg = if light {
        [241u8, 243, 246, 255]
    } else {
        [24u8, 28, 36, 255]
    };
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
        let color: [u8; 4] = if light {
            match state {
                PieceState::Downloaded => [5, 150, 105, 255],
                PieceState::StreamWindow => [14, 116, 214, 255],
                PieceState::Requested => [217, 119, 6, 255],
                PieceState::Missing => [216, 221, 228, 255],
            }
        } else {
            match state {
                PieceState::Downloaded => [16, 185, 129, 255],
                PieceState::StreamWindow => [92, 168, 255, 255],
                PieceState::Requested => [245, 158, 11, 255],
                PieceState::Missing => [43, 52, 66, 255],
            }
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

/// Synthesizes a crisp 16:9 wide backdrop directly from an already-decoded Bangumi poster RGBA buffer:
/// 1. Upper-biased 16:9 crop (around 30% from top so faces/skylines stay framed)
/// 2. Smooth bilinear resample to `(dst_w, dst_h)` (`960×540`) without muddy CPU blur
/// 3. Gentle exposure toning (`0.84`) so GPU `LinearGradient` scrims & bottom fade render cleanly in both Dark and Light themes.
pub(crate) fn render_atmospheric_backdrop(
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Vec<u8> {
    let dw = dst_w.max(1) as usize;
    let dh = dst_h.max(1) as usize;
    let mut out = vec![0u8; dw * dh * 4];
    if src_w == 0 || src_h == 0 || src_rgba.len() < (src_w as usize) * (src_h as usize) * 4 {
        for px in out.as_chunks_mut::<4>().0 {
            px[0] = 9;
            px[1] = 9;
            px[2] = 11;
            px[3] = 255;
        }
        return out;
    }

    let sw = src_w as f32;
    let sh = src_h as f32;
    let target_aspect = (dw as f32) / (dh as f32);
    let src_aspect = sw / sh;

    let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > target_aspect {
        let cw = sh * target_aspect;
        ((sw - cw) * 0.5, 0.0, cw, sh)
    } else {
        let ch = sw / target_aspect;
        (0.0, (sh - ch) * 0.30, sw, ch)
    };

    let sample_src = |fx: f32, fy: f32| -> [f32; 3] {
        let x = fx.clamp(0.0, sw - 1.0);
        let y = fy.clamp(0.0, sh - 1.0);
        let x0 = x.floor() as usize;
        let y0 = y.floor() as usize;
        let x1 = (x0 + 1).min(src_w as usize - 1);
        let y1 = (y0 + 1).min(src_h as usize - 1);
        let tx = x - x0 as f32;
        let ty = y - y0 as f32;
        let idx = |px: usize, py: usize| -> usize { (py * src_w as usize + px) * 4 };
        let c00 = &src_rgba[idx(x0, y0)..idx(x0, y0) + 3];
        let c10 = &src_rgba[idx(x1, y0)..idx(x1, y0) + 3];
        let c01 = &src_rgba[idx(x0, y1)..idx(x0, y1) + 3];
        let c11 = &src_rgba[idx(x1, y1)..idx(x1, y1) + 3];
        let mut rgb = [0.0f32; 3];
        for ch in 0..3 {
            let top = f32::from(c00[ch]) * (1.0 - tx) + f32::from(c10[ch]) * tx;
            let bot = f32::from(c01[ch]) * (1.0 - tx) + f32::from(c11[ch]) * tx;
            rgb[ch] = top * (1.0 - ty) + bot * ty;
        }
        rgb
    };

    let is_portrait_fallback = src_aspect < 1.2;
    let exposure = if is_portrait_fallback { 0.78 } else { 0.84 };

    for y in 0..dh {
        let v = (y as f32 + 0.5) / dh as f32;
        let sy = crop_y + v * crop_h;
        for x in 0..dw {
            let u = (x as f32 + 0.5) / dw as f32;
            let sx = crop_x + u * crop_w;
            let c = sample_src(sx, sy);
            let off = (y * dw + x) * 4;
            out[off] = (c[0] * exposure).round().clamp(0.0, 255.0) as u8;
            out[off + 1] = (c[1] * exposure).round().clamp(0.0, 255.0) as u8;
            out[off + 2] = (c[2] * exposure).round().clamp(0.0, 255.0) as u8;
            out[off + 3] = 255;
        }
    }

    // When synthesizing a 16:9 backdrop from a vertical 2:3 poster (no horizontal banner),
    // apply a smooth separable box blur (2 passes) so enlarged poster details melt into
    // an atmospheric ambient canvas behind the crisp 2:3 mini poster.
    if is_portrait_fallback {
        let radius = ((dw as f32 * (16.0 / 640.0)).round() as usize).clamp(4, 24);
        box_blur_rgba_in_place(&mut out, dw, dh, radius);
        box_blur_rgba_in_place(&mut out, dw, dh, radius);
    }

    out
}

fn box_blur_rgba_in_place(pixels: &mut [u8], w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 || radius == 0 || pixels.len() < w * h * 4 {
        return;
    }
    let mut temp = vec![0u8; w * h * 4];
    let window = (radius * 2 + 1) as u32;

    // Horizontal pass
    for y in 0..h {
        let row_off = y * w * 4;
        let mut sum_r = 0u32;
        let mut sum_g = 0u32;
        let mut sum_b = 0u32;
        for dx in -(radius as isize)..=(radius as isize) {
            let sx = dx.clamp(0, (w - 1) as isize) as usize;
            let off = row_off + sx * 4;
            sum_r += u32::from(pixels[off]);
            sum_g += u32::from(pixels[off + 1]);
            sum_b += u32::from(pixels[off + 2]);
        }
        for x in 0..w {
            let dst = row_off + x * 4;
            temp[dst] = (sum_r / window) as u8;
            temp[dst + 1] = (sum_g / window) as u8;
            temp[dst + 2] = (sum_b / window) as u8;
            temp[dst + 3] = 255;

            let remove_x = (x as isize - radius as isize).clamp(0, (w - 1) as isize) as usize;
            let add_x = (x as isize + radius as isize + 1).clamp(0, (w - 1) as isize) as usize;
            let r_off = row_off + remove_x * 4;
            let a_off = row_off + add_x * 4;
            sum_r = sum_r + u32::from(pixels[a_off]) - u32::from(pixels[r_off]);
            sum_g = sum_g + u32::from(pixels[a_off + 1]) - u32::from(pixels[r_off + 1]);
            sum_b = sum_b + u32::from(pixels[a_off + 2]) - u32::from(pixels[r_off + 2]);
        }
    }

    // Vertical pass
    for x in 0..w {
        let mut sum_r = 0u32;
        let mut sum_g = 0u32;
        let mut sum_b = 0u32;
        for dy in -(radius as isize)..=(radius as isize) {
            let sy = dy.clamp(0, (h - 1) as isize) as usize;
            let off = (sy * w + x) * 4;
            sum_r += u32::from(temp[off]);
            sum_g += u32::from(temp[off + 1]);
            sum_b += u32::from(temp[off + 2]);
        }
        for y in 0..h {
            let dst = (y * w + x) * 4;
            pixels[dst] = (sum_r / window) as u8;
            pixels[dst + 1] = (sum_g / window) as u8;
            pixels[dst + 2] = (sum_b / window) as u8;
            pixels[dst + 3] = 255;

            let remove_y = (y as isize - radius as isize).clamp(0, (h - 1) as isize) as usize;
            let add_y = (y as isize + radius as isize + 1).clamp(0, (h - 1) as isize) as usize;
            let r_off = (remove_y * w + x) * 4;
            let a_off = (add_y * w + x) * 4;
            sum_r = sum_r + u32::from(temp[a_off]) - u32::from(temp[r_off]);
            sum_g = sum_g + u32::from(temp[a_off + 1]) - u32::from(temp[r_off + 1]);
            sum_b = sum_b + u32::from(temp[a_off + 2]) - u32::from(temp[r_off + 2]);
        }
    }
}

fn premultiply_rgba_bytes(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = u16::from(px[3]);
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            px[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
            px[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
            px[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
        }
    }
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn hash_pieces(pieces: &[PieceState]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &p in pieces {
        h ^= p as u64 + 1;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn hash_visible_subjects(
    poster_subjects: &[&BangumiSubject],
    backdrop_subjects: &[&BangumiSubject],
) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for s in poster_subjects {
        h ^= s.id;
        h = h.wrapping_mul(0x0100_0000_01b3);
        for b in s.cover_url().as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xfe;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= 0x55aa_55aa_55aa_55aa;
    h = h.wrapping_mul(0x0100_0000_01b3);
    for s in backdrop_subjects {
        h ^= s.id;
        h = h.wrapping_mul(0x0100_0000_01b3);
        for b in s.cover_url().as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        if let Some(bd) = &s.images.backdrop_url {
            for b in bd.as_bytes() {
                h ^= u64::from(*b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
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
        let (_, _, a) = render_subtle_placeholder(18, 27, 400_602, false);
        let (_, _, b) = render_subtle_placeholder(18, 27, 2, false);
        let (_, _, light_a) = render_subtle_placeholder(18, 27, 400_602, true);
        assert_eq!(a, b);
        assert_ne!(a, light_a);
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
    fn cover_vram_lru_never_evicts_protected_when_visible_exceeds_cap() {
        let mut lru = CoverVramLru::new(2);
        lru.advance_frame();
        lru.mark_resident(1);
        lru.advance_frame();
        lru.mark_resident(2);
        lru.advance_frame();
        lru.mark_resident(3);

        // All 3 are protected: must not evict any visible item (avoids thrashing).
        let protected_all = HashSet::from([1, 2, 3]);
        assert!(lru.evict_overflow(&protected_all).is_empty());
        assert_eq!(lru.len(), 3);

        // Once 1 leaves the protected set, it is evicted immediately.
        let protected_two = HashSet::from([2, 3]);
        assert_eq!(lru.evict_overflow(&protected_two), vec![1]);
        assert_eq!(lru.len(), 2);
    }

    #[test]
    fn texture_store_has_new_video_frame_checks_generation_without_locking() {
        let store = TextureStore::new();
        let empty_slot = anineko_app::VideoFrameSlot::new();
        assert!(!store.has_new_video_frame(&empty_slot));

        let temp_root =
            std::env::temp_dir().join(format!("anineko-textures-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp_root);
        let paths = anineko_core::AppPaths::from_root(temp_root.clone());
        let _ = paths.ensure_dirs();
        let live = anineko_app::LiveServiceHooks::start(anineko_app::LiveRuntimeConfig {
            paths: paths.clone(),
            settings: anineko_core::AppSettings::default(),
            offline_mode: true,
            enable_librqbit: false,
            force_simulated_player: true,
            allow_simulated_player_fallback: true,
        })
        .expect("start offline simulated live hooks");
        let mut app = anineko_app::AninekoApp::new(paths, live.clone());
        let first_sid = app.catalog.subjects[0].id;
        app.set_watch_surface_active(true);
        app.dispatch(anineko_app::AppAction::Playback(
            anineko_app::PlaybackAction::PlayEpisode {
                subject_id: first_sid,
                episode_id: None,
                source_id: None,
            },
        ));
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
        let _ = std::fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn premultiply_rgba_bytes_handles_transparent_semi_and_opaque_pixels() {
        let mut pixels = vec![
            200, 100, 50, 0, // fully transparent -> RGB zeroed
            200, 100, 50, 128, // ~50% alpha -> RGB scaled
            200, 100, 50, 255, // fully opaque -> RGB unchanged
        ];
        premultiply_rgba_bytes(&mut pixels);
        assert_eq!(
            pixels,
            vec![
                0, 0, 0, 0, //
                100, 50, 25, 128, //
                200, 100, 50, 255, //
            ]
        );
    }

    #[test]
    fn atmospheric_backdrop_synthesizes_crisp_16_by_9_crop() {
        // 60x90 bright test poster
        let mut src = vec![0u8; 60 * 90 * 4];
        for px in src.as_chunks_mut::<4>().0 {
            px[0] = 220;
            px[1] = 180;
            px[2] = 240;
            px[3] = 255;
        }
        let bd = render_atmospheric_backdrop(&src, 60, 90, 160, 90);
        assert_eq!(bd.len(), 160 * 90 * 4);
        assert!(bd.as_chunks::<4>().0.iter().all(|px| px[3] == 255));

        let px = &bd[0..4];
        assert!(px[0] > 160 && px[0] < 200);
        assert!(px[2] > 180 && px[2] < 215);
    }

    #[test]
    fn cover_cooldown_reset_and_proxy_change_invalidate_last_visible_sig() {
        let mut store = TextureStore::new();
        store.last_visible_sig = Some(0xDEAD_BEEF);
        store.clear_failed_cover_cooldowns();
        assert_eq!(
            store.last_visible_sig, None,
            "clearing failed cooldowns must invalidate viewport signature so visible covers retry"
        );

        store.last_visible_sig = Some(0xCAFE_BABE);
        store.set_cover_proxy(Some("http://127.0.0.1:7890"));
        assert_eq!(
            store.last_visible_sig, None,
            "proxy change must invalidate viewport signature so visible covers re-enqueue"
        );

        store.last_visible_sig = Some(0x1234_5678);
        store.set_offline_mode(false);
        assert_eq!(
            store.last_visible_sig, None,
            "leaving offline mode must invalidate viewport signature"
        );
    }
}
