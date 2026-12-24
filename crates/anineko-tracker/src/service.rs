//! High-level Bangumi tracker service combining [`BangumiClient`], versioned atomic JSON
//! cache persistence (`anineko_core::storage`), secure [`TokenStore`], and graceful offline /
//! unauthenticated fallback to [`anineko_core::demo_catalog`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use anineko_core::storage::{AppPaths, load_json_versioned, save_json_atomic_compact};
use anineko_core::{
    AirDay, BangumiAccountConfig, BangumiSubject, CollectionStatus, DemoCatalog, EpisodeInfo,
    EpisodeStatus, ScheduleDay, demo_catalog,
};
use serde::{Deserialize, Serialize};

use crate::bangumi::{
    BangumiClient, BangumiSort, CollectionUpdateRequest, EpisodeCollectionType, OAuthConfig,
    SearchResult, SearchSort, SearchSubjectsRequest, calendar_to_schedule_days,
    matches_air_date_bounds, recalculate_subject_episode_counts,
};
use crate::token_store::{DefaultTokenStore, MemoryTokenStore, StoredToken, TokenStore};
use crate::{BangumiTracker, TrackerError};

/// Schema version for persisted [`TrackerCache`] files.
pub const TRACKER_CACHE_SCHEMA_VERSION: u32 = 1;

/// Detailed result returned by [`TrackerService::restore_saved_session_status`].
#[derive(Debug, Clone, PartialEq)]
pub enum SessionRestoreOutcome {
    Missing,
    Verified(BangumiAccountConfig),
    OfflineCached {
        account: BangumiAccountConfig,
        reason: String,
    },
}

/// Debounce window for coalescing rapid read-caching disk flushes.
const CACHE_SAVE_DEBOUNCE: Duration = Duration::from_millis(1500);

/// Persisted local cache of Bangumi calendar, subjects, user profile, and offline pending writes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackerCache {
    pub calendar: Vec<(AirDay, Vec<BangumiSubject>)>,
    pub subjects: BTreeMap<u64, BangumiSubject>,
    pub account: BangumiAccountConfig,
    /// Subject collection status updates made while offline awaiting remote sync.
    pub pending_collection_updates: BTreeMap<u64, CollectionStatus>,
    /// Episode check-in updates made while offline awaiting remote sync.
    pub pending_episode_updates: BTreeMap<u64, EpisodeStatus>,
}

impl TrackerCache {
    /// Loads a versioned cache from disk. Missing or corrupt files return a fresh empty cache.
    #[must_use]
    pub fn load_or_default(path: &Path) -> Self {
        match load_json_versioned::<Self>(path, TRACKER_CACHE_SCHEMA_VERSION) {
            Ok(Some(env)) => env.payload,
            Ok(None) | Err(_) => Self::default(),
        }
    }

    /// Saves the cache atomically via `anineko_core::storage::save_json_atomic_compact`.
    pub fn save_atomic(&self, path: &Path) -> Result<(), TrackerError> {
        save_json_atomic_compact(path, TRACKER_CACHE_SCHEMA_VERSION, self)
            .map_err(|err| TrackerError::Storage(err.to_string()))
    }
}

struct ServiceState {
    client: BangumiClient,
    cache: TrackerCache,
    offline_mode: bool,
    cache_dirty: bool,
    last_disk_save: Option<Instant>,
}

/// Thread-safe tracker coordinator for `anineko-app` and UI views.
pub struct TrackerService {
    state: RwLock<ServiceState>,
    cache_path: PathBuf,
    token_store: Arc<dyn TokenStore>,
    demo: DemoCatalog,
}

impl Drop for TrackerService {
    fn drop(&mut self) {
        let _ = self.flush_cache_if_dirty();
    }
}

impl std::fmt::Debug for TrackerService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrackerService")
            .field("cache_path", &self.cache_path)
            .finish()
    }
}

impl TrackerService {
    /// Creates a live-capable [`TrackerService`] using standard [`AppPaths`] and the platform
    /// [`DefaultTokenStore`] (Windows Credential Manager with file fallback).
    #[must_use]
    pub fn with_app_paths(paths: &AppPaths) -> Self {
        let cache_path = paths.cache_dir.join("tracker_cache.json");
        let token_fallback = paths.config_dir.join("bangumi_token.json");
        let token_store: Arc<dyn TokenStore> = Arc::new(DefaultTokenStore::new(token_fallback));
        Self::new(BangumiClient::default(), cache_path, token_store)
    }

    /// Creates a [`TrackerService`] with explicit client, cache file path, and token store.
    #[must_use]
    pub fn new(
        mut client: BangumiClient,
        cache_path: PathBuf,
        token_store: Arc<dyn TokenStore>,
    ) -> Self {
        let mut cache = TrackerCache::load_or_default(&cache_path);

        if let Ok(Some(stored)) = token_store.load()
            && !stored.access_token.trim().is_empty()
        {
            client.set_access_token(Some(stored.access_token.trim().to_owned()));
            cache.account.connected = true;
            if stored.username.is_some() {
                cache.account.username = stored.username;
            }
        } else if client.has_token() {
            cache.account.connected = true;
        } else {
            cache.account = BangumiAccountConfig::default();
        }

        Self {
            state: RwLock::new(ServiceState {
                client,
                cache,
                offline_mode: false,
                cache_dirty: false,
                last_disk_save: None,
            }),
            cache_path,
            token_store,
            demo: demo_catalog(),
        }
    }

    /// Creates an explicitly offline [`TrackerService`] (never performs HTTP calls; uses local
    /// cache with graceful fallback to [`demo_catalog`]). Ideal for offline mode and tests.
    #[must_use]
    pub fn offline_only(cache_path: PathBuf) -> Self {
        let service = Self::new(
            BangumiClient::default(),
            cache_path,
            Arc::new(MemoryTokenStore::default()),
        );
        service.set_offline_mode(true);
        service
    }

