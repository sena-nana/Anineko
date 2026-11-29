//! Application state coordinator, navigation model, Tokio-to-UI bridge contracts,
//! keymap definitions, and settings persistence orchestration.

use anineko_core::{
    AppSettings, BangumiSubject, CollectionStatus, DemoCatalog, DownloadId, DownloadTaskSnapshot,
    demo_catalog,
};
use serde::{Deserialize, Serialize};

/// Primary and logistics navigation routes matching the Anineko information architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavRoute {
    /// Default startup screen: Hero spotlight, Continue Watching, Today's Airing, Seasonal Picks.
    #[default]
    Home,
    /// Bangumi 5-state collection with Poster Wall / Flat List dual view.
    MyAnime,
    /// Weekly airing calendar & discovery grid.
    Schedule,
    /// Immersive playback & danmaku theater.
    Player,
    /// Central anime detail hub for a specific Bangumi subject ID.
    Detail(u64),
    /// Logistics: Pure-Rust download manager & 4-tab inspector.
    Downloads,
    /// Logistics: Permanent Jellyfin library & LRU stream cache management.
    Library,
    /// Logistics (M4): Automatic RSS subscription rules.
    Rss,
    /// Appearance, Bangumi account, download engine, and player settings.
    Settings,
}

/// Top-level UI-independent application state.
#[derive(Debug, Clone)]
pub struct AppState {
    pub route: NavRoute,
    pub settings: AppSettings,
    pub catalog: DemoCatalog,
    pub selected_collection_tab: CollectionStatus,
    pub selected_download_id: Option<DownloadId>,
    pub active_playback_subject: Option<u64>,
}

impl Default for AppState {
    fn default() -> Self {
        let catalog = demo_catalog();
        let selected_download_id = catalog.downloads.first().map(|d| d.id.clone());
        Self {
            route: NavRoute::Home,
            settings: AppSettings::default(),
            catalog,
            selected_collection_tab: CollectionStatus::Watching,
            selected_download_id,
            active_playback_subject: None,
        }
    }
}

impl AppState {
    pub fn navigate(&mut self, route: NavRoute) {
        self.route = route;
    }

    #[must_use]
    pub fn subject(&self, subject_id: u64) -> Option<&BangumiSubject> {
        self.catalog.subjects.iter().find(|s| s.id == subject_id)
    }

    #[must_use]
    pub fn selected_download(&self) -> Option<&DownloadTaskSnapshot> {
        let id = self.selected_download_id.as_ref()?;
        self.catalog.downloads.iter().find(|d| &d.id == id)
    }

    /// Aggregate active download and upload speeds in bytes/sec for the topbar capsule & status bar.
    #[must_use]
    pub fn global_transfer_rates(&self) -> (u64, u64) {
        self.catalog
            .downloads
            .iter()
            .fold((0, 0), |(dl, ul), task| {
                (
                    dl.saturating_add(task.download_bps),
                    ul.saturating_add(task.upload_bps),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_route_is_home_and_rates_aggregate() {
        let state = AppState::default();
        assert_eq!(state.route, NavRoute::Home);
        let (dl, ul) = state.global_transfer_rates();
        assert!(dl > 0);
        assert!(ul > 0);
    }
}
