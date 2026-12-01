//! Asynchronous Bangumi cover image downloader, pre-resized disk cache
//! (`%LOCALAPPDATA%\Anineko\cover_cache`), disk LRU pruning, and RGBA decoder
//! (`ureq = "=3.4.2"` + `image` crate) running strictly off the UI thread.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime};

use anineko_core::AppPaths;
use image::ImageEncoder;

const WORKER_COUNT: usize = 6;
const USER_AGENT: &str = "Anineko/0.1 (Windows; https://github.com/sena-nana/Anineko)";
const MAX_COVER_WIDTH: u32 = 360;
const MAX_COVER_HEIGHT: u32 = 540;
const DISK_CACHE_JPEG_QUALITY: u8 = 88;
const MAX_DISK_CACHE_BYTES: u64 = 128 * 1024 * 1024;
const STALE_TMP_AGE: Duration = Duration::from_secs(300);

/// Decoded RGBA8 cover image ready to upload onto the GPU (`HostTexture`).
pub(crate) struct DecodedCover {
    pub subject_id: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

struct SharedQueue {
    jobs: Mutex<VecDeque<(u64, String)>>,
    cv: Condvar,
    shutdown: AtomicBool,
    inflight: AtomicUsize,
}

/// Non-blocking background cover fetcher with persistent pre-resized disk caching.
pub(crate) struct CoverImageLoader {
    cache_dir: PathBuf,
    queue: Arc<SharedQueue>,
    rx: mpsc::Receiver<DecodedCover>,
    ready_count: Arc<AtomicUsize>,
    requested: HashSet<(u64, String)>,
    loaded_subjects: HashSet<u64>,
}

impl CoverImageLoader {
    #[must_use]
    pub(crate) fn new() -> Self {
        let cache_dir = AppPaths::resolve().cache_dir.join("cover_cache");
        let _ = std::fs::create_dir_all(&cache_dir);
        Self::with_cache_dir(cache_dir)
    }

    #[must_use]
    pub(crate) fn with_cache_dir(cache_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&cache_dir);
        let (tx, rx) = mpsc::channel();
        let ready_count = Arc::new(AtomicUsize::new(0));
        let queue = Arc::new(SharedQueue {
            jobs: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            shutdown: AtomicBool::new(false),
            inflight: AtomicUsize::new(0),
        });

        // Prune oversized disk cache asynchronously so UI startup is never blocked.
        let prune_dir = cache_dir.clone();
        let _ = std::thread::Builder::new()
            .name("anineko-cover-prune".into())
            .spawn(move || {
                let _ = prune_disk_cache(&prune_dir, MAX_DISK_CACHE_BYTES);
            });

        for worker_idx in 0..WORKER_COUNT {
            let q = Arc::clone(&queue);
            let tx_clone = tx.clone();
            let ready_clone = Arc::clone(&ready_count);
            let dir = cache_dir.clone();
            let _ = std::thread::Builder::new()
                .name(format!("anineko-cover-{worker_idx}"))
                .spawn(move || worker_loop(q, tx_clone, ready_clone, dir, worker_idx));
        }

        Self {
            cache_dir,
            queue,
            rx,
            ready_count,
            requested: HashSet::new(),
            loaded_subjects: HashSet::new(),
        }
    }