    /// Toggles explicit offline mode.
    pub fn set_offline_mode(&self, offline: bool) {
        if let Ok(mut guard) = self.state.write() {
            guard.offline_mode = offline;
        }
    }

    /// Updates the outbound HTTP/SOCKS5 proxy URL for live Bangumi requests.
    pub fn set_proxy(&self, proxy_url: Option<String>) {
        if let Ok(mut guard) = self.state.write() {
            guard.client.set_proxy(proxy_url);
        }
    }

    /// Returns a cloned [`BangumiClient`] reflecting the current token and proxy settings.
    #[must_use]
    pub fn client_snapshot(&self) -> Option<BangumiClient> {
        self.state.read().ok().map(|g| g.client.clone())
    }

    /// Returns whether the service is currently configured in explicit offline mode.
    #[must_use]
    pub fn is_offline_mode(&self) -> bool {
        self.state.read().map(|g| g.offline_mode).unwrap_or(true)
    }

    /// Returns true if a Bangumi Bearer token is currently configured.
    #[must_use]
    pub fn is_authenticated(&self) -> bool {
        self.state
            .read()
            .map(|g| g.client.has_token())
            .unwrap_or(false)
    }

    /// Returns the cached non-secret Bangumi account profile.
    #[must_use]
    pub fn account_config(&self) -> BangumiAccountConfig {
        self.state
            .read()
            .map(|g| g.cache.account.clone())
            .unwrap_or_default()
    }

    /// Returns the path of the versioned cache file.
    #[must_use]
    pub fn cache_path(&self) -> &Path {
        &self.cache_path
    }

    /// Returns cached startup catalog, schedule, and optional authenticated Bangumi account so
    /// both logged-in and logged-out launches can render cached Discover/Schedule data immediately.
    #[must_use]
    pub fn cached_startup_state(
        &self,
    ) -> Option<(BangumiAccountConfig, Vec<BangumiSubject>, Vec<ScheduleDay>)> {
        let guard = self.state.read().ok()?;
        if guard.cache.subjects.is_empty() && guard.cache.calendar.is_empty() {
            return None;
        }
        let authenticated = guard.client.has_token() && guard.cache.account.connected;
        let account = if authenticated {
            guard.cache.account.clone()
        } else {
            BangumiAccountConfig::default()
        };
        let subjects = guard
            .cache
            .subjects
            .values()
            .cloned()
            .map(|mut sub| {
                if !authenticated {
                    sub.collection = None;
                }
                sub
            })
            .collect();
        Some((
            account,
            subjects,
            calendar_to_schedule_days(&guard.cache.calendar),
        ))
    }

    /// Inserts `subject` into the local tracker cache if not yet present so offline check-ins
    /// for items originating from local tracking can enter the pending sync queue cleanly.
    pub fn cache_subject_if_missing(&self, subject: BangumiSubject) {
        let Ok(mut guard) = self.state.write() else {
            return;
        };
        if let std::collections::btree_map::Entry::Vacant(entry) =
            guard.cache.subjects.entry(subject.id)
        {
            entry.insert(subject);
            guard.cache_dirty = true;
        }
    }

    /// Returns cached authenticated Bangumi account, subjects, and schedule so startup
    /// can render immediately while background verification/sync refreshes from network.
    #[must_use]
    pub fn cached_authenticated_state(
        &self,
    ) -> Option<(BangumiAccountConfig, Vec<BangumiSubject>, Vec<ScheduleDay>)> {
        let guard = self.state.read().ok()?;
        if !guard.client.has_token()
            || !guard.cache.account.connected
            || guard.cache.subjects.is_empty()
        {
            return None;
        }
        Some((
            guard.cache.account.clone(),
            guard.cache.subjects.values().cloned().collect(),
            calendar_to_schedule_days(&guard.cache.calendar),
        ))
    }

    /// Returns a snapshot of the in-memory [`TrackerCache`].
    #[must_use]
    pub fn cache_snapshot(&self) -> TrackerCache {
        self.state
            .read()
            .map(|g| g.cache.clone())
            .unwrap_or_default()
    }

    /// Persists the current in-memory cache atomically to disk immediately and clears
    /// any pending dirty flag.
    pub fn save_cache(&self) -> Result<(), TrackerError> {
        let mut guard = self
            .state
            .write()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        guard.cache.save_atomic(&self.cache_path)?;
        guard.cache_dirty = false;
        guard.last_disk_save = Some(Instant::now());
        Ok(())
    }

    /// Flushes any pending debounced cache updates to disk if the cache is dirty.
    ///
    /// Returns `Ok(true)` if an atomic write was performed, or `Ok(false)` when the
    /// in-memory cache was already clean. Also invoked automatically on [`Drop`].
    pub fn flush_cache_if_dirty(&self) -> Result<bool, TrackerError> {
        let mut guard = self
            .state
            .write()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        if !guard.cache_dirty {
            return Ok(false);
        }
        guard.cache.save_atomic(&self.cache_path)?;
        guard.cache_dirty = false;
        guard.last_disk_save = Some(Instant::now());
        Ok(true)
    }

    /// Marks the in-memory cache dirty and persists immediately if no save has happened
    /// yet or at least [`CACHE_SAVE_DEBOUNCE`] (1500ms) has elapsed since the last flush.
    ///
    /// Rapid bursts of read-caching fetches coalesce into a single atomic disk write.
    fn mark_cache_dirty_and_maybe_save(&self) -> Result<bool, TrackerError> {
        let mut guard = self
            .state
            .write()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        guard.cache_dirty = true;
        let should_save = guard
            .last_disk_save
            .is_none_or(|last| last.elapsed() >= CACHE_SAVE_DEBOUNCE);
        if !should_save {
            return Ok(false);
        }
        guard.cache.save_atomic(&self.cache_path)?;
        guard.cache_dirty = false;
        guard.last_disk_save = Some(Instant::now());
        Ok(true)
    }

