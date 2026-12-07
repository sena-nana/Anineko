//! Multi-connection ranged HTTP/HTTPS downloader (with atomic resume metadata and
//! token-bucket throttling) and HLS `.m3u8` playlist parser & segment fetcher.

use crate::speed::SpeedLimiter;
use crate::torrent::is_video_filename;
use crate::{AddDownloadRequest, DownloadError};
use anineko_core::parser::parse_anime_title;
use anineko_core::storage::{load_json_versioned, save_json_atomic};
use anineko_core::{
    DownloadBackendKind, DownloadFileEntry, DownloadId, DownloadState, DownloadTaskSnapshot,
    FilePriority, PieceState, SpeedSample, StorageIntent,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use url::Url;

const DEFAULT_HTTP_CONNECTIONS: usize = 4;
const MIN_SEGMENTED_SIZE_BYTES: u64 = 256 * 1024;
const HTTP_READ_CHUNK_BYTES: usize = 32 * 1024;
const RESUME_SCHEMA_VERSION: u32 = 1;
const MAX_SPEED_SAMPLES: usize = 60;

/// Single byte-range chunk tracked for resumable multi-connection HTTP downloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpRangeChunk {
    pub index: usize,
    /// Inclusive start byte offset.
    pub start: u64,
    /// Inclusive end byte offset.
    pub end: u64,
    /// Bytes downloaded so far within this chunk (`0 ..= end - start + 1`).
    pub downloaded: u64,
}

impl HttpRangeChunk {
    #[must_use]
    pub const fn length(&self) -> u64 {
        self.end.saturating_sub(self.start).saturating_add(1)
    }

    #[must_use]
    pub const fn is_complete(&self) -> bool {
        self.downloaded >= self.length()
    }
}

/// Persisted sidecar metadata enabling pause/resume across restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpResumeMetadata {
    pub url: String,
    pub target_path: PathBuf,
    pub total_bytes: Option<u64>,
    pub accepts_ranges: bool,
    pub etag: Option<String>,
    pub chunks: Vec<HttpRangeChunk>,
    pub hls_completed_segments: usize,
    pub hls_total_segments: usize,
}

/// Variant stream entry inside an HLS Master Playlist (`#EXT-X-STREAM-INF`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HlsVariant {
    pub url: String,
    pub bandwidth: u64,
    pub resolution: Option<String>,
    pub codecs: Option<String>,
}

/// Single media segment inside an HLS Media Playlist (`#EXTINF`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HlsSegment {
    pub index: usize,
    pub url: String,
    pub duration_secs: f64,
    pub byte_range: Option<(u64, u64)>,
}

/// Parsed representation of an HLS `.m3u8` playlist (Master or Media).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum M3u8Playlist {
    Master {
        variants: Vec<HlsVariant>,
    },
    Media {
        target_duration_secs: Option<f64>,
        init_map_url: Option<String>,
        segments: Vec<HlsSegment>,
        is_endlist: bool,
    },
}

impl M3u8Playlist {
    /// Selects the highest-bandwidth variant from a Master playlist.
    #[must_use]
    pub fn best_variant(&self) -> Option<&HlsVariant> {
        match self {
            Self::Master { variants } => variants.iter().max_by_key(|v| v.bandwidth),
            Self::Media { .. } => None,
        }
    }
}

/// Parses an HLS `.m3u8` Master or Media playlist and resolves relative URLs against `base_url`.
pub fn parse_m3u8(content: &str, base_url: &Url) -> Result<M3u8Playlist, DownloadError> {
    let lines: Vec<&str> = content.lines().map(str::trim).collect();
    if !lines.contains(&"#EXTM3U") {
        return Err(DownloadError::Engine(
            "invalid m3u8 playlist: missing #EXTM3U header".to_owned(),
        ));
    }

    let is_master = lines.iter().any(|l| l.starts_with("#EXT-X-STREAM-INF:"));

    if is_master {
        let mut variants = Vec::new();
        let mut pending_attrs: Option<(u64, Option<String>, Option<String>)> = None;

        for line in lines {
            if line.is_empty() {
                continue;
            }
            if let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") {
                let bandwidth = parse_m3u8_attr(attrs, "BANDWIDTH")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0);
                let resolution = parse_m3u8_attr(attrs, "RESOLUTION");
                let codecs = parse_m3u8_attr(attrs, "CODECS");
                pending_attrs = Some((bandwidth, resolution, codecs));
            } else if !line.starts_with('#')
                && let Some((bandwidth, resolution, codecs)) = pending_attrs.take()
            {
                let resolved = base_url
                    .join(line)
                    .map_err(|e| DownloadError::InvalidUri(format!("bad HLS variant URL: {e}")))?;
                variants.push(HlsVariant {
                    url: resolved.to_string(),
                    bandwidth,
                    resolution,
                    codecs,
                });
            }
        }

        return Ok(M3u8Playlist::Master { variants });
    }

    let mut target_duration_secs = None;
    let mut init_map_url = None;
    let mut is_endlist = false;
    let mut segments = Vec::new();
    let mut pending_duration: Option<f64> = None;
    let mut pending_byterange: Option<(u64, Option<u64>)> = None;
    let mut last_byterange_end = 0u64;

    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some(val) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            target_duration_secs = val.trim().parse::<f64>().ok();
        } else if let Some(attrs) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(uri) = parse_m3u8_attr(attrs, "URI")
                && let Ok(resolved) = base_url.join(&uri)
            {
                init_map_url = Some(resolved.to_string());
            }
        } else if line == "#EXT-X-ENDLIST" {
            is_endlist = true;
        } else if let Some(val) = line.strip_prefix("#EXTINF:") {
            let dur_str = val.split(',').next().unwrap_or("0").trim();
            pending_duration = Some(dur_str.parse::<f64>().unwrap_or(0.0));
        } else if let Some(val) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            let mut parts = val.trim().split('@');
            if let Some(len) = parts.next().and_then(|s| s.parse::<u64>().ok()) {
                let offset = parts.next().and_then(|s| s.parse::<u64>().ok());
                pending_byterange = Some((len, offset));
            }
        } else if !line.starts_with('#')
            && let Some(duration_secs) = pending_duration.take()
        {
            let resolved = base_url
                .join(line)
                .map_err(|e| DownloadError::InvalidUri(format!("bad HLS segment URL: {e}")))?;
            let byte_range = pending_byterange.take().map(|(len, opt_offset)| {
                let start = opt_offset.unwrap_or(last_byterange_end);
                let end = start.saturating_add(len).saturating_sub(1);
                last_byterange_end = end.saturating_add(1);
                (start, end)
            });
            segments.push(HlsSegment {
                index: segments.len(),
                url: resolved.to_string(),
                duration_secs,
                byte_range,
            });
        }
    }

    Ok(M3u8Playlist::Media {
        target_duration_secs,
        init_map_url,
        segments,
        is_endlist,
    })
}

