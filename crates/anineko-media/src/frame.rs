//! Low-contention video frame handoff slot and deterministic simulated frame generator.
//!
//! [`VideoFrameSlot`] decouples the background decode/render thread from the NanaUI
//! render thread: the UI polls an atomic `generation` counter without taking any lock
//! and only clones the `Arc<VideoFrame>` when a newer frame is published.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use crate::RenderPipelineMode;

/// Shared DX12 / ANGLE zero-copy surface handle descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dx12SharedSurface {
    pub texture_handle: isize,
    pub fence_handle: isize,
    pub ready_value: u64,
    pub adapter_luid: i64,
}

/// Backing pixel or GPU surface payload for a [`VideoFrame`].
#[derive(Clone, PartialEq, Eq)]
pub enum VideoFrameData {
    /// Straight-alpha RGBA8 pixels ready for direct `HostTexture` upload.
    /// Row `y` starts at `offset + y * stride` and contains `width * 4` bytes.
    Rgba {
        pixels: Arc<Vec<u8>>,
        offset: usize,
        stride: usize,
    },
    /// Zero-copy Windows DX12 shared surface handle produced by ANGLE + `libmpv`.
    Dx12Shared(Dx12SharedSurface),
}

impl std::fmt::Debug for VideoFrameData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rgba {
                pixels,
                offset,
                stride,
            } => f
                .debug_struct("Rgba")
                .field("bytes", &pixels.len())
                .field("offset", offset)
                .field("stride", stride)
                .finish(),
            Self::Dx12Shared(surface) => f.debug_tuple("Dx12Shared").field(surface).finish(),
        }
    }
}

/// Single presented video frame ready for NanaUI `HostTexture` upload or DX12 import.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub pts_secs: f64,
    pub rgba_or_handle: VideoFrameData,
    pub generation: u64,
    pub render_mode: RenderPipelineMode,
}

impl VideoFrame {
    /// Returns the raw RGBA8 slice starting at the aligned pixel offset when backed by CPU pixels.
    #[must_use]
    pub fn rgba_pixels(&self) -> Option<&[u8]> {
        match &self.rgba_or_handle {
            VideoFrameData::Rgba { pixels, offset, .. } => pixels.get(*offset..),
            VideoFrameData::Dx12Shared(_) => None,
        }
    }

    /// Returns row stride in bytes for RGBA frames.
    #[must_use]
    pub fn stride(&self) -> Option<usize> {
        match &self.rgba_or_handle {
            VideoFrameData::Rgba { stride, .. } => Some(*stride),
            VideoFrameData::Dx12Shared(_) => None,
        }
    }

    /// Returns tightly packed RGBA8 (`width * height * 4` bytes) suitable for `HostTexture` upload.
    #[must_use]
    pub fn to_tightly_packed_rgba(&self) -> Option<Vec<u8>> {
        let VideoFrameData::Rgba {
            pixels,
            offset,
            stride,
        } = &self.rgba_or_handle
        else {
            return None;
        };
        let row_bytes = (self.width as usize).checked_mul(4)?;
        let height = self.height as usize;
        let used = stride.checked_mul(height)?;
        let data = pixels.get(*offset..)?.get(..used)?;
        if *stride == row_bytes {
            return Some(data.to_vec());
        }
        if *stride < row_bytes {
            return None;
        }
        let mut out = Vec::with_capacity(row_bytes * height);
        for y in 0..height {
            let start = y * *stride;
            out.extend_from_slice(&data[start..start + row_bytes]);
        }
        Some(out)
    }

    /// Returns the shared DX12 surface descriptor when zero-copy is active.
    #[must_use]
    pub fn dx12_surface(&self) -> Option<Dx12SharedSurface> {
        match &self.rgba_or_handle {
            VideoFrameData::Dx12Shared(surface) => Some(*surface),
            VideoFrameData::Rgba { .. } => None,
        }
    }
}

/// Low-contention latest-frame slot bridging media decode and UI presentation.
///
/// The generation counter is strictly monotonic (`1, 2, 3, ...`) and polled via an
/// atomic load with zero lock contention when no new frame has arrived.
///
/// Maintains a single-entry spare RGBA buffer pool so 30-60 FPS software/simulated
/// rendering reuses the same heap allocation instead of allocating and freeing
/// multi-megabyte `Vec<u8>` buffers every frame.
#[derive(Debug, Default)]
pub struct VideoFrameSlot {
    generation: AtomicU64,
    latest: RwLock<Option<Arc<VideoFrame>>>,
    spare: Mutex<Option<Vec<u8>>>,
}