    /// Reloads cache state from disk into memory.
    pub fn reload_cache(&self) -> Result<(), TrackerError> {
        let loaded =
            load_json_versioned::<TrackerCache>(&self.cache_path, TRACKER_CACHE_SCHEMA_VERSION)
                .map_err(|err| TrackerError::Storage(err.to_string()))?;

        if let Some(env) = loaded {
            let mut guard = self
                .state
                .write()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            guard.cache = env.payload;
            guard.cache_dirty = false;
            guard.last_disk_save = Some(Instant::now());
        }
        Ok(())
    }

    /// Connects a Bangumi account with a Personal Access Token or OAuth2 token.
    ///
    /// When online, strictly validates the token via `GET /v0/me` BEFORE persisting it to
    /// [`TokenStore`] or marking the account as connected. In explicit offline mode (used for
    /// offline tests), stores the token with the provided username without hitting the network.
    pub fn connect_with_token(
        &self,
        mut token: StoredToken,
    ) -> Result<BangumiAccountConfig, TrackerError> {
        let trimmed = token.access_token.trim().to_owned();
        if trimmed.is_empty() {
            return Err(TrackerError::InvalidRequest(
                "Bangumi 访问令牌不能为空".into(),
            ));
        }
        token.access_token = trimmed;

        let (probe_client, offline) = {
            let guard = self
                .state
                .read()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            (
                guard
                    .client
                    .with_updated_token(Some(token.access_token.clone())),
                guard.offline_mode,
            )
        };

        if !offline {
            let profile = probe_client.fetch_me()?;
            token.username = Some(profile.username.clone());
            self.token_store.save(&token)?;

            let account = BangumiAccountConfig::from(&profile);
            {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                guard
                    .client
                    .set_access_token(Some(token.access_token.clone()));
                guard.cache.account = account.clone();
            }
            let _ = self.save_cache();
            return Ok(account);
        }

        self.token_store.save(&token)?;
        let account = {
            let mut guard = self
                .state
                .write()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            guard
                .client
                .set_access_token(Some(token.access_token.clone()));
            guard.cache.account.connected = true;
            if token.username.is_some() {
                guard.cache.account.username = token.username.clone();
            }
            guard.cache.account.clone()
        };
        let _ = self.save_cache();
        Ok(account)
    }

    /// Exchanges an OAuth2 authorization `code` using this service's [`BangumiClient`].
    pub fn exchange_oauth_code(
        &self,
        oauth: &OAuthConfig,
        client_secret: &str,
        code: &str,
    ) -> Result<StoredToken, TrackerError> {
        let (client, offline) = self.client_and_mode()?;
        if offline {
            return Err(TrackerError::Network(
                "cannot exchange OAuth code while in offline mode".into(),
            ));
        }
        client.exchange_oauth_code(oauth, client_secret, code)
    }

    /// Exchanges an OAuth2 authorization `code`, verifies the resulting token against `GET /v0/me`,
    /// persists it in [`TokenStore`], and returns the verified [`BangumiAccountConfig`].
    pub fn connect_with_oauth_code(
        &self,
        oauth: &OAuthConfig,
        client_secret: &str,
        code: &str,
    ) -> Result<BangumiAccountConfig, TrackerError> {
        let mut token = self.exchange_oauth_code(oauth, client_secret, code)?;
        token.oauth_client_id =
            (!oauth.client_id.trim().is_empty()).then(|| oauth.client_id.trim().to_owned());
        token.oauth_client_secret =
            (!client_secret.trim().is_empty()).then(|| client_secret.trim().to_owned());
        token.oauth_redirect_uri =
            (!oauth.redirect_uri.trim().is_empty()).then(|| oauth.redirect_uri.trim().to_owned());
        self.connect_with_token(token)
    }

    /// Refreshes the stored OAuth2 token using its saved `refresh_token`, verifies the fresh token
    /// via `GET /v0/me`, and persists the updated credentials in [`TokenStore`].
    pub fn refresh_oauth_token(
        &self,
        oauth: &OAuthConfig,
        client_secret: &str,
    ) -> Result<BangumiAccountConfig, TrackerError> {
        let stored = self.token_store.load()?.ok_or(TrackerError::Unauthorized)?;
        let refresh = stored
            .refresh_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(TrackerError::Unauthorized)?;
        let (client, offline) = self.client_and_mode()?;
        if offline {
            return Err(TrackerError::Network(
                "cannot refresh OAuth token while in offline mode".into(),
            ));
        }
        let mut fresh = client.refresh_oauth_token(oauth, client_secret, refresh)?;
        fresh.oauth_client_id = Some(oauth.client_id.trim().to_owned());
        fresh.oauth_client_secret = Some(client_secret.trim().to_owned());
        fresh.oauth_redirect_uri = Some(oauth.redirect_uri.trim().to_owned());
        self.connect_with_token(fresh)
    }

    fn try_auto_refresh_stored_token(
        &self,
        client: &BangumiClient,
        stored: &StoredToken,
    ) -> Option<Result<BangumiAccountConfig, TrackerError>> {
        let refresh = stored
            .refresh_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let client_id = stored
            .oauth_client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let client_secret = stored
            .oauth_client_secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let redirect_uri = stored
            .oauth_redirect_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("http://127.0.0.1:43821/callback");
        let oauth = OAuthConfig::new(client_id, redirect_uri);
        Some(
            match client.refresh_oauth_token(&oauth, client_secret, refresh) {
                Ok(mut fresh) => {
                    fresh.oauth_client_id = Some(client_id.to_owned());
                    fresh.oauth_client_secret = Some(client_secret.to_owned());
                    fresh.oauth_redirect_uri = Some(redirect_uri.to_owned());
                    self.connect_with_token(fresh)
                }
                Err(err) => Err(err),
            },
        )
    }