fn parse_m3u8_attr(attrs: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    let mut rest = attrs;
    while !rest.is_empty() {
        rest = rest.trim_start_matches([',', ' ']);
        if let Some(after) = rest.strip_prefix(&prefix) {
            if let Some(quoted) = after.strip_prefix('"') {
                let end = quoted.find('"')?;
                return Some(quoted[..end].to_owned());
            }
            let end = after.find(',').unwrap_or(after.len());
            return Some(after[..end].trim().to_owned());
        }
        // Skip to next comma outside quotes.
        let mut in_quotes = false;
        let mut next_idx = rest.len();
        for (i, ch) in rest.char_indices() {
            match ch {
                '"' => in_quotes = !in_quotes,
                ',' if !in_quotes => {
                    next_idx = i + 1;
                    break;
                }
                _ => {}
            }
        }
        rest = &rest[next_idx..];
    }
    None
}

/// Computes balanced byte-range chunks for a multi-connection HTTP download.
#[must_use]
pub fn plan_http_chunks(total_bytes: u64, connections: usize) -> Vec<HttpRangeChunk> {
    if total_bytes == 0 {
        return Vec::new();
    }
    let count = if total_bytes < MIN_SEGMENTED_SIZE_BYTES {
        1
    } else {
        connections.clamp(1, 16)
    };
    let chunk_size = total_bytes.div_ceil(count as u64);
    let mut chunks = Vec::with_capacity(count);
    let mut offset = 0u64;
    for index in 0..count {
        if offset >= total_bytes {
            break;
        }
        let end = offset
            .saturating_add(chunk_size)
            .saturating_sub(1)
            .min(total_bytes - 1);
        chunks.push(HttpRangeChunk {
            index,
            start: offset,
            end,
            downloaded: 0,
        });
        offset = end.saturating_add(1);
    }
    chunks
}

struct HttpTaskState {
    id: DownloadId,
    name: String,
    backend: DownloadBackendKind,
    intent: StorageIntent,
    subject_id: Option<u64>,
    episode_number: Option<f32>,
    source_uri: String,
    save_dir: PathBuf,
    output_file: PathBuf,
    resume_meta_file: PathBuf,
    hardlink_target: Option<String>,
    stream_url: Option<String>,
    connections: usize,
    state: DownloadState,
    total_bytes: u64,
    downloaded_bytes: u64,
    download_bps: u64,
    piece_states: Vec<PieceState>,
    speed_history: VecDeque<SpeedSample>,
    error_message: Option<String>,
    created_at_unix: u64,
    http_headers: Vec<(String, String)>,
    proxy_url: Option<String>,
    cancel_flag: Arc<AtomicBool>,
    pause_flag: Arc<AtomicBool>,
}

/// Unified HTTP multi-connection ranged & HLS `.m3u8` downloader with global speed throttling.
pub struct HttpHlsDownloader {
    tasks: Arc<RwLock<HashMap<DownloadId, Arc<RwLock<HttpTaskState>>>>>,
    limiter: SpeedLimiter,
    id_counter: AtomicU64,
    default_proxy_url: Arc<RwLock<Option<String>>>,
}

fn parse_ureq_proxy(proxy_url: &str) -> Option<ureq::Proxy> {
    let trimmed = proxy_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("http://{trimmed}")
    };
    let parsed = Url::parse(&normalized).ok()?;
    let proto = match parsed.scheme().to_ascii_lowercase().as_str() {
        "http" => ureq::ProxyProtocol::Http,
        "https" => ureq::ProxyProtocol::Https,
        "socks4" => ureq::ProxyProtocol::Socks4,
        "socks4a" => ureq::ProxyProtocol::Socks4A,
        "socks5" | "socks" => ureq::ProxyProtocol::Socks5,
        "socks5h" => ureq::ProxyProtocol::Socks5h,
        _ => return None,
    };
    let host = parsed.host_str()?;
    let port = parsed.port_or_known_default().unwrap_or(match proto {
        ureq::ProxyProtocol::Http => 80,
        ureq::ProxyProtocol::Https => 443,
        _ => 1080,
    });
    let mut builder = ureq::Proxy::builder(proto)
        .host(host)
        .port(port)
        .no_proxy("localhost")
        .no_proxy("127.0.0.1")
        .no_proxy("::1");
    if !parsed.username().is_empty() {
        builder = builder.username(parsed.username());
    }
    if let Some(pass) = parsed.password() {
        builder = builder.password(pass);
    }
    builder.build().ok()
}

fn build_http_agent(proxy_url: Option<&str>) -> ureq::Agent {
    let cfg = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .user_agent(format!("Anineko/{}", env!("CARGO_PKG_VERSION")))
        .proxy(proxy_url.and_then(parse_ureq_proxy))
        .build();
    cfg.into()
}

fn apply_headers<B>(
    mut req: ureq::RequestBuilder<B>,
    headers: &[(String, String)],
) -> ureq::RequestBuilder<B> {
    for (k, v) in headers {
        let key = k.trim();
        let val = v.trim();
        if !key.is_empty() && !val.is_empty() {
            req = req.header(key, val);
        }
    }
    req
}

impl HttpHlsDownloader {
    /// Creates a new HTTP/HLS downloader sharing `limiter`.
    #[must_use]
    pub fn new(limiter: SpeedLimiter) -> Self {
        Self::new_with_proxy(limiter, None)
    }

    /// Creates a new HTTP/HLS downloader with an initial default HTTP/SOCKS5 proxy URL.
    #[must_use]
    pub fn new_with_proxy(limiter: SpeedLimiter, proxy_url: Option<String>) -> Self {
        Self {
            tasks: Arc::new(RwLock::new(HashMap::new())),
            limiter,
            id_counter: AtomicU64::new(1),
            default_proxy_url: Arc::new(RwLock::new(proxy_url)),
        }
    }

