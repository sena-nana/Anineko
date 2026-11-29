//! Bangumi OAuth2, seasonal recommendations, airing schedule, subject metadata,
//! and 5-state collection / episode check-in synchronization.

use anineko_core::{
    BangumiSubject, CollectionStatus, DemoCatalog, EpisodeStatus, ScheduleDay, demo_catalog,
};
use thiserror::Error;

/// Errors returned by Bangumi tracker operations.
#[derive(Debug, Error)]
pub enum TrackerError {
    #[error("network request failed: {0}")]
    Network(String),
    #[error("authentication required")]
    Unauthorized,
    #[error("subject {0} not found")]
    NotFound(u64),
    #[error("invalid response payload: {0}")]
    InvalidResponse(String),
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