    /// Restores a previously saved Bangumi session from [`TokenStore`].
    ///
    /// - If no token is stored, resets `cache.account` to disconnected (`connected = false`) and
    ///   returns `Ok(None)`.
    /// - If a token is stored and online, refreshes the profile via `GET /v0/me`:
    ///   - On `TrackerError::Unauthorized` (revoked/expired token), disconnects cleanly and returns
    ///     `Err(TrackerError::Unauthorized)`.
    ///   - On transient network errors, retains the cached account profile and returns `Ok(Some(_))`.
    ///
    /// Detailed result of restoring a saved Bangumi session.
    ///
    /// Distinguishes an online-verified token (`Verified`), a missing credential (`Missing`),
    /// and a transient network/offline fallback to the locally cached account (`OfflineCached`).
    pub fn restore_saved_session(&self) -> Result<Option<BangumiAccountConfig>, TrackerError> {
        match self.restore_saved_session_status()? {
            SessionRestoreOutcome::Missing => Ok(None),
            SessionRestoreOutcome::Verified(account)
            | SessionRestoreOutcome::OfflineCached { account, .. } => Ok(Some(account)),
        }
    }

    /// Restores a previously saved Bangumi session and reports whether it was verified online
    /// or loaded from local cache due to offline mode / transient network failure.
    pub fn restore_saved_session_status(&self) -> Result<SessionRestoreOutcome, TrackerError> {
        let loaded = self.token_store.load()?;
        let Some(mut stored) = loaded.filter(|t| !t.access_token.trim().is_empty()) else {
            let had_connected = {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                let was_connected = guard.cache.account.connected;
                guard.client.set_access_token(None);
                guard.cache.account = BangumiAccountConfig::default();
                was_connected
            };
            if had_connected {
                let _ = self.save_cache();
            }
            return Ok(SessionRestoreOutcome::Missing);
        };
        stored.access_token = stored.access_token.trim().to_owned();

        let (probe_client, offline) = {
            let guard = self
                .state
                .read()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            (
                guard
                    .client
                    .with_updated_token(Some(stored.access_token.clone())),
                guard.offline_mode,
            )
        };

        if offline {
            let account = {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                guard
                    .client
                    .set_access_token(Some(stored.access_token.clone()));
                guard.cache.account.connected = true;
                if stored.username.is_some() {
                    guard.cache.account.username = stored.username.clone();
                }
                guard.cache.account.clone()
            };
            return Ok(SessionRestoreOutcome::OfflineCached {
                account,
                reason: "离线模式".into(),
            });
        }

        if let Some(exp) = stored.expires_at_unix {
            let now_unix = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            if exp <= now_unix.saturating_add(300)
                && let Some(Ok(account)) =
                    self.try_auto_refresh_stored_token(&probe_client, &stored)
            {
                return Ok(SessionRestoreOutcome::Verified(account));
            }
        }

        match probe_client.fetch_me() {
            Ok(profile) => {
                if stored.username.as_deref() != Some(profile.username.as_str()) {
                    stored.username = Some(profile.username.clone());
                    let _ = self.token_store.save(&stored);
                }
                let account = BangumiAccountConfig::from(&profile);
                {
                    let mut guard = self
                        .state
                        .write()
                        .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                    guard
                        .client
                        .set_access_token(Some(stored.access_token.clone()));
                    guard.cache.account = account.clone();
                }
                let _ = self.mark_cache_dirty_and_maybe_save();
                Ok(SessionRestoreOutcome::Verified(account))
            }
            Err(TrackerError::Unauthorized) => {
                if let Some(Ok(account)) =
                    self.try_auto_refresh_stored_token(&probe_client, &stored)
                {
                    return Ok(SessionRestoreOutcome::Verified(account));
                }
                self.disconnect()?;
                Err(TrackerError::Unauthorized)
            }
            Err(err) => {
                let account = {
                    let mut guard = self
                        .state
                        .write()
                        .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                    guard
                        .client
                        .set_access_token(Some(stored.access_token.clone()));
                    if !guard.cache.account.connected {
                        guard.cache.account.connected = true;
                        if stored.username.is_some() {
                            guard.cache.account.username = stored.username.clone();
                        }
                    }
                    guard.cache.account.clone()
                };
                Ok(SessionRestoreOutcome::OfflineCached {
                    account,
                    reason: err.to_string(),
                })
            }
        }
    }

    /// Flushes queued offline collection status and episode check-in updates to Bangumi OpenAPI.
    ///
    /// Returns the number of queued updates successfully pushed to Bangumi.
    pub fn flush_pending_updates(&self) -> Result<usize, TrackerError> {
        let (client, offline, pending_collections, pending_episodes) = {
            let guard = self
                .state
                .read()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            (
                guard.client.clone(),
                guard.offline_mode,
                guard.cache.pending_collection_updates.clone(),
                guard.cache.pending_episode_updates.clone(),
            )
        };

        if offline || !client.has_token() {
            return Ok(0);
        }

        let mut flushed_collections = Vec::new();
        let mut network_unreachable = false;
        for (subject_id, status) in pending_collections {
            let req = CollectionUpdateRequest::status(status);
            match client.update_collection(subject_id, &req) {
                Ok(()) => flushed_collections.push(subject_id),
                Err(TrackerError::Unauthorized) => return Err(TrackerError::Unauthorized),
                Err(TrackerError::Network(_)) => {
                    network_unreachable = true;
                    break;
                }
                Err(_) => {}
            }
        }

        let mut flushed_episodes = Vec::new();
        if !network_unreachable {
            for (episode_id, ep_status) in pending_episodes {
                let ep_type = EpisodeCollectionType::from_episode_status(ep_status);
                match client.update_episode_collection(episode_id, ep_type) {
                    Ok(()) => flushed_episodes.push(episode_id),
                    Err(TrackerError::Unauthorized) => return Err(TrackerError::Unauthorized),
                    Err(TrackerError::Network(_)) => break,
                    Err(_) => {}
                }
            }
        }

        let total_flushed = flushed_collections.len() + flushed_episodes.len();
        if total_flushed > 0 {
            {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                for subject_id in flushed_collections {
                    guard.cache.pending_collection_updates.remove(&subject_id);
                }
                for episode_id in flushed_episodes {
                    guard.cache.pending_episode_updates.remove(&episode_id);
                }
            }
            let _ = self.save_cache();
        }
        Ok(total_flushed)
    }

