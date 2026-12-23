//! Decides which covers the active page can show, so downloads and GPU uploads stay viewport-scoped.

use std::collections::HashSet;

use anineko_app::{AninekoApp, DiscoverTab, Route, ScheduleViewMode};
use anineko_core::{BangumiSubject, CollectionStatus, HomeSectionKind};

pub(super) struct VisibleTexturesPlan<'a> {
    pub posters: Vec<&'a BangumiSubject>,
    pub backdrops: Vec<&'a BangumiSubject>,
}

/// Collects viewport-scoped posters and backdrops separately so poster walls do not synthesize
/// 16:9 backdrops or query AniList banners, and Schedule only loads the 7 day-column headers.
pub(super) fn collect_visible_texture_plan(app: &AninekoApp) -> VisibleTexturesPlan<'_> {
    fn extend_unique<'a>(
        seen: &mut HashSet<u64>,
        out: &mut Vec<&'a BangumiSubject>,
        items: impl IntoIterator<Item = &'a BangumiSubject>,
        limit: usize,
    ) {
        for s in items.into_iter().take(limit) {
            if seen.insert(s.id) {
                out.push(s);
            }
        }
    }

    let mut posters = Vec::new();
    let mut backdrops = Vec::new();
    let mut seen_posters = HashSet::new();
    let mut seen_backdrops = HashSet::new();

    match app.nav.route {
        Route::Tracking => {
            for sec in &app.settings.home_sections {
                if !sec.visible {
                    continue;
                }
                match sec.kind {
                    HomeSectionKind::Hero => {
                        let focus = app
                            .home_focus_item()
                            .and_then(|item| app.subject(item.subject_id));
                        extend_unique(&mut seen_backdrops, &mut backdrops, focus, 1);
                        let updates = app
                            .pending_update_items()
                            .into_iter()
                            .filter_map(|item| app.subject(item.subject_id));
                        extend_unique(&mut seen_posters, &mut posters, updates, 8);
                    }
                    HomeSectionKind::ContinueWatching => {
                        let cw = app
                            .continue_watching_items()
                            .into_iter()
                            .filter_map(|item| app.subject(item.subject_id));
                        extend_unique(&mut seen_backdrops, &mut backdrops, cw, 8);
                    }
                    HomeSectionKind::TrackingGrid => {
                        extend_unique(
                            &mut seen_posters,
                            &mut posters,
                            app.subjects_in_collection(app.tracking.collection_tab),
                            app.tracking.visible_limit,
                        );
                    }
                    HomeSectionKind::TodaySchedule => {
                        let today = app
                            .schedule_for_day(AninekoApp::today_air_day())
                            .iter()
                            .filter_map(|entry| app.subject(entry.subject_id));
                        extend_unique(&mut seen_posters, &mut posters, today, 12);
                    }
                    HomeSectionKind::LocalLibraryQuick => {
                        let local = app
                            .filtered_local_library_groups()
                            .into_iter()
                            .filter_map(|g| g.subject_id.and_then(|sid| app.subject(sid)));
                        extend_unique(&mut seen_posters, &mut posters, local, 12);
                    }
                }
            }
        }
        Route::Schedule => {
            if app.tracking.schedule_view_mode == ScheduleViewMode::DailyGrid {
                let day_subjects = app
                    .schedule_for_day(app.tracking.schedule_selected_day)
                    .iter()
                    .filter_map(|entry| app.subject(entry.subject_id))
                    .filter(|sub| {
                        !app.tracking.schedule_watching_only
                            || sub.collection == Some(CollectionStatus::Watching)
                    });
                extend_unique(&mut seen_posters, &mut posters, day_subjects, usize::MAX);
            }
        }
        Route::Discover => match app.discover.tab {
            DiscoverTab::Featured => {
                let mut seasonal =
                    app.seasonal_subjects(app.discover.season_year, app.discover.quarter);
                let trending = app.trending_subjects();
                if seasonal.is_empty() {
                    seasonal = trending.clone();
                }
                extend_unique(
                    &mut seen_backdrops,
                    &mut backdrops,
                    seasonal.iter().copied(),
                    5,
                );
                extend_unique(&mut seen_posters, &mut posters, seasonal.iter().copied(), 8);
                extend_unique(&mut seen_posters, &mut posters, trending.iter().copied(), 8);

                let (_, _, recs) = app.same_type_recommendations_detailed();
                extend_unique(&mut seen_posters, &mut posters, recs, 8);

                let mut genre_items = app.featured_genre_subjects();
                if genre_items.is_empty() {
                    genre_items = trending;
                }
                extend_unique(&mut seen_posters, &mut posters, genre_items, 8);

                extend_unique(
                    &mut seen_posters,
                    &mut posters,
                    app.top_ranked_subjects(),
                    8,
                );
            }
            DiscoverTab::Seasonal => {
                let seasonal =
                    app.seasonal_subjects(app.discover.season_year, app.discover.quarter);
                extend_unique(&mut seen_posters, &mut posters, seasonal, usize::MAX);
            }
            DiscoverTab::Index => {
                extend_unique(
                    &mut seen_posters,
                    &mut posters,
                    app.filtered_index_subjects(),
                    usize::MAX,
                );
            }
        },
        Route::Detail(_) => {
            let sub = app.active_detail_subject();
            posters.push(sub);
            backdrops.push(sub);
        }
        Route::Watch(_) => {
            if let Some(sub) = app.active_watch_subject_opt() {
                posters.push(sub);
            }
        }
        Route::Library => {
            let local = app
                .filtered_local_library_groups()
                .into_iter()
                .filter_map(|g| g.subject_id.and_then(|sid| app.subject(sid)));
            extend_unique(&mut seen_posters, &mut posters, local, usize::MAX);
        }
        Route::Cache | Route::Settings => {}
    }

    VisibleTexturesPlan { posters, backdrops }
}

/// Collects only the Bangumi subjects whose posters are actually rendered by the active route/tab
/// so cover downloads and GPU uploads stay viewport-scoped instead of downloading the whole catalog.
#[cfg(test)]
pub(super) fn collect_visible_subjects(app: &AninekoApp) -> Vec<&BangumiSubject> {
    let plan = collect_visible_texture_plan(app);
    let mut seen = HashSet::with_capacity(plan.posters.len() + plan.backdrops.len());
    let mut out = Vec::with_capacity(plan.posters.len() + plan.backdrops.len());
    for s in plan.backdrops.into_iter().chain(plan.posters) {
        if seen.insert(s.id) {
            out.push(s);
        }
    }
    out
}