    /// Enqueues an HTTP(S) cover URL for background download/decode if not yet requested.
    pub(crate) fn enqueue(&mut self, subject_id: u64, url: &str) {
        let trimmed = url.trim();
        if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
            return;
        }
        let key = (subject_id, trimmed.to_owned());
        if !self.requested.insert(key.clone()) {
            return;
        }
        self.queue.inflight.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut guard) = self.queue.jobs.lock() {
            guard.push_back(key);
            self.queue.cv.notify_one();
        } else {
            self.queue.inflight.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Clears in-memory request/loaded state after a GPU device loss (served from disk cache).
    pub(crate) fn reset_for_device_loss(&mut self) {
        self.requested.clear();
        self.loaded_subjects.clear();
    }

    /// Evicts a subject from the loaded/requested sets after VRAM LRU eviction so scrolling
    /// back to it reloads cleanly from the pre-resized disk cache.
    pub(crate) fn evict_subject(&mut self, subject_id: u64) {
        self.loaded_subjects.remove(&subject_id);
        self.requested.retain(|(sid, _)| *sid != subject_id);
    }

    /// Non-blocking drain of all covers decoded since the last frame.
    pub(crate) fn drain_ready(&mut self) -> Vec<DecodedCover> {
        let mut out = Vec::new();
        while let Ok(cover) = self.rx.try_recv() {
            self.ready_count.fetch_sub(1, Ordering::AcqRel);
            self.loaded_subjects.insert(cover.subject_id);
            out.push(cover);
        }
        out
    }

    /// Returns true if at least one newly decoded cover is queued and ready to upload onto the GPU.
    #[must_use]
    pub(crate) fn has_ready(&self) -> bool {
        self.ready_count.load(Ordering::Acquire) > 0
    }

    /// Returns true if a real Bangumi cover image has been decoded for `subject_id`.
    #[must_use]
    pub(crate) fn has_real_cover(&self, subject_id: u64) -> bool {
        self.loaded_subjects.contains(&subject_id)
    }

    /// Returns the disk cache path for `(subject_id, url)` if the cached image file exists.
    #[must_use]
    pub(crate) fn cached_cover_path(&self, subject_id: u64, url: &str) -> Option<PathBuf> {
        let trimmed = url.trim();
        if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
            return None;
        }
        let path = cache_file_path(&self.cache_dir, subject_id, trimmed);
        path.is_file().then_some(path)
    }

    /// Number of cover downloads/decodes currently queued or running.
    #[must_use]
    pub(crate) fn pending_count(&self) -> usize {
        self.queue.inflight.load(Ordering::SeqCst)
    }

    /// Waits up to `timeout` for all queued cover downloads to complete, returning all decoded covers.
    pub(crate) fn wait_until_idle(&mut self, timeout: Duration) -> Vec<DecodedCover> {
        let deadline = Instant::now() + timeout;
        let mut out = Vec::new();
        loop {
            out.extend(self.drain_ready());
            if self.pending_count() == 0 {
                out.extend(self.drain_ready());
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let slice = (deadline - now).min(Duration::from_millis(60));
            match self.rx.recv_timeout(slice) {
                Ok(cover) => {
                    self.ready_count.fetch_sub(1, Ordering::AcqRel);
                    self.loaded_subjects.insert(cover.subject_id);
                    out.push(cover);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        out
    }
}

impl Drop for CoverImageLoader {
    fn drop(&mut self) {
        self.queue.shutdown.store(true, Ordering::SeqCst);
        self.queue.cv.notify_all();
    }
}

fn worker_loop(
    queue: Arc<SharedQueue>,
    tx: mpsc::Sender<DecodedCover>,
    ready_count: Arc<AtomicUsize>,
    cache_dir: PathBuf,
    worker_idx: usize,
) {
    let agent_cfg = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .build();
    let agent = ureq::Agent::new_with_config(agent_cfg);

    loop {
        let job = {
            let Ok(mut guard) = queue.jobs.lock() else {
                return;
            };
            while guard.is_empty() && !queue.shutdown.load(Ordering::SeqCst) {
                let Ok(next) = queue.cv.wait(guard) else {
                    return;
                };
                guard = next;
            }
            if queue.shutdown.load(Ordering::SeqCst) {
                return;
            }
            guard.pop_front()
        };

        let Some((subject_id, url)) = job else {
            continue;
        };

        if let Some(decoded) = fetch_or_load_cover(&agent, &cache_dir, worker_idx, subject_id, &url)
        {
            ready_count.fetch_add(1, Ordering::AcqRel);
            if tx.send(decoded).is_err() {
                ready_count.fetch_sub(1, Ordering::AcqRel);
            }
        }
        queue.inflight.fetch_sub(1, Ordering::SeqCst);
    }
}

fn fetch_or_load_cover(
    agent: &ureq::Agent,
    cache_dir: &Path,
    worker_idx: usize,
    subject_id: u64,
    url: &str,
) -> Option<DecodedCover> {
    let cache_path = cache_file_path(cache_dir, subject_id, url);

    // 1. Try disk cache first (already pre-resized to <= 360x540 on modern saves).
    if let Ok(bytes) = std::fs::read(&cache_path)
        && let Some((decoded, was_oversized)) = decode_cover_bytes(subject_id, &bytes)
    {
        if was_oversized
            && let Some(compact) =
                encode_compact_cover(decoded.width, decoded.height, &decoded.rgba)
        {
            write_cache_file_atomic(&cache_path, worker_idx, &compact);
        }
        return Some(decoded);
    }

    // 2. Download over HTTP(S) using workspace ureq 3.4.2.
    let bytes = download_image_bytes(agent, url)?;
    if bytes.is_empty() {
        return None;
    }

    let (decoded, _) = decode_cover_bytes(subject_id, &bytes)?;

    // 3. Re-encode the already-resized cover compactly (JPEG q88 or PNG if transparent)
    // and persist atomically using a per-worker temp file name.
    if let Some(compact) = encode_compact_cover(decoded.width, decoded.height, &decoded.rgba) {
        write_cache_file_atomic(&cache_path, worker_idx, &compact);
    }

    Some(decoded)
}

fn worker_temp_path(cache_path: &Path, worker_idx: usize) -> PathBuf {
    let mut name = cache_path.as_os_str().to_os_string();
    name.push(format!(".{worker_idx}.tmp"));
    PathBuf::from(name)
}

fn write_cache_file_atomic(cache_path: &Path, worker_idx: usize, bytes: &[u8]) {
    let tmp_path = worker_temp_path(cache_path, worker_idx);
    if std::fs::write(&tmp_path, bytes).is_ok() {
        if std::fs::rename(&tmp_path, cache_path).is_err() {
            // On Windows, `rename` may fail if the destination already exists (e.g. upgrading
            // an oversized cache file or concurrent write). Replace safely and clean up temp.
            let _ = std::fs::remove_file(cache_path);
            if std::fs::rename(&tmp_path, cache_path).is_err() {
                let _ = std::fs::remove_file(&tmp_path);
            }
        }
    } else {
        let _ = std::fs::remove_file(&tmp_path);
    }
}

fn download_image_bytes(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
    let mut resp = agent
        .get(url)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "image/webp,image/jpeg,image/png,image/gif,*/*")
        .call()
        .ok()?;
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_to_vec()
        .ok()?;
    Some(bytes)
}

fn decode_cover_bytes(subject_id: u64, bytes: &[u8]) -> Option<(DecodedCover, bool)> {
    let img = image::load_from_memory(bytes).ok()?;
    let was_oversized = img.width() > MAX_COVER_WIDTH || img.height() > MAX_COVER_HEIGHT;
    let resized = if was_oversized {
        img.resize(
            MAX_COVER_WIDTH,
            MAX_COVER_HEIGHT,
            image::imageops::FilterType::Triangle,
        )
    } else {
        img
    };
    let rgba = resized.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    Some((
        DecodedCover {
            subject_id,
            width,
            height,
            rgba: rgba.into_raw(),
        },
        was_oversized,
    ))
}

/// Re-encodes a resized RGBA8 cover as compact JPEG (quality 88) when opaque, or PNG when
/// any pixel carries transparency, so restarts skip decoding multi-MB originals and CPU resizing.
fn encode_compact_cover(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if width == 0 || height == 0 || rgba.len() != expected {
        return None;
    }
    let has_transparency = rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
    let mut encoded = Vec::new();
    if has_transparency {
        let encoder = image::codecs::png::PngEncoder::new(&mut encoded);
        encoder
            .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
            .ok()?;
    } else {
        let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
        for px in rgba.as_chunks::<4>().0 {
            rgb.extend_from_slice(&px[..3]);
        }
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut encoded,
            DISK_CACHE_JPEG_QUALITY,
        );
        encoder
            .write_image(&rgb, width, height, image::ExtendedColorType::Rgb8)
            .ok()?;
    }
    Some(encoded)
}

/// Enforces a total size cap on `cache_dir` by evicting the oldest files by modification time.
pub(crate) fn prune_disk_cache(cache_dir: &Path, max_bytes: u64) -> usize {
    let Ok(read_dir) = std::fs::read_dir(cache_dir) else {
        return 0;
    };

    let now = SystemTime::now();
    let mut entries: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total_bytes: u64 = 0;

    for entry in read_dir.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
        {
            if now
                .duration_since(modified)
                .is_ok_and(|age| age >= STALE_TMP_AGE)
            {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        let len = meta.len();
        total_bytes = total_bytes.saturating_add(len);
        entries.push((path, len, modified));
    }

    if total_bytes <= max_bytes {
        return 0;
    }

    // Oldest mtime first; tie-break by path for deterministic eviction.
    entries.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.0.cmp(&b.0)));

    let mut removed = 0usize;
    for (path, len, _) in entries {
        if total_bytes <= max_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total_bytes = total_bytes.saturating_sub(len);
            removed += 1;
        }
    }
    removed
}

