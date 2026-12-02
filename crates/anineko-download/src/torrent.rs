//! Pure-Rust BitTorrent engine implementation backed by `librqbit = "9.1.0"`.

use crate::speed::EffectiveRateLimit;
use crate::stream_bridge::PieceScheduler;
use crate::{AddDownloadRequest, DownloadError, TorrentEngine};
use anineko_core::parser::parse_anime_title;
use anineko_core::{
    DownloadBackendKind, DownloadFileEntry, DownloadId, DownloadState, DownloadTaskSnapshot,
    FilePriority, PeerInfo, PieceState, SpeedSample, StorageIntent, TrackerInfo,
};
use librqbit::api::TorrentIdOrHash;
use librqbit::dht::Id20;
use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, Api, ConnectionOptions, DhtSessionConfig,
    ListenerOptions, Magnet, ManagedTorrent, Session, SessionOptions, SessionPersistenceConfig,
    TorrentStatsState,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_TASK_SPEED_SAMPLES: usize = 60;

/// Configuration for bootstrapping a pure-Rust [`LibrqbitEngine`].
#[derive(Debug, Clone)]
pub struct LibrqbitEngineConfig {
    pub default_output_dir: PathBuf,
    pub enable_dht: bool,
    pub enable_upnp: bool,
    pub disable_trackers: bool,
    pub disable_local_service_discovery: bool,
    pub fastresume: bool,
    pub persistence_dir: Option<PathBuf>,
    pub enable_listener: bool,
    pub initial_limits: EffectiveRateLimit,
    pub socks5_proxy_url: Option<String>,
}

impl Default for LibrqbitEngineConfig {
    fn default() -> Self {
        Self {
            default_output_dir: std::env::temp_dir().join("anineko-torrents"),
            enable_dht: true,
            enable_upnp: true,
            disable_trackers: false,
            disable_local_service_discovery: false,
            fastresume: true,
            persistence_dir: None,
            enable_listener: true,
            initial_limits: EffectiveRateLimit::unlimited(),
            socks5_proxy_url: None,
        }
    }
}

/// Metadata attached to a live `librqbit` torrent for Anineko's domain model and streaming bridge.
#[derive(Clone)]
struct TorrentTaskMeta {
    librqbit_id: usize,
    intent: StorageIntent,
    subject_id: Option<u64>,
    episode_number: Option<f32>,
    source_uri: String,
    save_dir: PathBuf,
    hardlink_target: Option<String>,
    stream_url: Option<String>,
    file_priorities: HashMap<usize, FilePriority>,
    speed_history: VecDeque<SpeedSample>,
    scheduler: Option<Arc<RwLock<PieceScheduler>>>,
    created_at_unix: u64,
}

/// Information required to mount a torrent file onto [`crate::LocalStreamBridge`].
pub struct TorrentStreamTarget {
    pub handle: Arc<ManagedTorrent>,
    pub file_idx: usize,
    pub file_offset_in_torrent: u64,
    pub file_len: u64,
    pub piece_length: u32,
    pub total_pieces: u32,
    pub file_name: String,
}

/// Pure-Rust `librqbit` engine implementing [`TorrentEngine`].
pub struct LibrqbitEngine {
    session: Arc<Session>,
    api: Api,
    runtime: tokio::runtime::Handle,
    tasks: RwLock<HashMap<DownloadId, TorrentTaskMeta>>,
    id_counter: AtomicU64,
}