    /// Updates the default proxy URL used for newly spawned/resumed HTTP & HLS downloads.
    pub fn set_proxy_url(&self, proxy_url: Option<String>) {
        if let Ok(mut guard) = self.default_proxy_url.write() {
            *guard = proxy_url;
        }
    }

    /// Enqueues a new HTTP/HTTPS or HLS `.m3u8` download task.
    pub fn enqueue(
        &self,
        request: AddDownloadRequest,
        connections: Option<usize>,
        preferred_task_id: Option<DownloadId>,
    ) -> Result<DownloadId, DownloadError> {
        let parsed_url = Url::parse(request.uri.trim())
            .map_err(|e| DownloadError::InvalidUri(format!("invalid HTTP/HLS URL: {e}")))?;

        if !matches!(parsed_url.scheme(), "http" | "https") {
            return Err(DownloadError::InvalidUri(format!(
                "unsupported HTTP scheme: {}",
                parsed_url.scheme()
            )));
        }

        let is_hls = is_hls_url(&parsed_url);
        let backend = if is_hls {
            DownloadBackendKind::Hls
        } else {
            DownloadBackendKind::HttpSegmented
        };

        let task_id = preferred_task_id.unwrap_or_else(|| {
            let seq = self.id_counter.fetch_add(1, Ordering::Relaxed);
            let prefix = if is_hls { "hls" } else { "http" };
            DownloadId::new(format!("{prefix}-{seq}"))
        });

        fs::create_dir_all(&request.save_dir)?;
        let file_name = infer_filename(&parsed_url, is_hls, &task_id);
        let output_file = request.save_dir.join(&file_name);
        let resume_meta_file = resume_metadata_path(&output_file);

        let initial_state = if request.start_paused {
            DownloadState::Paused
        } else {
            DownloadState::Queued
        };

        let state = Arc::new(RwLock::new(HttpTaskState {
            id: task_id.clone(),
            name: file_name,
            backend,
            intent: request.intent,
            subject_id: request.subject_id,
            episode_number: request.episode_number,
            source_uri: request.uri,
            save_dir: request.save_dir,
            output_file,
            resume_meta_file,
            hardlink_target: None,
            stream_url: None,
            connections: connections.unwrap_or(DEFAULT_HTTP_CONNECTIONS).clamp(1, 16),
            state: initial_state,
            total_bytes: 0,
            downloaded_bytes: 0,
            download_bps: 0,
            piece_states: Vec::new(),
            speed_history: VecDeque::with_capacity(MAX_SPEED_SAMPLES),
            error_message: None,
            created_at_unix: unix_now_secs(),
            http_headers: request.http_headers,
            proxy_url: request.proxy_url,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            pause_flag: Arc::new(AtomicBool::new(request.start_paused)),
        }));

        if let Ok(mut guard) = self.tasks.write() {
            guard.insert(task_id.clone(), Arc::clone(&state));
        }

        if !request.start_paused {
            self.spawn_worker(state);
        }

        Ok(task_id)
    }

    /// Pauses an active HTTP/HLS task, preserving its `.anineko.part.json` resume metadata.
    pub fn pause(&self, id: &DownloadId) -> Result<(), DownloadError> {
        let task = self.get_task(id)?;
        if let Ok(mut g) = task.write() {
            g.pause_flag.store(true, Ordering::SeqCst);
            if g.state != DownloadState::Completed {
                g.state = DownloadState::Paused;
                g.download_bps = 0;
            }
        }
        Ok(())
    }

    /// Resumes a paused or errored HTTP/HLS task from its saved chunk/segment offsets.
    pub fn resume(&self, id: &DownloadId) -> Result<(), DownloadError> {
        let task = self.get_task(id)?;
        let should_spawn = if let Ok(mut g) = task.write() {
            if g.state == DownloadState::Completed || g.state == DownloadState::Downloading {
                false
            } else {
                g.pause_flag.store(false, Ordering::SeqCst);
                g.cancel_flag.store(false, Ordering::SeqCst);
                g.error_message = None;
                g.state = DownloadState::Queued;
                true
            }
        } else {
            false
        };
        if should_spawn {
            self.spawn_worker(task);
        }
        Ok(())
    }

    /// Removes a task and optionally deletes its downloaded file and resume sidecar.
    pub fn remove(&self, id: &DownloadId, delete_files: bool) -> Result<(), DownloadError> {
        let task = {
            let mut guard = self
                .tasks
                .write()
                .map_err(|_| DownloadError::Engine("http tasks lock poisoned".to_owned()))?;
            guard
                .remove(id)
                .ok_or_else(|| DownloadError::NotFound(id.clone()))?
        };
        if let Ok(g) = task.read() {
            g.cancel_flag.store(true, Ordering::SeqCst);
            g.pause_flag.store(true, Ordering::SeqCst);
            if delete_files {
                let _ = fs::remove_file(&g.output_file);
                let _ = fs::remove_file(&g.resume_meta_file);
                let _ = fs::remove_dir(&g.save_dir);
            }
        }
        Ok(())
    }

    /// Returns `true` if `id` is tracked by `HttpHlsDownloader`.
    #[must_use]
    pub fn contains_task(&self, id: &DownloadId) -> bool {
        self.tasks
            .read()
            .map(|g| g.contains_key(id))
            .unwrap_or(false)
    }

    /// Returns the output file path and size for a task (for streaming or NTFS hardlinking).
    pub fn output_file_info(&self, id: &DownloadId) -> Result<(PathBuf, u64), DownloadError> {
        let task = self.get_task(id)?;
        let g = task
            .read()
            .map_err(|_| DownloadError::Engine("task lock poisoned".to_owned()))?;
        let size = fs::metadata(&g.output_file)
            .map(|m| m.len())
            .unwrap_or(g.total_bytes.max(g.downloaded_bytes));
        Ok((g.output_file.clone(), size))
    }

    /// Updates storage domain metadata after promoting a stream-cache task to permanent storage.
    pub fn update_storage_domain(
        &self,
        id: &DownloadId,
        intent: StorageIntent,
        new_save_dir: PathBuf,
    ) {
        if let Ok(task) = self.get_task(id)
            && let Ok(mut g) = task.write()
        {
            g.intent = intent;
            g.save_dir = new_save_dir.clone();
            if let Some(fname) = g.output_file.file_name().map(std::ffi::OsStr::to_os_string) {
                g.output_file = new_save_dir.join(fname);
                g.resume_meta_file = resume_metadata_path(&g.output_file);
            }
        }
    }

