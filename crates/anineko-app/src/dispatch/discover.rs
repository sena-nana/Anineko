//! Discover tabs, season/genre browsing and the broadcast schedule.

use crate::actions::DiscoverAction;
use crate::services::BangumiHooks;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(super) fn dispatch_discover(&mut self, action: DiscoverAction) {
        match action {
            DiscoverAction::SetDiscoverHeroIndex(idx) => {
                self.discover_hero_index = idx;
            }
            DiscoverAction::SetScheduleWatchingOnly(only) => {
                self.schedule_watching_only = only;
            }
            DiscoverAction::SetScheduleSelectedDay(day) => {
                self.schedule_selected_day = day;
            }
            DiscoverAction::SetScheduleViewMode(mode) => {
                self.schedule_view_mode = mode;
            }
            DiscoverAction::SetDiscoverTab(tab) => {
                self.discover_tab = tab;
                match tab {
                    DiscoverTab::Seasonal => {
                        if self.discover_season_year == DiscoverSeasonYear::All {
                            self.discover_season_year =
                                DiscoverSeasonYear::Year(current_year_and_quarter_utc().0);
                        }
                        if self.discover_season_results.is_none()
                            && self
                                .seasonal_subjects(self.discover_season_year, self.discover_quarter)
                                .len()
                                < 10
                        {
                            self.trigger_season_query();
                        }
                    }
                    DiscoverTab::Index => {
                        if self.discover_search_results.is_none()
                            && (!self.discover_search_query.is_empty()
                                || self.discover_genre.is_some()
                                || self.discover_index_year != DiscoverSeasonYear::All)
                        {
                            self.trigger_index_query();
                        }
                    }
                    DiscoverTab::Featured => {}
                }
            }
            DiscoverAction::SearchBangumi(query) => {
                let trimmed = query.trim().to_owned();
                let prev_route = self.route;
                self.discover_search_query = trimmed;
                self.discover_search_results = None;
                self.route = Route::Discover;
                self.push_nav_history(prev_route);
                self.discover_tab = DiscoverTab::Index;
                self.trigger_index_query();
            }
            DiscoverAction::LoadMoreDiscover => match self.discover_tab {
                DiscoverTab::Seasonal => {
                    if self.pending_season_query_id.is_none() {
                        let offset = self.discover_season_results.as_ref().map_or(0, Vec::len);
                        if offset > 0 {
                            self.trigger_season_query_page(offset);
                        } else {
                            self.trigger_season_query();
                        }
                    }
                }
                DiscoverTab::Index => {
                    if self.pending_index_query_id.is_none() {
                        let offset = self.discover_search_results.as_ref().map_or(0, Vec::len);
                        if offset > 0 {
                            self.trigger_index_query_page(offset);
                        } else {
                            self.trigger_index_query();
                        }
                    }
                }
                DiscoverTab::Featured => {}
            },
            DiscoverAction::RetryDiscoverQuery => {
                if self.services.is_live_runtime()
                    && !self.bangumi_hydrated
                    && !self.bangumi_hydrating
                {
                    self.bangumi_hydration_error = None;
                    self.hydration_retry_requested = true;
                }
                match self.discover_tab {
                    DiscoverTab::Featured => {
                        self.trigger_season_query();
                        self.trigger_featured_genre_query();
                    }
                    DiscoverTab::Seasonal => self.trigger_season_query(),
                    DiscoverTab::Index => self.trigger_index_query(),
                }
            }
            DiscoverAction::RetrySubjectDetail(subject_id) => {
                self.detail_load_error = None;
                if !is_synthetic_local_subject_id(subject_id) {
                    let _ = self.services.request_refresh_subject_detail(subject_id);
                }
                let _ = self.request_episode_sources(subject_id, None);
            }
            DiscoverAction::RetryBangumiHydration => {
                self.bangumi_hydration_error = None;
                self.hydration_retry_requested = true;
                self.cover_retry_requested = true;
            }
            DiscoverAction::RetryFailedCovers => {
                self.cover_retry_requested = true;
            }
            DiscoverAction::SetDiscoverSeasonYear(year) => {
                self.discover_season_year = year;
                self.discover_season_results = None;
                self.trigger_season_query();
            }
            DiscoverAction::SetDiscoverQuarter(quarter) => {
                self.discover_quarter = quarter;
                self.discover_season_results = None;
                self.trigger_season_query();
            }
            DiscoverAction::SelectFeaturedSeason { year, quarter } => {
                self.discover_season_year = year;
                self.discover_quarter = quarter;
                self.discover_season_results = None;
                self.trigger_season_query();
            }
            DiscoverAction::BrowseDiscoverSeason { year, quarter } => {
                let prev_route = self.route;
                self.discover_season_year = year;
                self.discover_quarter = quarter;
                self.discover_season_results = None;
                self.route = Route::Discover;
                self.push_nav_history(prev_route);
                self.discover_tab = DiscoverTab::Seasonal;
                self.trigger_season_query();
            }
            DiscoverAction::SetFeaturedGenre(genre) => {
                let cleaned = genre.trim().to_owned();
                if !cleaned.is_empty() {
                    self.featured_genre = cleaned;
                    self.discover_featured_genre_results = None;
                    self.trigger_featured_genre_query();
                }
            }
            DiscoverAction::BrowseDiscoverGenre(genre) => {
                let prev_route = self.route;
                let cleaned = genre.trim().to_owned();
                self.discover_search_query.clear();
                self.discover_genre = (!cleaned.is_empty()).then_some(cleaned);
                self.discover_index_year = DiscoverSeasonYear::All;
                self.discover_index_quarter = DiscoverQuarter::All;
                self.discover_sort = DiscoverSort::Recommended;
                self.discover_search_results = None;
                self.route = Route::Discover;
                self.push_nav_history(prev_route);
                self.discover_tab = DiscoverTab::Index;
                self.trigger_index_query();
            }
            DiscoverAction::BrowseDiscoverTopRanked => {
                let prev_route = self.route;
                self.discover_search_query.clear();
                self.discover_genre = None;
                self.discover_index_year = DiscoverSeasonYear::All;
                self.discover_index_quarter = DiscoverQuarter::All;
                self.discover_sort = DiscoverSort::Rank;
                self.discover_search_results = None;
                self.route = Route::Discover;
                self.push_nav_history(prev_route);
                self.discover_tab = DiscoverTab::Index;
                self.trigger_index_query();
            }
            DiscoverAction::SetDiscoverGenre(genre) => {
                self.discover_genre = genre.and_then(|g| {
                    let trimmed = g.trim().to_owned();
                    (!trimmed.is_empty()).then_some(trimmed)
                });
                self.discover_search_results = None;
                self.trigger_index_query();
            }
            DiscoverAction::SetDiscoverIndexYear(year) => {
                self.discover_index_year = year;
                self.discover_search_results = None;
                self.trigger_index_query();
            }
            DiscoverAction::SetDiscoverIndexQuarter(quarter) => {
                self.discover_index_quarter = quarter;
                self.discover_search_results = None;
                self.trigger_index_query();
            }
            DiscoverAction::SetDiscoverSort(sort) => {
                self.discover_sort = sort;
                match self.discover_tab {
                    DiscoverTab::Seasonal => {
                        self.discover_season_results = None;
                        self.trigger_season_query();
                    }
                    DiscoverTab::Index => {
                        self.discover_search_results = None;
                        self.trigger_index_query();
                    }
                    DiscoverTab::Featured => {}
                }
            }
        }
    }
}
