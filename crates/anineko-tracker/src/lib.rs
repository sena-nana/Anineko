//! Bangumi OAuth2, seasonal recommendations, airing schedule, subject metadata,
//! and 5-state collection / episode check-in synchronization.

pub mod aniskip;
pub mod bangumi;
pub mod broadcast;
pub mod oauth;
pub mod service;
pub mod token_store;

use anineko_core::{
    BangumiSubject, CollectionStatus, DemoCatalog, EpisodeStatus, ScheduleDay, demo_catalog,
};
use thiserror::Error;

/// Alias for [`BangumiSubject`] matching Bangumi anime tracking terminology.
pub type AnimeSubject = BangumiSubject;

pub use aniskip::{
    AniSkipCacheStore, SkipSegment, SkipSegmentKind, SkipSegmentSource,
    extract_skip_segments_from_chapters, fetch_aniskip_segments, parse_aniskip_response,
    parse_arm_mal_id,
};
pub use bangumi::{
    BANGUMI_SUBJECT_TYPE_ANIME, BangumiClient, BangumiClientConfig, BangumiSort,
    BangumiUserProfile, CollectionUpdateRequest, DEFAULT_API_BASE, DEFAULT_OAUTH_BASE,
    DEFAULT_USER_AGENT, EpisodeCollectionType, EpisodeCollectionUpdateRequest, OAuthConfig,
    OAuthTokenResponse, SearchFilter, SearchResult, SearchSort, SearchSubjectsRequest,
    UserCollectionsPage, UserEpisodeCollection, apply_user_episode_collections,
    calendar_to_schedule_days, matches_air_date_bounds, parse_calendar_json, parse_episodes_json,
    parse_oauth_token_response_json, parse_related_subjects_json, parse_search_response_json,
    parse_subject_json, parse_user_collections_json, parse_user_collections_page_json,
    parse_user_episodes_json, parse_user_profile_json, recalculate_subject_episode_counts,
    season_air_date_bounds, year_air_date_bounds,
};
pub use broadcast::{BroadcastCache, fetch_broadcast_slots, parse_broadcast_slots};
pub use oauth::{OAUTH_CALLBACK_PORT, OAuthLoopbackSession};
pub use service::{
    SessionRestoreOutcome, TRACKER_CACHE_SCHEMA_VERSION, TrackerCache, TrackerService,
};
pub use token_store::{
    DEFAULT_CREDENTIAL_TARGET, DefaultTokenStore, FileTokenStore, MemoryTokenStore, StoredToken,
    TokenStore,
};
#[cfg(windows)]
pub use token_store::{WindowsCredentialStore, delete_os_secret, read_os_secret, write_os_secret};

/// Errors returned by Bangumi tracker operations.
#[derive(Debug, Error)]
pub enum TrackerError {
    #[error("network request failed: {0}")]
    Network(String),
    #[error("authentication required")]
    Unauthorized,
    #[error("subject {0} not found")]
    NotFound(u64),
    #[error("episode {0} not found")]
    EpisodeNotFound(u64),
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("invalid response payload: {0}")]
    InvalidResponse(String),
    #[error("local storage error: {0}")]
    Storage(String),
}

/// Abstract Bangumi tracker contract implemented by live HTTP and offline demo backends.
pub trait BangumiTracker: Send + Sync {
    fn fetch_schedule(&self) -> Result<Vec<ScheduleDay>, TrackerError>;
    fn fetch_subject(&self, subject_id: u64) -> Result<BangumiSubject, TrackerError>;
    fn list_collection(
        &self,
        status: Option<CollectionStatus>,
    ) -> Result<Vec<BangumiSubject>, TrackerError>;
    fn set_collection_status(
        &self,
        subject_id: u64,
        status: CollectionStatus,
    ) -> Result<(), TrackerError>;
    fn set_episode_status(
        &self,
        subject_id: u64,
        episode_id: u64,
        status: EpisodeStatus,
    ) -> Result<(), TrackerError>;
}

/// Offline fixture-backed tracker used for previews, tests, and unauthenticated fallback.
#[derive(Debug, Clone)]
pub struct OfflineDemoTracker {
    catalog: DemoCatalog,
}

impl Default for OfflineDemoTracker {
    fn default() -> Self {
        Self {
            catalog: demo_catalog(),
        }
    }
}

impl BangumiTracker for OfflineDemoTracker {
    fn fetch_schedule(&self) -> Result<Vec<ScheduleDay>, TrackerError> {
        Ok(self.catalog.schedule.clone())
    }

    fn fetch_subject(&self, subject_id: u64) -> Result<BangumiSubject, TrackerError> {
        self.catalog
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
        Ok(self
            .catalog
            .subjects
            .iter()
            .filter(|s| status.is_none() || s.collection == status)
            .cloned()
            .collect())
    }

    fn set_collection_status(
        &self,
        subject_id: u64,
        _status: CollectionStatus,
    ) -> Result<(), TrackerError> {
        self.fetch_subject(subject_id).map(|_| ())
    }

    fn set_episode_status(
        &self,
        subject_id: u64,
        _episode_id: u64,
        _status: EpisodeStatus,
    ) -> Result<(), TrackerError> {
        self.fetch_subject(subject_id).map(|_| ())
    }
}
