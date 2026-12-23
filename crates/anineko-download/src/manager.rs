//! Unified thread-safe `DownloadManager` actor, `DownloadHandle`, live snapshots
//! (with 60-sample global speed history), and versioned atomic persistence.

use crate::http_hls::HttpHlsDownloader;
use crate::organizer::{
    ArchiveOutcome, EvictionReport, StorageDomainConfig, available_disk_space_bytes,
    dir_size_bytes, evict_stream_cache_lru, hardlink_to_library, promote_to_permanent,
};
use crate::speed::{
    EffectiveRateLimit, SpeedLimitPreset, SpeedLimiter, current_day_and_hour, evaluate_speed_mode,
};
use crate::stream_bridge::LocalStreamBridge;
use crate::torrent::{LibrqbitEngine, LibrqbitEngineConfig, is_video_filename};
use crate::{AddDownloadRequest, DownloadError, TorrentEngine};
use anineko_core::parser::parse_anime_title;
use anineko_core::storage::{AppPaths, load_json_versioned, save_json_atomic};
use anineko_core::{
    DownloadBackendKind, DownloadId, DownloadSettings, DownloadState, DownloadTaskSnapshot,
    FilePriority, SpeedLimitMode, SpeedLimitSchedule, SpeedSample, StorageIntent,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot, watch};

/// Schema version for `downloads.json` persisted via `anineko_core::storage`.
pub const DOWNLOADS_STATE_SCHEMA_VERSION: u32 = 1;

const MAX_GLOBAL_SPEED_SAMPLES: usize = 60;
const COMMAND_CHANNEL_CAPACITY: usize = 128;

/// Persisted download task record saved atomically to `downloads.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistedTaskRecord {
    pub id: DownloadId,
    pub backend: DownloadBackendKind,
    pub uri: String,
    pub save_dir: PathBuf,
    pub intent: StorageIntent,
    pub subject_id: Option<u64>,
    pub episode_number: Option<f32>,
    pub hardlink_target: Option<String>,
    pub paused: bool,
    pub only_files: Option<Vec<usize>>,
}

/// Top-level versioned state payload persisted to `downloads.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PersistedDownloadState {
    pub tasks: Vec<PersistedTaskRecord>,
    pub speed_limit_mode: SpeedLimitMode,
    pub manual_max_download_kib_s: u32,
    pub manual_max_upload_kib_s: u32,
    pub schedule: SpeedLimitSchedule,
}

/// Configuration for bootstrapping [`DownloadManager`].
#[derive(Debug, Clone)]
pub struct DownloadManagerConfig {
    pub paths: AppPaths,
    pub settings: DownloadSettings,
    /// Snapshot refresh interval pushed to UI subscribers (defaults to 250ms).
    pub snapshot_interval: Duration,
    /// Whether to initialize the embedded `librqbit` BitTorrent session.
    pub enable_torrent_engine: bool,
    /// Whether to bind the local HTTP Range sequential streaming bridge (`127.0.0.1:0`).
    pub enable_stream_bridge: bool,
    /// Optional explicit override for `LibrqbitEngineConfig`.
    pub torrent_engine_config: Option<LibrqbitEngineConfig>,
    /// Optional HTTP/HTTPS/SOCKS proxy URL applied to `HttpHlsDownloader`.
    pub http_proxy_url: Option<String>,
    /// Optional SOCKS5 proxy URL (`socks5://...`) passed to `librqbit` when enabled.
    pub socks5_proxy_url: Option<String>,
}

impl DownloadManagerConfig {
    /// Builds a standard production configuration from `AppPaths` and `DownloadSettings`.
    #[must_use]
    pub fn from_app_paths(paths: AppPaths, settings: DownloadSettings) -> Self {
        Self {
            paths,
            settings,
            snapshot_interval: Duration::from_millis(250),
            enable_torrent_engine: true,
            enable_stream_bridge: true,
            torrent_engine_config: None,
            http_proxy_url: None,
            socks5_proxy_url: None,
        }
    }

    #[must_use]
    pub fn storage_domains(&self) -> StorageDomainConfig {
        let raw_cache = self.settings.stream_cache_dir.trim();
        let stream_cache_dir = if raw_cache.is_empty() || raw_cache.contains('%') {
            self.paths.stream_cache_dir()
        } else {
            PathBuf::from(raw_cache)
        };
        let raw_perm = self.settings.permanent_library_dir.trim();
        let permanent_library_dir = if raw_perm.is_empty() || raw_perm.contains('%') {
            self.paths.default_permanent_library_dir()
        } else {
            PathBuf::from(raw_perm)
        };
        let quota_gib = u64::from(self.settings.stream_cache_quota_gib.max(1));
        StorageDomainConfig {
            stream_cache_dir,
            permanent_library_dir,
            stream_cache_quota_bytes: quota_gib * 1024 * 1024 * 1024,
        }
    }
}

/// Live UI-ready aggregate snapshot published by [`DownloadManager`] on a throttled cadence.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DownloadManagerSnapshot {
    /// Monotonic revision incremented only when download manager state actually changes.
    #[serde(default)]
    pub revision: u64,
    pub tasks: Vec<DownloadTaskSnapshot>,
    pub global_download_bps: u64,
    pub global_upload_bps: u64,
    /// Rolling window of up to 60 bandwidth samples for the real-time chart.
    pub speed_history: Vec<SpeedSample>,
    pub dht_nodes: u32,
    pub speed_limit_mode: SpeedLimitMode,
    pub effective_download_limit_bps: Option<u64>,
    pub effective_upload_limit_bps: Option<u64>,
    pub stream_cache_used_bytes: u64,
    pub stream_cache_quota_bytes: u64,
    #[serde(default)]
    pub permanent_library_used_bytes: u64,
    #[serde(default)]
    pub free_disk_bytes: u64,
    pub stream_bridge_base_url: Option<String>,
}

/// Commands accepted by the [`DownloadManager`] actor loop.
pub enum DownloadCommand {
    AddMagnet {
        request: AddDownloadRequest,
        only_files: Option<Vec<usize>>,
        reply: oneshot::Sender<Result<DownloadId, DownloadError>>,
    },
    AddTorrentBytes {
        bytes: Vec<u8>,
        request: AddDownloadRequest,
        only_files: Option<Vec<usize>>,
        reply: oneshot::Sender<Result<DownloadId, DownloadError>>,
    },
    AddHttp {
        request: AddDownloadRequest,
        connections: Option<usize>,
        reply: oneshot::Sender<Result<DownloadId, DownloadError>>,
    },
    Pause {
        id: DownloadId,
        reply: oneshot::Sender<Result<(), DownloadError>>,
    },
    Resume {
        id: DownloadId,
        reply: oneshot::Sender<Result<(), DownloadError>>,
    },
    PauseAll {
        reply: oneshot::Sender<Result<(), DownloadError>>,
    },
    ResumeAll {
        reply: oneshot::Sender<Result<(), DownloadError>>,
    },
    SetFilePriority {
        id: DownloadId,
        file_index: usize,
        priority: FilePriority,
        reply: oneshot::Sender<Result<(), DownloadError>>,
    },
    SetSpeedMode {
        mode: SpeedLimitMode,
        manual_dl_kib_s: Option<u32>,
        manual_ul_kib_s: Option<u32>,
        schedule: Option<SpeedLimitSchedule>,
        reply: oneshot::Sender<Result<EffectiveRateLimit, DownloadError>>,
    },
    PromoteToPermanent {
        id: DownloadId,
        reply: oneshot::Sender<Result<PathBuf, DownloadError>>,
    },
    HardlinkToLibrary {
        id: DownloadId,
        file_index: usize,
        title: String,
        season: u32,
        episode: f32,
        group: Option<String>,
        reply: oneshot::Sender<Result<ArchiveOutcome, DownloadError>>,
    },
    StartStreaming {
        id: DownloadId,
        file_index: usize,
        reply: oneshot::Sender<Result<String, DownloadError>>,
    },
    StopStreaming {
        id: DownloadId,
        reply: oneshot::Sender<Result<(), DownloadError>>,
    },
    EvictStreamCache {
        reply: oneshot::Sender<Result<EvictionReport, DownloadError>>,
    },
    ClearStreamCache {
        reply: oneshot::Sender<Result<EvictionReport, DownloadError>>,
    },
    Remove {
        id: DownloadId,
        delete_files: bool,
        reply: oneshot::Sender<Result<(), DownloadError>>,
    },
    UpdateStorageDomains {
        stream_cache_dir: Option<PathBuf>,
        permanent_library_dir: Option<PathBuf>,
        stream_cache_quota_bytes: Option<u64>,
        reply: oneshot::Sender<Result<(), DownloadError>>,
    },
    UpdateProxy {
        http_proxy: Option<String>,
        socks5_proxy: Option<String>,
        reply: oneshot::Sender<Result<(), DownloadError>>,
    },
    SetRuntimeOptions {
        sequential_download: Option<bool>,
        auto_hardlink_on_complete: Option<bool>,
        enable_dht: Option<bool>,
        max_active_downloads: Option<u32>,
        reply: oneshot::Sender<Result<(), DownloadError>>,
    },
    FlushPersistence {
        reply: oneshot::Sender<Result<(), DownloadError>>,
    },
    Shutdown,
}

/// Cloneable, thread-safe handle to the background [`DownloadManager`] actor.
///
/// Designed for ergonomic integration with `anineko-app` and `anineko-desktop`.
#[derive(Clone)]
pub struct DownloadHandle {
    cmd_tx: mpsc::Sender<DownloadCommand>,
    snapshot_rx: watch::Receiver<DownloadManagerSnapshot>,
    snapshot_revision: Arc<AtomicU64>,
}

impl DownloadHandle {
    /// Lock-free `O(1)` read of the latest published snapshot revision.
    ///
    /// Stays constant while the manager is idle and increments monotonically whenever
    /// download state changes.
    #[must_use]
    pub fn snapshot_revision(&self) -> u64 {
        self.snapshot_revision.load(Ordering::Acquire)
    }

    /// Fast-path non-blocking snapshot poll: returns `None` in `O(1)` without cloning
    /// `tasks` or `piece_states` when `snapshot_revision() == *last_revision`.
    ///
    /// When a newer revision has been published, updates `*last_revision` and returns
    /// the cloned [`DownloadManagerSnapshot`].
    pub fn latest_snapshot_if_newer(
        &self,
        last_revision: &mut u64,
    ) -> Option<DownloadManagerSnapshot> {
        let current = self.snapshot_revision.load(Ordering::Acquire);
        if current == *last_revision {
            return None;
        }
        let snap = self.snapshot_rx.borrow().clone();
        *last_revision = snap.revision;
        Some(snap)
    }

    /// Non-blocking read of the latest throttled [`DownloadManagerSnapshot`].
    #[must_use]
    pub fn latest_snapshot(&self) -> DownloadManagerSnapshot {
        self.snapshot_rx.borrow().clone()
    }