    /// Synchronizes ALL real Bangumi anime collections for the authenticated account.
    ///
    /// - Requires a valid authenticated session (`client.has_token()` + resolved `username`).
    /// - Flushes queued pending updates via [`Self::flush_pending_updates`] first.
    /// - Paginates `GET /v0/users/{username}/collections?subject_type=2&limit=50&offset=...`
    ///   (up to 500 items), clears stale collection flags on cached subjects removed on Bangumi,
    ///   upserts all returned subjects, saves the cache, and returns the real collection list.
    /// - Never falls back to [`demo_catalog`].
    pub fn sync_user_collections(&self) -> Result<Vec<BangumiSubject>, TrackerError> {
        let (client, offline, mut username) = {
            let guard = self
                .state
                .read()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            (
                guard.client.clone(),
                guard.offline_mode,
                guard
                    .cache
                    .account
                    .username
                    .clone()
                    .map(|u| u.trim().to_owned())
                    .filter(|u| !u.is_empty()),
            )
        };

        if !client.has_token() {
            return Err(TrackerError::Unauthorized);
        }

        if username.is_none() {
            if offline {
                return Err(TrackerError::Unauthorized);
            }
            let profile = client.fetch_me()?;
            let resolved_username = profile.username.trim().to_owned();
            if resolved_username.is_empty() {
                return Err(TrackerError::Unauthorized);
            }
            {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                guard.cache.account = BangumiAccountConfig::from(&profile);
            }
            username = Some(resolved_username);
        }

        let Some(username) = username else {
            return Err(TrackerError::Unauthorized);
        };

        if offline {
            let guard = self
                .state
                .read()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            return Ok(guard
                .cache
                .subjects
                .values()
                .filter(|s| s.collection.is_some())
                .cloned()
                .collect());
        }

        if let Err(TrackerError::Unauthorized) = self.flush_pending_updates() {
            return Err(TrackerError::Unauthorized);
        }

        let remote_items = client.fetch_all_user_collections(&username, None, 500)?;
        let synced = {
            let mut guard = self
                .state
                .write()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            for sub in guard.cache.subjects.values_mut() {
                sub.collection = None;
            }
            let mut synced_ids = std::collections::HashSet::with_capacity(remote_items.len());
            for sub in remote_items {
                synced_ids.insert(sub.id);
                upsert_subject_preserving_local(&mut guard.cache.subjects, sub);
            }

            // Preserve still-pending offline updates if partial flush failed on non-auth errors.
            let pending_cols: Vec<(u64, CollectionStatus)> = guard
                .cache
                .pending_collection_updates
                .iter()
                .map(|(&k, &v)| (k, v))
                .collect();
            for (sid, status) in &pending_cols {
                if let Some(sub) = guard.cache.subjects.get_mut(sid) {
                    sub.collection = Some(*status);
                }
            }
            let pending_eps: Vec<(u64, EpisodeStatus)> = guard
                .cache
                .pending_episode_updates
                .iter()
                .map(|(&k, &v)| (k, v))
                .collect();
            for (ep_id, ep_status) in pending_eps {
                for sub in guard.cache.subjects.values_mut() {
                    if let Some(ep) = sub.episodes.iter_mut().find(|e| e.id == ep_id) {
                        ep.status = ep_status;
                        let eps_clone = sub.episodes.clone();
                        recalculate_subject_episode_counts(sub, &eps_clone);
                        break;
                    }
                }
            }

            let mut merged: Vec<BangumiSubject> = guard
                .cache
                .subjects
                .values()
                .filter(|s| s.collection.is_some() || synced_ids.contains(&s.id))
                .cloned()
                .collect();
            merged.sort_by_key(|s| s.id);
            merged
        };

        self.save_cache()?;
        Ok(synced)
    }

    /// Disconnects the Bangumi account, removing the stored token from [`TokenStore`],
    /// resetting account metadata, clearing stale collection flags and pending updates,
    /// and persisting the cleaned cache.
    pub fn disconnect(&self) -> Result<(), TrackerError> {
        self.token_store.delete()?;
        {
            let mut guard = self
                .state
                .write()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            guard.client.set_access_token(None);
            guard.cache.account = BangumiAccountConfig::default();
            for sub in guard.cache.subjects.values_mut() {
                sub.collection = None;
            }
            guard.cache.pending_collection_updates.clear();
            guard.cache.pending_episode_updates.clear();
        }
        self.save_cache()
    }

    /// Fetches the 7-day airing calendar (`GET /calendar`), falling back gracefully to local
    /// cache and then to [`demo_catalog`] when offline or unreachable.
    pub fn fetch_calendar(&self) -> Result<Vec<(AirDay, Vec<BangumiSubject>)>, TrackerError> {
        let (client, offline) = self.client_and_mode()?;
        if !offline
            && let Ok(calendar) = client.fetch_calendar()
            && !calendar.is_empty()
        {
            {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                for (_, subjects) in &calendar {
                    for sub in subjects {
                        upsert_subject_preserving_local(&mut guard.cache.subjects, sub.clone());
                    }
                }
                guard.cache.calendar = calendar.clone();
            }
            let _ = self.mark_cache_dirty_and_maybe_save();
            return Ok(calendar);
        }

        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        if !guard.cache.calendar.is_empty() {
            return Ok(guard.cache.calendar.clone());
        }
        if offline {
            return Ok(demo_calendar(&self.demo));
        }
        Ok(Vec::new())
    }

    /// Fetches popular/trending Bangumi anime (`POST /v0/search/subjects` with `sort = heat`),
    /// falling back to local cached subjects (or demo subjects in offline mode).
    pub fn fetch_trending(&self, limit: usize) -> Result<Vec<BangumiSubject>, TrackerError> {
        let (client, offline) = self.client_and_mode()?;
        if !offline
            && let Ok(items) = client.fetch_trending(limit)
            && !items.is_empty()
        {
            {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                for sub in &items {
                    upsert_subject_preserving_local(&mut guard.cache.subjects, sub.clone());
                }
            }
            let _ = self.mark_cache_dirty_and_maybe_save();
            return Ok(items);
        }

        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        let mut items: Vec<BangumiSubject> = if !guard.cache.subjects.is_empty() {
            guard.cache.subjects.values().cloned().collect()
        } else if offline {
            self.demo.subjects.clone()
        } else {
            Vec::new()
        };
        items.sort_by(|a, b| b.score.total_cmp(&a.score));
        items.truncate(limit);
        Ok(items)
    }