    /// Records the hardlink archive target path on the task snapshot.
    pub fn set_hardlink_target(&self, id: &DownloadId, target: String) {
        if let Ok(task) = self.get_task(id)
            && let Ok(mut g) = task.write()
        {
            g.hardlink_target = Some(target);
        }
    }

    /// Records the active local stream URL on the task snapshot.
    pub fn set_stream_url(&self, id: &DownloadId, url: String) {
        if let Ok(task) = self.get_task(id)
            && let Ok(mut g) = task.write()
        {
            g.stream_url = Some(url);
        }
    }

    /// Returns snapshots for all HTTP and HLS tasks.
    #[must_use]
    pub fn list_snapshots(&self) -> Vec<DownloadTaskSnapshot> {
        let tasks: Vec<Arc<RwLock<HttpTaskState>>> = self
            .tasks
            .read()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default();

        let now_ms = unix_now_ms();
        let mut out = Vec::with_capacity(tasks.len());

        for task in tasks {
            if let Ok(mut g) = task.write() {
                let download_bps = g.download_bps;
                if g.speed_history.len() >= MAX_SPEED_SAMPLES {
                    g.speed_history.pop_front();
                }
                g.speed_history.push_back(SpeedSample {
                    timestamp_ms: now_ms,
                    download_bps,
                    upload_bps: 0,
                });

                let progress = if g.total_bytes > 0 {
                    (g.downloaded_bytes as f64 / g.total_bytes as f64).clamp(0.0, 1.0) as f32
                } else if g.state == DownloadState::Completed {
                    1.0
                } else {
                    0.0
                };

                let eta_secs = if g.state == DownloadState::Downloading
                    && g.download_bps > 0
                    && g.total_bytes > g.downloaded_bytes
                {
                    Some((g.total_bytes - g.downloaded_bytes) / g.download_bps)
                } else {
                    None
                };

                let is_video = is_video_filename(&g.name);
                let parsed_episode = if is_video {
                    parse_anime_title(&g.name).episode
                } else {
                    None
                };

                let file_entry = DownloadFileEntry {
                    index: 0,
                    relative_path: g.name.clone(),
                    size_bytes: g.total_bytes.max(g.downloaded_bytes),
                    downloaded_bytes: g.downloaded_bytes,
                    priority: FilePriority::Normal,
                    is_video,
                    parsed_episode,
                };

                out.push(DownloadTaskSnapshot {
                    id: g.id.clone(),
                    name: g.name.clone(),
                    backend: g.backend,
                    intent: g.intent,
                    state: g.state,
                    subject_id: g.subject_id,
                    episode_number: g.episode_number,
                    info_hash: None,
                    source_uri: g.source_uri.clone(),
                    save_dir: g.save_dir.to_string_lossy().into_owned(),
                    hardlink_target: g.hardlink_target.clone(),
                    total_bytes: g.total_bytes.max(g.downloaded_bytes),
                    downloaded_bytes: g.downloaded_bytes,
                    uploaded_bytes: 0,
                    download_bps: g.download_bps,
                    upload_bps: 0,
                    progress,
                    eta_secs,
                    ratio: 0.0,
                    connected_peers: u32::from(g.state == DownloadState::Downloading),
                    connected_seeds: 0,
                    total_pieces: g.piece_states.len() as u32,
                    piece_length: 0,
                    piece_states: g.piece_states.clone(),
                    files: vec![file_entry],
                    trackers: Vec::new(),
                    peers: Vec::new(),
                    speed_history: g.speed_history.iter().copied().collect(),
                    stream_url: g.stream_url.clone(),
                    error_message: g.error_message.clone(),
                    created_at_unix: g.created_at_unix,
                });
            }
        }

        out.sort_by_key(|s| s.created_at_unix);
        out
    }

    fn get_task(&self, id: &DownloadId) -> Result<Arc<RwLock<HttpTaskState>>, DownloadError> {
        self.tasks
            .read()
            .map_err(|_| DownloadError::Engine("http tasks lock poisoned".to_owned()))?
            .get(id)
            .cloned()
            .ok_or_else(|| DownloadError::NotFound(id.clone()))
    }

