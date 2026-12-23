//! Discover tabs, season/genre browsing and the broadcast schedule.

use crate::actions::DiscoverAction;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(super) fn dispatch_discover(&mut self, action: DiscoverAction) {
        match action {
            DiscoverAction::SetDiscoverHeroIndex(idx) => {
                self.discover.hero_index = idx;
            }
            DiscoverAction::SetScheduleWatchingOnly(only) => {
                self.tracking.schedule_watching_only = only;
            }
            DiscoverAction::SetScheduleSelectedDay(day) => {
                self.tracking.schedule_selected_day = day;
            }
            DiscoverAction::SetScheduleViewMode(mode) => {
                self.tracking.schedule_view_mode = mode;
            }
            DiscoverAction::SetDiscoverTab(tab) => {
                self.discover.tab = tab;
                match tab {
                    DiscoverTab::Seasonal => {
                        if self.discover.season_year == DiscoverSeasonYear::All {
                            self.discover.season_year =
                                DiscoverSeasonYear::Year(current_year_and_quarter_utc().0);
                        }
                        if self.discover.season_results.is_none()
                            && self
                                .seasonal_subjects(self.discover.season_year, self.discover.quarter)
                                .len()
                                < 10
                        {
                            self.trigger_season_query();
                        }
                    }
                    DiscoverTab::Index => {
                        if self.discover.search_results.is_none()
                            && (!self.discover.search_query.is_empty()
                                || self.discover.genre.is_some()
                                || self.discover.index_year != DiscoverSeasonYear::All)
                        {
                            self.trigger_index_query();
                        }
                    }
                    DiscoverTab::Featured => {}
                }
            }
            DiscoverAction::SearchBangumi(query) => {
                let trimmed = query.trim().to_owned();
                let prev_route = self.nav.route;
                self.discover.search_query = trimmed;
                self.discover.search_results = None;
                self.nav.route = Route::Discover;
                self.push_nav_history(prev_route);
                self.discover.tab = DiscoverTab::Index;
                self.trigger_index_query();
            }
            DiscoverAction::LoadMoreDiscover => match self.discover.tab {
                DiscoverTab::Seasonal => {
                    if self.discover.pending_season_query_id.is_none() {
                        let offset = self.discover.season_results.as_ref().map_or(0, Vec::len);
                        if offset > 0 {
                            self.trigger_season_query_page(offset);
                        } else {
                            self.trigger_season_query();
                        }
                    }
                }
                DiscoverTab::Index => {
                    if self.discover.pending_index_query_id.is_none() {
                        let offset = self.discover.search_results.as_ref().map_or(0, Vec::len);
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
                if self.services.is_live_runtime() && !self.hydration.done && !self.hydration.busy {
                    self.hydration.error = None;
                    self.hydration.retry_requested = true;
                }
                match self.discover.tab {
                    DiscoverTab::Featured => {
                        self.trigger_season_query();
                        self.trigger_featured_genre_query();
                    }
                    DiscoverTab::Seasonal => self.trigger_season_query(),
                    DiscoverTab::Index => self.trigger_index_query(),
                }
            }
            DiscoverAction::RetrySubjectDetail(subject_id) => {
                self.hydration.detail_error = None;
                if !is_synthetic_local_subject_id(subject_id) {
                    let _ = self.services.request_refresh_subject_detail(subject_id);
                }
                let _ = self.request_episode_sources(subject_id, None);
            }
            DiscoverAction::RetryBangumiHydration => {
                self.hydration.error = None;
                self.hydration.retry_requested = true;
                self.hydration.cover_retry_requested = true;
            }
            DiscoverAction::RetryFailedCovers => {
                self.hydration.cover_retry_requested = true;
            }
            DiscoverAction::SetDiscoverSeasonYear(year) => {
                self.discover.season_year = year;
                self.discover.season_results = None;
                self.trigger_season_query();
            }
            DiscoverAction::SetDiscoverQuarter(quarter) => {
                self.discover.quarter = quarter;
                self.discover.season_results = None;
                self.trigger_season_query();
            }
            DiscoverAction::SelectFeaturedSeason { year, quarter } => {
                self.discover.season_year = year;
                self.discover.quarter = quarter;
                self.discover.season_results = None;
                self.trigger_season_query();
            }
            DiscoverAction::BrowseDiscoverSeason { year, quarter } => {
                let prev_route = self.nav.route;
                self.discover.season_year = year;
                self.discover.quarter = quarter;
                self.discover.season_results = None;
                self.nav.route = Route::Discover;
                self.push_nav_history(prev_route);
                self.discover.tab = DiscoverTab::Seasonal;
                self.trigger_season_query();
            }
            DiscoverAction::SetFeaturedGenre(genre) => {
                let cleaned = genre.trim().to_owned();
                if !cleaned.is_empty() {
                    self.discover.featured_genre = cleaned;
                    self.discover.featured_genre_results = None;
                    self.trigger_featured_genre_query();
                }
            }
            DiscoverAction::BrowseDiscoverGenre(genre) => {
                let prev_route = self.nav.route;
                let cleaned = genre.trim().to_owned();
                self.discover.search_query.clear();
                self.discover.genre = (!cleaned.is_empty()).then_some(cleaned);
                self.discover.index_year = DiscoverSeasonYear::All;
                self.discover.index_quarter = DiscoverQuarter::All;
                self.discover.sort = DiscoverSort::Recommended;
                self.discover.search_results = None;
                self.nav.route = Route::Discover;
                self.push_nav_history(prev_route);
                self.discover.tab = DiscoverTab::Index;
                self.trigger_index_query();
            }
            DiscoverAction::BrowseDiscoverTopRanked => {
                let prev_route = self.nav.route;
                self.discover.search_query.clear();
                self.discover.genre = None;
                self.discover.index_year = DiscoverSeasonYear::All;
                self.discover.index_quarter = DiscoverQuarter::All;
                self.discover.sort = DiscoverSort::Rank;
                self.discover.search_results = None;
                self.nav.route = Route::Discover;
                self.push_nav_history(prev_route);
                self.discover.tab = DiscoverTab::Index;
                self.trigger_index_query();
            }
            DiscoverAction::SetDiscoverGenre(genre) => {
                self.discover.genre = genre.and_then(|g| {
                    let trimmed = g.trim().to_owned();
                    (!trimmed.is_empty()).then_some(trimmed)
                });
                self.discover.search_results = None;
                self.trigger_index_query();
            }
            DiscoverAction::SetDiscoverIndexYear(year) => {
                self.discover.index_year = year;
                self.discover.search_results = None;
                self.trigger_index_query();
            }
            DiscoverAction::SetDiscoverIndexQuarter(quarter) => {
                self.discover.index_quarter = quarter;
                self.discover.search_results = None;
                self.trigger_index_query();
            }
            DiscoverAction::SetDiscoverSort(sort) => {
                self.discover.sort = sort;
                match self.discover.tab {
                    DiscoverTab::Seasonal => {
                        self.discover.season_results = None;
                        self.trigger_season_query();
                    }
                    DiscoverTab::Index => {
                        self.discover.search_results = None;
                        self.trigger_index_query();
                    }
                    DiscoverTab::Featured => {}
                }
            }
        }
    }
}