    /// Searches Bangumi subjects (`POST /v0/search/subjects`), falling back to local cached &
    /// demo subjects when offline.
    pub fn search_subjects(
        &self,
        keyword: &str,
        limit: usize,
        offset: usize,
    ) -> Result<SearchResult, TrackerError> {
        self.search_subjects_filtered(keyword, SearchSort::Match, None, limit, offset)
    }

    /// Fetches seasonal anime (`POST /v0/search/subjects` with `filter.air_date` bounds) for a
    /// specific `(year, quarter)` (`quarter`: `1` = Jan, `2` = Apr, `3` = Jul, `4` = Oct).
    pub fn fetch_season(
        &self,
        year: u16,
        quarter: u8,
        sort: BangumiSort,
        limit: usize,
    ) -> Result<Vec<BangumiSubject>, TrackerError> {
        let req = SearchSubjectsRequest::for_season(year, quarter, sort);
        Ok(self.search_subjects_request(&req, limit, 0)?.items)
    }

    /// Searches Bangumi subjects with explicit sort order and optional tag filter.
    pub fn search_subjects_filtered(
        &self,
        keyword: &str,
        sort: SearchSort,
        tag: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<SearchResult, TrackerError> {
        let mut req = SearchSubjectsRequest::anime(keyword).with_sort(sort);
        if let Some(t) = tag {
            req = req.with_tag(t);
        }
        self.search_subjects_request(&req, limit, offset)
    }

    /// Searches Bangumi subjects using a full [`SearchSubjectsRequest`] (keyword, tags,
    /// `meta_tags`, `air_date` bounds, and sort), with automatic caching and offline fallback.
    pub fn search_subjects_request(
        &self,
        request: &SearchSubjectsRequest,
        limit: usize,
        offset: usize,
    ) -> Result<SearchResult, TrackerError> {
        let (client, offline) = self.client_and_mode()?;
        if !offline {
            let result = client.search_subjects(request, limit, offset)?;
            {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                for sub in &result.items {
                    upsert_subject_preserving_local(&mut guard.cache.subjects, sub.clone());
                }
            }
            let _ = self.mark_cache_dirty_and_maybe_save();
            return Ok(result);
        }

        let needle = request.keyword.trim().to_ascii_lowercase();
        let tag_needles: Vec<String> = request
            .filter
            .tag
            .iter()
            .chain(request.filter.meta_tags.iter())
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;

        let mut pool: BTreeMap<u64, BangumiSubject> = if offline {
            self.demo
                .subjects
                .iter()
                .map(|s| (s.id, s.clone()))
                .collect()
        } else {
            BTreeMap::new()
        };
        for (id, sub) in &guard.cache.subjects {
            pool.insert(*id, sub.clone());
        }

        let mut matched: Vec<BangumiSubject> = pool
            .into_values()
            .filter(|sub| {
                let text_ok = needle.is_empty()
                    || sub.name.to_ascii_lowercase().contains(&needle)
                    || sub.name_cn.to_ascii_lowercase().contains(&needle)
                    || sub.summary.to_ascii_lowercase().contains(&needle)
                    || sub
                        .tags
                        .iter()
                        .any(|t| t.to_ascii_lowercase().contains(&needle));
                let tags_ok = tag_needles.iter().all(|tn| {
                    sub.tags.iter().any(|t| t.to_ascii_lowercase().contains(tn))
                        || sub.summary.to_ascii_lowercase().contains(tn)
                });
                let date_ok = matches_air_date_bounds(&sub.air_date, &request.filter.air_date);
                text_ok && tags_ok && date_ok
            })
            .collect();

        match request.sort {
            SearchSort::Score | SearchSort::Heat => {
                matched.sort_by(|a, b| b.score.total_cmp(&a.score));
            }
            SearchSort::Rank => {
                matched.sort_by_key(|s| s.rank.unwrap_or(u32::MAX));
            }
            SearchSort::Match => {}
        }

        let total = matched.len() as u32;
        let items: Vec<BangumiSubject> = matched.into_iter().skip(offset).take(limit).collect();

        Ok(SearchResult {
            items,
            total,
            limit: limit as u32,
            offset: offset as u32,
        })
    }

    /// Convenience "+1 点格子" helper: marks the next unwatched aired episode as [`EpisodeStatus::Watched`].
    pub fn check_in_next_episode(
        &self,
        subject_id: u64,
    ) -> Result<Option<EpisodeInfo>, TrackerError> {
        let subject = self.fetch_subject(subject_id)?;
        let next_ep = subject
            .episodes
            .iter()
            .find(|ep| !matches!(ep.status, EpisodeStatus::Watched | EpisodeStatus::Unaired))
            .cloned();

        let Some(mut ep) = next_ep else {
            return Ok(None);
        };

        self.set_episode_status(subject_id, ep.id, EpisodeStatus::Watched)?;
        ep.status = EpisodeStatus::Watched;
        Ok(Some(ep))
    }

    fn client_and_mode(&self) -> Result<(BangumiClient, bool), TrackerError> {
        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        Ok((guard.client.clone(), guard.offline_mode))
    }

    fn ensure_subject_in_cache(&self, subject_id: u64) -> Result<(), TrackerError> {
        let mut guard = self
            .state
            .write()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        if guard.cache.subjects.contains_key(&subject_id) {
            return Ok(());
        }
        if guard.offline_mode
            && let Some(demo_sub) = self.demo.subjects.iter().find(|s| s.id == subject_id)
        {
            guard.cache.subjects.insert(subject_id, demo_sub.clone());
            return Ok(());
        }
        Err(TrackerError::NotFound(subject_id))
    }

    /// Reads cached collections strictly from local tracker state without any network requests.
    pub fn cached_collections(
        &self,
        status: Option<CollectionStatus>,
    ) -> Result<Vec<BangumiSubject>, TrackerError> {
        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        Ok(guard
            .cache
            .subjects
            .values()
            .filter(|s| s.collection.is_some() && (status.is_none() || s.collection == status))
            .cloned()
            .collect())
    }

    /// Updates a subject's collection status, 1-10 rating (`None` or `Some(0)` clears),
    /// short comment, and user tags cleanly in both local cache and remote Bangumi v0 API.
    pub fn update_subject_review(
        &self,
        subject_id: u64,
        status: CollectionStatus,
        rate: Option<u8>,
        comment: Option<String>,
        tags: Vec<String>,
    ) -> Result<bool, TrackerError> {
        self.ensure_subject_in_cache(subject_id)?;
        let clean_rate = rate.filter(|&r| (1..=10).contains(&r));
        let clean_comment = comment
            .map(|c| c.trim().to_owned())
            .filter(|c| !c.is_empty());
        let clean_tags: Vec<String> = tags
            .into_iter()
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .collect();

        let (client, offline) = {
            let mut guard = self
                .state
                .write()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            if let Some(sub) = guard.cache.subjects.get_mut(&subject_id) {
                sub.collection = Some(status);
                sub.user_rate = clean_rate;
                sub.user_comment = clean_comment.clone();
                sub.user_tags = clean_tags.clone();
            }
            (guard.client.clone(), guard.offline_mode)
        };

        let mut synced = false;
        if !offline && client.has_token() {
            let req = CollectionUpdateRequest::review(
                status,
                Some(clean_rate.unwrap_or(0)),
                Some(clean_comment.unwrap_or_default()),
                Some(clean_tags),
            );
            match client.update_collection(subject_id, &req) {
                Ok(()) => synced = true,
                Err(TrackerError::Network(_)) => synced = false,
                Err(err) => return Err(err),
            }
        }
        self.save_cache()?;
        Ok(synced)
    }
}

impl BangumiTracker for TrackerService {
    fn fetch_schedule(&self) -> Result<Vec<ScheduleDay>, TrackerError> {
        let (client, offline) = self.client_and_mode()?;
        if !offline
            && let Ok(calendar) = client.fetch_calendar()
            && !calendar.is_empty()
        {
            {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                for (_, subjects) in &calendar {
                    for sub in subjects {
                        upsert_subject_preserving_local(&mut guard.cache.subjects, sub.clone());
                    }
                }
                guard.cache.calendar = calendar.clone();
            }
            let _ = self.mark_cache_dirty_and_maybe_save();
            return Ok(calendar_to_schedule_days(&calendar));
        }

        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        if !guard.cache.calendar.is_empty() {
            return Ok(calendar_to_schedule_days(&guard.cache.calendar));
        }
        if offline {
            return Ok(self.demo.schedule.clone());
        }
        Ok(Vec::new())
    }