    /// Returns a cloned watch receiver for reactive UI updates.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<DownloadManagerSnapshot> {
        self.snapshot_rx.clone()
    }

    /// Adds a magnet URI, `.torrent` URL, or local `.torrent` path to the pure-Rust `librqbit` engine.
    pub async fn add_magnet(
        &self,
        request: AddDownloadRequest,
        only_files: Option<Vec<usize>>,
    ) -> Result<DownloadId, DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::AddMagnet {
            request,
            only_files,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Adds raw `.torrent` bencoded bytes to `librqbit`.
    pub async fn add_torrent_bytes(
        &self,
        bytes: Vec<u8>,
        request: AddDownloadRequest,
        only_files: Option<Vec<usize>>,
    ) -> Result<DownloadId, DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::AddTorrentBytes {
            bytes,
            request,
            only_files,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Adds an HTTP/HTTPS multi-connection download or HLS `.m3u8` stream task.
    pub async fn add_http(
        &self,
        request: AddDownloadRequest,
        connections: Option<usize>,
    ) -> Result<DownloadId, DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::AddHttp {
            request,
            connections,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    pub async fn pause(&self, id: DownloadId) -> Result<(), DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::Pause { id, reply }).await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    pub async fn resume(&self, id: DownloadId) -> Result<(), DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::Resume { id, reply }).await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    pub async fn pause_all(&self) -> Result<(), DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::PauseAll { reply }).await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    pub async fn resume_all(&self) -> Result<(), DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::ResumeAll { reply }).await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    pub async fn set_file_priority(
        &self,
        id: DownloadId,
        file_index: usize,
        priority: FilePriority,
    ) -> Result<(), DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::SetFilePriority {
            id,
            file_index,
            priority,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    pub async fn set_speed_mode(
        &self,
        mode: SpeedLimitMode,
        manual_dl_kib_s: Option<u32>,
        manual_ul_kib_s: Option<u32>,
        schedule: Option<SpeedLimitSchedule>,
    ) -> Result<EffectiveRateLimit, DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::SetSpeedMode {
            mode,
            manual_dl_kib_s,
            manual_ul_kib_s,
            schedule,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Convenience helper accepting a high-level [`SpeedLimitPreset`].
    pub async fn set_speed_preset(
        &self,
        preset: SpeedLimitPreset,
    ) -> Result<EffectiveRateLimit, DownloadError> {
        let (mode, dl, ul, sched) = preset.to_settings_fields();
        self.set_speed_mode(mode, Some(dl), Some(ul), sched).await
    }

    /// Promotes a `StreamCache` task into `PermanentLibrary`, moving its data safely.
    pub async fn promote_to_permanent(&self, id: DownloadId) -> Result<PathBuf, DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::PromoteToPermanent { id, reply })
            .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Hardlinks a downloaded file into the canonical Jellyfin library directory.
    pub async fn hardlink_to_library(
        &self,
        id: DownloadId,
        file_index: usize,
        title: String,
        season: u32,
        episode: f32,
        group: Option<String>,
    ) -> Result<ArchiveOutcome, DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::HardlinkToLibrary {
            id,
            file_index,
            title,
            season,
            episode,
            group,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Exposes a task file on the local HTTP Byte-Range streaming bridge and returns its URL.
    pub async fn start_streaming(
        &self,
        id: DownloadId,
        file_index: usize,
    ) -> Result<String, DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::StartStreaming {
            id,
            file_index,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Unregisters a task from active streaming and releases its LRU cache pin.
    pub async fn stop_streaming(&self, id: DownloadId) -> Result<(), DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::StopStreaming { id, reply })
            .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Runs LRU eviction on the stream cache directory while strictly protecting permanent
    /// library files and active streaming tasks.
    pub async fn evict_stream_cache(&self) -> Result<EvictionReport, DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::EvictStreamCache { reply })
            .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Evicts all unprotected entries inside the stream cache directory (used by manual clear).
    pub async fn clear_stream_cache(&self) -> Result<EvictionReport, DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::ClearStreamCache { reply })
            .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    pub async fn remove(&self, id: DownloadId, delete_files: bool) -> Result<(), DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::Remove {
            id,
            delete_files,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Updates runtime storage domain roots and/or stream cache quota without restarting.
    pub async fn update_storage_domains(
        &self,
        stream_cache_dir: Option<PathBuf>,
        permanent_library_dir: Option<PathBuf>,
        stream_cache_quota_bytes: Option<u64>,
    ) -> Result<(), DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::UpdateStorageDomains {
            stream_cache_dir,
            permanent_library_dir,
            stream_cache_quota_bytes,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Updates runtime HTTP/SOCKS5 proxy settings (`http_hls` updates immediately).
    pub async fn update_proxy(
        &self,
        http_proxy: Option<String>,
        socks5_proxy: Option<String>,
    ) -> Result<(), DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::UpdateProxy {
            http_proxy,
            socks5_proxy,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Updates runtime download behavior (auto-hardlink, sequential mode, DHT preference and how
    /// many downloads may run at once, `0` = no limit).
    pub async fn set_runtime_options(
        &self,
        sequential_download: Option<bool>,
        auto_hardlink_on_complete: Option<bool>,
        enable_dht: Option<bool>,
        max_active_downloads: Option<u32>,
    ) -> Result<(), DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::SetRuntimeOptions {
            sequential_download,
            auto_hardlink_on_complete,
            enable_dht,
            max_active_downloads,
            reply,
        })
        .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Forces an immediate atomic write of `downloads.json`.
    pub async fn flush_persistence(&self) -> Result<(), DownloadError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(DownloadCommand::FlushPersistence { reply })
            .await?;
        rx.await
            .map_err(|_| DownloadError::Engine("download manager dropped reply".to_owned()))?
    }

    /// Gracefully stops the background manager, stream bridge, and `librqbit` session.
    pub async fn shutdown(&self) {
        let _ = self.cmd_tx.send(DownloadCommand::Shutdown).await;
    }

    async fn send_cmd(&self, cmd: DownloadCommand) -> Result<(), DownloadError> {
        self.cmd_tx
            .send(cmd)
            .await
            .map_err(|_| DownloadError::Engine("download manager has shut down".to_owned()))
    }
}

/// Unified pure-Rust download manager coordinating `LibrqbitEngine`, `HttpHlsDownloader`,
/// `LocalStreamBridge`, dual-domain storage, global speed limits, and atomic persistence.
pub struct DownloadManager;

impl DownloadManager {
    /// Starts the background download manager on the active Tokio runtime and returns a
    /// thread-safe [`DownloadHandle`].
    pub async fn start(config: DownloadManagerConfig) -> Result<DownloadHandle, DownloadError> {
        config
            .paths
            .ensure_dirs()
            .map_err(|e| DownloadError::Engine(format!("failed to prepare app dirs: {e}")))?;

        let domains = config.storage_domains();
        std::fs::create_dir_all(&domains.stream_cache_dir)?;
        std::fs::create_dir_all(&domains.permanent_library_dir)?;

        let state_file = config.paths.downloads_state_file();
        let persisted = match load_json_versioned::<PersistedDownloadState>(
            &state_file,
            DOWNLOADS_STATE_SCHEMA_VERSION,
        ) {
            Ok(Some(env)) => env.payload,
            Ok(None) => PersistedDownloadState {
                tasks: Vec::new(),
                speed_limit_mode: config.settings.speed_limit_mode,
                manual_max_download_kib_s: config.settings.manual_max_download_kib_s,
                manual_max_upload_kib_s: config.settings.manual_max_upload_kib_s,
                schedule: config.settings.schedule.clone(),
            },
            Err(_) => {
                // Corrupt file has already been quarantined by `anineko_core::storage`; start fresh.
                PersistedDownloadState {
                    tasks: Vec::new(),
                    speed_limit_mode: config.settings.speed_limit_mode,
                    manual_max_download_kib_s: config.settings.manual_max_download_kib_s,
                    manual_max_upload_kib_s: config.settings.manual_max_upload_kib_s,
                    schedule: config.settings.schedule.clone(),
                }
            }
        };

        let (day, hour) = current_day_and_hour();
        let initial_limits = evaluate_speed_mode(
            persisted.speed_limit_mode,
            persisted.manual_max_download_kib_s,
            persisted.manual_max_upload_kib_s,
            &persisted.schedule,
            day,
            hour,
        );

        let speed_limiter = SpeedLimiter::new(initial_limits);
        let http_hls = Arc::new(HttpHlsDownloader::new_with_proxy(
            speed_limiter.clone(),
            config.http_proxy_url.clone(),
        ));

        let torrent_engine = if config.enable_torrent_engine {
            let mut bt_cfg = config
                .torrent_engine_config
                .unwrap_or_else(|| LibrqbitEngineConfig {
                    default_output_dir: domains.permanent_library_dir.clone(),
                    enable_dht: config.settings.enable_dht,
                    enable_upnp: config.settings.enable_upnp,
                    persistence_dir: Some(config.paths.data_dir.join("rqbit_session")),
                    initial_limits,
                    socks5_proxy_url: config.socks5_proxy_url.clone(),
                    ..LibrqbitEngineConfig::default()
                });
            bt_cfg.initial_limits = initial_limits;
            match LibrqbitEngine::new(bt_cfg.clone()).await {
                Ok(engine) => Some(Arc::new(engine)),
                Err(first_err) => {
                    eprintln!(
                        "anineko-download: librqbit init failed ({first_err}), retrying in degraded offline-safe mode"
                    );
                    let degraded_cfg = LibrqbitEngineConfig {
                        enable_dht: false,
                        enable_upnp: false,
                        enable_listener: false,
                        disable_local_service_discovery: true,
                        socks5_proxy_url: None,
                        ..bt_cfg
                    };
                    match LibrqbitEngine::new(degraded_cfg).await {
                        Ok(engine) => Some(Arc::new(engine)),
                        Err(fallback_err) => {
                            eprintln!(
                                "anineko-download: librqbit degraded init also failed ({fallback_err}), continuing without BT engine"
                            );
                            None
                        }
                    }
                }
            }
        } else {
            None
        };

        let stream_bridge = if config.enable_stream_bridge {
            Some(LocalStreamBridge::start().await?)
        } else {
            None
        };

        let mut records: HashMap<DownloadId, PersistedTaskRecord> = HashMap::new();
        let mut deferred_bt_records: Vec<PersistedTaskRecord> = Vec::new();
        for mut record in persisted.tasks {
            // Every task comes back paused, so the record must say so too.
            record.paused = true;
            let restored = match record.backend {
                DownloadBackendKind::HttpSegmented | DownloadBackendKind::Hls => {
                    let req = AddDownloadRequest {
                        uri: record.uri.clone(),
                        save_dir: record.save_dir.clone(),
                        intent: record.intent,
                        subject_id: record.subject_id,
                        episode_number: record.episode_number,
                        // Always restore paused on startup so restarts never surprise-saturate links.
                        start_paused: true,
                        ..AddDownloadRequest::default()
                    };
                    if http_hls.enqueue(req, None, Some(record.id.clone())).is_ok() {
                        if let Some(hl) = &record.hardlink_target {
                            http_hls.set_hardlink_target(&record.id, hl.clone());
                        }
                        true
                    } else {
                        false
                    }
                }
                DownloadBackendKind::Librqbit => {
                    if let Some(bt) = &torrent_engine {
                        let req = AddDownloadRequest {
                            uri: record.uri.clone(),
                            save_dir: record.save_dir.clone(),
                            intent: record.intent,
                            subject_id: record.subject_id,
                            episode_number: record.episode_number,
                            start_paused: true,
                            ..AddDownloadRequest::default()
                        };
                        if bt
                            .try_attach_existing_torrent(
                                req,
                                record.only_files.clone(),
                                Some(record.id.clone()),
                            )
                            .await
                            .is_some()
                        {
                            if let Some(hl) = &record.hardlink_target {
                                bt.set_hardlink_target(&record.id, hl.clone());
                            }
                            true
                        } else {
                            deferred_bt_records.push(record);
                            continue;
                        }
                    } else {
                        true
                    }
                }
                _ => true,
            };
            if restored {
                records.insert(record.id.clone(), record);
            }
        }

        let initial_free_disk_bytes = available_disk_space_bytes(&domains.permanent_library_dir)
            .or_else(|| available_disk_space_bytes(&domains.stream_cache_dir))
            .unwrap_or(0);

        let initial_snapshot = DownloadManagerSnapshot {
            revision: 0,
            tasks: Vec::new(),
            global_download_bps: 0,
            global_upload_bps: 0,
            speed_history: Vec::new(),
            dht_nodes: torrent_engine
                .as_ref()
                .map(|bt| bt.dht_node_count())
                .unwrap_or(0),
            speed_limit_mode: persisted.speed_limit_mode,
            effective_download_limit_bps: initial_limits.download_bps,
            effective_upload_limit_bps: initial_limits.upload_bps,
            stream_cache_used_bytes: 0,
            stream_cache_quota_bytes: domains.stream_cache_quota_bytes,
            permanent_library_used_bytes: 0,
            free_disk_bytes: initial_free_disk_bytes,
            stream_bridge_base_url: stream_bridge.as_ref().map(LocalStreamBridge::base_url),
        };

        let (cmd_tx, cmd_rx) = mpsc::channel(COMMAND_CHANNEL_CAPACITY);
        let (internal_tx, internal_rx) = tokio::sync::mpsc::unbounded_channel();
        let (snapshot_tx, snapshot_rx) = watch::channel(initial_snapshot);
        let snapshot_revision = Arc::new(AtomicU64::new(0));

        let bg_domains = domains.clone();
        let bg_disk_tx = internal_tx.clone();
        tokio::spawn(async move {
            if let Ok((stream_used, perm_used, free_bytes)) =
                tokio::task::spawn_blocking(move || {
                    let stream_used = dir_size_bytes(&bg_domains.stream_cache_dir).unwrap_or(0);
                    let perm_used = dir_size_bytes(&bg_domains.permanent_library_dir).unwrap_or(0);
                    let free_bytes = available_disk_space_bytes(&bg_domains.permanent_library_dir)
                        .or_else(|| available_disk_space_bytes(&bg_domains.stream_cache_dir))
                        .unwrap_or(0);
                    (stream_used, perm_used, free_bytes)
                })
                .await
                && (stream_used > 0 || perm_used > 0)
            {
                let _ = bg_disk_tx.send(InternalEvent::DiskUsageComputed {
                    stream_cache_used_bytes: stream_used,
                    permanent_library_used_bytes: perm_used,
                    free_disk_bytes: free_bytes,
                });
            }
        });

        if !deferred_bt_records.is_empty()
            && let Some(bt) = torrent_engine.clone()
        {
            let bg_bt_tx = internal_tx;
            tokio::spawn(async move {
                for record in deferred_bt_records {
                    let req = AddDownloadRequest {
                        uri: record.uri.clone(),
                        save_dir: record.save_dir.clone(),
                        intent: record.intent,
                        subject_id: record.subject_id,
                        episode_number: record.episode_number,
                        start_paused: true,
                        ..AddDownloadRequest::default()
                    };
                    if let Ok(Ok(_)) = tokio::time::timeout(
                        Duration::from_secs(20),
                        bt.add_torrent(req, record.only_files.clone(), Some(record.id.clone())),
                    )
                    .await
                    {
                        if let Some(hl) = &record.hardlink_target {
                            bt.set_hardlink_target(&record.id, hl.clone());
                        }
                        let _ = bg_bt_tx.send(InternalEvent::RestoredBtRecord(record));
                    }
                }
            });
        }

        let mut actor = ManagerActor {
            state_file,
            domains,
            snapshot_interval: config.snapshot_interval.max(Duration::from_millis(50)),
            torrent_engine,
            http_hls,
            stream_bridge,
            speed_limiter,
            speed_limit_mode: persisted.speed_limit_mode,
            manual_max_download_kib_s: persisted.manual_max_download_kib_s,
            manual_max_upload_kib_s: persisted.manual_max_upload_kib_s,
            schedule: persisted.schedule,
            auto_hardlink_on_complete: config.settings.auto_hardlink_on_complete,
            sequential_download: false,
            enable_dht: config.settings.enable_dht,
            max_active_downloads: config.settings.max_active_downloads,
            waiting: VecDeque::new(),
            socks5_proxy_url: config.socks5_proxy_url,
            auto_hardlinked_ids: HashSet::new(),
            records,
            active_stream_ids: HashSet::new(),
            global_speed_history: VecDeque::with_capacity(MAX_GLOBAL_SPEED_SAMPLES),
            id_seq: AtomicU64::new(1),
            snapshot_tx,
            snapshot_revision: Arc::clone(&snapshot_revision),
            pending_disk_stats: None,
        };

        actor.publish_snapshot_inner(true, false);
        tokio::spawn(actor.run(cmd_rx, internal_rx));

        Ok(DownloadHandle {
            cmd_tx,
            snapshot_rx,
            snapshot_revision,
        })
    }
}

enum InternalEvent {
    DiskUsageComputed {
        stream_cache_used_bytes: u64,
        permanent_library_used_bytes: u64,
        free_disk_bytes: u64,
    },
    RestoredBtRecord(PersistedTaskRecord),
}

struct ManagerActor {
    state_file: PathBuf,
    domains: StorageDomainConfig,
    snapshot_interval: Duration,
    torrent_engine: Option<Arc<LibrqbitEngine>>,
    http_hls: Arc<HttpHlsDownloader>,
    stream_bridge: Option<LocalStreamBridge>,
    speed_limiter: SpeedLimiter,
    speed_limit_mode: SpeedLimitMode,
    manual_max_download_kib_s: u32,
    manual_max_upload_kib_s: u32,
    schedule: SpeedLimitSchedule,
    auto_hardlink_on_complete: bool,
    sequential_download: bool,
    enable_dht: bool,
    /// How many library downloads may run at once (`0` = no limit). Playback streams are exempt.
    max_active_downloads: u32,
    /// Tasks the user wants running that wait for a free slot; paused inside their engine.
    waiting: VecDeque<DownloadId>,
    socks5_proxy_url: Option<String>,
    auto_hardlinked_ids: HashSet<DownloadId>,
    records: HashMap<DownloadId, PersistedTaskRecord>,
    active_stream_ids: HashSet<DownloadId>,
    global_speed_history: VecDeque<SpeedSample>,
    id_seq: AtomicU64,
    snapshot_tx: watch::Sender<DownloadManagerSnapshot>,
    snapshot_revision: Arc<AtomicU64>,
    pending_disk_stats: Option<(u64, u64, u64)>,
}

impl ManagerActor {
    async fn run(
        mut self,
        mut cmd_rx: mpsc::Receiver<DownloadCommand>,
        mut internal_rx: tokio::sync::mpsc::UnboundedReceiver<InternalEvent>,
    ) {
        let mut ticker = tokio::time::interval(self.snapshot_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    self.refresh_effective_speed_limits();
                    self.start_waiting_tasks().await;
                    self.publish_snapshot(false);
                }
                maybe_ev = internal_rx.recv() => {
                    if let Some(ev) = maybe_ev {
                        match ev {
                            InternalEvent::DiskUsageComputed {
                                stream_cache_used_bytes,
                                permanent_library_used_bytes,
                                free_disk_bytes,
                            } => {
                                self.pending_disk_stats = Some((
                                    stream_cache_used_bytes,
                                    permanent_library_used_bytes,
                                    free_disk_bytes,
                                ));
                                self.publish_snapshot_inner(false, false);
                            }
                            InternalEvent::RestoredBtRecord(record) => {
                                self.records.insert(record.id.clone(), record);
                                self.publish_snapshot_inner(true, false);
                            }
                        }
                    }
                }
                maybe_cmd = cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        break;
                    };
                    if matches!(cmd, DownloadCommand::Shutdown) {
                        let _ = self.persist_state();
                        if let Some(bridge) = &self.stream_bridge {
                            bridge.shutdown();
                        }
                        if let Some(bt) = &self.torrent_engine {
                            bt.shutdown().await;
                        }
                        break;
                    }
                    let (force_publish, rescan_cache_dir) = self.handle_command(cmd).await;
                    if force_publish || rescan_cache_dir {
                        self.publish_snapshot_inner(force_publish, rescan_cache_dir);
                    }
                    if self.start_waiting_tasks().await {
                        self.publish_snapshot_inner(true, false);
                    }
                }
            }
        }
    }

    /// Executes a command and returns `(force_publish, rescan_cache_dir)`.
    async fn handle_command(&mut self, cmd: DownloadCommand) -> (bool, bool) {
        match cmd {
            DownloadCommand::AddMagnet {
                mut request,
                only_files,
                reply,
            } => {
                let res = self.cmd_add_magnet(&mut request, only_files).await;
                let ok = res.is_ok();
                let _ = reply.send(res);
                (ok, ok)
            }
            DownloadCommand::AddTorrentBytes {
                bytes,
                mut request,
                only_files,
                reply,
            } => {
                let res = self
                    .cmd_add_torrent_bytes(bytes, &mut request, only_files)
                    .await;
                let ok = res.is_ok();
                let _ = reply.send(res);
                (ok, ok)
            }
            DownloadCommand::AddHttp {
                mut request,
                connections,
                reply,
            } => {
                let res = self.cmd_add_http(&mut request, connections);
                let ok = res.is_ok();
                let _ = reply.send(res);
                (ok, ok)
            }
            DownloadCommand::Pause { id, reply } => {
                let res = self.cmd_pause(&id).await;
                let ok = res.is_ok();
                let _ = reply.send(res);
                (ok, false)
            }
            DownloadCommand::Resume { id, reply } => {
                let res = self.cmd_resume(&id).await;
                let ok = res.is_ok();
                let _ = reply.send(res);
                (ok, false)
            }
            DownloadCommand::PauseAll { reply } => {
                let had_tasks = !self.records.is_empty();
                let res = self.cmd_pause_all().await;
                let ok = res.is_ok() && had_tasks;
                let _ = reply.send(res);
                (ok, false)
            }
            DownloadCommand::ResumeAll { reply } => {
                let had_tasks = !self.records.is_empty();
                let res = self.cmd_resume_all().await;
                let ok = res.is_ok() && had_tasks;
                let _ = reply.send(res);
                (ok, false)
            }
            DownloadCommand::SetFilePriority {
                id,
                file_index,
                priority,
                reply,
            } => {
                let res = self.cmd_set_file_priority(&id, file_index, priority).await;
                let ok = res.is_ok();
                let _ = reply.send(res);
                (ok, false)
            }
            DownloadCommand::SetSpeedMode {
                mode,
                manual_dl_kib_s,
                manual_ul_kib_s,
                schedule,
                reply,
            } => {
                self.speed_limit_mode = mode;
                if let Some(dl) = manual_dl_kib_s {
                    self.manual_max_download_kib_s = dl;
                }
                if let Some(ul) = manual_ul_kib_s {
                    self.manual_max_upload_kib_s = ul;
                }
                if let Some(sched) = schedule {
                    self.schedule = sched;
                }
                let effective = self.refresh_effective_speed_limits();
                let res = self.persist_state().map(|()| effective);
                let _ = reply.send(res);
                (true, false)
            }
            DownloadCommand::PromoteToPermanent { id, reply } => {
                let res = self.cmd_promote_to_permanent(&id).await;
                let ok = res.is_ok();
                let _ = reply.send(res);
                (ok, ok)
            }
            DownloadCommand::HardlinkToLibrary {
                id,
                file_index,
                title,
                season,
                episode,
                group,
                reply,
            } => {
                let res = self.cmd_hardlink_to_library(
                    &id,
                    file_index,
                    &title,
                    season,
                    episode,
                    group.as_deref(),
                );
                let ok = res.is_ok();
                let _ = reply.send(res);
                (ok, false)
            }
            DownloadCommand::StartStreaming {
                id,
                file_index,
                reply,
            } => {
                let res = self.cmd_start_streaming(&id, file_index);
                let ok = res.is_ok();
                let _ = reply.send(res);
                (ok, false)
            }
            DownloadCommand::StopStreaming { id, reply } => {
                let removed = self.active_stream_ids.remove(&id);
                if let Some(bridge) = &self.stream_bridge {
                    bridge.unregister_task(&id);
                }
                let _ = reply.send(Ok(()));
                (removed, false)
            }
            DownloadCommand::EvictStreamCache { reply } => {
                let protected = self.protected_cache_ids();
                let res = evict_stream_cache_lru(
                    &self.domains.stream_cache_dir,
                    self.domains.stream_cache_quota_bytes,
                    &protected,
                );
                let freed = res.as_ref().is_ok_and(|r| r.evicted_bytes > 0);
                let _ = reply.send(res);
                (freed, true)
            }
            DownloadCommand::ClearStreamCache { reply } => {
                let protected = self.protected_cache_ids();
                let res = evict_stream_cache_lru(&self.domains.stream_cache_dir, 0, &protected);
                let freed = res.as_ref().is_ok_and(|r| r.evicted_bytes > 0);
                let _ = reply.send(res);
                (freed, true)
            }
            DownloadCommand::Remove {
                id,
                delete_files,
                reply,
            } => {
                let res = self.cmd_remove(&id, delete_files).await;
                let ok = res.is_ok();
                let _ = reply.send(res);
                (ok, ok)
            }
            DownloadCommand::UpdateStorageDomains {
                stream_cache_dir,
                permanent_library_dir,
                stream_cache_quota_bytes,
                reply,
            } => {
                let res = self.cmd_update_storage_domains(
                    stream_cache_dir,
                    permanent_library_dir,
                    stream_cache_quota_bytes,
                );
                let ok = res.is_ok();
                let _ = reply.send(res);
                (ok, ok)
            }
            DownloadCommand::UpdateProxy {
                http_proxy,
                socks5_proxy,
                reply,
            } => {
                self.http_hls.set_proxy_url(http_proxy);
                self.socks5_proxy_url = socks5_proxy;
                let _ = reply.send(Ok(()));
                (false, false)
            }
            DownloadCommand::SetRuntimeOptions {
                sequential_download,
                auto_hardlink_on_complete,
                enable_dht,
                max_active_downloads,
                reply,
            } => {
                if let Some(seq) = sequential_download {
                    self.sequential_download = seq;
                }
                if let Some(hl) = auto_hardlink_on_complete {
                    self.auto_hardlink_on_complete = hl;
                }
                if let Some(dht) = enable_dht {
                    self.enable_dht = dht;
                }
                if let Some(max) = max_active_downloads {
                    self.max_active_downloads = max;
                }
                let _ = reply.send(Ok(()));
                (false, false)
            }
            DownloadCommand::FlushPersistence { reply } => {
                let _ = reply.send(self.persist_state());
                (false, false)
            }
            DownloadCommand::Shutdown => (false, false),
        }
    }

    async fn cmd_add_magnet(
        &mut self,
        request: &mut AddDownloadRequest,
        only_files: Option<Vec<usize>>,
    ) -> Result<DownloadId, DownloadError> {
        let Some(bt) = &self.torrent_engine else {
            return Err(DownloadError::Engine(
                "BitTorrent engine is disabled in DownloadManagerConfig".to_owned(),
            ));
        };
        let task_id = self.next_task_id("bt");
        if request.save_dir.as_os_str().is_empty() {
            request.save_dir = self.domains.task_dir_for(request.intent, &task_id);
        }
        let mut engine_request = request.clone();
        let must_wait = self.hold_for_slot(&task_id, &mut engine_request);
        let id = bt
            .add_torrent(engine_request, only_files.clone(), Some(task_id))
            .await?;

        self.records.insert(
            id.clone(),
            PersistedTaskRecord {
                id: id.clone(),
                backend: DownloadBackendKind::Librqbit,
                uri: request.uri.clone(),
                save_dir: request.save_dir.clone(),
                intent: request.intent,
                subject_id: request.subject_id,
                episode_number: request.episode_number,
                hardlink_target: None,
                paused: request.start_paused,
                only_files,
            },
        );
        if must_wait {
            self.waiting.push_back(id.clone());
        }
        self.persist_state()?;
        Ok(id)
    }

    async fn cmd_add_torrent_bytes(
        &mut self,
        bytes: Vec<u8>,
        request: &mut AddDownloadRequest,
        only_files: Option<Vec<usize>>,
    ) -> Result<DownloadId, DownloadError> {
        let Some(bt) = &self.torrent_engine else {
            return Err(DownloadError::Engine(
                "BitTorrent engine is disabled in DownloadManagerConfig".to_owned(),
            ));
        };
        let task_id = self.next_task_id("bt");
        if request.save_dir.as_os_str().is_empty() {
            request.save_dir = self.domains.task_dir_for(request.intent, &task_id);
        }
        let mut engine_request = request.clone();
        let must_wait = self.hold_for_slot(&task_id, &mut engine_request);
        let id = bt
            .add_torrent_bytes(bytes, engine_request, only_files.clone(), Some(task_id))
            .await?;

        self.records.insert(
            id.clone(),
            PersistedTaskRecord {
                id: id.clone(),
                backend: DownloadBackendKind::Librqbit,
                uri: request.uri.clone(),
                save_dir: request.save_dir.clone(),
                intent: request.intent,
                subject_id: request.subject_id,
                episode_number: request.episode_number,
                hardlink_target: None,
                paused: request.start_paused,
                only_files,
            },
        );
        if must_wait {
            self.waiting.push_back(id.clone());
        }
        self.persist_state()?;
        Ok(id)
    }

    fn cmd_add_http(
        &mut self,
        request: &mut AddDownloadRequest,
        connections: Option<usize>,
    ) -> Result<DownloadId, DownloadError> {
        let is_hls = request.uri.to_ascii_lowercase().contains(".m3u8");
        let task_id = self.next_task_id(if is_hls { "hls" } else { "http" });
        if request.save_dir.as_os_str().is_empty() {
            request.save_dir = self.domains.task_dir_for(request.intent, &task_id);
        }
        let mut engine_request = request.clone();
        let must_wait = self.hold_for_slot(&task_id, &mut engine_request);
        let id = self
            .http_hls
            .enqueue(engine_request, connections, Some(task_id))?;

        let backend = if is_hls {
            DownloadBackendKind::Hls
        } else {
            DownloadBackendKind::HttpSegmented
        };

        self.records.insert(
            id.clone(),
            PersistedTaskRecord {
                id: id.clone(),
                backend,
                uri: request.uri.clone(),
                save_dir: request.save_dir.clone(),
                intent: request.intent,
                subject_id: request.subject_id,
                episode_number: request.episode_number,
                hardlink_target: None,
                paused: request.start_paused,
                only_files: None,
            },
        );
        if must_wait {
            self.waiting.push_back(id.clone());
        }
        self.persist_state()?;
        Ok(id)
    }

    /// Whether `intent` competes for a download slot. Streams feed the player and never wait.
    fn is_limited(&self, id: &DownloadId, intent: StorageIntent) -> bool {
        self.max_active_downloads > 0
            && intent == StorageIntent::PermanentLibrary
            && !self.active_stream_ids.contains(id)
    }

    /// Marks `request` paused when it has to wait for a slot, and returns whether it does.
    fn hold_for_slot(&self, id: &DownloadId, request: &mut AddDownloadRequest) -> bool {
        let must_wait = !request.start_paused
            && self.is_limited(id, request.intent)
            && (!self.waiting.is_empty()
                || self.active_count(&self.engine_states()) >= self.max_active_downloads as usize);
        request.start_paused |= must_wait;
        must_wait
    }

    /// Limited tasks that occupy a slot.
    fn active_count(&self, states: &HashMap<DownloadId, DownloadState>) -> usize {
        let is_done = |id| {
            matches!(
                states.get(id),
                Some(DownloadState::Completed | DownloadState::Seeding | DownloadState::Error)
            )
        };
        self.records
            .values()
            .filter(|record| {
                !record.paused
                    && !self.waiting.contains(&record.id)
                    && self.is_limited(&record.id, record.intent)
                    && !is_done(&record.id)
            })
            .count()
    }

    /// Starts waiting tasks in order while slots are free. Returns `true` if any was started.
    async fn start_waiting_tasks(&mut self) -> bool {
        if self.waiting.is_empty() {
            return false;
        }
        let states = self.engine_states();
        let mut active = self.active_count(&states);
        let mut started = false;
        for id in std::mem::take(&mut self.waiting) {
            let Some(intent) = self.records.get(&id).map(|record| record.intent) else {
                continue;
            };
            let state = states.get(&id).copied();
            let is_done = matches!(
                state,
                Some(DownloadState::Completed | DownloadState::Seeding)
            );
            let needs_slot = self.is_limited(&id, intent) && !is_done;
            if needs_slot && active >= self.max_active_downloads as usize {
                self.waiting.push_back(id);
                continue;
            }
            active += usize::from(needs_slot);
            match state {
                // librqbit ignores a resume while it verifies files, so try again next tick.
                Some(DownloadState::Checking) => self.waiting.push_back(id),
                Some(DownloadState::Downloading | DownloadState::Seeding) => {}
                _ => {
                    started = true;
                    if self.engine_resume(&id).await.is_err()
                        && let Some(record) = self.records.get_mut(&id)
                    {
                        record.paused = true;
                    }
                }
            }
        }
        started
    }

    fn engine_states(&self) -> HashMap<DownloadId, DownloadState> {
        let torrents = self
            .torrent_engine
            .iter()
            .flat_map(|bt| bt.list_snapshots());
        torrents
            .chain(self.http_hls.list_snapshots())
            .map(|task| (task.id, task.state))
            .collect()
    }

    async fn engine_resume(&self, id: &DownloadId) -> Result<(), DownloadError> {
        if let Some(bt) = &self.torrent_engine
            && bt.contains_task(id)
        {
            bt.resume_async(id).await
        } else if self.http_hls.contains_task(id) {
            self.http_hls.resume(id)
        } else {
            Err(DownloadError::NotFound(id.clone()))
        }
    }

    async fn cmd_pause(&mut self, id: &DownloadId) -> Result<(), DownloadError> {
        let was_waiting = self.waiting.contains(id);
        self.waiting.retain(|waiting| waiting != id);
        if was_waiting {
            // The engine already holds it paused.
        } else if let Some(bt) = &self.torrent_engine
            && bt.contains_task(id)
        {
            bt.pause_async(id).await?;
        } else if self.http_hls.contains_task(id) {
            self.http_hls.pause(id)?;
        } else {
            return Err(DownloadError::NotFound(id.clone()));
        }
        if let Some(rec) = self.records.get_mut(id) {
            rec.paused = true;
        }
        self.persist_state()?;
        Ok(())
    }

    async fn cmd_resume(&mut self, id: &DownloadId) -> Result<(), DownloadError> {
        let known = self.http_hls.contains_task(id)
            || self
                .torrent_engine
                .as_ref()
                .is_some_and(|bt| bt.contains_task(id));
        if !known {
            return Err(DownloadError::NotFound(id.clone()));
        }
        if !self.waiting.contains(id) {
            self.waiting.push_back(id.clone());
        }
        if let Some(rec) = self.records.get_mut(id) {
            rec.paused = false;
        }
        self.persist_state()?;
        Ok(())
    }

    async fn cmd_pause_all(&mut self) -> Result<(), DownloadError> {
        let ids: Vec<DownloadId> = self.records.keys().cloned().collect();
        for id in ids {
            let _ = self.cmd_pause(&id).await;
        }
        Ok(())
    }

    async fn cmd_resume_all(&mut self) -> Result<(), DownloadError> {
        let mut ids: Vec<DownloadId> = self
            .records
            .values()
            .filter(|record| record.paused)
            .map(|record| record.id.clone())
            .collect();
        // Ids end in a sequence number, so this resumes in the order the tasks were added.
        ids.sort_by_key(|id| {
            let sequence = id.as_str().rsplit('-').next().unwrap_or_default();
            sequence.parse::<u64>().unwrap_or(u64::MAX)
        });
        for id in ids {
            let _ = self.cmd_resume(&id).await;
        }
        Ok(())
    }

    async fn cmd_set_file_priority(
        &mut self,
        id: &DownloadId,
        file_index: usize,
        priority: FilePriority,
    ) -> Result<(), DownloadError> {
        if let Some(bt) = &self.torrent_engine
            && bt.contains_task(id)
        {
            bt.set_file_priority_async(id, file_index, priority).await?;
            return Ok(());
        }
        if self.http_hls.contains_task(id) {
            return Ok(());
        }
        Err(DownloadError::NotFound(id.clone()))
    }

    async fn cmd_promote_to_permanent(
        &mut self,
        id: &DownloadId,
    ) -> Result<PathBuf, DownloadError> {
        let current_dir = self
            .records
            .get(id)
            .map(|r| r.save_dir.clone())
            .ok_or_else(|| DownloadError::NotFound(id.clone()))?;

        // Pause before relocating on-disk storage so no writer holds open handles.
        if let Some(bt) = &self.torrent_engine
            && bt.contains_task(id)
        {
            let _ = bt.pause_async(id).await;
        } else if self.http_hls.contains_task(id) {
            let _ = self.http_hls.pause(id);
        }

        let new_dir = promote_to_permanent(id, &current_dir, &self.domains.permanent_library_dir)?;

        if let Some(bt) = &self.torrent_engine
            && bt.contains_task(id)
        {
            bt.update_storage_domain(id, StorageIntent::PermanentLibrary, new_dir.clone());
        } else if self.http_hls.contains_task(id) {
            self.http_hls.update_storage_domain(
                id,
                StorageIntent::PermanentLibrary,
                new_dir.clone(),
            );
        }

        if let Some(rec) = self.records.get_mut(id) {
            rec.intent = StorageIntent::PermanentLibrary;
            rec.save_dir = new_dir.clone();
        }
        self.persist_state()?;
        Ok(new_dir)
    }

    fn cmd_hardlink_to_library(
        &mut self,
        id: &DownloadId,
        file_index: usize,
        title: &str,
        season: u32,
        episode: f32,
        group: Option<&str>,
    ) -> Result<ArchiveOutcome, DownloadError> {
        let src_file = if let Some(bt) = &self.torrent_engine
            && bt.contains_task(id)
        {
            bt.file_disk_path(id, file_index)?
        } else if self.http_hls.contains_task(id) {
            let (path, _) = self.http_hls.output_file_info(id)?;
            path
        } else {
            return Err(DownloadError::NotFound(id.clone()));
        };

        let outcome = hardlink_to_library(
            &src_file,
            &self.domains.permanent_library_dir,
            title,
            season,
            episode,
            group,
        )?;

        if outcome.is_archived() {
            let target_str = outcome.target_path().to_string_lossy().into_owned();
            if let Some(bt) = &self.torrent_engine
                && bt.contains_task(id)
            {
                bt.set_hardlink_target(id, target_str.clone());
            } else if self.http_hls.contains_task(id) {
                self.http_hls.set_hardlink_target(id, target_str.clone());
            }
            if let Some(rec) = self.records.get_mut(id) {
                rec.hardlink_target = Some(target_str);
            }
            self.persist_state()?;
        }

        Ok(outcome)
    }

    fn cmd_start_streaming(
        &mut self,
        id: &DownloadId,
        file_index: usize,
    ) -> Result<String, DownloadError> {
        let Some(bridge) = &self.stream_bridge else {
            return Err(DownloadError::Engine(
                "local HTTP streaming bridge is disabled".to_owned(),
            ));
        };

        if let Some(bt) = &self.torrent_engine
            && bt.contains_task(id)
        {
            let target = bt.stream_target(id, file_index)?;
            let (url, scheduler) = bridge.register_torrent_file(id.clone(), target);
            bt.attach_stream_scheduler(id, url.clone(), scheduler);
            self.active_stream_ids.insert(id.clone());
            return Ok(url);
        }

        if self.http_hls.contains_task(id) {
            let (path, file_len) = self.http_hls.output_file_info(id)?;
            let (url, _scheduler) =
                bridge.register_local_file(id.clone(), file_index, path, file_len, 256 * 1024);
            self.http_hls.set_stream_url(id, url.clone());
            self.active_stream_ids.insert(id.clone());
            return Ok(url);
        }

        Err(DownloadError::NotFound(id.clone()))
    }

    async fn cmd_remove(
        &mut self,
        id: &DownloadId,
        delete_files: bool,
    ) -> Result<(), DownloadError> {
        self.active_stream_ids.remove(id);
        self.waiting.retain(|waiting| waiting != id);
        if let Some(bridge) = &self.stream_bridge {
            bridge.unregister_task(id);
        }

        let record_save_dir = self.records.get(id).map(|r| r.save_dir.clone());
        let mut removed_any = false;
        if let Some(bt) = &self.torrent_engine
            && bt.contains_task(id)
        {
            bt.remove_async(id, delete_files).await?;
            removed_any = true;
        }
        if self.http_hls.contains_task(id) {
            self.http_hls.remove(id, delete_files)?;
            removed_any = true;
        }
        if self.records.remove(id).is_some() {
            removed_any = true;
        }

        if !removed_any {
            return Err(DownloadError::NotFound(id.clone()));
        }

        if delete_files
            && let Some(save_dir) = record_save_dir
            && save_dir.parent().is_some_and(|p| {
                p == self.domains.stream_cache_dir || p == self.domains.permanent_library_dir
            })
        {
            // Only remove if now empty so unrelated files are never deleted.
            let _ = std::fs::remove_dir(&save_dir);
        }

        self.persist_state()?;
        Ok(())
    }

    fn cmd_update_storage_domains(
        &mut self,
        stream_cache_dir: Option<PathBuf>,
        permanent_library_dir: Option<PathBuf>,
        stream_cache_quota_bytes: Option<u64>,
    ) -> Result<(), DownloadError> {
        if let Some(dir) = &stream_cache_dir {
            std::fs::create_dir_all(dir)?;
        }
        if let Some(dir) = &permanent_library_dir {
            std::fs::create_dir_all(dir)?;
        }
        if let Some(dir) = stream_cache_dir {
            self.domains.stream_cache_dir = dir;
        }
        if let Some(dir) = permanent_library_dir {
            self.domains.permanent_library_dir = dir;
        }
        if let Some(quota) = stream_cache_quota_bytes {
            self.domains.stream_cache_quota_bytes = quota.max(1024 * 1024);
        }
        Ok(())
    }

    fn protected_cache_ids(&self) -> HashSet<DownloadId> {
        let mut protected = self.active_stream_ids.clone();
        for (id, rec) in &self.records {
            if rec.intent == StorageIntent::PermanentLibrary {
                protected.insert(id.clone());
            }
        }
        protected
    }

    fn refresh_effective_speed_limits(&self) -> EffectiveRateLimit {
        let (day, hour) = current_day_and_hour();
        let limits = evaluate_speed_mode(
            self.speed_limit_mode,
            self.manual_max_download_kib_s,
            self.manual_max_upload_kib_s,
            &self.schedule,
            day,
            hour,
        );
        self.speed_limiter.set_limits(limits);
        if let Some(bt) = &self.torrent_engine {
            bt.set_rate_limits(limits);
        }
        limits
    }

    fn publish_snapshot(&mut self, force: bool) {
        self.publish_snapshot_inner(force, force);
    }

    fn auto_hardlink_completed_tasks(&mut self, tasks: &mut [DownloadTaskSnapshot]) {
        if !self.auto_hardlink_on_complete {
            return;
        }
        struct Candidate {
            id: DownloadId,
            task_name: String,
            fallback_ep: Option<f32>,
            video_files: Vec<(usize, String)>,
        }
        let candidates: Vec<Candidate> = tasks
            .iter()
            .filter(|t| {
                matches!(t.state, DownloadState::Completed | DownloadState::Seeding)
                    && t.hardlink_target.is_none()
                    && !self.auto_hardlinked_ids.contains(&t.id)
            })
            .map(|t| Candidate {
                id: t.id.clone(),
                task_name: t.name.clone(),
                fallback_ep: t.episode_number,
                video_files: t
                    .files
                    .iter()
                    .filter(|f| f.is_video || is_video_filename(&f.relative_path))
                    .map(|f| (f.index, f.relative_path.clone()))
                    .collect(),
            })
            .collect();

        for c in candidates {
            self.auto_hardlinked_ids.insert(c.id.clone());
            if c.video_files.is_empty() {
                continue;
            }
            for (file_idx, rel_path) in c.video_files {
                let parsed = parse_anime_title(&rel_path);
                let fallback_parsed = parse_anime_title(&c.task_name);
                let title = if !parsed.title.is_empty() {
                    parsed.title
                } else if !fallback_parsed.title.is_empty() {
                    fallback_parsed.title
                } else {
                    c.task_name.clone()
                };
                let season = parsed.season.or(fallback_parsed.season).unwrap_or(1);
                let episode = parsed
                    .episode
                    .or(fallback_parsed.episode)
                    .or(c.fallback_ep)
                    .unwrap_or(1.0);
                let group = parsed.fansub_group.or(fallback_parsed.fansub_group);
                if let Ok(outcome) = self.cmd_hardlink_to_library(
                    &c.id,
                    file_idx,
                    &title,
                    season,
                    episode,
                    group.as_deref(),
                ) && outcome.is_archived()
                    && let Some(task) = tasks.iter_mut().find(|t| t.id == c.id)
                    && task.hardlink_target.is_none()
                {
                    task.hardlink_target =
                        Some(outcome.target_path().to_string_lossy().into_owned());
                }
            }
        }
    }

    fn publish_snapshot_inner(&mut self, force: bool, rescan_cache_dir: bool) {
        let mut tasks = Vec::new();
        if let Some(bt) = &self.torrent_engine {
            tasks.extend(bt.list_snapshots());
        }
        tasks.extend(self.http_hls.list_snapshots());
        for task in &mut tasks {
            if matches!(task.state, DownloadState::Paused | DownloadState::Error)
                && self.waiting.contains(&task.id)
            {
                task.state = DownloadState::Queued;
            }
        }
        self.auto_hardlink_completed_tasks(&mut tasks);

        // If torrent engine is disabled (e.g. unit test), surface persisted metadata records gracefully.
        if self.torrent_engine.is_none() {
            for rec in self.records.values() {
                if rec.backend == DownloadBackendKind::Librqbit {
                    tasks.push(DownloadTaskSnapshot {
                        id: rec.id.clone(),
                        name: rec.uri.clone(),
                        backend: rec.backend,
                        intent: rec.intent,
                        state: if rec.paused {
                            DownloadState::Paused
                        } else {
                            DownloadState::Queued
                        },
                        subject_id: rec.subject_id,
                        episode_number: rec.episode_number,
                        info_hash: None,
                        source_uri: rec.uri.clone(),
                        save_dir: rec.save_dir.to_string_lossy().into_owned(),
                        hardlink_target: rec.hardlink_target.clone(),
                        total_bytes: 0,
                        downloaded_bytes: 0,
                        uploaded_bytes: 0,
                        download_bps: 0,
                        upload_bps: 0,
                        progress: 0.0,
                        eta_secs: None,
                        ratio: 0.0,
                        connected_peers: 0,
                        connected_seeds: 0,
                        total_pieces: 0,
                        piece_length: 0,
                        piece_states: Vec::new(),
                        files: Vec::new(),
                        trackers: Vec::new(),
                        peers: Vec::new(),
                        speed_history: Vec::new(),
                        stream_url: None,
                        error_message: None,
                        created_at_unix: 0,
                    });
                }
            }
        }

        tasks.sort_by(|a, b| {
            a.created_at_unix
                .cmp(&b.created_at_unix)
                .then_with(|| a.id.cmp(&b.id))
        });

        let global_download_bps: u64 = tasks.iter().map(|t| t.download_bps).sum();
        let global_upload_bps: u64 = tasks.iter().map(|t| t.upload_bps).sum();
        let has_active_transfer = global_download_bps > 0
            || global_upload_bps > 0
            || tasks.iter().any(|t| {
                t.state.is_active()
                    || matches!(t.state, DownloadState::Seeding | DownloadState::Queued)
            });

        let limits = self.speed_limiter.current_limits();
        let dht_nodes = self
            .torrent_engine
            .as_ref()
            .map(|bt| bt.dht_node_count())
            .unwrap_or(0);
        let stream_bridge_base_url = self.stream_bridge.as_ref().map(LocalStreamBridge::base_url);

        let (
            changed,
            stream_cache_used_bytes,
            permanent_library_used_bytes,
            free_disk_bytes,
            prev_dl_bps,
            prev_ul_bps,
        ) = {
            let prev = self.snapshot_tx.borrow();
            let refresh_disk = rescan_cache_dir || has_active_transfer;
            let (stream_cache_used_bytes, permanent_library_used_bytes, free_disk_bytes) =
                if refresh_disk {
                    self.pending_disk_stats = None;
                    (
                        dir_size_bytes(&self.domains.stream_cache_dir).unwrap_or(0),
                        dir_size_bytes(&self.domains.permanent_library_dir).unwrap_or(0),
                        available_disk_space_bytes(&self.domains.permanent_library_dir)
                            .or_else(|| available_disk_space_bytes(&self.domains.stream_cache_dir))
                            .unwrap_or(0),
                    )
                } else if let Some((s, p, f)) = self.pending_disk_stats.take() {
                    (s, p, f)
                } else {
                    (
                        prev.stream_cache_used_bytes,
                        prev.permanent_library_used_bytes,
                        prev.free_disk_bytes,
                    )
                };
            let manager_changed = prev.dht_nodes != dht_nodes
                || prev.speed_limit_mode != self.speed_limit_mode
                || prev.effective_download_limit_bps != limits.download_bps
                || prev.effective_upload_limit_bps != limits.upload_bps
                || prev.stream_cache_used_bytes != stream_cache_used_bytes
                || prev.stream_cache_quota_bytes != self.domains.stream_cache_quota_bytes
                || prev.permanent_library_used_bytes != permanent_library_used_bytes
                || prev.free_disk_bytes != free_disk_bytes
                || prev.stream_bridge_base_url != stream_bridge_base_url
                || prev.global_download_bps != global_download_bps
                || prev.global_upload_bps != global_upload_bps;
            let tasks_changed = !task_snapshots_materially_equal(&prev.tasks, &tasks);
            (
                force || has_active_transfer || manager_changed || tasks_changed,
                stream_cache_used_bytes,
                permanent_library_used_bytes,
                free_disk_bytes,
                prev.global_download_bps,
                prev.global_upload_bps,
            )
        };

        if !changed {
            return;
        }

        if has_active_transfer
            || self.global_speed_history.is_empty()
            || global_download_bps != prev_dl_bps
            || global_upload_bps != prev_ul_bps
        {
            if self.global_speed_history.len() >= MAX_GLOBAL_SPEED_SAMPLES {
                self.global_speed_history.pop_front();
            }
            self.global_speed_history.push_back(SpeedSample {
                timestamp_ms: unix_now_ms(),
                download_bps: global_download_bps,
                upload_bps: global_upload_bps,
            });
        }

        let next_rev = self
            .snapshot_revision
            .load(Ordering::Relaxed)
            .saturating_add(1);

        let snap = DownloadManagerSnapshot {
            revision: next_rev,
            tasks,
            global_download_bps,
            global_upload_bps,
            speed_history: self.global_speed_history.iter().copied().collect(),
            dht_nodes,
            speed_limit_mode: self.speed_limit_mode,
            effective_download_limit_bps: limits.download_bps,
            effective_upload_limit_bps: limits.upload_bps,
            stream_cache_used_bytes,
            stream_cache_quota_bytes: self.domains.stream_cache_quota_bytes,
            permanent_library_used_bytes,
            free_disk_bytes,
            stream_bridge_base_url,
        };

        let _ = self.snapshot_tx.send(snap);
        self.snapshot_revision.store(next_rev, Ordering::Release);
    }

    fn persist_state(&self) -> Result<(), DownloadError> {
        let mut tasks: Vec<PersistedTaskRecord> = self.records.values().cloned().collect();
        tasks.sort_by(|a, b| a.id.cmp(&b.id));
        let payload = PersistedDownloadState {
            tasks,
            speed_limit_mode: self.speed_limit_mode,
            manual_max_download_kib_s: self.manual_max_download_kib_s,
            manual_max_upload_kib_s: self.manual_max_upload_kib_s,
            schedule: self.schedule.clone(),
        };
        save_json_atomic(&self.state_file, DOWNLOADS_STATE_SCHEMA_VERSION, &payload)
            .map_err(|e| DownloadError::Engine(format!("failed to persist downloads state: {e}")))
    }

    fn next_task_id(&self, prefix: &str) -> DownloadId {
        loop {
            let n = self.id_seq.fetch_add(1, Ordering::Relaxed);
            let candidate = DownloadId::new(format!("{prefix}-{n}"));
            if !self.records.contains_key(&candidate) {
                return candidate;
            }
        }
    }
}

