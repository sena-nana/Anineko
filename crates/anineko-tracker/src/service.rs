//! High-level Bangumi tracker service combining [`BangumiClient`], versioned atomic JSON
//! cache persistence (`anineko_core::storage`), secure [`TokenStore`], and graceful offline /
//! unauthenticated fallback to [`anineko_core::demo_catalog`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anineko_core::storage::{AppPaths, load_json_versioned, save_json_atomic};
use anineko_core::{
    AirDay, BangumiAccountConfig, BangumiSubject, CollectionStatus, DemoCatalog, EpisodeInfo,
    EpisodeStatus, ScheduleDay, demo_catalog,
};
use serde::{Deserialize, Serialize};

use crate::bangumi::{
    BangumiClient, BangumiSort, CollectionUpdateRequest, EpisodeCollectionType, SearchResult,
    SearchSort, SearchSubjectsRequest, calendar_to_schedule_days, matches_air_date_bounds,
    recalculate_subject_episode_counts,
};
use crate::token_store::{DefaultTokenStore, MemoryTokenStore, StoredToken, TokenStore};
use crate::{BangumiTracker, TrackerError};

/// Schema version for persisted [`TrackerCache`] files.
pub const TRACKER_CACHE_SCHEMA_VERSION: u32 = 1;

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

    /// Saves the cache atomically via `anineko_core::storage::save_json_atomic`.
    pub fn save_atomic(&self, path: &Path) -> Result<(), TrackerError> {
        save_json_atomic(path, TRACKER_CACHE_SCHEMA_VERSION, self)
            .map_err(|err| TrackerError::Storage(err.to_string()))
    }
}

struct ServiceState {
    client: BangumiClient,
    cache: TrackerCache,
    offline_mode: bool,
}

/// Thread-safe tracker coordinator for `anineko-app` and UI views.
pub struct TrackerService {
    state: RwLock<ServiceState>,
    cache_path: PathBuf,
    token_store: Arc<dyn TokenStore>,
    demo: DemoCatalog,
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

        if let Ok(Some(stored)) = token_store.load() {
            client.set_access_token(Some(stored.access_token));
            cache.account.connected = true;
            if stored.username.is_some() {
                cache.account.username = stored.username;
            }
        } else if client.has_token() {
            cache.account.connected = true;
        }

        Self {
            state: RwLock::new(ServiceState {
                client,
                cache,
                offline_mode: false,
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

    /// Returns a snapshot of the in-memory [`TrackerCache`].
    #[must_use]
    pub fn cache_snapshot(&self) -> TrackerCache {
        self.state
            .read()
            .map(|g| g.cache.clone())
            .unwrap_or_default()
    }

    /// Persists the current in-memory cache atomically to disk.
    pub fn save_cache(&self) -> Result<(), TrackerError> {
        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        guard.cache.save_atomic(&self.cache_path)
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
        }
        Ok(())
    }

    /// Connects a Bangumi account with a Personal Access Token or OAuth2 token, persists it via
    /// [`TokenStore`], and (when online) hydrates the profile from `GET /v0/me`.
    pub fn connect_with_token(
        &self,
        token: StoredToken,
    ) -> Result<BangumiAccountConfig, TrackerError> {
        self.token_store.save(&token)?;

        let (client_clone, offline) = {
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
            (guard.client.clone(), guard.offline_mode)
        };

        if !offline
            && let Ok(profile) = client_clone.fetch_me()
            && let Ok(mut guard) = self.state.write()
        {
            guard.cache.account = BangumiAccountConfig::from(&profile);
        }

        let _ = self.save_cache();
        Ok(self.account_config())
    }

    /// Disconnects the Bangumi account, removing the stored token from [`TokenStore`].
    pub fn disconnect(&self) -> Result<(), TrackerError> {
        self.token_store.delete()?;
        {
            let mut guard = self
                .state
                .write()
                .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
            guard.client.set_access_token(None);
            guard.cache.account = BangumiAccountConfig::default();
        }
        let _ = self.save_cache();
        Ok(())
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
            let _ = self.save_cache();
            return Ok(calendar);
        }

        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        if !guard.cache.calendar.is_empty() {
            return Ok(guard.cache.calendar.clone());
        }
        Ok(demo_calendar(&self.demo))
    }

    /// Fetches popular/trending Bangumi anime (`POST /v0/search/subjects` with `sort = heat`),
    /// falling back to local cached & demo subjects when offline.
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
            let _ = self.save_cache();
            return Ok(items);
        }

        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        let mut items: Vec<BangumiSubject> = if !guard.cache.subjects.is_empty() {
            guard.cache.subjects.values().cloned().collect()
        } else {
            self.demo.subjects.clone()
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
        if !offline && let Ok(result) = client.search_subjects(request, limit, offset) {
            {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                for sub in &result.items {
                    upsert_subject_preserving_local(&mut guard.cache.subjects, sub.clone());
                }
            }
            let _ = self.save_cache();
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

        let mut pool: BTreeMap<u64, BangumiSubject> = self
            .demo
            .subjects
            .iter()
            .map(|s| (s.id, s.clone()))
            .collect();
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
        if let Some(demo_sub) = self.demo.subjects.iter().find(|s| s.id == subject_id) {
            guard.cache.subjects.insert(subject_id, demo_sub.clone());
            return Ok(());
        }
        Err(TrackerError::NotFound(subject_id))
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
            let _ = self.save_cache();
            return Ok(calendar_to_schedule_days(&calendar));
        }

        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        if !guard.cache.calendar.is_empty() {
            return Ok(calendar_to_schedule_days(&guard.cache.calendar));
        }
        Ok(self.demo.schedule.clone())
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
            let _ = self.save_cache();
            return Ok(merged);
        }

        let guard = self
            .state
            .read()
            .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
        if let Some(cached) = guard.cache.subjects.get(&subject_id) {
            return Ok(cached.clone());
        }
        self.demo
            .subjects
            .iter()
            .find(|s| s.id == subject_id)
            .cloned()
            .ok_or(TrackerError::NotFound(subject_id))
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
            && let Ok(remote_items) = client.fetch_user_collections(user, status, 50, 0)
        {
            {
                let mut guard = self
                    .state
                    .write()
                    .map_err(|_| TrackerError::Storage("tracker state lock poisoned".into()))?;
                for sub in &remote_items {
                    upsert_subject_preserving_local(&mut guard.cache.subjects, sub.clone());
                }
            }
            let _ = self.save_cache();
            return Ok(remote_items);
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

        let source_list = if !cached_collections.is_empty() {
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

        let (client, offline) = {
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
            if status == EpisodeStatus::Watched && sub.collection.is_none() {
                sub.collection = Some(CollectionStatus::Watching);
            }

            (guard.client.clone(), guard.offline_mode)
        };

        let mut synced = false;
        if !offline && client.has_token() {
            let ep_type = EpisodeCollectionType::from_episode_status(status);
            match client.update_episode_collection(episode_id, ep_type) {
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
                guard.cache.pending_episode_updates.remove(&episode_id);
            } else {
                guard
                    .cache
                    .pending_episode_updates
                    .insert(episode_id, status);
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
        if incoming.collection.is_none() {
            incoming.collection = existing.collection;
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
            incoming.watched_episodes = existing.watched_episodes;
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