impl LibrqbitEngine {
    /// Initializes a new `librqbit::Session` on the active Tokio runtime.
    pub async fn new(config: LibrqbitEngineConfig) -> Result<Self, DownloadError> {
        std::fs::create_dir_all(&config.default_output_dir)?;

        let dht = config.enable_dht.then_some(DhtSessionConfig {
            bootstrap_addrs: None,
            port: None,
            persistence: None,
        });

        let listen = if config.enable_listener {
            let mut listen_addr = ListenerOptions::default().listen_addr;
            listen_addr.set_port(0);
            Some(ListenerOptions {
                enable_upnp_port_forwarding: config.enable_upnp,
                listen_addr,
                ..ListenerOptions::default()
            })
        } else {
            None
        };

        let persistence = config
            .persistence_dir
            .map(|folder| SessionPersistenceConfig::Json {
                folder: Some(folder),
            });

        let connect = config
            .socks5_proxy_url
            .filter(|s| !s.trim().is_empty())
            .map(|proxy_url| ConnectionOptions {
                proxy_url: Some(proxy_url),
                ..Default::default()
            });

        let session_opts = SessionOptions {
            dht,
            disable_trackers: config.disable_trackers,
            fastresume: config.fastresume,
            persistence,
            listen,
            connect,
            disable_local_service_discovery: config.disable_local_service_discovery,
            ratelimits: LimitsConfig {
                download_bps: config.initial_limits.librqbit_download_bps(),
                upload_bps: config.initial_limits.librqbit_upload_bps(),
            },
            client_name_and_version: Some(format!("Anineko {}", env!("CARGO_PKG_VERSION"))),
            ..SessionOptions::default()
        };

        let session = Session::new_with_opts(config.default_output_dir, session_opts)
            .await
            .map_err(|e| {
                DownloadError::Engine(format!("failed to start librqbit session: {e:#}"))
            })?;

        let api = Api::new(Arc::clone(&session), None);
        let runtime = tokio::runtime::Handle::current();

        Ok(Self {
            session,
            api,
            runtime,
            tasks: RwLock::new(HashMap::new()),
            id_counter: AtomicU64::new(1),
        })
    }