fn task_snapshots_materially_equal(a: &[DownloadTaskSnapshot], b: &[DownloadTaskSnapshot]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).all(|(lhs, rhs)| {
        lhs.id == rhs.id
            && lhs.name == rhs.name
            && lhs.backend == rhs.backend
            && lhs.intent == rhs.intent
            && lhs.state == rhs.state
            && lhs.subject_id == rhs.subject_id
            && lhs.episode_number == rhs.episode_number
            && lhs.info_hash == rhs.info_hash
            && lhs.source_uri == rhs.source_uri
            && lhs.save_dir == rhs.save_dir
            && lhs.hardlink_target == rhs.hardlink_target
            && lhs.total_bytes == rhs.total_bytes
            && lhs.downloaded_bytes == rhs.downloaded_bytes
            && lhs.uploaded_bytes == rhs.uploaded_bytes
            && lhs.download_bps == rhs.download_bps
            && lhs.upload_bps == rhs.upload_bps
            && lhs.progress == rhs.progress
            && lhs.eta_secs == rhs.eta_secs
            && lhs.ratio == rhs.ratio
            && lhs.connected_peers == rhs.connected_peers
            && lhs.connected_seeds == rhs.connected_seeds
            && lhs.total_pieces == rhs.total_pieces
            && lhs.piece_length == rhs.piece_length
            && lhs.piece_states == rhs.piece_states
            && lhs.files == rhs.files
            && lhs.trackers == rhs.trackers
            && lhs.peers == rhs.peers
            && lhs.stream_url == rhs.stream_url
            && lhs.error_message == rhs.error_message
            && lhs.created_at_unix == rhs.created_at_unix
    })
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
    use anineko_core::AirDay;

    fn unique_temp_root(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "anineko-dl-mgr-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[tokio::test]
    async fn library_downloads_wait_for_a_slot_while_streams_start_at_once() {
        let root = unique_temp_root("slots");
        let mut cfg = DownloadManagerConfig::from_app_paths(
            AppPaths::from_root(root.clone()),
            DownloadSettings {
                max_active_downloads: 1,
                ..DownloadSettings::default()
            },
        );
        cfg.enable_torrent_engine = false;
        // A server that accepts and never answers keeps started tasks running.
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((socket, _)) = server.accept().await {
                open.push(socket);
            }
        });
        let handle = DownloadManager::start(cfg).await.expect("start manager");
        let add = |name: &str, intent| {
            handle.add_http(
                AddDownloadRequest {
                    uri: format!("{base}/{name}.mkv"),
                    save_dir: PathBuf::new(),
                    intent,
                    start_paused: false,
                    ..AddDownloadRequest::default()
                },
                Some(1),
            )
        };
        let first = add("1", StorageIntent::PermanentLibrary).await.unwrap();
        let second = add("2", StorageIntent::PermanentLibrary).await.unwrap();
        let stream = add("3", StorageIntent::StreamCache).await.unwrap();

        let settle = || async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            let snapshot = handle.latest_snapshot();
            move |id: &DownloadId| {
                let task = snapshot.tasks.iter().find(|t| &t.id == id);
                task.map(|t| t.state).expect("task")
            }
        };
        let running = |state| !matches!(state, DownloadState::Queued | DownloadState::Paused);
        let state = settle().await;
        assert!(running(state(&first)), "{:?}", state(&first));
        assert_eq!(state(&second), DownloadState::Queued);
        assert!(running(state(&stream)), "{:?}", state(&stream));

        // Pausing the running task hands its slot over; resuming it goes to the back of the line.
        handle.pause(first.clone()).await.unwrap();
        handle.resume(first.clone()).await.unwrap();
        let state = settle().await;
        assert!(running(state(&second)), "{:?}", state(&second));
        assert_eq!(state(&first), DownloadState::Queued);

        handle
            .set_runtime_options(None, None, None, Some(0))
            .await
            .unwrap();
        let state = settle().await;
        assert!(running(state(&first)), "{:?}", state(&first));

        handle.shutdown().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn persistence_round_trip_restores_tasks_and_speed_schedule() {
        let root = unique_temp_root("persist");
        let paths = AppPaths::from_root(root.clone());

        let mut cfg =
            DownloadManagerConfig::from_app_paths(paths.clone(), DownloadSettings::default());
        cfg.enable_torrent_engine = false;
        cfg.enable_stream_bridge = true;

        let handle = DownloadManager::start(cfg.clone())
            .await
            .expect("start manager #1");

        let custom_schedule = SpeedLimitSchedule {
            enabled: true,
            start_hour: 21,
            end_hour: 3,
            max_download_kib_s: 8192,
            max_upload_kib_s: 512,
            active_days: vec![AirDay::Friday, AirDay::Saturday],
        };
        handle
            .set_speed_mode(
                SpeedLimitMode::Scheduled,
                Some(2048),
                Some(256),
                Some(custom_schedule.clone()),
            )
            .await
            .expect("set speed mode");

        let task_id = handle
            .add_http(
                AddDownloadRequest {
                    uri: "https://example.invalid/anime/frieren_01.mkv".to_owned(),
                    save_dir: PathBuf::new(),
                    intent: StorageIntent::StreamCache,
                    subject_id: Some(400_602),
                    episode_number: Some(1.0),
                    start_paused: true,
                    ..AddDownloadRequest::default()
                },
                Some(4),
            )
            .await
            .expect("add paused http task");

        // Promote from StreamCache -> PermanentLibrary before restart.
        let promoted_dir = handle
            .promote_to_permanent(task_id.clone())
            .await
            .expect("promote to permanent");
        assert!(promoted_dir.starts_with(paths.default_permanent_library_dir()));

        handle.flush_persistence().await.expect("flush");
        handle.shutdown().await;

        // Verify persisted envelope directly via anineko_core::storage.
        let envelope = load_json_versioned::<PersistedDownloadState>(
            &paths.downloads_state_file(),
            DOWNLOADS_STATE_SCHEMA_VERSION,
        )
        .expect("load persisted json")
        .expect("envelope exists");
        assert_eq!(envelope.schema_version, DOWNLOADS_STATE_SCHEMA_VERSION);
        assert_eq!(envelope.payload.speed_limit_mode, SpeedLimitMode::Scheduled);
        assert_eq!(envelope.payload.schedule, custom_schedule);
        assert_eq!(envelope.payload.tasks.len(), 1);
        assert_eq!(
            envelope.payload.tasks[0].intent,
            StorageIntent::PermanentLibrary
        );

        // Restart manager from the same AppPaths and verify state is restored.
        let handle2 = DownloadManager::start(cfg).await.expect("start manager #2");
        let snap2 = handle2.latest_snapshot();
        assert_eq!(snap2.speed_limit_mode, SpeedLimitMode::Scheduled);
        assert_eq!(snap2.tasks.len(), 1);
        assert_eq!(snap2.tasks[0].id, task_id);
        assert_eq!(snap2.tasks[0].intent, StorageIntent::PermanentLibrary);
        assert!(snap2.stream_bridge_base_url.is_some());

        handle2.shutdown().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn librqbit_engine_initializes_adds_local_torrent_and_maps_piece_states() {
        let root = unique_temp_root("rqbit");
        let seed_src = root.join("seed_source");
        let download_dir = root.join("downloads");
        std::fs::create_dir_all(&seed_src).expect("mkdir seed");
        std::fs::create_dir_all(&download_dir).expect("mkdir dl");

        // Create a real local media fixture and build a valid .torrent using librqbit::create_torrent.
        let sample_video = seed_src.join("[LoliHouse] Frieren - 09 [WebRip 1080p].mkv");
        std::fs::write(&sample_video, vec![0xABu8; 64 * 1024]).expect("write fixture");

        let engine = LibrqbitEngine::new(LibrqbitEngineConfig {
            default_output_dir: download_dir.clone(),
            enable_dht: false,
            enable_upnp: false,
            disable_trackers: true,
            disable_local_service_discovery: true,
            fastresume: false,
            persistence_dir: None,
            enable_listener: false,
            initial_limits: EffectiveRateLimit::unlimited(),
            socks5_proxy_url: None,
        })
        .await
        .expect("start librqbit engine");

        assert_eq!(engine.backend_name(), "librqbit");

        let (created, _seed_handle) = engine
            .session()
            .create_and_serve_torrent(&sample_video, librqbit::CreateTorrentOptions::default())
            .await
            .expect("create local torrent");
        let torrent_bytes = created.as_bytes().expect("torrent bytes").to_vec();

        // Add the torrent in paused mode to verify metadata parsing, episode extraction, and PieceState mapping.
        let task_id = engine
            .add_torrent_bytes(
                torrent_bytes,
                AddDownloadRequest {
                    uri: "local://frieren-09.torrent".to_owned(),
                    save_dir: download_dir.clone(),
                    intent: StorageIntent::StreamCache,
                    subject_id: Some(400_602),
                    episode_number: Some(9.0),
                    start_paused: true,
                    ..AddDownloadRequest::default()
                },
                None,
                None,
            )
            .await
            .expect("add torrent bytes");

        // Give librqbit a brief moment to complete initial check.
        tokio::time::sleep(Duration::from_millis(150)).await;

        let snaps = engine.list_snapshots();
        let snap = snaps
            .iter()
            .find(|s| s.id == task_id)
            .expect("task snapshot");
        assert_eq!(snap.backend, DownloadBackendKind::Librqbit);
        assert_eq!(snap.intent, StorageIntent::StreamCache);
        assert_eq!(snap.total_bytes, 64 * 1024);
        assert!(snap.total_pieces >= 1);
        assert_eq!(snap.piece_states.len(), snap.total_pieces as usize);
        assert_eq!(snap.files.len(), 1);
        assert!(snap.files[0].is_video);
        assert_eq!(snap.files[0].parsed_episode, Some(9.0));

        // Attach a PieceScheduler and verify PieceState::StreamWindow highlighting on missing pieces.
        let target = engine.stream_target(&task_id, 0).expect("stream target");
        let scheduler = Arc::new(std::sync::RwLock::new(
            crate::stream_bridge::PieceScheduler::new(
                target.file_offset_in_torrent,
                target.file_len,
                target.piece_length,
                target.total_pieces,
            ),
        ));
        engine.attach_stream_scheduler(
            &task_id,
            "http://127.0.0.1:12345/stream/bt-1/0".to_owned(),
            scheduler,
        );

        let snaps_after = engine.list_snapshots();
        let snap_after = snaps_after
            .iter()
            .find(|s| s.id == task_id)
            .expect("snapshot with stream");
        assert!(snap_after.stream_url.is_some());
        assert!(snap_after.piece_states.iter().all(|p| matches!(
            p,
            anineko_core::PieceState::Downloaded | anineko_core::PieceState::StreamWindow
        )));

        engine.remove_async(&task_id, false).await.expect("remove");
        engine.shutdown().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn end_to_end_manager_stream_bridge_lru_protection_and_hardlink() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        use tokio::net::{TcpListener, TcpStream};

        let root = unique_temp_root("e2e-flow");
        let paths = AppPaths::from_root(root.clone());

        // Stand up a local HTTP server serving a 64 KiB video fixture.
        let payload: Arc<Vec<u8>> =
            Arc::new((0..64 * 1024).map(|i| ((i * 7) % 251) as u8).collect());
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let srv_addr = listener.local_addr().expect("addr");
        let p_srv = Arc::clone(&payload);
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let p = Arc::clone(&p_srv);
                tokio::spawn(async move {
                    let (r, mut w) = s.split();
                    let mut br = BufReader::new(r);
                    let mut req_line = String::new();
                    if br.read_line(&mut req_line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let method = req_line.split_whitespace().next().unwrap_or("");
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if br.read_line(&mut line).await.unwrap_or(0) == 0
                            || line == "\r\n"
                            || line == "\n"
                        {
                            break;
                        }
                    }
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                        p.len()
                    );
                    let _ = w.write_all(hdr.as_bytes()).await;
                    if method != "HEAD" {
                        let _ = w.write_all(&p).await;
                    }
                });
            }
        });

        let mut cfg =
            DownloadManagerConfig::from_app_paths(paths.clone(), DownloadSettings::default());
        cfg.enable_torrent_engine = false;
        cfg.enable_stream_bridge = true;
        cfg.snapshot_interval = Duration::from_millis(50);

        let handle = DownloadManager::start(cfg).await.expect("start manager");
        let task_id = handle
            .add_http(
                AddDownloadRequest {
                    uri: format!("http://{srv_addr}/frieren_ep09.mkv"),
                    save_dir: PathBuf::new(),
                    intent: StorageIntent::StreamCache,
                    subject_id: Some(400_602),
                    episode_number: Some(9.0),
                    start_paused: false,
                    ..AddDownloadRequest::default()
                },
                Some(2),
            )
            .await
            .expect("enqueue http");

        // Wait for download completion.
        for _ in 0..80 {
            let snap = handle.latest_snapshot();
            if snap
                .tasks
                .iter()
                .any(|t| t.id == task_id && t.state == DownloadState::Completed)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Start local Range streaming and verify HTTP 206 Partial Content.
        let stream_url = handle
            .start_streaming(task_id.clone(), 0)
            .await
            .expect("start streaming");
        let parsed = url::Url::parse(&stream_url).expect("parse stream url");
        let bridge_addr = format!(
            "{}:{}",
            parsed.host_str().expect("host"),
            parsed.port().expect("port")
        );
        let mut conn = TcpStream::connect(&bridge_addr)
            .await
            .expect("connect bridge");
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=4096-8191\r\n\r\n",
            parsed.path()
        );
        conn.write_all(req.as_bytes()).await.expect("write req");
        let mut resp = Vec::new();
        conn.read_to_end(&mut resp).await.expect("read resp");
        let sep = resp.windows(4).position(|w| w == b"\r\n\r\n").expect("sep");
        let hdrs = String::from_utf8_lossy(&resp[..sep]);
        assert!(hdrs.starts_with("HTTP/1.1 206 Partial Content"));
        assert_eq!(&resp[sep + 4..], &payload[4096..=8191]);

        // Stop streaming, promote to permanent library, and create NTFS hardlink.
        handle
            .stop_streaming(task_id.clone())
            .await
            .expect("stop streaming");
        let _ = handle
            .promote_to_permanent(task_id.clone())
            .await
            .expect("promote");
        let outcome = handle
            .hardlink_to_library(
                task_id.clone(),
                0,
                "葬送的芙莉莲".to_owned(),
                1,
                9.0,
                Some("LoliHouse".to_owned()),
            )
            .await
            .expect("hardlink");
        assert!(matches!(outcome, ArchiveOutcome::Hardlinked { .. }));
        assert_eq!(
            std::fs::read(outcome.target_path()).expect("read linked"),
            *payload
        );

        let final_snap = handle.latest_snapshot();
        assert!(!final_snap.speed_history.is_empty());
        assert!(final_snap.speed_history.len() <= MAX_GLOBAL_SPEED_SAMPLES);
        let task_snap = final_snap
            .tasks
            .iter()
            .find(|t| t.id == task_id)
            .expect("task present");
        assert_eq!(task_snap.intent, StorageIntent::PermanentLibrary);
        assert!(task_snap.hardlink_target.is_some());

        handle.shutdown().await;
        server.abort();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn live_librqbit_torrent_streams_206_partial_content_via_local_bridge() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpStream;

        let root = unique_temp_root("rqbit-stream");
        let paths = AppPaths::from_root(root.clone());
        let seed_dir = root.join("seed");
        std::fs::create_dir_all(&seed_dir).expect("mkdir seed");

        let payload: Vec<u8> = (0..64 * 1024).map(|i| ((i * 13) % 241) as u8).collect();
        let media_path = seed_dir.join("[ANi] Dungeon Meshi - 06 [1080P].mkv");
        std::fs::write(&media_path, &payload).expect("write fixture");

        let mut cfg =
            DownloadManagerConfig::from_app_paths(paths.clone(), DownloadSettings::default());
        cfg.enable_torrent_engine = true;
        cfg.enable_stream_bridge = true;
        cfg.torrent_engine_config = Some(LibrqbitEngineConfig {
            default_output_dir: seed_dir.clone(),
            enable_dht: false,
            enable_upnp: false,
            disable_trackers: true,
            disable_local_service_discovery: true,
            fastresume: false,
            persistence_dir: None,
            enable_listener: false,
            initial_limits: EffectiveRateLimit::unlimited(),
            socks5_proxy_url: None,
        });

        let handle = DownloadManager::start(cfg).await.expect("start manager");

        // Build a valid torrent file for `media_path` using librqbit's helper.
        let created = librqbit::create_torrent(
            &media_path,
            librqbit::CreateTorrentOptions::default(),
            &librqbit::spawn_utils::BlockingSpawner::new(1),
        )
        .await
        .expect("create torrent");
        let torrent_bytes = created.as_bytes().expect("bytes").to_vec();

        // Point save_dir at `seed_dir` so all pieces verify complete immediately and can stream live!
        let task_id = handle
            .add_torrent_bytes(
                torrent_bytes,
                AddDownloadRequest {
                    uri: "local://dungeon-meshi-06.torrent".to_owned(),
                    save_dir: seed_dir.clone(),
                    intent: StorageIntent::StreamCache,
                    subject_id: Some(395_490),
                    episode_number: Some(6.0),
                    start_paused: false,
                    ..AddDownloadRequest::default()
                },
                None,
            )
            .await
            .expect("add torrent");

        // Wait for initial check to finish.
        for _ in 0..40 {
            let snap = handle.latest_snapshot();
            if snap
                .tasks
                .iter()
                .any(|t| t.id == task_id && t.downloaded_bytes == payload.len() as u64)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let stream_url = handle
            .start_streaming(task_id.clone(), 0)
            .await
            .expect("start torrent stream");
        let parsed = url::Url::parse(&stream_url).expect("parse url");
        let bridge_addr = format!(
            "{}:{}",
            parsed.host_str().expect("host"),
            parsed.port().expect("port")
        );

        let mut conn = TcpStream::connect(&bridge_addr)
            .await
            .expect("connect bridge");
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=2048-6143\r\n\r\n",
            parsed.path()
        );
        conn.write_all(req.as_bytes()).await.expect("write req");
        let mut resp = Vec::new();
        conn.read_to_end(&mut resp).await.expect("read resp");
        let sep = resp.windows(4).position(|w| w == b"\r\n\r\n").expect("sep");
        let hdrs = String::from_utf8_lossy(&resp[..sep]);
        assert!(hdrs.starts_with("HTTP/1.1 206 Partial Content"));
        assert!(hdrs.contains("Content-Range: bytes 2048-6143/65536"));
        assert_eq!(&resp[sep + 4..], &payload[2048..=6143]);

        handle.shutdown().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn snapshot_revision_stays_stable_when_idle_and_deduplicates_clones() {
        let root = unique_temp_root("revision-idle");
        let paths = AppPaths::from_root(root.clone());

        let mut cfg =
            DownloadManagerConfig::from_app_paths(paths.clone(), DownloadSettings::default());
        cfg.enable_torrent_engine = false;
        cfg.enable_stream_bridge = false;
        cfg.snapshot_interval = Duration::from_millis(50);

        let handle = DownloadManager::start(cfg).await.expect("start manager");
        let initial_rev = handle.snapshot_revision();
        assert_eq!(initial_rev, 1);

        // First poll with last_rev = 0 receives initial snapshot and updates last_rev.
        let mut last_rev = 0;
        let snap1 = handle
            .latest_snapshot_if_newer(&mut last_rev)
            .expect("initial snapshot must be returned");
        assert_eq!(snap1.revision, initial_rev);
        assert_eq!(last_rev, initial_rev);
        assert!(snap1.tasks.is_empty());

        // Second immediate poll returns None without cloning.
        assert!(handle.latest_snapshot_if_newer(&mut last_rev).is_none());

        // Multiple periodic ticks while completely idle must NOT bump revision!
        tokio::time::sleep(Duration::from_millis(220)).await;
        assert_eq!(
            handle.snapshot_revision(),
            initial_rev,
            "idle manager must keep snapshot_revision constant"
        );
        assert!(handle.latest_snapshot_if_newer(&mut last_rev).is_none());

        // Speed-limit mutation bumps revision once and delivers the new snapshot.
        handle
            .set_speed_mode(SpeedLimitMode::Manual, Some(4096), Some(512), None)
            .await
            .expect("set speed mode");
        let rev_after_speed = handle.snapshot_revision();
        assert!(rev_after_speed > initial_rev);
        let snap2 = handle
            .latest_snapshot_if_newer(&mut last_rev)
            .expect("speed change must produce newer snapshot");
        assert_eq!(snap2.revision, rev_after_speed);
        assert_eq!(last_rev, rev_after_speed);
        assert_eq!(snap2.speed_limit_mode, SpeedLimitMode::Manual);
        assert!(handle.latest_snapshot_if_newer(&mut last_rev).is_none());

        // Adding a paused task bumps revision, then staying paused does NOT bump on idle ticks.
        let task_id = handle
            .add_http(
                AddDownloadRequest {
                    uri: "https://example.invalid/anime/frieren_02.mkv".to_owned(),
                    save_dir: PathBuf::new(),
                    intent: StorageIntent::StreamCache,
                    subject_id: Some(400_602),
                    episode_number: Some(2.0),
                    start_paused: true,
                    ..AddDownloadRequest::default()
                },
                Some(2),
            )
            .await
            .expect("add paused http task");
        let rev_after_add = handle.snapshot_revision();
        assert!(rev_after_add > rev_after_speed);
        let snap3 = handle
            .latest_snapshot_if_newer(&mut last_rev)
            .expect("add task must produce newer snapshot");
        assert_eq!(snap3.tasks.len(), 1);
        assert_eq!(snap3.tasks[0].id, task_id);

        tokio::time::sleep(Duration::from_millis(180)).await;
        assert_eq!(
            handle.snapshot_revision(),
            rev_after_add,
            "paused task with no state changes must not bump revision on idle ticks"
        );
        assert!(handle.latest_snapshot_if_newer(&mut last_rev).is_none());

        // Removing the task bumps revision again.
        handle.remove(task_id, true).await.expect("remove task");
        let rev_after_remove = handle.snapshot_revision();
        assert!(rev_after_remove > rev_after_add);
        let snap4 = handle
            .latest_snapshot_if_newer(&mut last_rev)
            .expect("remove task must produce newer snapshot");
        assert!(snap4.tasks.is_empty());
        assert_eq!(last_rev, rev_after_remove);

        handle.shutdown().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn storage_domains_ignores_unexpanded_env_paths_and_clear_stream_cache_evicts_all() {
        let root = std::env::temp_dir().join(format!(
            "anineko-dl-clear-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let paths = AppPaths::from_root(root.clone());
        let settings = DownloadSettings {
            stream_cache_dir: r"%LOCALAPPDATA%\Anineko\stream_cache".into(),
            permanent_library_dir: r"%USERPROFILE%\Anime".into(),
            ..Default::default()
        };

        let mut cfg = DownloadManagerConfig::from_app_paths(paths.clone(), settings);
        cfg.enable_torrent_engine = false;
        cfg.enable_stream_bridge = false;
        let domains = cfg.storage_domains();
        assert_eq!(domains.stream_cache_dir, paths.stream_cache_dir());
        assert_eq!(
            domains.permanent_library_dir,
            paths.default_permanent_library_dir()
        );

        let handle = DownloadManager::start(cfg).await.expect("start manager");
        let stale_cache = paths.stream_cache_dir().join("stale-ep01.mkv");
        std::fs::write(&stale_cache, vec![1u8; 4096]).expect("write cache file");
        assert!(stale_cache.exists());

        let report = handle
            .clear_stream_cache()
            .await
            .expect("clear stream cache");
        assert_eq!(report.evicted_bytes, 4096);
        assert!(!stale_cache.exists());

        handle.shutdown().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn update_storage_domains_routes_new_tasks_and_updates_quota() {
        let root = unique_temp_root("update-domains");
        let paths = AppPaths::from_root(root.clone());
        let mut cfg =
            DownloadManagerConfig::from_app_paths(paths.clone(), DownloadSettings::default());
        cfg.enable_torrent_engine = false;
        cfg.enable_stream_bridge = false;

        let handle = DownloadManager::start(cfg).await.expect("start manager");

        let new_cache = root.join("custom_cache");
        let new_perm = root.join("custom_perm");
        let custom_quota = 50u64 * 1024 * 1024 * 1024;
        handle
            .update_storage_domains(
                Some(new_cache.clone()),
                Some(new_perm.clone()),
                Some(custom_quota),
            )
            .await
            .expect("update storage domains");

        assert!(new_cache.is_dir());
        assert!(new_perm.is_dir());

        let snap = handle.latest_snapshot();
        assert_eq!(snap.stream_cache_quota_bytes, custom_quota);

        let task_id = handle
            .add_http(
                AddDownloadRequest {
                    uri: "https://example.invalid/anime/ep01.mkv".to_owned(),
                    save_dir: PathBuf::new(),
                    intent: StorageIntent::StreamCache,
                    subject_id: Some(400_602),
                    episode_number: Some(1.0),
                    start_paused: true,
                    ..AddDownloadRequest::default()
                },
                Some(2),
            )
            .await
            .expect("add http task");

        let snap2 = handle.latest_snapshot();
        let task = snap2
            .tasks
            .iter()
            .find(|t| t.id == task_id)
            .expect("added task present");
        assert!(
            PathBuf::from(&task.save_dir).starts_with(&new_cache),
            "new task save_dir {:?} should be inside updated cache dir {:?}",
            task.save_dir,
            new_cache
        );

        handle.shutdown().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