    fn spawn_worker(&self, task: Arc<RwLock<HttpTaskState>>) {
        let default_proxy = self.default_proxy_url.read().ok().and_then(|g| g.clone());
        let limiter = self.limiter.clone();

        tokio::task::spawn_blocking(move || {
            let (
                backend,
                url,
                output_file,
                resume_meta_file,
                connections,
                http_headers,
                task_proxy,
                pause_flag,
                cancel_flag,
            ) = {
                let Ok(mut g) = task.write() else {
                    return;
                };
                g.state = DownloadState::Downloading;
                g.error_message = None;
                (
                    g.backend,
                    g.source_uri.clone(),
                    g.output_file.clone(),
                    g.resume_meta_file.clone(),
                    g.connections,
                    g.http_headers.clone(),
                    g.proxy_url.clone(),
                    Arc::clone(&g.pause_flag),
                    Arc::clone(&g.cancel_flag),
                )
            };

            let effective_proxy = task_proxy.or(default_proxy);
            let agent = build_http_agent(effective_proxy.as_deref());

            let result = match backend {
                DownloadBackendKind::Hls => run_hls_download(
                    &agent,
                    &limiter,
                    &url,
                    &http_headers,
                    &output_file,
                    &resume_meta_file,
                    &task,
                    &pause_flag,
                    &cancel_flag,
                ),
                _ => run_http_download(
                    &agent,
                    &limiter,
                    &url,
                    &http_headers,
                    &output_file,
                    &resume_meta_file,
                    connections,
                    &task,
                    &pause_flag,
                    &cancel_flag,
                ),
            };

            if let Ok(mut g) = task.write() {
                g.download_bps = 0;
                match result {
                    Ok(()) => {
                        if cancel_flag.load(Ordering::SeqCst) || pause_flag.load(Ordering::SeqCst) {
                            g.state = DownloadState::Paused;
                        } else {
                            g.state = DownloadState::Completed;
                            if g.total_bytes == 0 {
                                g.total_bytes = g.downloaded_bytes;
                            }
                            g.piece_states.fill(PieceState::Downloaded);
                            let _ = fs::remove_file(&resume_meta_file);
                        }
                    }
                    Err(err) => {
                        if pause_flag.load(Ordering::SeqCst) || cancel_flag.load(Ordering::SeqCst) {
                            g.state = DownloadState::Paused;
                        } else {
                            g.state = DownloadState::Error;
                            g.error_message = Some(err.to_string());
                        }
                    }
                }
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn run_http_download(
    agent: &ureq::Agent,
    limiter: &SpeedLimiter,
    url: &str,
    http_headers: &[(String, String)],
    output_file: &Path,
    resume_meta_file: &Path,
    connections: usize,
    task: &Arc<RwLock<HttpTaskState>>,
    pause_flag: &Arc<AtomicBool>,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<(), DownloadError> {
    // 1. Probe remote length & Range support via HEAD (fallback to single stream if HEAD unsupported).
    let (total_bytes, accepts_ranges, etag) = probe_http_target(agent, url, http_headers);

    // 2. Load existing resume metadata if compatible, or plan fresh chunks.
    let mut resume =
        load_json_versioned::<HttpResumeMetadata>(resume_meta_file, RESUME_SCHEMA_VERSION)
            .ok()
            .flatten()
            .map(|env| env.payload)
            .filter(|meta| {
                meta.url == url
                    && meta.total_bytes == total_bytes
                    && (meta.etag.is_none() || meta.etag == etag)
                    && output_file.exists()
            })
            .unwrap_or_else(|| {
                let chunks = match (total_bytes, accepts_ranges) {
                    (Some(len), true) if len > 0 => plan_http_chunks(len, connections),
                    (Some(len), false) if len > 0 => vec![HttpRangeChunk {
                        index: 0,
                        start: 0,
                        end: len - 1,
                        downloaded: 0,
                    }],
                    _ => Vec::new(),
                };
                HttpResumeMetadata {
                    url: url.to_owned(),
                    target_path: output_file.to_path_buf(),
                    total_bytes,
                    accepts_ranges,
                    etag: etag.clone(),
                    chunks,
                    hls_completed_segments: 0,
                    hls_total_segments: 0,
                }
            });

    if let Some(total) = total_bytes {
        // Pre-allocate target file for ranged parallel writes.
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(output_file)?;
        if file.metadata()?.len() < total {
            file.set_len(total)?;
        }
    }

    // Update initial snapshot state.
    let initial_downloaded: u64 = resume.chunks.iter().map(|c| c.downloaded).sum();
    if let Ok(mut g) = task.write() {
        g.total_bytes = total_bytes.unwrap_or(0);
        g.downloaded_bytes = initial_downloaded;
        g.piece_states = resume
            .chunks
            .iter()
            .map(|c| {
                if c.is_complete() {
                    PieceState::Downloaded
                } else {
                    PieceState::Missing
                }
            })
            .collect();
    }

    // Single-stream fallback when Content-Length is unknown or server doesn't support ranges.
    if !resume.accepts_ranges || resume.chunks.len() <= 1 {
        let mut resp = apply_headers(agent.get(url), http_headers)
            .call()
            .map_err(|e| DownloadError::Engine(format!("HTTP GET failed: {e}")))?;
        let mut out = File::create(output_file)?;
        let mut reader = resp.body_mut().as_reader();
        let mut buf = vec![0u8; HTTP_READ_CHUNK_BYTES];
        let mut downloaded = 0u64;
        let mut window_bytes = 0u64;
        let mut window_start = Instant::now();

        loop {
            if pause_flag.load(Ordering::SeqCst) || cancel_flag.load(Ordering::SeqCst) {
                let _ = save_json_atomic(resume_meta_file, RESUME_SCHEMA_VERSION, &resume);
                return Ok(());
            }
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            limiter.acquire_download_blocking(n as u64);
            out.write_all(&buf[..n])?;
            downloaded += n as u64;
            window_bytes += n as u64;
            if let Some(first) = resume.chunks.first_mut() {
                first.downloaded = downloaded;
            }

            let elapsed = window_start.elapsed();
            if elapsed >= Duration::from_millis(200) {
                let bps = (window_bytes as f64 / elapsed.as_secs_f64()) as u64;
                if let Ok(mut g) = task.write() {
                    g.downloaded_bytes = downloaded;
                    g.download_bps = bps;
                }
                window_bytes = 0;
                window_start = Instant::now();
            }
        }
        out.sync_all()?;
        if let Ok(mut g) = task.write() {
            g.downloaded_bytes = downloaded;
            if g.total_bytes == 0 {
                g.total_bytes = downloaded;
            }
        }
        return Ok(());
    }

    // Multi-connection ranged parallel download using scoped worker threads.
    let shared_resume = Arc::new(RwLock::new(resume));
    let total_downloaded = Arc::new(AtomicU64::new(initial_downloaded));
    let bytes_in_window = Arc::new(AtomicU64::new(0));
    let first_error: Arc<RwLock<Option<DownloadError>>> = Arc::new(RwLock::new(None));

    let chunk_count = shared_resume.read().map(|r| r.chunks.len()).unwrap_or(0);

    std::thread::scope(|scope| {
        for chunk_idx in 0..chunk_count {
            let agent = agent.clone();
            let limiter = limiter.clone();
            let shared_resume = Arc::clone(&shared_resume);
            let total_downloaded = Arc::clone(&total_downloaded);
            let bytes_in_window = Arc::clone(&bytes_in_window);
            let first_error = Arc::clone(&first_error);
            let pause_flag = Arc::clone(pause_flag);
            let cancel_flag = Arc::clone(cancel_flag);
            let task = Arc::clone(task);
            let http_headers = http_headers.to_vec();
            let output_file = output_file.to_path_buf();
            let resume_meta_file = resume_meta_file.to_path_buf();

            scope.spawn(move || {
                let chunk = {
                    let Ok(g) = shared_resume.read() else {
                        return;
                    };
                    g.chunks[chunk_idx].clone()
                };
                if chunk.is_complete() {
                    return;
                }

                let start_offset = chunk.start + chunk.downloaded;
                let range_header = format!("bytes={start_offset}-{}", chunk.end);
                let mut resp = match apply_headers(agent.get(url), &http_headers)
                    .header("Range", &range_header)
                    .call()
                {
                    Ok(r) => r,
                    Err(e) => {
                        if let Ok(mut err_slot) = first_error.write()
                            && err_slot.is_none()
                        {
                            *err_slot = Some(DownloadError::Engine(format!(
                                "chunk {chunk_idx} HTTP Range GET failed: {e}"
                            )));
                        }
                        return;
                    }
                };

                let mut file = match OpenOptions::new().write(true).open(&output_file) {
                    Ok(f) => f,
                    Err(e) => {
                        if let Ok(mut err_slot) = first_error.write()
                            && err_slot.is_none()
                        {
                            *err_slot = Some(DownloadError::Io(e));
                        }
                        return;
                    }
                };
                if let Err(e) = file.seek(SeekFrom::Start(start_offset)) {
                    if let Ok(mut err_slot) = first_error.write()
                        && err_slot.is_none()
                    {
                        *err_slot = Some(DownloadError::Io(e));
                    }
                    return;
                }

                let mut reader = resp.body_mut().as_reader();
                let mut buf = vec![0u8; HTTP_READ_CHUNK_BYTES];
                let mut local_downloaded = chunk.downloaded;
                let expected_len = chunk.length();
                let mut last_tick = Instant::now();

                while local_downloaded < expected_len {
                    if pause_flag.load(Ordering::SeqCst) || cancel_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    let remaining = (expected_len - local_downloaded) as usize;
                    let to_read = remaining.min(buf.len());
                    let n = match reader.read(&mut buf[..to_read]) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(e) => {
                            if let Ok(mut err_slot) = first_error.write()
                                && err_slot.is_none()
                            {
                                *err_slot = Some(DownloadError::Io(e));
                            }
                            return;
                        }
                    };

                    limiter.acquire_download_blocking(n as u64);

                    if let Err(e) = file.write_all(&buf[..n]) {
                        if let Ok(mut err_slot) = first_error.write()
                            && err_slot.is_none()
                        {
                            *err_slot = Some(DownloadError::Io(e));
                        }
                        return;
                    }

                    local_downloaded += n as u64;
                    let agg = total_downloaded.fetch_add(n as u64, Ordering::Relaxed) + n as u64;
                    bytes_in_window.fetch_add(n as u64, Ordering::Relaxed);

                    if let Ok(mut rg) = shared_resume.write() {
                        rg.chunks[chunk_idx].downloaded = local_downloaded;
                    }

                    let elapsed = last_tick.elapsed();
                    if elapsed >= Duration::from_millis(200) {
                        let wb = bytes_in_window.swap(0, Ordering::Relaxed);
                        let bps = (wb as f64 / elapsed.as_secs_f64()) as u64;
                        if let Ok(mut tg) = task.write() {
                            tg.downloaded_bytes = agg;
                            tg.download_bps = bps;
                            if let Some(ps) = tg.piece_states.get_mut(chunk_idx) {
                                *ps = if local_downloaded >= expected_len {
                                    PieceState::Downloaded
                                } else {
                                    PieceState::Requested
                                };
                            }
                        }
                        last_tick = Instant::now();
                    }
                }

                let _ = file.flush();
                if let Ok(rg) = shared_resume.read() {
                    let _ = save_json_atomic(&resume_meta_file, RESUME_SCHEMA_VERSION, &*rg);
                }
                if let Ok(mut tg) = task.write() {
                    tg.downloaded_bytes = total_downloaded.load(Ordering::Relaxed);
                    if let Some(ps) = tg.piece_states.get_mut(chunk_idx)
                        && local_downloaded >= expected_len
                    {
                        *ps = PieceState::Downloaded;
                    }
                }
            });
        }
    });

    if let Ok(mut err_slot) = first_error.write()
        && let Some(err) = err_slot.take()
    {
        return Err(err);
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_hls_download(
    agent: &ureq::Agent,
    limiter: &SpeedLimiter,
    url: &str,
    http_headers: &[(String, String)],
    output_file: &Path,
    resume_meta_file: &Path,
    task: &Arc<RwLock<HttpTaskState>>,
    pause_flag: &Arc<AtomicBool>,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<(), DownloadError> {
    let base_url = Url::parse(url)
        .map_err(|e| DownloadError::InvalidUri(format!("invalid HLS playlist URL: {e}")))?;

    let playlist_body = apply_headers(agent.get(url), http_headers)
        .call()
        .map_err(|e| DownloadError::Engine(format!("HLS playlist GET failed: {e}")))?
        .body_mut()
        .read_to_string()
        .map_err(|e| DownloadError::Engine(format!("HLS playlist read failed: {e}")))?;

    let parsed = parse_m3u8(&playlist_body, &base_url)?;
    let (init_map_url, segments) = match parsed {
        M3u8Playlist::Master { variants } => {
            let best = variants
                .into_iter()
                .max_by_key(|v| v.bandwidth)
                .ok_or_else(|| {
                    DownloadError::Engine("HLS master playlist contains no variants".to_owned())
                })?;
            let variant_url = Url::parse(&best.url)
                .map_err(|e| DownloadError::InvalidUri(format!("invalid variant URL: {e}")))?;
            let media_body = apply_headers(agent.get(&best.url), http_headers)
                .call()
                .map_err(|e| DownloadError::Engine(format!("HLS variant GET failed: {e}")))?
                .body_mut()
                .read_to_string()
                .map_err(|e| DownloadError::Engine(format!("HLS variant read failed: {e}")))?;
            match parse_m3u8(&media_body, &variant_url)? {
                M3u8Playlist::Media {
                    init_map_url,
                    segments,
                    ..
                } => (init_map_url, segments),
                M3u8Playlist::Master { .. } => {
                    return Err(DownloadError::Engine(
                        "nested HLS master playlists are unsupported".to_owned(),
                    ));
                }
            }
        }
        M3u8Playlist::Media {
            init_map_url,
            segments,
            ..
        } => (init_map_url, segments),
    };

    if segments.is_empty() {
        return Err(DownloadError::Engine(
            "HLS media playlist contains zero segments".to_owned(),
        ));
    }

    let mut resume =
        load_json_versioned::<HttpResumeMetadata>(resume_meta_file, RESUME_SCHEMA_VERSION)
            .ok()
            .flatten()
            .map(|env| env.payload)
            .filter(|m| {
                m.url == url && m.hls_total_segments == segments.len() && output_file.exists()
            })
            .unwrap_or_else(|| HttpResumeMetadata {
                url: url.to_owned(),
                target_path: output_file.to_path_buf(),
                total_bytes: None,
                accepts_ranges: false,
                etag: None,
                chunks: Vec::new(),
                hls_completed_segments: 0,
                hls_total_segments: segments.len(),
            });

    let mut out = if resume.hls_completed_segments > 0 && output_file.exists() {
        OpenOptions::new().append(true).open(output_file)?
    } else {
        File::create(output_file)?
    };

    let mut downloaded = out.metadata().map(|m| m.len()).unwrap_or(0);

    if let Ok(mut g) = task.write() {
        g.downloaded_bytes = downloaded;
        g.piece_states = (0..segments.len())
            .map(|i| {
                if i < resume.hls_completed_segments {
                    PieceState::Downloaded
                } else {
                    PieceState::Missing
                }
            })
            .collect();
    }

    // Download fMP4 initialization segment (#EXT-X-MAP) if starting fresh.
    if resume.hls_completed_segments == 0
        && let Some(map_url) = init_map_url
    {
        let mut resp = apply_headers(agent.get(&map_url), http_headers)
            .call()
            .map_err(|e| DownloadError::Engine(format!("HLS init map GET failed: {e}")))?;
        let mut reader = resp.body_mut().as_reader();
        let mut buf = vec![0u8; HTTP_READ_CHUNK_BYTES];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            limiter.acquire_download_blocking(n as u64);
            out.write_all(&buf[..n])?;
            downloaded += n as u64;
        }
    }

    for seg in segments.iter().skip(resume.hls_completed_segments) {
        if pause_flag.load(Ordering::SeqCst) || cancel_flag.load(Ordering::SeqCst) {
            let _ = out.flush();
            let _ = save_json_atomic(resume_meta_file, RESUME_SCHEMA_VERSION, &resume);
            return Ok(());
        }

        if let Ok(mut g) = task.write()
            && let Some(ps) = g.piece_states.get_mut(seg.index)
        {
            *ps = PieceState::Requested;
        }

        let seg_start = Instant::now();
        let mut seg_bytes = 0u64;

        let mut req = apply_headers(agent.get(&seg.url), http_headers);
        if let Some((start, end)) = seg.byte_range {
            req = req.header("Range", &format!("bytes={start}-{end}"));
        }
        let mut resp = req
            .call()
            .map_err(|e| DownloadError::Engine(format!("HLS segment {} failed: {e}", seg.index)))?;
        let mut reader = resp.body_mut().as_reader();
        let mut buf = vec![0u8; HTTP_READ_CHUNK_BYTES];

        loop {
            if pause_flag.load(Ordering::SeqCst) || cancel_flag.load(Ordering::SeqCst) {
                let _ = out.flush();
                let _ = save_json_atomic(resume_meta_file, RESUME_SCHEMA_VERSION, &resume);
                return Ok(());
            }
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            limiter.acquire_download_blocking(n as u64);
            out.write_all(&buf[..n])?;
            seg_bytes += n as u64;
            downloaded += n as u64;
        }

        resume.hls_completed_segments = seg.index + 1;
        let _ = save_json_atomic(resume_meta_file, RESUME_SCHEMA_VERSION, &resume);

        let elapsed = seg_start.elapsed().as_secs_f64().max(0.001);
        let bps = (seg_bytes as f64 / elapsed) as u64;
        let estimated_total = if resume.hls_completed_segments > 0 {
            (downloaded / resume.hls_completed_segments as u64) * segments.len() as u64
        } else {
            downloaded
        };

        if let Ok(mut g) = task.write() {
            g.downloaded_bytes = downloaded;
            g.total_bytes = estimated_total.max(downloaded);
            g.download_bps = bps;
            if let Some(ps) = g.piece_states.get_mut(seg.index) {
                *ps = PieceState::Downloaded;
            }
        }
    }

    out.sync_all()?;
    if let Ok(mut g) = task.write() {
        g.downloaded_bytes = downloaded;
        g.total_bytes = downloaded;
    }
    Ok(())
}

fn probe_http_target(
    agent: &ureq::Agent,
    url: &str,
    http_headers: &[(String, String)],
) -> (Option<u64>, bool, Option<String>) {
    let Ok(resp) = apply_headers(agent.head(url), http_headers).call() else {
        return (None, false, None);
    };
    let headers = resp.headers();
    let content_len = headers
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());
    let accepts_ranges = headers
        .get("accept-ranges")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("bytes"))
        .unwrap_or(false);
    let etag = headers
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    (content_len, accepts_ranges, etag)
}

fn is_hls_url(url: &Url) -> bool {
    let path_lower = url.path().to_ascii_lowercase();
    path_lower.ends_with(".m3u8") || path_lower.ends_with(".m3u")
}

fn infer_filename(url: &Url, is_hls: bool, task_id: &DownloadId) -> String {
    let raw = url
        .path_segments()
        .and_then(|mut s| s.next_back())
        .filter(|seg| !seg.is_empty())
        .unwrap_or(task_id.as_str());
    let sanitized = anineko_core::naming::sanitize_windows_filename(raw);
    if is_hls {
        let stem = sanitized
            .strip_suffix(".m3u8")
            .or_else(|| sanitized.strip_suffix(".m3u"))
            .unwrap_or(&sanitized);
        format!("{stem}.ts")
    } else {
        sanitized
    }
}

fn resume_metadata_path(output_file: &Path) -> PathBuf {
    let name = output_file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "download".to_owned());
    output_file.with_file_name(format!("{name}.anineko.part.json"))
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    #[test]
    fn parses_master_and_media_m3u8_playlists() {
        let master = "\
#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=1200000,RESOLUTION=1280x720,CODECS=\"avc1.4d401f\"
720p/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=4500000,RESOLUTION=1920x1080,CODECS=\"avc1.640028,mp4a.40.2\"
1080p/index.m3u8
";
        let base = Url::parse("https://cdn.example.com/anime/ep01/master.m3u8").expect("base url");
        let parsed = parse_m3u8(master, &base).expect("parse master");
        let best = parsed.best_variant().expect("best variant");
        assert_eq!(best.bandwidth, 4_500_000);
        assert_eq!(best.resolution.as_deref(), Some("1920x1080"));
        assert_eq!(
            best.url,
            "https://cdn.example.com/anime/ep01/1080p/index.m3u8"
        );

        let media = "\
#EXTM3U
#EXT-X-TARGETDURATION:6
#EXT-X-MAP:URI=\"init.mp4\"
#EXTINF:5.5,
seg_000.ts
#EXTINF:6.0,
#EXT-X-BYTERANGE:1024@512
seg_001.ts
#EXT-X-ENDLIST
";
        let media_base =
            Url::parse("https://cdn.example.com/anime/ep01/1080p/index.m3u8").expect("media base");
        match parse_m3u8(media, &media_base).expect("parse media") {
            M3u8Playlist::Media {
                target_duration_secs,
                init_map_url,
                segments,
                is_endlist,
            } => {
                assert_eq!(target_duration_secs, Some(6.0));
                assert_eq!(
                    init_map_url.as_deref(),
                    Some("https://cdn.example.com/anime/ep01/1080p/init.mp4")
                );
                assert!(is_endlist);
                assert_eq!(segments.len(), 2);
                assert_eq!(
                    segments[0].url,
                    "https://cdn.example.com/anime/ep01/1080p/seg_000.ts"
                );
                assert_eq!(segments[1].byte_range, Some((512, 1535)));
            }
            M3u8Playlist::Master { .. } => panic!("expected Media playlist"),
        }
    }

    #[tokio::test]
    async fn downloads_ranged_http_and_hls_playlist_from_local_server() {
        let payload: Arc<Vec<u8>> = Arc::new((0..300 * 1024).map(|i| (i % 253) as u8).collect());
        let seg0: Arc<Vec<u8>> = Arc::new(b"TS_SEGMENT_ZERO_".repeat(256));
        let seg1: Arc<Vec<u8>> = Arc::new(b"TS_SEGMENT_ONE__".repeat(256));

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");

        let p_srv = Arc::clone(&payload);
        let s0_srv = Arc::clone(&seg0);
        let s1_srv = Arc::clone(&seg1);

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let p = Arc::clone(&p_srv);
                let s0 = Arc::clone(&s0_srv);
                let s1 = Arc::clone(&s1_srv);
                tokio::spawn(async move {
                    let (r, mut w) = stream.split();
                    let mut br = BufReader::new(r);
                    let mut req_line = String::new();
                    if br.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("/");
                    let mut range_hdr = None;
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if br.read_line(&mut line).await.unwrap_or(0) == 0
                            || line == "\r\n"
                            || line == "\n"
                        {
                            break;
                        }
                        if let Some((k, v)) = line.split_once(':')
                            && k.trim().eq_ignore_ascii_case("range")
                        {
                            range_hdr = Some(v.trim().to_owned());
                        }
                    }

                    match path {
                        "/episode01.mkv" => {
                            let total = p.len();
                            if method == "HEAD" {
                                let hdr = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"
                                );
                                let _ = w.write_all(hdr.as_bytes()).await;
                                return;
                            }
                            if let Some(rh) = range_hdr
                                && let Ok(Some(brange)) =
                                    crate::stream_bridge::parse_byte_range(&rh, total as u64)
                            {
                                let slice = &p[brange.start as usize..=brange.end as usize];
                                let hdr = format!(
                                    "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {}-{}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    brange.start,
                                    brange.end,
                                    slice.len()
                                );
                                let _ = w.write_all(hdr.as_bytes()).await;
                                let _ = w.write_all(slice).await;
                                return;
                            }
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"
                            );
                            let _ = w.write_all(hdr.as_bytes()).await;
                            let _ = w.write_all(&p).await;
                        }
                        "/stream.m3u8" => {
                            let body = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nseg0.ts\n#EXTINF:4.0,\nseg1.ts\n#EXT-X-ENDLIST\n";
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = w.write_all(hdr.as_bytes()).await;
                            let _ = w.write_all(body.as_bytes()).await;
                        }
                        "/seg0.ts" => {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                s0.len()
                            );
                            let _ = w.write_all(hdr.as_bytes()).await;
                            let _ = w.write_all(&s0).await;
                        }
                        "/seg1.ts" => {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                s1.len()
                            );
                            let _ = w.write_all(hdr.as_bytes()).await;
                            let _ = w.write_all(&s1).await;
                        }
                        _ => {
                            let _ = w
                                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                .await;
                        }
                    }
                });
            }
        });

        let temp_dir = std::env::temp_dir().join(format!(
            "anineko-http-hls-test-{}-{}",
            std::process::id(),
            unix_now_ms()
        ));

        let downloader = HttpHlsDownloader::new(SpeedLimiter::default());
        let http_id = downloader
            .enqueue(
                AddDownloadRequest {
                    uri: format!("http://{addr}/episode01.mkv"),
                    save_dir: temp_dir.clone(),
                    intent: StorageIntent::PermanentLibrary,
                    subject_id: Some(400_602),
                    episode_number: Some(1.0),
                    start_paused: false,
                    ..AddDownloadRequest::default()
                },
                Some(4),
                None,
            )
            .expect("enqueue http");

        let hls_id = downloader
            .enqueue(
                AddDownloadRequest {
                    uri: format!("http://{addr}/stream.m3u8"),
                    save_dir: temp_dir.clone(),
                    intent: StorageIntent::StreamCache,
                    subject_id: Some(400_602),
                    episode_number: Some(2.0),
                    start_paused: false,
                    ..AddDownloadRequest::default()
                },
                None,
                None,
            )
            .expect("enqueue hls");

        // Wait up to 5 seconds for both downloads to finish.
        for _ in 0..100 {
            let snaps = downloader.list_snapshots();
            let done_http = snaps
                .iter()
                .any(|s| s.id == http_id && s.state == DownloadState::Completed);
            let done_hls = snaps
                .iter()
                .any(|s| s.id == hls_id && s.state == DownloadState::Completed);
            if done_http && done_hls {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let (http_path, _) = downloader.output_file_info(&http_id).expect("http path");
        assert_eq!(fs::read(&http_path).expect("read http file"), *payload);

        let (hls_path, _) = downloader.output_file_info(&hls_id).expect("hls path");
        let mut expected_hls = (*seg0).clone();
        expected_hls.extend_from_slice(&seg1);
        assert_eq!(fs::read(&hls_path).expect("read hls file"), expected_hls);

        server.abort();
        let _ = fs::remove_dir_all(&temp_dir);
    }
}
