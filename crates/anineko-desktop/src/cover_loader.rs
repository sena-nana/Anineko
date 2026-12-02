//! Asynchronous Bangumi cover image downloader, pre-resized disk cache
//! (`%LOCALAPPDATA%\Anineko\cover_cache`), disk LRU pruning, and RGBA decoder
//! (`ureq = "=3.4.2"` + `image` crate) running strictly off the UI thread.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime};

use anineko_core::AppPaths;
use image::ImageEncoder;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

const DISK_WORKER_COUNT: usize = 2;
const NET_WORKER_COUNT: usize = 6;
const MAX_RETRY_ATTEMPTS: u8 = 3;
const USER_AGENT: &str = "Anineko/0.1 (Windows; https://github.com/sena-nana/Anineko)";
const MAX_COVER_WIDTH: u32 = 360;
const MAX_COVER_HEIGHT: u32 = 540;
const DISK_CACHE_JPEG_QUALITY: u8 = 88;
const MAX_DISK_CACHE_BYTES: u64 = 128 * 1024 * 1024;
const STALE_TMP_AGE: Duration = Duration::from_secs(300);

type WakeCallback = Arc<dyn Fn() + Send + Sync>;

/// Resolver that prioritizes IPv4 addresses ahead of IPv6 while retaining IPv6 fallback.
#[derive(Debug, Default)]
struct Ipv4PreferredResolver(DefaultResolver);

impl Resolver for Ipv4PreferredResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let resolved = self.0.resolve(uri, config, timeout)?;
        let mut out = self.empty();
        for &addr in resolved.iter() {
            if addr.is_ipv4() {
                out.push(addr);
            }
        }
        for &addr in resolved.iter() {
            if !addr.is_ipv4() {
                out.push(addr);
            }
        }
        Ok(out)
    }
}