impl VideoFrameSlot {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a reusable RGBA byte buffer of length `required_len`.
    ///
    /// Reuses a previously recycled heap allocation when available (zero heap
    /// allocation once warmed up). Existing bytes in a reused buffer may contain
    /// pixel data from a prior frame and should be overwritten by the caller.
    #[must_use]
    pub fn take_reusable_buffer(&self, required_len: usize) -> Vec<u8> {
        let recycled = self
            .spare
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        match recycled {
            Some(mut buf) => {
                if buf.len() != required_len {
                    buf.resize(required_len, 0);
                }
                buf
            }
            None => vec![0u8; required_len],
        }
    }

    /// Returns an owned byte buffer to the slot's single-entry spare pool for reuse
    /// by subsequent frame renders.
    pub fn recycle_buffer(&self, buf: Vec<u8>) {
        if buf.capacity() == 0 {
            return;
        }
        let mut spare = self
            .spare
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let should_store = spare
            .as_ref()
            .is_none_or(|existing| buf.capacity() >= existing.capacity());
        if should_store {
            *spare = Some(buf);
        }
    }

    /// Attempts to reclaim the RGBA pixel buffer from a consumed [`VideoFrame`] if
    /// no other consumer holds a strong reference to it.
    ///
    /// Returns `true` when the underlying `Vec<u8>` was successfully recycled into
    /// the spare pool.
    pub fn recycle_frame(&self, frame: Arc<VideoFrame>) -> bool {
        let Ok(frame) = Arc::try_unwrap(frame) else {
            return false;
        };
        let VideoFrameData::Rgba { pixels, .. } = frame.rgba_or_handle else {
            return false;
        };
        let Ok(buf) = Arc::try_unwrap(pixels) else {
            return false;
        };
        self.recycle_buffer(buf);
        true
    }

    /// Publishes a new RGBA8 frame into the slot and returns its monotonic generation number.
    pub fn publish_rgba(
        &self,
        width: u32,
        height: u32,
        stride: usize,
        pts_secs: f64,
        pixels: Vec<u8>,
        render_mode: RenderPipelineMode,
    ) -> u64 {
        self.publish_rgba_with_offset(width, height, stride, 0, pts_secs, pixels, render_mode)
    }

    /// Publishes an RGBA8 frame starting at `offset` inside `pixels` (used by aligned
    /// software render targets so `libmpv` renders straight into the pooled buffer with
    /// zero intermediate memcpy).
    #[allow(clippy::too_many_arguments)]
    pub fn publish_rgba_with_offset(
        &self,
        width: u32,
        height: u32,
        stride: usize,
        offset: usize,
        pts_secs: f64,
        pixels: Vec<u8>,
        render_mode: RenderPipelineMode,
    ) -> u64 {
        self.publish(
            width,
            height,
            pts_secs,
            VideoFrameData::Rgba {
                pixels: Arc::new(pixels),
                offset,
                stride,
            },
            render_mode,
        )
    }

    /// Publishes a zero-copy DX12 shared surface handle and returns its monotonic generation.
    pub fn publish_dx12_handle(
        &self,
        width: u32,
        height: u32,
        pts_secs: f64,
        surface: Dx12SharedSurface,
    ) -> u64 {
        self.publish(
            width,
            height,
            pts_secs,
            VideoFrameData::Dx12Shared(surface),
            RenderPipelineMode::Dx12AngleZeroCopy,
        )
    }

    /// Publishes a frame payload and atomically bumps the monotonic generation counter.
    pub fn publish(
        &self,
        width: u32,
        height: u32,
        pts_secs: f64,
        rgba_or_handle: VideoFrameData,
        render_mode: RenderPipelineMode,
    ) -> u64 {
        let (next_gen, prev) = {
            let mut guard = self
                .latest
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let next_gen = self.generation.load(Ordering::Relaxed).saturating_add(1);
            let frame = Arc::new(VideoFrame {
                width,
                height,
                pts_secs,
                rgba_or_handle,
                generation: next_gen,
                render_mode,
            });
            let prev = guard.replace(frame);
            self.generation.store(next_gen, Ordering::Release);
            (next_gen, prev)
        };
        if let Some(prev_frame) = prev {
            let _ = self.recycle_frame(prev_frame);
        }
        next_gen
    }