    fn fetch_subject(&self, subject_id: u64) -> Result<BangumiSubject, TrackerError> {
        let (client, offline) = self.client_and_mode()?;
        if !offline && let Ok(remote) = client.fetch_subject_with_episodes(subject_id) {
            let merged = {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                upsert_subject_preserving_local(&mut guard.cache.subjects, remote)
            };
            let _ = self.mark_cache_dirty_and_maybe_save();
            return Ok(merged);
        }

        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        if let Some(cached) = guard.cache.subjects.get(&subject_id) {
            return Ok(cached.clone());
        }
        if offline {
            return self
                .demo
                .subjects
                .iter()
                .find(|s| s.id == subject_id)
                .cloned()
                .ok_or(TrackerError::NotFound(subject_id));
        }
        Err(TrackerError::NotFound(subject_id))
    }

    fn list_collection(
        &self,
        status: Option<CollectionStatus>,
    ) -> Result<Vec<BangumiSubject>, TrackerError> {
        let (client, offline, username) = {
            let guard = self
                .state
                .read()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            (
                guard.client.clone(),
                guard.offline_mode,
                guard.cache.account.username.clone(),
            )
        };

        if !offline
            && client.has_token()
            && let Some(ref user) = username
            && let Ok(remote_items) = client.fetch_all_user_collections(user, status, 500)
        {
            let synced = {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                if status.is_none() {
                    for sub in guard.cache.subjects.values_mut() {
                        sub.collection = None;
                    }
                }
                let mut merged = Vec::with_capacity(remote_items.len());
                for sub in remote_items {
                    merged.push(upsert_subject_preserving_local(
                        &mut guard.cache.subjects,
                        sub,
                    ));
                }
                merged
            };
            let _ = self.mark_cache_dirty_and_maybe_save();
            return Ok(synced);
        }

        // In online mode without authentication, never leak synthetic demo collections.
        if !offline && !client.has_token() {
            return Ok(Vec::new());
        }

        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;

        let cached_collections: Vec<BangumiSubject> = guard
            .cache
            .subjects
            .values()
            .filter(|s| s.collection.is_some())
            .cloned()
            .collect();

        let source_list = if !cached_collections.is_empty() || !offline {
            cached_collections
        } else {
            self.demo.subjects.clone()
        };

        Ok(source_list
            .into_iter()
            .filter(|s| status.is_none() || s.collection == status)
            .collect())
    }