/// Decoded RGBA8 cover image ready to upload onto the GPU (`HostTexture`).
pub(crate) struct DecodedCover {
    pub subject_id: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

struct SharedQueue {
    disk_jobs: Mutex<VecDeque<(u64, String)>>,
    disk_cv: Condvar,
    net_jobs: Mutex<VecDeque<(u64, String)>>,
    net_cv: Condvar,
    shutdown: AtomicBool,
    inflight: AtomicUsize,
    wake_ui: RwLock<Option<WakeCallback>>,
}

/// Non-blocking background cover fetcher with persistent pre-resized disk caching.
pub(crate) struct CoverImageLoader {
    cache_dir: PathBuf,
    queue: Arc<SharedQueue>,
    agent: Arc<RwLock<ureq::Agent>>,
    rx: mpsc::Receiver<DecodedCover>,
    failed_rx: mpsc::Receiver<(u64, String)>,
    ready_count: Arc<AtomicUsize>,
    requested: HashSet<(u64, String)>,
    loaded_subjects: HashSet<u64>,
    failed_attempts: HashMap<(u64, String), (u8, Instant)>,
}

fn build_cover_agent(proxy_url: Option<&str>) -> ureq::Agent {
    let proxy = proxy_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|raw| ureq::Proxy::new(raw).ok());
    let agent_cfg = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(15)))
        .max_idle_connections_per_host(8)
        .proxy(proxy)
        .build();
    ureq::Agent::with_parts(
        agent_cfg,
        DefaultConnector::default(),
        Ipv4PreferredResolver::default(),
    )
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
        let (failed_tx, failed_rx) = mpsc::channel();
        let ready_count = Arc::new(AtomicUsize::new(0));
        let queue = Arc::new(SharedQueue {
            disk_jobs: Mutex::new(VecDeque::new()),
            disk_cv: Condvar::new(),
            net_jobs: Mutex::new(VecDeque::new()),
            net_cv: Condvar::new(),
            shutdown: AtomicBool::new(false),
            inflight: AtomicUsize::new(0),
            wake_ui: RwLock::new(None),
        });

        let shared_agent = Arc::new(RwLock::new(build_cover_agent(None)));

        // Prune oversized disk cache asynchronously so UI startup is never blocked.
        let prune_dir = cache_dir.clone();
        let _ = std::thread::Builder::new()
            .name("anineko-cover-prune".into())
            .spawn(move || {
                let _ = prune_disk_cache(&prune_dir, MAX_DISK_CACHE_BYTES);
            });

        for worker_idx in 0..DISK_WORKER_COUNT {
            let q = Arc::clone(&queue);
            let tx_clone = tx.clone();
            let failed_clone = failed_tx.clone();
            let ready_clone = Arc::clone(&ready_count);
            let dir = cache_dir.clone();
            let agent = Arc::clone(&shared_agent);
            let _ = std::thread::Builder::new()
                .name(format!("anineko-cover-disk-{worker_idx}"))
                .spawn(move || {
                    disk_worker_loop(
                        q,
                        agent,
                        tx_clone,
                        failed_clone,
                        ready_clone,
                        dir,
                        worker_idx,
                    )
                });
        }

        for worker_idx in 0..NET_WORKER_COUNT {
            let q = Arc::clone(&queue);
            let tx_clone = tx.clone();
            let failed_clone = failed_tx.clone();
            let ready_clone = Arc::clone(&ready_count);
            let dir = cache_dir.clone();
            let agent = Arc::clone(&shared_agent);
            let _ = std::thread::Builder::new()
                .name(format!("anineko-cover-net-{worker_idx}"))
                .spawn(move || {
                    net_worker_loop(
                        q,
                        agent,
                        tx_clone,
                        failed_clone,
                        ready_clone,
                        dir,
                        DISK_WORKER_COUNT + worker_idx,
                    )
                });
        }

        Self {
            cache_dir,
            queue,
            agent: shared_agent,
            rx,
            failed_rx,
            ready_count,
            requested: HashSet::new(),
            loaded_subjects: HashSet::new(),
            failed_attempts: HashMap::new(),
        }
    }

    /// Updates the outbound HTTP/SOCKS5 proxy URL used by cover download workers.
    pub(crate) fn set_proxy(&mut self, proxy_url: Option<&str>) {
        if let Ok(mut guard) = self.agent.write() {
            *guard = build_cover_agent(proxy_url);
        }
    }

    /// Registers a callback invoked when decoded covers transition from empty to ready
    /// so the UI uploads them immediately instead of waiting for a periodic timer.
    pub(crate) fn set_wake_callback(&mut self, wake: WakeCallback) {
        if let Ok(mut guard) = self.queue.wake_ui.write() {
            *guard = Some(wake);
        }
    }

    fn drain_failed(&mut self) {
        while let Ok(key) = self.failed_rx.try_recv() {
            self.requested.remove(&key);
            let now = Instant::now();
            let entry = self.failed_attempts.entry(key).or_insert((0, now));
            entry.0 = entry.0.saturating_add(1);
            let cooldown = match entry.0 {
                1 => Duration::from_secs(3),
                2 => Duration::from_secs(8),
                _ => Duration::from_secs(3600),
            };
            entry.1 = now + cooldown;
        }
    }

    /// Drops queued (not-yet-started) off-screen jobs when the user switches tabs/routes so
    /// newly visible covers are never stuck behind stale off-screen downloads.
    pub(crate) fn prioritize_visible(&mut self, visible_ids: &HashSet<u64>) {
        self.drain_failed();
        let mut removed_keys = Vec::new();

        if let Ok(mut guard) = self.queue.disk_jobs.lock() {
            let mut kept = VecDeque::with_capacity(guard.len());
            for item in guard.drain(..) {
                if visible_ids.contains(&item.0) {
                    kept.push_back(item);
                } else {
                    removed_keys.push(item);
                }
            }
            *guard = kept;
        }
        if let Ok(mut guard) = self.queue.net_jobs.lock() {
            let mut kept = VecDeque::with_capacity(guard.len());
            for item in guard.drain(..) {
                if visible_ids.contains(&item.0) {
                    kept.push_back(item);
                } else {
                    removed_keys.push(item);
                }
            }
            *guard = kept;
        }

        if !removed_keys.is_empty() {
            let removed_count = removed_keys.len();
            self.queue
                .inflight
                .fetch_sub(removed_count, Ordering::SeqCst);
            for key in removed_keys {
                self.requested.remove(&key);
            }
        }
    }

    /// Enqueues an HTTP(S) cover URL for background download/decode if not yet requested.
    pub(crate) fn enqueue(&mut self, subject_id: u64, url: &str) {
        self.drain_failed();
        let trimmed = url.trim();
        if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
            return;
        }
        let key = (subject_id, trimmed.to_owned());
        if let Some(&(attempts, retry_after)) = self.failed_attempts.get(&key)
            && (attempts >= MAX_RETRY_ATTEMPTS || Instant::now() < retry_after)
        {
            return;
        }
        if !self.requested.insert(key.clone()) {
            return;
        }
        let is_cached = cache_file_path(&self.cache_dir, subject_id, trimmed).is_file();
        self.queue.inflight.fetch_add(1, Ordering::SeqCst);
        let pushed = if is_cached {
            if let Ok(mut guard) = self.queue.disk_jobs.lock() {
                guard.push_back(key);
                self.queue.disk_cv.notify_one();
                true
            } else {
                false
            }
        } else if let Ok(mut guard) = self.queue.net_jobs.lock() {
            guard.push_back(key);
            self.queue.net_cv.notify_one();
            true
        } else {
            false
        };
        if !pushed {
            self.queue.inflight.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Clears in-memory request/loaded state after a GPU device loss (served from disk cache).
    pub(crate) fn reset_for_device_loss(&mut self) {
        self.requested.clear();
        self.loaded_subjects.clear();
        self.failed_attempts.clear();
    }

    /// Evicts a subject from the loaded/requested sets after VRAM LRU eviction so scrolling
    /// back to it reloads cleanly from the pre-resized disk cache.
    pub(crate) fn evict_subject(&mut self, subject_id: u64) {
        self.loaded_subjects.remove(&subject_id);
        self.requested.retain(|(sid, _)| *sid != subject_id);
    }

    /// Non-blocking drain of all covers decoded since the last frame.
    pub(crate) fn drain_ready(&mut self) -> Vec<DecodedCover> {
        self.drain_failed();
        let mut out = Vec::new();
        while let Ok(cover) = self.rx.try_recv() {
            self.ready_count.fetch_sub(1, Ordering::AcqRel);
            self.loaded_subjects.insert(cover.subject_id);
            self.failed_attempts
                .retain(|(sid, _), _| *sid != cover.subject_id);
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
        self.queue.disk_cv.notify_all();
        self.queue.net_cv.notify_all();
    }
}

fn disk_worker_loop(
    queue: Arc<SharedQueue>,
    agent: Arc<RwLock<ureq::Agent>>,
    tx: mpsc::Sender<DecodedCover>,
    failed_tx: mpsc::Sender<(u64, String)>,
    ready_count: Arc<AtomicUsize>,
    cache_dir: PathBuf,
    worker_idx: usize,
) {
    worker_loop_impl(
        &queue,
        &queue.disk_jobs,
        &queue.disk_cv,
        &agent,
        &tx,
        &failed_tx,
        &ready_count,
        &cache_dir,
        worker_idx,
    );
}

fn net_worker_loop(
    queue: Arc<SharedQueue>,
    agent: Arc<RwLock<ureq::Agent>>,
    tx: mpsc::Sender<DecodedCover>,
    failed_tx: mpsc::Sender<(u64, String)>,
    ready_count: Arc<AtomicUsize>,
    cache_dir: PathBuf,
    worker_idx: usize,
) {
    worker_loop_impl(
        &queue,
        &queue.net_jobs,
        &queue.net_cv,
        &agent,
        &tx,
        &failed_tx,
        &ready_count,
        &cache_dir,
        worker_idx,
    );
}

#[allow(clippy::too_many_arguments)]
fn worker_loop_impl(
    queue: &SharedQueue,
    jobs: &Mutex<VecDeque<(u64, String)>>,
    cv: &Condvar,
    agent_lock: &RwLock<ureq::Agent>,
    tx: &mpsc::Sender<DecodedCover>,
    failed_tx: &mpsc::Sender<(u64, String)>,
    ready_count: &AtomicUsize,
    cache_dir: &Path,
    worker_idx: usize,
) {
    loop {
        let job = {
            let Ok(mut guard) = jobs.lock() else {
                return;
            };
            while guard.is_empty() && !queue.shutdown.load(Ordering::SeqCst) {
                let Ok(next) = cv.wait(guard) else {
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

        let agent = match agent_lock.read() {
            Ok(guard) => guard.clone(),
            Err(_) => return,
        };

        if let Some(decoded) = fetch_or_load_cover(&agent, cache_dir, worker_idx, subject_id, &url)
        {
            let prev_ready = ready_count.fetch_add(1, Ordering::AcqRel);
            if tx.send(decoded).is_err() {
                ready_count.fetch_sub(1, Ordering::AcqRel);
            } else if prev_ready == 0
                && let Ok(guard) = queue.wake_ui.read()
                && let Some(wake) = guard.as_ref()
            {
                wake();
            }
        } else {
            let _ = failed_tx.send((subject_id, url));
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

fn prefer_resized_bgm_cover_url(url: &str) -> Option<String> {
    url.strip_prefix("https://lain.bgm.tv/pic/cover/l/")
        .map(|rest| format!("https://lain.bgm.tv/r/400/pic/cover/l/{rest}"))
}

fn fetch_image_once(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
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
    (!bytes.is_empty()).then_some(bytes)
}

fn download_image_bytes(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
    if let Some(resized_url) = prefer_resized_bgm_cover_url(url)
        && let Some(bytes) = fetch_image_once(agent, &resized_url)
    {
        return Some(bytes);
    }
    fetch_image_once(agent, url)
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

    #[test]
    fn prefer_resized_bgm_cover_url_rewrites_raw_large_urls_only() {
        assert_eq!(
            prefer_resized_bgm_cover_url("https://lain.bgm.tv/pic/cover/l/c2/4c/253_t3XWb.jpg")
                .as_deref(),
            Some("https://lain.bgm.tv/r/400/pic/cover/l/c2/4c/253_t3XWb.jpg")
        );
        assert_eq!(
            prefer_resized_bgm_cover_url(
                "https://lain.bgm.tv/r/400/pic/cover/l/ef/8f/283643_2bcm7.jpg"
            ),
            None
        );
    }

    #[test]
    fn prioritize_visible_prunes_offscreen_queued_jobs_and_fires_wake_callback() {
        let dir = temp_test_dir("prioritize_and_wake");
        let u1 = "https://example.invalid/cover-1.jpg";
        let u2 = "https://example.invalid/cover-2.jpg";
        let u3 = "https://example.invalid/cover-3.jpg";
        let png = make_solid_png(60, 90, [32, 96, 200, 255]);
        std::fs::write(cache_file_path(&dir, 1, u1), &png).expect("seed cover 1");

        // 1. Verify prioritize_visible deterministically prunes off-screen queued jobs
        // without racing against worker threads.
        {
            let mut loader = CoverImageLoader::with_cache_dir(dir.clone());
            {
                let mut net = loader.queue.net_jobs.lock().unwrap();
                loader.queue.shutdown.store(true, Ordering::SeqCst);
                loader.queue.net_cv.notify_all();
                loader.requested.insert((2, u2.to_owned()));
                loader.requested.insert((3, u3.to_owned()));
                loader.queue.inflight.fetch_add(2, Ordering::SeqCst);
                net.push_back((2, u2.to_owned()));
                net.push_back((3, u3.to_owned()));
            }
            loader.prioritize_visible(&HashSet::from([3]));
            assert!(!loader.requested.contains(&(2, u2.to_owned())));
            assert!(loader.requested.contains(&(3, u3.to_owned())));
            assert_eq!(loader.queue.inflight.load(Ordering::SeqCst), 1);
            let net = loader.queue.net_jobs.lock().unwrap();
            assert_eq!(net.len(), 1);
            assert_eq!(net.front().map(|(id, _)| *id), Some(3));
        }

        // 2. Verify active disk worker decodes cached cover and fires wake callback on 0 -> 1.
        let mut loader = CoverImageLoader::with_cache_dir(dir.clone());
        let woke = Arc::new(AtomicUsize::new(0));
        let woke_clone = Arc::clone(&woke);
        loader.set_wake_callback(Arc::new(move || {
            woke_clone.fetch_add(1, Ordering::SeqCst);
        }));

        loader.enqueue(1, u1);
        let decoded = loader.wait_until_idle(Duration::from_secs(3));
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].subject_id, 1);
        assert!(woke.load(Ordering::SeqCst) >= 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
