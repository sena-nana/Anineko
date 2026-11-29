//! Asynchronous Bangumi cover image downloader, disk cache (`%LOCALAPPDATA%\Anineko\cover_cache`),
//! and RGBA decoder (`ureq = "=3.4.2"` + `image` crate) running strictly off the UI thread.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use anineko_core::AppPaths;

const WORKER_COUNT: usize = 6;
const USER_AGENT: &str = "Anineko/0.1 (Windows; https://github.com/sena-nana/Anineko)";
const MAX_COVER_WIDTH: u32 = 360;
const MAX_COVER_HEIGHT: u32 = 540;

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

/// Non-blocking background cover fetcher with persistent disk caching.
pub(crate) struct CoverImageLoader {
    queue: Arc<SharedQueue>,
    rx: mpsc::Receiver<DecodedCover>,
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
        let queue = Arc::new(SharedQueue {
            jobs: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            shutdown: AtomicBool::new(false),
            inflight: AtomicUsize::new(0),
        });

        for worker_idx in 0..WORKER_COUNT {
            let q = Arc::clone(&queue);
            let tx_clone = tx.clone();
            let dir = cache_dir.clone();
            let _ = std::thread::Builder::new()
                .name(format!("anineko-cover-{worker_idx}"))
                .spawn(move || worker_loop(q, tx_clone, dir));
        }

        Self {
            queue,
            rx,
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

    /// Re-enqueues all already-loaded covers after a GPU device loss (served directly from disk cache).
    pub(crate) fn reset_for_device_loss(&mut self) {
        self.requested.clear();
        self.loaded_subjects.clear();
    }

    /// Non-blocking drain of all covers decoded since the last frame.
    pub(crate) fn drain_ready(&mut self) -> Vec<DecodedCover> {
        let mut out = Vec::new();
        while let Ok(cover) = self.rx.try_recv() {
            self.loaded_subjects.insert(cover.subject_id);
            out.push(cover);
        }
        out
    }

    /// Returns true if a real Bangumi cover image has been decoded for `subject_id`.
    #[must_use]
    pub(crate) fn has_real_cover(&self, subject_id: u64) -> bool {
        self.loaded_subjects.contains(&subject_id)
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

fn worker_loop(queue: Arc<SharedQueue>, tx: mpsc::Sender<DecodedCover>, cache_dir: PathBuf) {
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

        if let Some(decoded) = fetch_or_load_cover(&agent, &cache_dir, subject_id, &url) {
            let _ = tx.send(decoded);
        }
        queue.inflight.fetch_sub(1, Ordering::SeqCst);
    }
}

fn fetch_or_load_cover(
    agent: &ureq::Agent,
    cache_dir: &Path,
    subject_id: u64,
    url: &str,
) -> Option<DecodedCover> {
    let cache_path = cache_file_path(cache_dir, subject_id, url);

    // 1. Try disk cache first.
    if let Ok(bytes) = std::fs::read(&cache_path)
        && let Some(decoded) = decode_cover_bytes(subject_id, &bytes)
    {
        return Some(decoded);
    }

    // 2. Download over HTTP(S) using workspace ureq 3.4.2.
    let bytes = download_image_bytes(agent, url)?;
    if bytes.is_empty() {
        return None;
    }

    let decoded = decode_cover_bytes(subject_id, &bytes)?;

    // 3. Persist valid image bytes atomically to disk cache.
    let tmp_path = cache_path.with_extension("tmp");
    if std::fs::write(&tmp_path, &bytes).is_ok() {
        let _ = std::fs::rename(&tmp_path, &cache_path);
    }

    Some(decoded)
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

fn decode_cover_bytes(subject_id: u64, bytes: &[u8]) -> Option<DecodedCover> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = if img.width() > MAX_COVER_WIDTH || img.height() > MAX_COVER_HEIGHT {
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
    Some(DecodedCover {
        subject_id,
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

fn cache_file_path(cache_dir: &Path, subject_id: u64, url: &str) -> PathBuf {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    cache_dir.join(format!("bgm_{subject_id}_{hash:016x}.img"))
}