    fn set_collection_status(
        &self,
        subject_id: u64,
        status: CollectionStatus,
    ) -> Result<(), TrackerError> {
        self.ensure_subject_in_cache(subject_id)?;

        let (client, offline) = {
            let mut guard = self
                .state
                .write()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            if let Some(sub) = guard.cache.subjects.get_mut(&subject_id) {
                sub.collection = Some(status);
            }
            (guard.client.clone(), guard.offline_mode)
        };

        let mut synced = false;
        if !offline && client.has_token() {
            let req = CollectionUpdateRequest::status(status);
            match client.update_collection(subject_id, &req) {
                Ok(()) => synced = true,
                Err(TrackerError::Network(_)) => synced = false,
                Err(err) => return Err(err),
            }
        }

        {
            let mut guard = self
                .state
                .write()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            if synced {
                guard.cache.pending_collection_updates.remove(&subject_id);
            } else {
                guard
                    .cache
                    .pending_collection_updates
                    .insert(subject_id, status);
            }
        }

        self.save_cache()
    }

    fn set_episode_status(
        &self,
        subject_id: u64,
        episode_id: u64,
        status: EpisodeStatus,
    ) -> Result<(), TrackerError> {
        self.ensure_subject_in_cache(subject_id)?;

        let (client, offline, auto_promoted_watching) = {
            let mut guard = self
                .state
                .write()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            let sub = guard
                .cache
                .subjects
                .get_mut(&subject_id)
                .ok_or(TrackerError::NotFound(subject_id))?;

            let mut found = false;
            for ep in &mut sub.episodes {
                if ep.id == episode_id {
                    ep.status = status;
                    found = true;
                    break;
                }
            }

            if !found && !sub.episodes.is_empty() {
                return Err(TrackerError::EpisodeNotFound(episode_id));
            }

            let eps_clone = sub.episodes.clone();
            recalculate_subject_episode_counts(sub, &eps_clone);

            // Auto-promote to Watching if user checks in an episode on a subject not yet in Watching/Done.
            let auto_promoted = status == EpisodeStatus::Watched && sub.collection.is_none();
            if auto_promoted {
                sub.collection = Some(CollectionStatus::Watching);
            }

            (guard.client.clone(), guard.offline_mode, auto_promoted)
        };

        let mut synced = false;
        let mut promoted_synced = false;
        if !offline && client.has_token() {
            let ep_type = EpisodeCollectionType::from_episode_status(status);
            match client.update_episode_collection(episode_id, ep_type) {
                Ok(()) => synced = true,
                Err(TrackerError::Network(_)) => synced = false,
                Err(err) => return Err(err),
            }
            if auto_promoted_watching {
                let req = CollectionUpdateRequest::status(CollectionStatus::Watching);
                match client.update_collection(subject_id, &req) {
                    Ok(()) => promoted_synced = true,
                    Err(TrackerError::Network(_)) => promoted_synced = false,
                    Err(err) => return Err(err),
                }
            }
        }

        {
            let mut guard = self
                .state
                .write()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            if synced {
                guard.cache.pending_episode_updates.remove(&episode_id);
            } else {
                guard
                    .cache
                    .pending_episode_updates
                    .insert(episode_id, status);
            }
            if auto_promoted_watching {
                if promoted_synced {
                    guard.cache.pending_collection_updates.remove(&subject_id);
                } else {
                    guard
                        .cache
                        .pending_collection_updates
                        .insert(subject_id, CollectionStatus::Watching);
                }
            }
        }

        self.save_cache()
    }
}

fn upsert_subject_preserving_local(
    map: &mut BTreeMap<u64, BangumiSubject>,
    mut incoming: BangumiSubject,
) -> BangumiSubject {
    if let Some(existing) = map.get(&incoming.id) {
        incoming.keep_extras_of(existing);
        if incoming.collection.is_none() {
            incoming.collection = existing.collection;
        }
        if incoming.user_rate.is_none() {
            incoming.user_rate = existing.user_rate;
        }
        if incoming.user_comment.is_none() {
            incoming.user_comment = existing.user_comment.clone();
        }
        if incoming.user_tags.is_empty() && !existing.user_tags.is_empty() {
            incoming.user_tags = existing.user_tags.clone();
        }
        if incoming.summary.trim().is_empty() && !existing.summary.trim().is_empty() {
            incoming.summary = existing.summary.clone();
        }
        if incoming.studio.is_none() {
            incoming.studio = existing.studio.clone();
        }
        if incoming.tags.is_empty() && !existing.tags.is_empty() {
            incoming.tags = existing.tags.clone();
        }
        if incoming.air_date.trim().is_empty() && !existing.air_date.trim().is_empty() {
            incoming.air_date = existing.air_date.clone();
        }
        if incoming.images.poster_url.trim().is_empty()
            && !existing.images.poster_url.trim().is_empty()
        {
            incoming.images = existing.images.clone();
        }
        if incoming.episodes.is_empty() && !existing.episodes.is_empty() {
            incoming.episodes = existing.episodes.clone();
            if incoming.collection.is_none() {
                incoming.watched_episodes = existing.watched_episodes;
            }
        } else {
            for ep in &mut incoming.episodes {
                if let Some(prev) = existing.episodes.iter().find(|e| e.id == ep.id) {
                    if ep.local_path.is_none() {
                        ep.local_path = prev.local_path.clone();
                    }
                    if ep.resume_position_secs.is_none() {
                        ep.resume_position_secs = prev.resume_position_secs;
                    }
                    if ep.download_progress.is_none() {
                        ep.download_progress = prev.download_progress;
                    }
                    if ep.status == EpisodeStatus::Unwatched
                        && matches!(
                            prev.status,
                            EpisodeStatus::Cached | EpisodeStatus::Downloading
                        )
                    {
                        ep.status = prev.status;
                    }
                }
            }
        }
    }
    map.insert(incoming.id, incoming.clone());
    incoming
}

fn demo_calendar(catalog: &DemoCatalog) -> Vec<(AirDay, Vec<BangumiSubject>)> {
    let mut grouped: BTreeMap<AirDay, Vec<BangumiSubject>> = BTreeMap::new();
    for day in AirDay::all() {
        grouped.insert(day, Vec::new());
    }
    for sub in &catalog.subjects {
        let day = sub.air_day.unwrap_or(AirDay::Friday);
        grouped.entry(day).or_default().push(sub.clone());
    }
    grouped
        .into_iter()
        .filter(|(_, items)| !items.is_empty())
        .collect()
}