    /// Underlying `librqbit::Session` reference for advanced callers.
    #[must_use]
    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }

    /// Attempts to attach to a torrent already managed by the persisted `librqbit::Session`
    /// without invoking `session.add_torrent` (which would re-resolve magnet metadata over the network).
    pub async fn try_attach_existing_torrent(
        &self,
        request: AddDownloadRequest,
        only_files: Option<Vec<usize>>,
        preferred_task_id: Option<DownloadId>,
    ) -> Option<DownloadId> {
        let info_hash = parse_uri_info_hash(request.uri.trim())?;
        let (librqbit_id, handle) = self.find_managed_torrent(info_hash)?;
        Some(
            self.register_managed_torrent(
                librqbit_id,
                handle,
                request,
                only_files,
                preferred_task_id,
            )
            .await,
        )
    }

    /// Adds a magnet URI, `.torrent` URL, or local `.torrent` file path to the session.
    pub async fn add_torrent(
        &self,
        request: AddDownloadRequest,
        only_files: Option<Vec<usize>>,
        preferred_task_id: Option<DownloadId>,
    ) -> Result<DownloadId, DownloadError> {
        let uri = request.uri.trim();
        if uri.is_empty() {
            return Err(DownloadError::InvalidUri("empty torrent URI".to_owned()));
        }

        if let Some(info_hash) = parse_uri_info_hash(uri)
            && let Some((librqbit_id, handle)) = self.find_managed_torrent(info_hash)
        {
            return Ok(self
                .register_managed_torrent(
                    librqbit_id,
                    handle,
                    request,
                    only_files,
                    preferred_task_id,
                )
                .await);
        }

        std::fs::create_dir_all(&request.save_dir)?;

        let add_source = if uri.starts_with("magnet:")
            || uri.starts_with("http://")
            || uri.starts_with("https://")
            || (uri.len() == 40 && uri.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            AddTorrent::from_url(uri.to_owned())
        } else {
            let local_path = Path::new(uri);
            if !local_path.is_file() {
                return Err(DownloadError::InvalidUri(format!(
                    "unsupported torrent URI or missing .torrent file: {uri}"
                )));
            }
            let bytes = tokio::fs::read(local_path).await?;
            AddTorrent::from_bytes(bytes)
        };

        let opts = AddTorrentOptions {
            paused: request.start_paused,
            only_files: only_files.clone(),
            overwrite: true,
            output_folder: Some(request.save_dir.to_string_lossy().into_owned()),
            ..AddTorrentOptions::default()
        };

        let resp = self
            .session
            .add_torrent(add_source, Some(opts))
            .await
            .map_err(|e| DownloadError::Engine(format!("librqbit add_torrent failed: {e:#}")))?;

        let (librqbit_id, handle) = match resp {
            AddTorrentResponse::Added(id, h) | AddTorrentResponse::AlreadyManaged(id, h) => (id, h),
            AddTorrentResponse::ListOnly(_) => {
                return Err(DownloadError::Engine(
                    "unexpected ListOnly response from librqbit".to_owned(),
                ));
            }
        };

        Ok(self
            .register_managed_torrent(librqbit_id, handle, request, only_files, preferred_task_id)
            .await)
    }

    fn find_managed_torrent(&self, info_hash: Id20) -> Option<(usize, Arc<ManagedTorrent>)> {
        self.session.with_torrents(|iter| {
            for (id, t) in iter {
                if t.info_hash() == info_hash {
                    return Some((id, t.clone()));
                }
            }
            None
        })
    }

    async fn register_managed_torrent(
        &self,
        librqbit_id: usize,
        handle: Arc<ManagedTorrent>,
        request: AddDownloadRequest,
        only_files: Option<Vec<usize>>,
        preferred_task_id: Option<DownloadId>,
    ) -> DownloadId {
        if request.start_paused && !handle.is_paused() {
            let _ = self.session.pause(&handle).await;
        }

        let task_id = preferred_task_id.unwrap_or_else(|| {
            let seq = self.id_counter.fetch_add(1, Ordering::Relaxed);
            DownloadId::new(format!("bt-{seq}"))
        });

        let mut file_priorities = HashMap::new();
        if let Some(selected) = &only_files {
            let file_count = handle
                .with_metadata(|m| m.file_infos.len())
                .unwrap_or_default();
            let selected_set: HashSet<usize> = selected.iter().copied().collect();
            for idx in 0..file_count {
                let prio = if selected_set.contains(&idx) {
                    FilePriority::Normal
                } else {
                    FilePriority::Skip
                };
                file_priorities.insert(idx, prio);
            }
        }

        let meta = TorrentTaskMeta {
            librqbit_id,
            intent: request.intent,
            subject_id: request.subject_id,
            episode_number: request.episode_number,
            source_uri: request.uri,
            save_dir: request.save_dir,
            hardlink_target: None,
            stream_url: None,
            file_priorities,
            speed_history: VecDeque::with_capacity(MAX_TASK_SPEED_SAMPLES),
            scheduler: None,
            created_at_unix: unix_now_secs(),
        };

        if let Ok(mut guard) = self.tasks.write() {
            guard.insert(task_id.clone(), meta);
        }

        task_id
    }

    /// Adds a torrent directly from raw `.torrent` bencoded bytes (handy for local tests & drag-drop).
    pub async fn add_torrent_bytes(
        &self,
        bytes: Vec<u8>,
        request: AddDownloadRequest,
        only_files: Option<Vec<usize>>,
        preferred_task_id: Option<DownloadId>,
    ) -> Result<DownloadId, DownloadError> {
        std::fs::create_dir_all(&request.save_dir)?;

        let opts = AddTorrentOptions {
            paused: request.start_paused,
            only_files,
            overwrite: true,
            output_folder: Some(request.save_dir.to_string_lossy().into_owned()),
            ..AddTorrentOptions::default()
        };

        let resp = self
            .session
            .add_torrent(AddTorrent::from_bytes(bytes), Some(opts))
            .await
            .map_err(|e| {
                DownloadError::Engine(format!("librqbit add_torrent_bytes failed: {e:#}"))
            })?;

        let (librqbit_id, _handle) = match resp {
            AddTorrentResponse::Added(id, h) | AddTorrentResponse::AlreadyManaged(id, h) => (id, h),
            AddTorrentResponse::ListOnly(_) => {
                return Err(DownloadError::Engine(
                    "unexpected ListOnly response".to_owned(),
                ));
            }
        };

        let task_id = preferred_task_id.unwrap_or_else(|| {
            let seq = self.id_counter.fetch_add(1, Ordering::Relaxed);
            DownloadId::new(format!("bt-{seq}"))
        });

        let meta = TorrentTaskMeta {
            librqbit_id,
            intent: request.intent,
            subject_id: request.subject_id,
            episode_number: request.episode_number,
            source_uri: request.uri,
            save_dir: request.save_dir,
            hardlink_target: None,
            stream_url: None,
            file_priorities: HashMap::new(),
            speed_history: VecDeque::with_capacity(MAX_TASK_SPEED_SAMPLES),
            scheduler: None,
            created_at_unix: unix_now_secs(),
        };

        if let Ok(mut guard) = self.tasks.write() {
            guard.insert(task_id.clone(), meta);
        }

        Ok(task_id)
    }

    /// Async pause for callers already executing inside Tokio.
    pub async fn pause_async(&self, id: &DownloadId) -> Result<(), DownloadError> {
        let librqbit_id = self.resolve_librqbit_id(id)?;
        let handle = self
            .session
            .get(TorrentIdOrHash::Id(librqbit_id))
            .ok_or_else(|| DownloadError::NotFound(id.clone()))?;
        if handle.is_paused() {
            return Ok(());
        }
        self.session
            .pause(&handle)
            .await
            .map_err(|e| DownloadError::Engine(format!("pause failed: {e:#}")))
    }

    /// Async resume for callers already executing inside Tokio.
    pub async fn resume_async(&self, id: &DownloadId) -> Result<(), DownloadError> {
        let librqbit_id = self.resolve_librqbit_id(id)?;
        let handle = self
            .session
            .get(TorrentIdOrHash::Id(librqbit_id))
            .ok_or_else(|| DownloadError::NotFound(id.clone()))?;
        let is_errored = handle.stats().error.is_some();
        if !handle.is_paused() && !is_errored {
            return Ok(());
        }
        self.session
            .unpause(&handle)
            .await
            .map_err(|e| DownloadError::Engine(format!("resume failed: {e:#}")))
    }

    /// Async remove for callers already executing inside Tokio.
    pub async fn remove_async(
        &self,
        id: &DownloadId,
        delete_files: bool,
    ) -> Result<(), DownloadError> {
        let librqbit_id = self.resolve_librqbit_id(id)?;
        let res = self
            .session
            .delete(TorrentIdOrHash::Id(librqbit_id), delete_files)
            .await
            .map_err(|e| DownloadError::Engine(format!("remove failed: {e:#}")));
        if let Ok(mut guard) = self.tasks.write() {
            guard.remove(id);
        }
        res
    }

    /// Async file-priority update (`FilePriority::Skip` excludes the file via `update_only_files`).
    pub async fn set_file_priority_async(
        &self,
        id: &DownloadId,
        file_index: usize,
        priority: FilePriority,
    ) -> Result<(), DownloadError> {
        let librqbit_id = self.resolve_librqbit_id(id)?;
        let handle = self
            .session
            .get(TorrentIdOrHash::Id(librqbit_id))
            .ok_or_else(|| DownloadError::NotFound(id.clone()))?;

        let file_count = handle
            .with_metadata(|m| m.file_infos.len())
            .map_err(|e| DownloadError::Engine(format!("metadata unavailable: {e:#}")))?;

        if file_index >= file_count {
            return Err(DownloadError::Engine(format!(
                "file index {file_index} out of range (total {file_count})"
            )));
        }

        let selected: HashSet<usize> = {
            let mut guard = self
                .tasks
                .write()
                .map_err(|_| DownloadError::Engine("task metadata lock poisoned".to_owned()))?;
            let meta = guard
                .get_mut(id)
                .ok_or_else(|| DownloadError::NotFound(id.clone()))?;
            meta.file_priorities.insert(file_index, priority);
            (0..file_count)
                .filter(|idx| {
                    meta.file_priorities
                        .get(idx)
                        .copied()
                        .unwrap_or(FilePriority::Normal)
                        != FilePriority::Skip
                })
                .collect()
        };

        self.session
            .update_only_files(&handle, &selected)
            .await
            .map_err(|e| DownloadError::Engine(format!("update_only_files failed: {e:#}")))
    }

    /// Updates global download/upload bandwidth limits directly inside `librqbit::Session`.
    pub fn set_rate_limits(&self, limits: EffectiveRateLimit) {
        self.session
            .ratelimits
            .set_download_bps(limits.librqbit_download_bps());
        self.session
            .ratelimits
            .set_upload_bps(limits.librqbit_upload_bps());
    }

    /// Returns the total number of routing table nodes discovered by DHT (IPv4 + IPv6).
    #[must_use]
    pub fn dht_node_count(&self) -> u32 {
        self.api
            .api_dht_stats()
            .map(|stats| (stats.routing_table_size + stats.routing_table_size_v6) as u32)
            .unwrap_or(0)
    }

    /// Resolves a torrent file's handle and byte-layout metadata for [`crate::LocalStreamBridge`].
    pub fn stream_target(
        &self,
        id: &DownloadId,
        file_idx: usize,
    ) -> Result<TorrentStreamTarget, DownloadError> {
        let librqbit_id = self.resolve_librqbit_id(id)?;
        let handle = self
            .session
            .get(TorrentIdOrHash::Id(librqbit_id))
            .ok_or_else(|| DownloadError::NotFound(id.clone()))?;

        let (file_offset_in_torrent, file_len, piece_length, total_pieces, file_name) = handle
            .with_metadata(|meta| {
                let fi = meta.file_infos.get(file_idx)?;
                let lengths = meta.lengths();
                Some((
                    fi.offset_in_torrent,
                    fi.len,
                    lengths.default_piece_length(),
                    lengths.total_pieces(),
                    fi.relative_filename.to_string_lossy().into_owned(),
                ))
            })
            .map_err(|e| DownloadError::Engine(format!("torrent metadata not resolved: {e:#}")))?
            .ok_or_else(|| {
                DownloadError::Engine(format!("file index {file_idx} not found in torrent"))
            })?;

        Ok(TorrentStreamTarget {
            handle,
            file_idx,
            file_offset_in_torrent,
            file_len,
            piece_length,
            total_pieces,
            file_name,
        })
    }

    /// Attaches an active sequential [`PieceScheduler`] and stream URL to a torrent task so its
    /// [`DownloadTaskSnapshot::piece_states`] highlights the live playback window.
    pub fn attach_stream_scheduler(
        &self,
        id: &DownloadId,
        stream_url: String,
        scheduler: Arc<RwLock<PieceScheduler>>,
    ) {
        if let Ok(mut guard) = self.tasks.write()
            && let Some(meta) = guard.get_mut(id)
        {
            meta.stream_url = Some(stream_url);
            meta.scheduler = Some(scheduler);
        }
    }

    /// Updates stored intent / save directory metadata (e.g. after promoting from `StreamCache`).
    pub fn update_storage_domain(
        &self,
        id: &DownloadId,
        intent: StorageIntent,
        new_save_dir: PathBuf,
    ) {
        if let Ok(mut guard) = self.tasks.write()
            && let Some(meta) = guard.get_mut(id)
        {
            meta.intent = intent;
            meta.save_dir = new_save_dir;
        }
    }

    /// Records a completed NTFS hardlink archive destination on the task snapshot.
    pub fn set_hardlink_target(&self, id: &DownloadId, target: String) {
        if let Ok(mut guard) = self.tasks.write()
            && let Some(meta) = guard.get_mut(id)
        {
            meta.hardlink_target = Some(target);
        }
    }

    /// Resolves the absolute on-disk path of `file_idx` inside a managed torrent.
    pub fn file_disk_path(
        &self,
        id: &DownloadId,
        file_idx: usize,
    ) -> Result<PathBuf, DownloadError> {
        let librqbit_id = self.resolve_librqbit_id(id)?;
        let handle = self
            .session
            .get(TorrentIdOrHash::Id(librqbit_id))
            .ok_or_else(|| DownloadError::NotFound(id.clone()))?;
        let base = handle.output_folder().to_path_buf();
        let rel = handle
            .with_metadata(|m| {
                m.file_infos
                    .get(file_idx)
                    .map(|fi| fi.relative_filename.clone())
            })
            .map_err(|e| DownloadError::Engine(format!("metadata unavailable: {e:#}")))?
            .ok_or_else(|| DownloadError::Engine(format!("file index {file_idx} out of range")))?;
        Ok(base.join(rel))
    }

    /// Returns `true` if `id` is managed by this `LibrqbitEngine`.
    #[must_use]
    pub fn contains_task(&self, id: &DownloadId) -> bool {
        self.tasks
            .read()
            .map(|g| g.contains_key(id))
            .unwrap_or(false)
    }

    /// Gracefully stops the underlying `librqbit::Session`.
    pub async fn shutdown(&self) {
        self.session.stop().await;
    }

    fn resolve_librqbit_id(&self, id: &DownloadId) -> Result<usize, DownloadError> {
        self.tasks
            .read()
            .map_err(|_| DownloadError::Engine("task lock poisoned".to_owned()))?
            .get(id)
            .map(|m| m.librqbit_id)
            .ok_or_else(|| DownloadError::NotFound(id.clone()))
    }

    fn run_blocking_future<F, T>(&self, fut: F) -> T
    where
        F: std::future::Future<Output = T> + Send,
        T: Send,
    {
        if let Ok(current) = tokio::runtime::Handle::try_current() {
            match current.runtime_flavor() {
                tokio::runtime::RuntimeFlavor::MultiThread => {
                    tokio::task::block_in_place(|| current.block_on(fut))
                }
                _ => {
                    let handle = self.runtime.clone();
                    std::thread::scope(|s| s.spawn(move || handle.block_on(fut)).join())
                        .expect("librqbit bridge thread panicked")
                }
            }
        } else {
            self.runtime.block_on(fut)
        }
    }

    fn build_snapshot(
        &self,
        task_id: &DownloadId,
        meta: &mut TorrentTaskMeta,
    ) -> Option<DownloadTaskSnapshot> {
        let handle = self.session.get(TorrentIdOrHash::Id(meta.librqbit_id))?;
        let stats = handle.stats();

        let (download_bps, upload_bps, connected_peers, connected_seeds) = match &stats.live {
            Some(live) => (
                live.download_speed.as_bytes(),
                live.upload_speed.as_bytes(),
                live.snapshot.peer_stats.live,
                live.snapshot.peer_stats.live_seeders,
            ),
            None => (0, 0, 0, 0),
        };

        let state = match stats.state {
            TorrentStatsState::Initializing { paused: true } => DownloadState::Paused,
            TorrentStatsState::Initializing { paused: false } => DownloadState::Checking,
            TorrentStatsState::Paused => {
                if stats.finished {
                    DownloadState::Completed
                } else {
                    DownloadState::Paused
                }
            }
            TorrentStatsState::Live => {
                if stats.finished {
                    DownloadState::Seeding
                } else {
                    DownloadState::Downloading
                }
            }
            TorrentStatsState::Error => DownloadState::Error,
        };

        let progress = if stats.total_bytes == 0 {
            0.0
        } else {
            (stats.progress_bytes as f64 / stats.total_bytes as f64).clamp(0.0, 1.0) as f32
        };

        let eta_secs =
            if !stats.finished && download_bps > 0 && stats.total_bytes > stats.progress_bytes {
                Some((stats.total_bytes - stats.progress_bytes) / download_bps)
            } else {
                None
            };

        let ratio = if stats.progress_bytes == 0 {
            0.0
        } else {
            (stats.uploaded_bytes as f64 / stats.progress_bytes as f64) as f32
        };

        let (total_pieces, piece_length, files) = handle
            .with_metadata(|md| {
                let lengths = md.lengths();
                let files: Vec<DownloadFileEntry> = md
                    .file_infos
                    .iter()
                    .enumerate()
                    .map(|(idx, fi)| {
                        let rel = fi.relative_filename.to_string_lossy().into_owned();
                        let downloaded_bytes = stats
                            .file_progress
                            .get(idx)
                            .copied()
                            .unwrap_or(0)
                            .min(fi.len);
                        let priority = meta
                            .file_priorities
                            .get(&idx)
                            .copied()
                            .unwrap_or(FilePriority::Normal);
                        let is_video = is_video_filename(&rel);
                        let parsed_episode = if is_video {
                            parse_anime_title(&rel).episode
                        } else {
                            None
                        };
                        DownloadFileEntry {
                            index: idx,
                            relative_path: rel,
                            size_bytes: fi.len,
                            downloaded_bytes,
                            priority,
                            is_video,
                            parsed_episode,
                        }
                    })
                    .collect();
                (
                    lengths.total_pieces(),
                    lengths.default_piece_length(),
                    files,
                )
            })
            .unwrap_or_else(|_| (0, 0, Vec::new()));

        let mut piece_states = match self
            .api
            .api_dump_haves(TorrentIdOrHash::Id(meta.librqbit_id))
        {
            Ok((bf, len)) => (0..len as usize)
                .map(|idx| {
                    if bf.get(idx).as_deref().copied().unwrap_or(false) {
                        PieceState::Downloaded
                    } else {
                        PieceState::Missing
                    }
                })
                .collect::<Vec<_>>(),
            Err(_) => vec![PieceState::Missing; total_pieces as usize],
        };

        if let Some(sched) = &meta.scheduler
            && let Ok(guard) = sched.read()
        {
            guard.apply_to_piece_states(&mut piece_states);
        }

        let trackers: Vec<TrackerInfo> = handle
            .shared()
            .trackers
            .iter()
            .map(|url| TrackerInfo {
                url: url.to_string(),
                status: if matches!(state, DownloadState::Downloading | DownloadState::Seeding) {
                    "working".to_owned()
                } else {
                    "idle".to_owned()
                },
                peers: connected_peers,
                seeders: Some(connected_seeds),
                leechers: Some(connected_peers.saturating_sub(connected_seeds)),
                last_announce_secs_ago: None,
            })
            .collect();

        let peers: Vec<PeerInfo> = self
            .api
            .api_peer_stats(TorrentIdOrHash::Id(meta.librqbit_id), Default::default())
            .map(|snap| {
                snap.peers
                    .into_iter()
                    .map(|(addr, p)| PeerInfo {
                        addr,
                        client: p.client_name.unwrap_or_else(|| "Unknown".to_owned()),
                        progress: 0.0,
                        download_bps: p.counters.fetched_bytes,
                        upload_bps: p.counters.uploaded_bytes,
                        flags: format!(
                            "{}{}",
                            p.state,
                            p.conn_kind.map(|k| format!(" {k:?}")).unwrap_or_default()
                        ),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let now_ms = unix_now_ms();
        if meta.speed_history.len() >= MAX_TASK_SPEED_SAMPLES {
            meta.speed_history.pop_front();
        }
        meta.speed_history.push_back(SpeedSample {
            timestamp_ms: now_ms,
            download_bps,
            upload_bps,
        });

        let name = handle
            .name()
            .unwrap_or_else(|| handle.info_hash().as_string());

        Some(DownloadTaskSnapshot {
            id: task_id.clone(),
            name,
            backend: DownloadBackendKind::Librqbit,
            intent: meta.intent,
            state,
            subject_id: meta.subject_id,
            episode_number: meta.episode_number,
            info_hash: Some(handle.info_hash().as_string()),
            source_uri: meta.source_uri.clone(),
            save_dir: meta.save_dir.to_string_lossy().into_owned(),
            hardlink_target: meta.hardlink_target.clone(),
            total_bytes: stats.total_bytes,
            downloaded_bytes: stats.progress_bytes,
            uploaded_bytes: stats.uploaded_bytes,
            download_bps,
            upload_bps,
            progress,
            eta_secs,
            ratio,
            connected_peers,
            connected_seeds,
            total_pieces,
            piece_length,
            piece_states,
            files,
            trackers,
            peers,
            speed_history: meta.speed_history.iter().copied().collect(),
            stream_url: meta.stream_url.clone(),
            error_message: stats.error,
            created_at_unix: meta.created_at_unix,
        })
    }
}

impl TorrentEngine for LibrqbitEngine {
    fn backend_name(&self) -> &'static str {
        "librqbit"
    }

    fn list_snapshots(&self) -> Vec<DownloadTaskSnapshot> {
        let Ok(mut guard) = self.tasks.write() else {
            return Vec::new();
        };
        let mut snapshots = Vec::with_capacity(guard.len());
        let keys: Vec<DownloadId> = guard.keys().cloned().collect();
        for key in keys {
            if let Some(meta) = guard.get_mut(&key)
                && let Some(snap) = self.build_snapshot(&key, meta)
            {
                snapshots.push(snap);
            }
        }
        snapshots.sort_by_key(|s| s.created_at_unix);
        snapshots
    }

    fn pause(&self, id: &DownloadId) -> Result<(), DownloadError> {
        self.run_blocking_future(self.pause_async(id))
    }

    fn resume(&self, id: &DownloadId) -> Result<(), DownloadError> {
        self.run_blocking_future(self.resume_async(id))
    }

    fn remove(&self, id: &DownloadId, delete_files: bool) -> Result<(), DownloadError> {
        self.run_blocking_future(self.remove_async(id, delete_files))
    }

    fn set_file_priority(
        &self,
        id: &DownloadId,
        file_index: usize,
        priority: FilePriority,
    ) -> Result<(), DownloadError> {
        self.run_blocking_future(self.set_file_priority_async(id, file_index, priority))
    }
}

pub(crate) fn is_video_filename(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        ".mkv", ".mp4", ".webm", ".ts", ".m2ts", ".avi", ".mov", ".m4v", ".flv",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn parse_uri_info_hash(uri: &str) -> Option<Id20> {
    let trimmed = uri.trim();
    if trimmed.starts_with("magnet:") {
        return Magnet::parse(trimmed).ok()?.as_id20();
    }
    if trimmed.len() == 40 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut bytes = [0u8; 20];
        for (idx, chunk) in trimmed.as_bytes().as_chunks::<2>().0.iter().enumerate() {
            let hex_pair = std::str::from_utf8(chunk).ok()?;
            bytes[idx] = u8::from_str_radix(hex_pair, 16).ok()?;
        }
        return Some(Id20::new(bytes));
    }
    None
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
    use super::parse_uri_info_hash;

    #[test]
    fn parse_uri_info_hash_supports_base32_hex_magnets_and_bare_hashes() {
        let base32 = "magnet:?xt=urn:btih:BBGGCX4C6HUVO7HDX4IVA2OPHRMRCEDF&tr=http://example.com";
        assert_eq!(
            parse_uri_info_hash(base32).map(|h| h.as_string()),
            Some("084c615f82f1e9577ce3bf115069cf3c59111065".to_owned())
        );

        let hex_magnet = "magnet:?xt=urn:btih:7f52f73e32d2f789740a94c7f13816b17d6f8c20";
        assert_eq!(
            parse_uri_info_hash(hex_magnet).map(|h| h.as_string()),
            Some("7f52f73e32d2f789740a94c7f13816b17d6f8c20".to_owned())
        );

        let bare_hex = "cc6e9b95b1b484d7e808e070f6ac46bf25ffd02c";
        assert_eq!(
            parse_uri_info_hash(bare_hex).map(|h| h.as_string()),
            Some(bare_hex.to_owned())
        );

        assert!(parse_uri_info_hash("https://example.com/test.torrent").is_none());
    }
}