    /// Current monotonic frame generation (`0` until the first frame is published).
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Clones the latest frame handle if one has been published.
    #[must_use]
    pub fn latest(&self) -> Option<Arc<VideoFrame>> {
        if self.generation() == 0 {
            return None;
        }
        self.latest
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Fast-path UI poll: returns `Some(frame)` only when `generation() > *last_seen`,
    /// advancing `*last_seen` to the returned frame's generation.
    pub fn take_if_newer(&self, last_seen: &mut u64) -> Option<Arc<VideoFrame>> {
        let current = self.generation.load(Ordering::Acquire);
        if current == 0 || current <= *last_seen {
            return None;
        }
        let frame = self
            .latest
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()?;
        *last_seen = frame.generation;
        Some(frame)
    }

    /// Clears the stored frame while preserving generation monotonicity so consumers
    /// never confuse a newly opened video with an old generation.
    pub fn clear(&self) {
        let prev = {
            let mut guard = self
                .latest
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.take()
        };
        if let Some(prev_frame) = prev {
            let _ = self.recycle_frame(prev_frame);
        }
    }
}

/// Deterministic anime-cinematic preview frame generator used when `libmpv` is unavailable
/// or during headless visual-capture tests.
#[derive(Debug, Clone)]
pub struct SimulatedFrameGenerator {
    seed: u64,
}

impl SimulatedFrameGenerator {
    #[must_use]
    pub fn from_source(source: &str) -> Self {
        // Stable FNV-1a 64-bit hash so identical sources always produce identical palettes.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in source.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        Self { seed: hash }
    }

    /// Renders a deterministic tightly-packed RGBA8 frame (`width * height * 4` bytes, alpha = 255).
    #[must_use]
    pub fn generate_rgba(&self, width: u32, height: u32, pts_secs: f64) -> Vec<u8> {
        let w = width.max(1) as usize;
        let h = height.max(1) as usize;
        let mut pixels = vec![0u8; w * h * 4];
        self.generate_rgba_into(width, height, pts_secs, &mut pixels);
        pixels
    }

    /// Renders a deterministic tightly-packed RGBA8 frame directly into a caller-supplied
    /// buffer (resizing only when needed so recycled frame buffers incur zero allocations).
    pub fn generate_rgba_into(&self, width: u32, height: u32, pts_secs: f64, pixels: &mut Vec<u8>) {
        let w = width.max(1) as usize;
        let h = height.max(1) as usize;
        let needed = w * h * 4;
        if pixels.len() != needed {
            pixels.resize(needed, 0);
        }

        // Derive a calm anime twilight / sky palette from the source hash.
        let hue_shift = ((self.seed & 0xff) as f32) / 255.0;
        let t = (pts_secs.max(0.0) * 0.35) as f32;
        let band_pos = ((pts_secs * 0.12).fract() as f32).clamp(0.0, 1.0);
        let letterbox = (h as f32 * 0.045) as usize;

        for y in 0..h {
            let v = y as f32 / h as f32;
            let in_letterbox = y < letterbox || y >= h.saturating_sub(letterbox);
            let horizon = (1.0 - ((v - 0.62).abs() * 3.2).clamp(0.0, 1.0)).powi(2);

            for x in 0..w {
                let u = x as f32 / w as f32;
                let idx = (y * w + x) * 4;

                if in_letterbox {
                    pixels[idx] = 10;
                    pixels[idx + 1] = 12;
                    pixels[idx + 2] = 18;
                    pixels[idx + 3] = 255;
                    continue;
                }

                // Smooth anime dusk sky gradient + animated aurora ribbon + crisp horizon glow.
                let wave = ((u * 4.5 + t + hue_shift * std::f32::consts::TAU).sin() * 0.5 + 0.5)
                    * ((v * 3.0 - t * 0.5).cos() * 0.5 + 0.5);
                let sweep_dist = (u - band_pos).abs();
                let sweep = (1.0 - (sweep_dist * 16.0).min(1.0)) * 0.22;

                // Subtle silhouette mountain ridge near bottom third for scenic depth.
                let ridge_height =
                    0.72 + 0.06 * (u * 7.0 + hue_shift * 3.0).sin() + 0.03 * (u * 19.0).cos();
                let is_ridge = v > ridge_height;

                let (r, g, b) = if is_ridge {
                    let depth =
                        ((v - ridge_height) / (1.0 - ridge_height).max(0.01)).clamp(0.0, 1.0);
                    (
                        18.0 + (1.0 - depth) * 26.0,
                        22.0 + (1.0 - depth) * 32.0,
                        42.0 + (1.0 - depth) * 46.0,
                    )
                } else {
                    let base_r = 24.0
                        + 95.0 * horizon
                        + 60.0 * wave * (0.4 + 0.6 * hue_shift)
                        + sweep * 140.0;
                    let base_g =
                        34.0 + 75.0 * (1.0 - v) + 55.0 * horizon + 45.0 * wave + sweep * 120.0;
                    let base_b =
                        76.0 + 110.0 * (1.0 - v * 0.65) + 40.0 * (1.0 - hue_shift) + sweep * 180.0;
                    (base_r, base_g, base_b)
                };

                pixels[idx] = r.clamp(0.0, 255.0) as u8;
                pixels[idx + 1] = g.clamp(0.0, 255.0) as u8;
                pixels[idx + 2] = b.clamp(0.0, 255.0) as u8;
                pixels[idx + 3] = 255;
            }
        }
    }
}