fn cache_file_path(cache_dir: &Path, subject_id: u64, url: &str) -> PathBuf {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    cache_dir.join(format!("bgm_{subject_id}_{hash:016x}.img"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "anineko_cover_loader_{tag}_{}_{nanos}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn make_solid_png(width: u32, height: u32, rgba_pixel: [u8; 4]) -> Vec<u8> {
        let mut raw = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..(width * height) {
            raw.extend_from_slice(&rgba_pixel);
        }
        let mut buf = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut buf);
        encoder
            .write_image(&raw, width, height, image::ExtendedColorType::Rgba8)
            .expect("encode test png");
        buf
    }

    #[test]
    fn has_ready_tracks_decoded_covers_and_clears_after_drain() {
        let dir = temp_test_dir("ready_flag");
        let url = "https://example.invalid/cover-ready-test.jpg";
        let cache_path = cache_file_path(&dir, 400_602, url);
        let png = make_solid_png(120, 180, [48, 128, 240, 255]);
        std::fs::write(&cache_path, &png).expect("seed disk cache");

        let mut loader = CoverImageLoader::with_cache_dir(dir.clone());
        assert!(!loader.has_ready());

        loader.enqueue(400_602, url);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !loader.has_ready() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            loader.has_ready(),
            "has_ready() must become true once a cached cover finishes decoding"
        );

        let drained = loader.drain_ready();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].subject_id, 400_602);
        assert_eq!(drained[0].width, 120);
        assert_eq!(drained[0].height, 180);
        assert!(
            !loader.has_ready(),
            "has_ready() must clear once drain_ready() consumes queued covers"
        );
        assert!(loader.has_real_cover(400_602));

        // Evicting allows re-enqueueing and reloading cleanly from disk cache.
        loader.evict_subject(400_602);
        assert!(!loader.has_real_cover(400_602));
        loader.enqueue(400_602, url);
        let reloaded = loader.wait_until_idle(Duration::from_secs(3));
        assert_eq!(reloaded.len(), 1);
        assert!(!loader.has_ready());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compact_encoder_uses_jpeg_for_opaque_and_png_for_transparent() {
        let opaque_rgba = vec![255u8; 16 * 24 * 4];
        let jpeg_bytes = encode_compact_cover(16, 24, &opaque_rgba).expect("encode opaque");
        assert!(
            jpeg_bytes.starts_with(&[0xFF, 0xD8]),
            "opaque cover should encode as compact JPEG"
        );

        let mut alpha_rgba = vec![255u8; 16 * 24 * 4];
        alpha_rgba[3] = 128;
        let png_bytes = encode_compact_cover(16, 24, &alpha_rgba).expect("encode transparent");
        assert!(
            png_bytes.starts_with(&[0x89, b'P', b'N', b'G']),
            "transparent cover should preserve alpha as PNG"
        );
    }

    #[test]
    fn worker_temp_paths_are_unique_per_worker() {
        let base = PathBuf::from("bgm_42_0123456789abcdef.img");
        let p0 = worker_temp_path(&base, 0);
        let p1 = worker_temp_path(&base, 1);
        assert_ne!(p0, p1);
        assert!(p0.to_string_lossy().ends_with(".0.tmp"));
        assert!(p1.to_string_lossy().ends_with(".1.tmp"));
    }

    #[test]
    fn prune_disk_cache_evicts_oldest_files_until_under_cap() {
        let dir = temp_test_dir("disk_lru");
        let f1 = dir.join("old_1.img");
        let f2 = dir.join("mid_2.img");
        let f3 = dir.join("new_3.img");

        std::fs::write(&f1, vec![1u8; 100]).expect("write f1");
        std::thread::sleep(Duration::from_millis(25));
        std::fs::write(&f2, vec![2u8; 100]).expect("write f2");
        std::thread::sleep(Duration::from_millis(25));
        std::fs::write(&f3, vec![3u8; 100]).expect("write f3");

        let removed = prune_disk_cache(&dir, 180);
        assert_eq!(removed, 2);
        assert!(!f1.exists());
        assert!(!f2.exists());
        assert!(f3.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
