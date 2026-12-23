use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::actions::{AppAction, DownloadAction, PlaybackAction, SettingsAction, ShellAction};
use crate::formatters::*;
use crate::library;
use crate::state::AninekoApp;
use crate::types::*;
use anineko_core::{
    AirDay, BangumiSubject, CollectionStatus, DownloadState, DownloadTaskSnapshot, EpisodeStatus,
    LocalLibraryFilter, LocalLibraryGroup, LocalMediaItem, MediaSourceItem, ScheduleEntry,
    SourceProtocol, StorageIntent, SubjectImages, today_unix_day,
};
use anineko_tracker::AnimeSubject;

impl AninekoApp {
    pub(crate) fn rebuild_subject_index(&mut self) {
        self.subject_index = build_subject_index(&self.catalog.subjects);
        self.bump_catalog_revision();
    }

    pub(crate) fn bump_catalog_revision(&mut self) {
        self.catalog_revision = self.catalog_revision.saturating_add(1);
        // The demo catalog states its own aired episodes.
        if self.services.is_live_runtime() {
            self.aired_day = today_unix_day();
            for subject in &mut self.catalog.subjects {
                subject.refresh_aired_state(self.aired_day);
            }
        }
        if let Ok(mut guard) = self.rec_cache.write() {
            *guard = None;
        }
    }

    pub(crate) fn push_subject(&mut self, subject: BangumiSubject) {
        let idx = self.catalog.subjects.len();
        self.subject_index.insert(subject.id, idx);
        self.catalog.subjects.push(subject);
        self.bump_catalog_revision();
    }

    pub(crate) fn replace_subjects(&mut self, subjects: Vec<BangumiSubject>) {
        self.catalog.subjects = subjects;
        self.rebuild_subject_index();
    }

    pub(crate) fn subject_index_in_sync(&self) -> bool {
        let len = self.catalog.subjects.len();
        if self.subject_index.len() != len {
            return false;
        }
        if len == 0 {
            return true;
        }
        let first_ok = self.subject_index.get(&self.catalog.subjects[0].id) == Some(&0);
        let last_ok =
            self.subject_index.get(&self.catalog.subjects[len - 1].id) == Some(&(len - 1));
        first_ok && last_ok
    }

    #[must_use]
    pub fn subject(&self, subject_id: SubjectId) -> Option<&BangumiSubject> {
        if let Some(&idx) = self.subject_index.get(&subject_id)
            && let Some(sub) = self.catalog.subjects.get(idx)
            && sub.id == subject_id
        {
            return Some(sub);
        }
        if self.subject_index_in_sync() {
            return None;
        }
        self.catalog.subjects.iter().find(|s| s.id == subject_id)
    }

    pub(crate) fn subject_mut(&mut self, subject_id: SubjectId) -> Option<&mut BangumiSubject> {
        if let Some(&idx) = self.subject_index.get(&subject_id)
            && self
                .catalog
                .subjects
                .get(idx)
                .is_some_and(|s| s.id == subject_id)
        {
            return self.catalog.subjects.get_mut(idx);
        }
        if !self.subject_index_in_sync() {
            self.rebuild_subject_index();
            if let Some(&idx) = self.subject_index.get(&subject_id) {
                return self.catalog.subjects.get_mut(idx);
            }
        }
        None
    }

    /// Broadcast schedule entries for a specific weekday.
    #[must_use]
    pub fn schedule_for_day(&self, day: AirDay) -> &[ScheduleEntry] {
        self.catalog
            .schedule
            .iter()
            .find(|d| d.day == day)
            .map_or(&[], |d| d.items.as_slice())
    }

    /// Bangumi trending / popular anime in live heat order.
    #[must_use]
    pub fn trending_subjects(&self) -> Vec<&BangumiSubject> {
        let mut items: Vec<&BangumiSubject> = self
            .discover
            .trending_ids
            .iter()
            .filter_map(|&id| self.subject(id))
            .collect();
        if items.is_empty() {
            items = self.catalog.subjects.iter().collect();
        }
        items
    }

    /// Bangumi top-ranked anime masterpieces ordered by Bangumi rank / score.
    #[must_use]
    pub fn top_ranked_subjects(&self) -> Vec<&AnimeSubject> {
        let mut items: Vec<&AnimeSubject> = self
            .discover
            .top_ranked_ids
            .iter()
            .filter_map(|&id| self.subject(id))
            .filter(|s| s.rank.is_some() || s.score > 0.0)
            .collect();
        if items.is_empty() {
            items = self.catalog.subjects.iter().collect();
            items.sort_by(|a, b| {
                a.rank
                    .unwrap_or(u32::MAX)
                    .cmp(&b.rank.unwrap_or(u32::MAX))
                    .then_with(|| b.score.total_cmp(&a.score))
            });
        }
        items
    }

    /// Inspects the user's `Watching` / `Done` anime tags (e.g. *葬送的芙莉莲* → `奇幻 / 治愈 / 冒险`)
    /// and ranks unwatched/other Bangumi subjects by shared tag overlap + Bangumi score.
    ///
    /// Returns `(reason_label, ranked_subjects)`.
    #[must_use]
    pub fn same_type_recommendations(&self) -> (String, Vec<&AnimeSubject>) {
        let (reason, _tags, items) = self.same_type_recommendations_detailed();
        (reason, items)
    }

    pub(crate) fn recommendation_cache_key(&self) -> RecommendationCacheKey {
        RecommendationCacheKey {
            catalog_revision: self.catalog_revision,
            subject_count: self.catalog.subjects.len(),
            first_sig: self.catalog.subjects.first().map(|s| (s.id, s.collection)),
            last_sig: self.catalog.subjects.last().map(|s| (s.id, s.collection)),
            active_subject_id: self.playback.subject_id,
        }
    }

    pub(crate) fn ensure_recommendation_cache(&self) -> RecommendationCache {
        let key = self.recommendation_cache_key();
        if let Ok(guard) = self.rec_cache.read()
            && let Some(cached) = guard.as_ref()
            && cached.key == key
        {
            return cached.clone();
        }

        let mut watched_or_watching: Vec<&AnimeSubject> = self
            .catalog
            .subjects
            .iter()
            .filter(|s| {
                matches!(
                    s.collection,
                    Some(CollectionStatus::Watching | CollectionStatus::Done)
                )
            })
            .collect();

        // Prioritize the user's currently active Watching anime (if it has genre tags),
        // then Watching subjects with curated genre tags & highest Bangumi score.
        let active_sid = self.playback.subject_id;
        watched_or_watching.sort_by(|a, b| {
            let a_active = a.id == active_sid && a.tags.iter().any(|t| is_curated_genre_tag(t));
            let b_active = b.id == active_sid && b.tags.iter().any(|t| is_curated_genre_tag(t));
            let a_watching = a.collection == Some(CollectionStatus::Watching);
            let b_watching = b.collection == Some(CollectionStatus::Watching);
            let a_has_curated = a.tags.iter().any(|t| is_curated_genre_tag(t));
            let b_has_curated = b.tags.iter().any(|t| is_curated_genre_tag(t));
            let a_has_tags = a.tags.iter().any(|t| is_meaningful_genre_tag(t));
            let b_has_tags = b.tags.iter().any(|t| is_meaningful_genre_tag(t));
            b_active
                .cmp(&a_active)
                .then_with(|| b_watching.cmp(&a_watching))
                .then_with(|| b_has_curated.cmp(&a_has_curated))
                .then_with(|| b_has_tags.cmp(&a_has_tags))
                .then_with(|| b.score.total_cmp(&a.score))
        });

        let anchor = watched_or_watching.first().copied();
        let watched_ids: HashSet<SubjectId> = watched_or_watching.iter().map(|s| s.id).collect();

        let mut taste_weights: HashMap<String, f32> = HashMap::new();
        let mut profile_tags: HashSet<String> = HashSet::new();
        for sub in &watched_or_watching {
            let base = if sub.collection == Some(CollectionStatus::Watching) {
                1.5
            } else {
                1.0
            };
            let anchor_boost = if anchor.is_some_and(|a| a.id == sub.id) {
                1.8
            } else {
                0.0
            };
            for tag in sub.tags.iter().filter(|t| is_meaningful_genre_tag(t)) {
                let lower = tag.to_lowercase();
                profile_tags.insert(lower.clone());
                let genre_mult = if is_curated_genre_tag(tag) { 1.4 } else { 0.8 };
                *taste_weights.entry(lower).or_insert(0.0) += (base + anchor_boost) * genre_mult;
            }
        }

        let mut anchor_tags: Vec<String> = anchor
            .map(|a| {
                let mut curated: Vec<String> = a
                    .tags
                    .iter()
                    .filter(|t| is_curated_genre_tag(t))
                    .take(3)
                    .cloned()
                    .collect();
                if curated.len() < 3 {
                    for t in a.tags.iter().filter(|t| is_meaningful_genre_tag(t)) {
                        if !curated.iter().any(|existing| existing == t) {
                            curated.push(t.clone());
                            if curated.len() >= 3 {
                                break;
                            }
                        }
                    }
                }
                curated
            })
            .unwrap_or_default();

        if anchor_tags.is_empty() {
            let mut ranked_tags: Vec<(String, f32)> =
                taste_weights.iter().map(|(k, &w)| (k.clone(), w)).collect();
            ranked_tags.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            anchor_tags = ranked_tags.into_iter().take(3).map(|(k, _)| k).collect();
        }

        let score_candidate = |sub: &AnimeSubject| -> (usize, f32) {
            let mut overlap_count = 0usize;
            let mut overlap_weight = 0.0f32;
            for tag in sub.tags.iter().filter(|t| is_meaningful_genre_tag(t)) {
                if let Some(&w) = taste_weights.get(&tag.to_lowercase()) {
                    overlap_count += 1;
                    overlap_weight += w;
                }
            }
            let cover_bonus = if sub.cover_url().starts_with("http") {
                1.2
            } else {
                0.0
            };
            let total = overlap_weight * 3.0 + sub.score.max(0.0) * 0.55 + cover_bonus;
            (overlap_count, total)
        };

        // Prefer unwatched / non-Watching / non-Done Bangumi subjects first.
        let mut primary: Vec<(&AnimeSubject, usize, f32)> = self
            .catalog
            .subjects
            .iter()
            .filter(|s| !watched_ids.contains(&s.id))
            .map(|s| {
                let (cnt, sc) = score_candidate(s);
                (s, cnt, sc)
            })
            .collect();
        primary.sort_by(|a, b| {
            (b.1 > 0)
                .cmp(&(a.1 > 0))
                .then_with(|| b.2.total_cmp(&a.2))
                .then_with(|| b.0.score.total_cmp(&a.0.score))
        });

        let mut ranked_ids: Vec<SubjectId> = primary.into_iter().map(|(s, _, _)| s.id).collect();

        // If the offline catalog has fewer than 5 unwatched subjects, top up from other non-anchor subjects.
        if ranked_ids.len() < 5 {
            let anchor_id = anchor.map(|a| a.id);
            let mut existing_ids: HashSet<SubjectId> = ranked_ids.iter().copied().collect();
            let mut extras: Vec<(&AnimeSubject, usize, f32)> = self
                .catalog
                .subjects
                .iter()
                .filter(|s| Some(s.id) != anchor_id && !existing_ids.contains(&s.id))
                .map(|s| {
                    let (cnt, sc) = score_candidate(s);
                    (s, cnt, sc)
                })
                .collect();
            extras.sort_by(|a, b| {
                (b.1 > 0)
                    .cmp(&(a.1 > 0))
                    .then_with(|| b.2.total_cmp(&a.2))
                    .then_with(|| b.0.score.total_cmp(&a.0.score))
            });
            for (s, _, _) in extras {
                if existing_ids.insert(s.id) {
                    ranked_ids.push(s.id);
                }
                if ranked_ids.len() >= 10 {
                    break;
                }
            }
        }

        let reason = match anchor {
            Some(a) => format!("因为你在看《{}》", a.display_title()),
            None => "为你精选高分人气动画".to_owned(),
        };

        let computed = RecommendationCache {
            key,
            profile_tags,
            reason,
            anchor_tags,
            ranked_ids,
        };
        if let Ok(mut guard) = self.rec_cache.write() {
            *guard = Some(computed.clone());
        }
        computed
    }

    /// Detailed variant of [`Self::same_type_recommendations`] also returning the top matched genre tags.
    #[must_use]
    pub fn same_type_recommendations_detailed(&self) -> (String, Vec<String>, Vec<&AnimeSubject>) {
        let cached = self.ensure_recommendation_cache();
        let ranked: Vec<&AnimeSubject> = cached
            .ranked_ids
            .iter()
            .filter_map(|&id| self.subject(id))
            .collect();
        (cached.reason, cached.anchor_tags, ranked)
    }

    /// Returns the lowercased set of meaningful genre tags across the user's `Watching`/`Done` profile.
    /// Cached per catalog revision to avoid repeated `HashSet` rebuilds when rendering card grids.
    #[must_use]
    pub fn watching_profile_tags(&self) -> HashSet<String> {
        let key = self.recommendation_cache_key();
        if let Ok(guard) = self.rec_cache.read()
            && let Some(cached) = guard.as_ref()
            && cached.key == key
        {
            return cached.profile_tags.clone();
        }
        self.ensure_recommendation_cache().profile_tags
    }

    /// Matches `subject`'s meaningful genre tags against a precomputed `profile_tags` set.
    #[must_use]
    pub fn shared_tags_from_profile(
        subject: &AnimeSubject,
        profile_tags: &HashSet<String>,
    ) -> Vec<String> {
        subject
            .tags
            .iter()
            .filter(|t| is_meaningful_genre_tag(t) && profile_tags.contains(&t.to_lowercase()))
            .take(2)
            .cloned()
            .collect()
    }

    /// Returns shared meaningful genre tags between `subject` and the user's `Watching`/`Done` profile.
    #[must_use]
    pub fn shared_tags_with_watching(&self, subject: &AnimeSubject) -> Vec<String> {
        let key = self.recommendation_cache_key();
        if let Ok(guard) = self.rec_cache.read()
            && let Some(cached) = guard.as_ref()
            && cached.key == key
        {
            return Self::shared_tags_from_profile(subject, &cached.profile_tags);
        }
        let cached = self.ensure_recommendation_cache();
        Self::shared_tags_from_profile(subject, &cached.profile_tags)
    }

    /// Seasonal Bangumi anime matching `(year, quarter)` — combines live Bangumi seasonal
    /// results when matching the active selection with instant client-side filtering over all
    /// hydrated Bangumi subjects!
    #[must_use]
    pub fn seasonal_subjects(
        &self,
        year: DiscoverSeasonYear,
        quarter: DiscoverQuarter,
    ) -> Vec<&AnimeSubject> {
        let mut items: Vec<&AnimeSubject> = Vec::new();
        let mut seen: HashSet<SubjectId> = HashSet::new();

        if year == self.discover.season_year
            && quarter == self.discover.quarter
            && let Some(ids) = &self.discover.season_results
        {
            for &id in ids {
                if let Some(sub) = self.subject(id)
                    && year.matches_air_date(&sub.air_date)
                    && quarter.matches_air_date(&sub.air_date)
                    && seen.insert(id)
                {
                    items.push(sub);
                }
            }
        }

        for sub in &self.catalog.subjects {
            if year.matches_air_date(&sub.air_date)
                && quarter.matches_air_date(&sub.air_date)
                && seen.insert(sub.id)
            {
                items.push(sub);
            }
        }

        sort_discover_subjects(&mut items, self.discover.sort);
        items
    }

    /// Anime displayed on `精选推荐 -> 题材探索` for `self.featured_genre`.
    #[must_use]
    pub fn featured_genre_subjects(&self) -> Vec<&AnimeSubject> {
        let genre_lower = self.discover.featured_genre.trim().to_lowercase();
        let mut items: Vec<&AnimeSubject> = Vec::new();
        let mut seen: HashSet<SubjectId> = HashSet::new();

        if let Some(ids) = &self.discover.featured_genre_results {
            for &id in ids {
                if let Some(sub) = self.subject(id)
                    && seen.insert(id)
                {
                    items.push(sub);
                }
            }
        }

        for sub in &self.catalog.subjects {
            if seen.contains(&sub.id) {
                continue;
            }
            let matches = genre_lower.is_empty()
                || sub
                    .tags
                    .iter()
                    .any(|t| t.to_lowercase().contains(&genre_lower))
                || sub.summary.to_lowercase().contains(&genre_lower);
            if matches && seen.insert(sub.id) {
                items.push(sub);
            }
        }

        if self.discover.featured_genre_results.is_none() {
            items.sort_by(|a, b| {
                let a_http = a.cover_url().starts_with("http");
                let b_http = b.cover_url().starts_with("http");
                b_http
                    .cmp(&a_http)
                    .then_with(|| b.score.total_cmp(&a.score))
            });
        }
        items
    }

    /// Multi-faceted streaming index subjects for `找番 -> 分类索引`, combining live Bangumi
    /// search results with instant client-side filtering over all hydrated subjects.
    #[must_use]
    pub fn filtered_index_subjects(&self) -> Vec<&AnimeSubject> {
        let needle = self.discover.search_query.trim().to_lowercase();
        let genre_lower = self
            .discover
            .genre
            .as_deref()
            .map(|g| g.trim().to_lowercase())
            .filter(|g| !g.is_empty());

        let matches_filters = |s: &BangumiSubject, require_genre: bool| -> bool {
            let text_ok = needle.is_empty()
                || s.name.to_lowercase().contains(&needle)
                || s.name_cn.to_lowercase().contains(&needle)
                || s.summary.to_lowercase().contains(&needle)
                || s.tags.iter().any(|t| t.to_lowercase().contains(&needle));
            let genre_ok = !require_genre
                || genre_lower.as_ref().is_none_or(|gl| {
                    s.tags.iter().any(|t| t.to_lowercase().contains(gl))
                        || s.summary.to_lowercase().contains(gl)
                });
            let year_ok = self.discover.index_year.matches_air_date(&s.air_date);
            let quarter_ok = self.discover.index_quarter.matches_air_date(&s.air_date);
            text_ok && genre_ok && year_ok && quarter_ok
        };

        let mut items: Vec<&AnimeSubject> = Vec::new();
        let mut seen: HashSet<SubjectId> = HashSet::new();

        if let Some(ids) = &self.discover.search_results {
            // Live Bangumi results already matched the server-side tag/keyword query; still honor
            // year & quarter bounds strictly.
            for &id in ids {
                if let Some(sub) = self.subject(id)
                    && self.discover.index_year.matches_air_date(&sub.air_date)
                    && self.discover.index_quarter.matches_air_date(&sub.air_date)
                    && seen.insert(id)
                {
                    items.push(sub);
                }
            }
        }

        // Also include matching hydrated local catalog subjects for instant responsive feedback.
        for sub in &self.catalog.subjects {
            if !seen.contains(&sub.id) && matches_filters(sub, true) && seen.insert(sub.id) {
                items.push(sub);
            }
        }

        // Only re-sort when explicit ordering or when no live server ordering is active.
        if self.discover.search_results.is_none() || self.discover.sort != DiscoverSort::Recommended
        {
            sort_discover_subjects(&mut items, self.discover.sort);
        }
        items
    }

    /// Subjects matching a specific Bangumi 5-state collection bucket.
    #[must_use]
    pub fn subjects_in_collection(&self, status: CollectionStatus) -> Vec<&BangumiSubject> {
        self.catalog
            .subjects
            .iter()
            .filter(|s| s.collection == Some(status))
            .collect()
    }

    /// Counts all 5 Bangumi collection buckets in a single linear pass over `catalog.subjects`,
    /// ordered to match [`CollectionStatus::all()`].
    #[must_use]
    pub fn collection_counts(&self) -> [usize; 5] {
        let mut counts = [0usize; 5];
        for s in &self.catalog.subjects {
            if let Some(status) = s.collection {
                let idx = match status {
                    CollectionStatus::Watching => 0,
                    CollectionStatus::Wish => 1,
                    CollectionStatus::Done => 2,
                    CollectionStatus::OnHold => 3,
                    CollectionStatus::Dropped => 4,
                };
                counts[idx] += 1;
            }
        }
        counts
    }

    /// Pushes `from` onto navigation back history and clears the forward stack.
    pub(crate) fn push_nav_history(&mut self, from: Route) {
        if from == self.nav.route {
            return;
        }
        if self.nav.back_stack.last().copied() != Some(from) {
            self.nav.back_stack.push(from);
            if self.nav.back_stack.len() > 50 {
                self.nav.back_stack.remove(0);
            }
        }
        self.nav.forward_stack.clear();
    }

    /// Returns `true` when there is a previous route to navigate back to.
    #[must_use]
    pub fn can_go_back(&self) -> bool {
        !self.nav.back_stack.is_empty()
    }

    /// Returns `true` when there is a forward route in navigation history.
    #[must_use]
    pub fn can_go_forward(&self) -> bool {
        !self.nav.forward_stack.is_empty()
    }

    /// Sets a brief transient Watch stage OSD message (~1.8s).
    pub(crate) fn set_watch_osd(&mut self, message: impl Into<String>) {
        self.watch.osd_message = Some((message.into(), std::time::Instant::now()));
    }

    /// Returns the active transient Watch OSD message if it has not expired yet.
    #[must_use]
    pub fn active_watch_osd_text(&self) -> Option<&str> {
        self.watch
            .osd_message
            .as_ref()
            .filter(|(_, ts)| ts.elapsed() < std::time::Duration::from_millis(1800))
            .map(|(text, _)| text.as_str())
    }

    /// Opens the standalone Seanime-style Anime Detail page without auto-starting playback.
    pub fn open_anime_detail(&mut self, subject_id: SubjectId) {
        let prev_route = self.nav.route;
        if !matches!(self.nav.route, Route::Detail(_) | Route::Watch(_)) {
            self.nav.detail_return_route = self.nav.route;
            self.nav.previous_route = self.nav.route;
        }
        if self.nav.detail_subject_id != subject_id {
            self.watch.detail_episode_limit = 48;
            self.hydration.detail_error = None;
        }
        self.nav.detail_subject_id = subject_id;
        self.nav.route = Route::Detail(subject_id);
        self.push_nav_history(prev_route);

        let (has_cached_detail, target_ep, target_has_local_file) = self
            .subject(subject_id)
            .map(|s| {
                let target_ep_obj = s
                    .episodes
                    .iter()
                    .find(|ep| {
                        ep.status != EpisodeStatus::Watched && ep.status != EpisodeStatus::Unaired
                    })
                    .or_else(|| s.episodes.first());
                let target_ep = target_ep_obj.map(|ep| ep.number);
                let target_has_local_file = target_ep_obj
                    .and_then(|ep| ep.local_path.as_deref())
                    .is_some_and(|p| {
                        self.library.items.iter().any(|item| item.path == p)
                            || Path::new(p).is_file()
                    });
                let has_cached_detail = !s.episodes.is_empty() && !s.summary.trim().is_empty();
                (has_cached_detail, target_ep, target_has_local_file)
            })
            .unwrap_or((false, None, false));

        if !is_synthetic_local_subject_id(subject_id)
            && (self.settings.bangumi.connected
                || (self.services.is_live_runtime() && !has_cached_detail))
        {
            let _ = self.services.request_refresh_subject_detail(subject_id);
        }
        if self.services.is_live_runtime()
            && self.sources.subject_id != Some(subject_id)
            && !target_has_local_file
        {
            let _ = self.request_episode_sources(subject_id, target_ep);
        }
    }

    /// Active Watch or Detail page subject (`None` when catalog is empty or ID missing).
    #[must_use]
    pub fn active_watch_subject_opt(&self) -> Option<&BangumiSubject> {
        let id = match self.nav.route {
            Route::Watch(id) | Route::Detail(id) => id,
            _ if self.playback.subject_id > 0 => self.playback.subject_id,
            _ => self.nav.detail_subject_id,
        };
        if id > 0
            && let Some(sub) = self.subject(id)
        {
            return Some(sub);
        }
        self.catalog.subjects.first()
    }

    /// Active subject for `Route::Detail(_)` or `Route::Watch(_)`.
    #[must_use]
    pub fn active_detail_subject(&self) -> &BangumiSubject {
        self.active_watch_subject()
    }

    /// Resumable 16:9 items for the Home Dashboard `继续观看` shelf.
    #[must_use]
    pub fn continue_watching_items(&self) -> Vec<ContinueWatchingItem> {
        let mut items = Vec::new();
        let mut seen_subjects = HashSet::new();
        for entry in &self.watch_history {
            if let Some(sid) = entry.subject_id
                && !seen_subjects.insert(sid)
            {
                continue;
            }
            let ratio = if entry.duration_secs > 0.0 {
                (entry.position_secs / entry.duration_secs).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            if ratio >= FINISHED_RATIO {
                // A finished episode has nothing left to continue; offer the next aired one instead.
                if let Some(next) = entry
                    .subject_id
                    .and_then(|sid| self.subject(sid))
                    .and_then(|sub| next_unwatched_after(sub, entry.episode_number))
                {
                    items.push(next);
                    if items.len() >= 8 {
                        return items;
                    }
                }
                continue;
            }
            let file_path = entry.local_path.clone().filter(|p| !p.trim().is_empty());
            items.push(ContinueWatchingItem {
                subject_id: entry.subject_id.unwrap_or(0),
                title: entry.title.clone(),
                episode_id: entry.episode_id.unwrap_or(0),
                episode_number: entry.episode_number,
                episode_title: entry.episode_title.clone(),
                position_secs: entry.position_secs,
                duration_secs: entry.duration_secs,
                progress_ratio: ratio,
                source_label: entry.source_label.clone(),
                file_path,
            });
            if items.len() >= 8 {
                return items;
            }
        }

        for sub in self.subjects_in_collection(CollectionStatus::Watching) {
            if !seen_subjects.insert(sub.id) {
                continue;
            }
            let target_ep = sub.episodes.iter().find(|ep| {
                matches!(
                    ep.status,
                    EpisodeStatus::Cached | EpisodeStatus::Downloading | EpisodeStatus::Unwatched
                )
            });
            if target_ep.is_none() && !sub.episodes.is_empty() {
                // Caught up with everything that has aired.
                continue;
            }
            let (ep_id, ep_num, ep_title, pos, dur) = match target_ep {
                Some(ep) => (
                    ep.id,
                    ep.number,
                    ep.display_title().to_owned(),
                    ep.resume_position_secs
                        .or_else(|| self.local_tracking.get_resume(sub.id, ep.id))
                        .unwrap_or(0.0),
                    f64::from(ep.duration_secs.unwrap_or(1440)),
                ),
                None => (
                    sub.id.saturating_mul(1000).saturating_add(1),
                    (sub.watched_episodes.saturating_add(1)) as f32,
                    format!("第 {} 话", sub.watched_episodes.saturating_add(1)),
                    0.0,
                    1440.0,
                ),
            };
            let ratio = if dur > 0.0 {
                (pos / dur).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let file_path = target_ep.and_then(|ep| ep.local_path.clone());
            items.push(ContinueWatchingItem {
                subject_id: sub.id,
                title: sub.display_title().to_owned(),
                episode_id: ep_id,
                episode_number: ep_num,
                episode_title: ep_title,
                position_secs: pos,
                duration_secs: dur,
                progress_ratio: ratio,
                source_label: sub.studio.clone().unwrap_or_else(|| "追番进度".into()),
                file_path,
            });
            if items.len() >= 8 {
                break;
            }
        }
        items
    }

    /// The single item the Home focus card should resume: whatever was watched most recently.
    #[must_use]
    pub fn home_focus_item(&self) -> Option<ContinueWatchingItem> {
        self.continue_watching_items().into_iter().next()
    }

    /// Followed anime that have aired episodes the user has not watched yet (`待看更新`).
    ///
    /// Shows with the smallest backlog come first: those are the ones actually being kept up with,
    /// while long backlogs sink to the end.
    #[must_use]
    pub fn pending_update_items(&self) -> Vec<PendingUpdateItem> {
        let mut out: Vec<PendingUpdateItem> = self
            .subjects_in_collection(CollectionStatus::Watching)
            .into_iter()
            .filter_map(pending_update_for)
            .collect();
        out.sort_by_key(|item| item.backlog);
        out
    }

    /// Current local weekday mapped onto [`AirDay`] (UTC+8 fallback via std `SystemTime`).
    #[must_use]
    pub fn today_air_day() -> AirDay {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let local_days = (secs + 8 * 3600) / 86_400;
        let iso = ((local_days + 3) % 7) as u8 + 1;
        AirDay::from_iso_weekday(iso).unwrap_or(AirDay::Monday)
    }

    /// Number of anime airing today across the loaded schedule.
    #[must_use]
    pub fn today_schedule_count(&self) -> usize {
        self.schedule_for_day(Self::today_air_day()).len()
    }

    /// 6-column KPI summary for `本地库` (`Route::Library`).
    #[must_use]
    pub fn library_kpi_summary(&self) -> LibraryKpiSummary {
        let total_bytes = self.local_library_total_bytes(LocalLibraryFilter::All);
        let file_count = self.library.items.len();
        let anime_count = self.local_library_group_count(LocalLibraryFilter::All);
        let cached_count = self.local_library_group_count(LocalLibraryFilter::Cached);
        let user_added_count = self.local_library_group_count(LocalLibraryFilter::UserAdded);
        let watched_dirs_count = self.settings.user_library_dirs.len();
        LibraryKpiSummary {
            total_bytes,
            file_count,
            anime_count,
            cached_count,
            user_added_count,
            watched_dirs_count,
        }
    }

    /// Active Watch page subject (falls back to a static empty sentinel if catalog is empty).
    #[must_use]
    pub fn active_watch_subject(&self) -> &BangumiSubject {
        static EMPTY_SUBJECT: OnceLock<BangumiSubject> = OnceLock::new();
        self.active_watch_subject_opt().unwrap_or_else(|| {
            EMPTY_SUBJECT.get_or_init(|| BangumiSubject {
                id: 0,
                name: String::new(),
                name_cn: String::new(),
                summary: String::new(),
                score: 0.0,
                rank: None,
                air_date: String::new(),
                air_day: None,
                air_time: None,
                total_episodes: 0,
                aired_episodes: 0,
                watched_episodes: 0,
                season_number: 1,
                studio: None,
                tags: Vec::new(),
                images: SubjectImages::default(),
                collection: None,
                user_rate: None,
                user_comment: None,
                user_tags: Vec::new(),
                episodes: Vec::new(),
            })
        })
    }

    /// Ranked media sources for a given subject & optional episode number.
    #[must_use]
    pub fn sources_for_episode(
        &self,
        subject_id: SubjectId,
        episode_number: Option<f32>,
    ) -> Vec<&MediaSourceItem> {
        if self.services.is_live_runtime() && self.sources.subject_id != Some(subject_id) {
            return Vec::new();
        }
        let mut items: Vec<&MediaSourceItem> = self
            .catalog
            .sources
            .iter()
            .filter(|src| {
                episode_number.is_none()
                    || src.episode.is_none()
                    || src
                        .episode
                        .is_some_and(|e| (e - episode_number.unwrap_or(e)).abs() < 0.05)
            })
            .collect();
        if items.is_empty() && !self.services.is_live_runtime() {
            items = self.catalog.sources.iter().collect();
        }
        items.sort_by_key(|a| std::cmp::Reverse(a.quality_score));
        items
    }

    /// Number of currently enabled online streaming / self-hosted HTTP/HLS sources.
    #[must_use]
    pub fn enabled_online_source_count(&self) -> usize {
        self.settings
            .streaming_sources
            .iter()
            .filter(|s| s.enabled && s.kind.is_online_streaming())
            .count()
    }

    /// Total number of configured online streaming / self-hosted HTTP/HLS sources.
    #[must_use]
    pub fn configured_online_source_count(&self) -> usize {
        self.settings
            .streaming_sources
            .iter()
            .filter(|s| s.kind.is_online_streaming())
            .count()
    }

    /// Number of currently enabled BT / RSS sources.
    #[must_use]
    pub fn enabled_bt_source_count(&self) -> usize {
        self.settings
            .streaming_sources
            .iter()
            .filter(|s| s.enabled && !s.kind.is_online_streaming())
            .count()
    }

    /// Ranked media sources filtered by the active Watch source filter controls.
    #[must_use]
    pub fn filtered_sources_for_episode(
        &self,
        subject_id: SubjectId,
        episode_number: Option<f32>,
    ) -> Vec<&MediaSourceItem> {
        let mut items = self.sources_for_episode(subject_id, episode_number);
        if let Some(proto) = self.watch.source_protocol_filter {
            items.retain(|s| match proto {
                WatchSourceProtocolFilter::Online => {
                    matches!(s.protocol, SourceProtocol::Http | SourceProtocol::Hls)
                }
                WatchSourceProtocolFilter::BitTorrent => s.protocol == SourceProtocol::BitTorrent,
                WatchSourceProtocolFilter::Http => s.protocol == SourceProtocol::Http,
                WatchSourceProtocolFilter::Hls => s.protocol == SourceProtocol::Hls,
            });
        }
        if let Some(res_filter) = self
            .watch
            .source_resolution_filter
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            items.retain(|s| {
                s.resolution
                    .as_deref()
                    .is_some_and(|r| r.eq_ignore_ascii_case(res_filter))
            });
        }
        if let Some(sub_filter) = self
            .watch
            .source_subtitle_filter
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            items.retain(|s| {
                s.subtitle_tags
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case(sub_filter))
            });
        }
        if let Some(fansub_filter) = self
            .watch
            .source_fansub_filter
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let needle = fansub_filter.to_ascii_lowercase();
            items.retain(|s| {
                s.fansub_group
                    .as_deref()
                    .is_some_and(|g| g.to_ascii_lowercase().contains(&needle))
                    || s.provider.to_ascii_lowercase().contains(&needle)
            });
        }
        items
    }

    /// Selected download task snapshot for the 4-tab Inspector in `缓存`.
    #[must_use]
    pub fn selected_download(&self) -> Option<&DownloadTaskSnapshot> {
        let id = self.downloads.selected_id.as_ref()?;
        self.catalog.downloads.iter().find(|d| &d.id == id)
    }

    /// Download tasks filtered by `download_filter` and `download_search`.
    #[must_use]
    pub fn filtered_downloads(&self) -> Vec<&DownloadTaskSnapshot> {
        let needle = self.downloads.search.trim().to_lowercase();
        self.catalog
            .downloads
            .iter()
            .filter(|task| self.downloads.filter.matches(task))
            .filter(|task| {
                needle.is_empty()
                    || task.name.to_lowercase().contains(&needle)
                    || task.save_dir.to_lowercase().contains(&needle)
            })
            .collect()
    }

    /// Count of items matching a given `DownloadFilter` tab in `缓存`.
    #[must_use]
    pub fn download_count(&self, filter: DownloadFilter) -> usize {
        if filter == DownloadFilter::ArchivedLibrary {
            return self.catalog.library.len();
        }
        if filter == DownloadFilter::RssSubscriptions {
            return self.rss.store.rules.len();
        }
        self.catalog
            .downloads
            .iter()
            .filter(|t| filter.matches(t))
            .count()
    }

    /// Number of currently active (downloading / seeding) tasks.
    #[must_use]
    pub fn active_download_count(&self) -> usize {
        self.catalog
            .downloads
            .iter()
            .filter(|t| matches!(t.state, DownloadState::Downloading | DownloadState::Seeding))
            .count()
    }

    /// Number of download tasks currently in an error state.
    #[must_use]
    pub fn failed_download_count(&self) -> usize {
        self.catalog
            .downloads
            .iter()
            .filter(|t| t.state == DownloadState::Error)
            .count()
    }

    /// Aggregate global `(download_bps, upload_bps)` across all download tasks.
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

    /// Storage summary `(permanent_bytes, stream_cache_bytes)` for `缓存`.
    #[must_use]
    pub fn library_storage_usage(&self) -> (u64, u64) {
        if self.services.is_live_runtime()
            && (self.downloads.permanent_library_used_bytes > 0
                || self.downloads.stream_cache_used_bytes > 0
                || self.catalog.library.is_empty())
        {
            return (
                self.downloads.permanent_library_used_bytes,
                self.downloads.stream_cache_used_bytes,
            );
        }
        self.catalog
            .library
            .iter()
            .fold((0, 0), |(perm, cache), e| match e.intent {
                StorageIntent::PermanentLibrary => (perm.saturating_add(e.size_bytes), cache),
                StorageIntent::StreamCache => (perm, cache.saturating_add(e.size_bytes)),
            })
    }

    /// Rebuilds the in-memory `本地库` index synchronously from cached downloads/library entries
    /// and all user-added directories (`settings.user_library_dirs`).
    ///
    /// Used as the deterministic fallback for `NoopServiceHooks` and unit tests; live UI actions
    /// call [`Self::request_local_library_rescan`] so directory traversal runs off the UI thread.
    pub fn rescan_local_library(&mut self) {
        let mut user_items = library::scan_user_library_dirs(
            &self.settings.user_library_dirs,
            &self.catalog.subjects,
        );
        library::resolve_subject_matches_with_bindings(
            &mut user_items,
            &self.catalog.subjects,
            &self.library.bindings,
        );
        if self.services.is_live_runtime() {
            let mut entries = library::scan_archived_library_entries(
                &self.settings.download.permanent_library_dir,
                &self.settings.download.stream_cache_dir,
                &self.catalog.subjects,
            );
            library::resolve_library_entry_matches_with_bindings(
                &mut entries,
                &self.catalog.subjects,
                &self.library.bindings,
            );
            self.catalog.library = entries;
        }
        self.merge_local_library_items(user_items);
    }

    /// Triggers an asynchronous background rescan of `settings.user_library_dirs` when supported
    /// by the active [`AppServiceHooks`], or falls back to synchronous [`Self::rescan_local_library`].
    /// Returns `true` when queued asynchronously.
    pub fn request_local_library_rescan(&mut self, notify_on_complete: bool) -> bool {
        if self.services.submit_local_library_scan_full(
            self.settings.user_library_dirs.clone(),
            self.settings.download.permanent_library_dir.clone(),
            self.settings.download.stream_cache_dir.clone(),
        ) {
            self.library.pending_scan = true;
            self.library.notify_scan_complete |= notify_on_complete;
            return true;
        }
        if self
            .services
            .submit_local_library_scan(self.settings.user_library_dirs.clone())
        {
            self.library.pending_scan = true;
            self.library.notify_scan_complete |= notify_on_complete;
            return true;
        }
        self.rescan_local_library();
        false
    }

    pub(crate) fn merge_local_library_items(&mut self, user_items: Vec<LocalMediaItem>) {
        let require_existing = self.services.is_live_runtime();
        let mut combined = library::build_cached_local_items_strict(
            &self.catalog,
            &self.settings,
            require_existing,
        );
        let mut seen_paths: HashSet<String> = combined
            .iter()
            .map(|item| library::normalize_path_key(&item.path))
            .collect();
        for item in user_items {
            if seen_paths.insert(library::normalize_path_key(&item.path)) {
                combined.push(item);
            }
        }
        self.library.items = combined;
    }

    pub(crate) fn merge_local_library_items_with_disk(
        &mut self,
        cached_disk_items: Vec<LocalMediaItem>,
        user_items: Vec<LocalMediaItem>,
    ) {
        let mut combined = cached_disk_items;
        let mut seen_paths: HashSet<String> = combined
            .iter()
            .map(|item| library::normalize_path_key(&item.path))
            .collect();
        let require_existing = self.services.is_live_runtime();
        for item in library::build_cached_local_items_strict(
            &self.catalog,
            &self.settings,
            require_existing,
        ) {
            if seen_paths.insert(library::normalize_path_key(&item.path)) {
                combined.push(item);
            }
        }
        for item in user_items {
            if seen_paths.insert(library::normalize_path_key(&item.path)) {
                combined.push(item);
            }
        }
        self.library.items = combined;
    }

    /// Returns all indexed local media files matching `filter`.
    #[must_use]
    pub fn local_media_items_for_filter(&self, filter: LocalLibraryFilter) -> Vec<&LocalMediaItem> {
        self.library
            .items
            .iter()
            .filter(|item| filter.matches_origin(item.origin))
            .collect()
    }

    /// Returns local media files matching the active `self.library_filter`, search query,
    /// and sort mode (for `文件列表` view).
    #[must_use]
    pub fn filtered_local_media_items(&self) -> Vec<&LocalMediaItem> {
        let mut items = self.local_media_items_for_filter(self.library.filter);
        let needle = self.library.search.trim().to_lowercase();
        if !needle.is_empty() {
            items.retain(|item| {
                item.title.to_lowercase().contains(&needle)
                    || item.path.to_lowercase().contains(&needle)
                    || item
                        .fansub_group
                        .as_deref()
                        .is_some_and(|fg| fg.to_lowercase().contains(&needle))
            });
        }
        match self.library.sort {
            LocalLibrarySort::Title => {
                items.sort_by(|a, b| {
                    a.title
                        .to_lowercase()
                        .cmp(&b.title.to_lowercase())
                        .then_with(|| a.episode_number.total_cmp(&b.episode_number))
                });
            }
            LocalLibrarySort::EpisodeCount => {
                items.sort_by(|a, b| {
                    a.episode_number
                        .total_cmp(&b.episode_number)
                        .then_with(|| a.title.cmp(&b.title))
                });
            }
            LocalLibrarySort::TotalSize => {
                items.sort_by(|a, b| {
                    b.size_bytes
                        .cmp(&a.size_bytes)
                        .then_with(|| a.title.cmp(&b.title))
                });
            }
        }
        items
    }

    /// Returns grouped anime entries for a specific [`LocalLibraryFilter`].
    #[must_use]
    pub fn local_library_groups_for_filter(
        &self,
        filter: LocalLibraryFilter,
    ) -> Vec<LocalLibraryGroup> {
        let filtered: Vec<LocalMediaItem> = self
            .library
            .items
            .iter()
            .filter(|item| filter.matches_origin(item.origin))
            .cloned()
            .collect();
        library::group_local_media_items(&filtered)
    }

    /// Returns grouped anime entries for the active `self.library_filter`, filtered by search
    /// and sorted by `self.local_library_sort` (for `本地库` view).
    #[must_use]
    pub fn filtered_local_library_groups(&self) -> Vec<LocalLibraryGroup> {
        let mut groups = self.local_library_groups_for_filter(self.library.filter);
        let needle = self.library.search.trim().to_lowercase();
        if !needle.is_empty() {
            groups.retain(|g| {
                g.title.to_lowercase().contains(&needle)
                    || g.directory.to_lowercase().contains(&needle)
                    || g.episodes.iter().any(|e| {
                        e.path.to_lowercase().contains(&needle)
                            || e.fansub_group
                                .as_deref()
                                .is_some_and(|fg| fg.to_lowercase().contains(&needle))
                    })
            });
        }
        match self.library.sort {
            LocalLibrarySort::Title => {
                groups.sort_by_key(|a| a.title.to_lowercase());
            }
            LocalLibrarySort::EpisodeCount => {
                groups.sort_by(|a, b| {
                    b.episode_count
                        .cmp(&a.episode_count)
                        .then_with(|| a.title.cmp(&b.title))
                });
            }
            LocalLibrarySort::TotalSize => {
                groups.sort_by(|a, b| {
                    b.total_size_bytes
                        .cmp(&a.total_size_bytes)
                        .then_with(|| a.title.cmp(&b.title))
                });
            }
        }
        groups
    }

    /// Finds the active [`LocalLibraryGroup`] matching `group_key` (either `"sid:<id>"` or `"dir:<norm>"` / `"title:<norm>"`).
    #[must_use]
    pub fn find_local_library_group(&self, group_key: &str) -> Option<LocalLibraryGroup> {
        self.local_library_groups_for_filter(LocalLibraryFilter::All)
            .into_iter()
            .find(|g| {
                library::local_group_binding_key(&g.title, &g.directory) == group_key
                    || g.subject_id
                        .is_some_and(|sid| format!("sid:{sid}") == group_key)
            })
    }

    /// Number of anime groups matching `filter` inside `本地库`.
    #[must_use]
    pub fn local_library_group_count(&self, filter: LocalLibraryFilter) -> usize {
        self.local_library_groups_for_filter(filter).len()
    }

    /// Aggregate file size in bytes across all indexed files matching `filter`.
    #[must_use]
    pub fn local_library_total_bytes(&self, filter: LocalLibraryFilter) -> u64 {
        self.library
            .items
            .iter()
            .filter(|item| filter.matches_origin(item.origin))
            .fold(0u64, |acc, item| acc.saturating_add(item.size_bytes))
    }

    /// Searches anime titles, navigation routes, and quick actions for `Ctrl+K` Command Palette.
    #[must_use]
    pub fn search_commands(&self, query: &str) -> Vec<CommandEntry> {
        let mut all = Vec::new();
        let mut seen_subject_ids = HashSet::new();

        // 0. Live remote Bangumi matches fetched for the active palette query
        for &sid in &self.palette.remote_results {
            if let Some(subject) = self.subject(sid)
                && seen_subject_ids.insert(sid)
            {
                all.push(CommandEntry {
                    id: format!("subject:{}", subject.id),
                    title: subject.display_title().to_owned(),
                    subtitle: format!("在线检索 · {} · ★ {:.1}", subject.name, subject.score),
                    category: "Bangumi 在线搜索",
                    shortcut: None,
                    kind: CommandKind::Anime,
                });
            }
        }

        // 1. Anime subjects -> opens Seanime Detail page
        for subject in &self.catalog.subjects {
            if !seen_subject_ids.insert(subject.id) {
                continue;
            }
            all.push(CommandEntry {
                id: format!("subject:{}", subject.id),
                title: subject.display_title().to_owned(),
                subtitle: format!(
                    "{} · ★ {:.1} · {}/{} 话",
                    subject.name, subject.score, subject.watched_episodes, subject.total_episodes
                ),
                category: "番剧详情",
                shortcut: None,
                kind: CommandKind::Anime,
            });
        }

        // 2. Top-level routes
        let routes = [
            (
                "route:tracking",
                "前往 首页 / 我的追番",
                "继续观看、待看更新与 Bangumi 追番墙",
            ),
            (
                "route:schedule",
                "前往 放送日历",
                "7 列周一至周日新番放送网格时间表",
            ),
            (
                "route:discover",
                "前往 找番",
                "精选推荐聚光灯、按季度与分类索引",
            ),
            (
                "route:library",
                "前往 媒体库 · 本地番剧",
                "本地库：已缓存番剧与用户添加的本地目录",
            ),
            (
                "route:cache",
                "前往 媒体库 · 下载任务",
                "查看缓存进度、暂停 / 恢复与限速",
            ),
            (
                "route:rss",
                "前往 媒体库 · 自动追新",
                "管理 RSS 追新规则与检查频率",
            ),
            (
                "route:settings",
                "前往 设置",
                "外观、播放、下载、数据源与账号",
            ),
        ];
        for (id, title, sub) in routes {
            all.push(CommandEntry {
                id: id.into(),
                title: title.into(),
                subtitle: sub.into(),
                category: "页面跳转",
                shortcut: shortcut_for_command(id),
                kind: CommandKind::Route,
            });
        }

        // 3. Quick actions
        let actions = [
            (
                "action:bangumi_account",
                "登录 / 管理 Bangumi 账号",
                "配置个人访问令牌或 OAuth2 授权以同步真实追番",
            ),
            (
                "action:sync_bangumi",
                "立即同步 Bangumi 追番列表",
                "从 Bangumi 拉取最新五态收藏并推送待同步点格子",
            ),
            (
                "action:new_download",
                "新建缓存任务",
                "粘贴磁力链 / HTTP / HLS 并预解析",
            ),
            (
                "action:add_library_dir",
                "添加本地番剧目录",
                "扫描本地动画文件夹或视频文件加入本地库",
            ),
            (
                "action:pause_all",
                "暂停全部缓存任务",
                "立即暂停所有活跃 BT/HTTP 任务",
            ),
            (
                "action:resume_all",
                "恢复全部缓存任务",
                "恢复所有已暂停的下载队列",
            ),
            (
                "action:toggle_theme",
                "切换深色 / 浅色主题",
                "立即切换 NanaUI 主题外观",
            ),
            (
                "action:mark_watched",
                "标记当前播放话为已看过",
                "同步 Bangumi 点格子进度",
            ),
            (
                "action:toggle_page_fullscreen",
                "切换页面全屏",
                "在应用窗口内沉浸式铺满播放视口",
            ),
            (
                "action:toggle_monitor_fullscreen",
                "切换显示器全屏",
                "进入或退出无边框原生显示器全屏",
            ),
            (
                "action:toggle_pip",
                "切换画中画 (PiP)",
                "切换为置顶悬浮 16:9 迷你播放窗口",
            ),
            (
                "action:cycle_vsr",
                "切换超分辨率 (RTX VSR / 高质量缩放)",
                "循环切换视频超分增强管线",
            ),
            (
                "action:cycle_hdr",
                "切换自动 HDR / 色调映射",
                "循环切换 HDR 输出与色调映射模式",
            ),
        ];
        for (id, title, sub) in actions {
            all.push(CommandEntry {
                id: id.into(),
                title: title.into(),
                subtitle: sub.into(),
                category: "快捷命令",
                shortcut: shortcut_for_command(id),
                kind: CommandKind::Action,
            });
        }

        let trimmed_query = query.trim();
        let needle = trimmed_query.to_lowercase();
        if needle.is_empty() {
            return all;
        }
        let mut matched: Vec<CommandEntry> = all
            .into_iter()
            .filter(|item| {
                item.title.to_lowercase().contains(&needle)
                    || item.subtitle.to_lowercase().contains(&needle)
                    || item.category.to_lowercase().contains(&needle)
            })
            .collect();
        for &sid in &self.palette.remote_results {
            if !matched.iter().any(|e| e.id == format!("subject:{sid}"))
                && let Some(subject) = self.subject(sid)
            {
                matched.insert(
                    0,
                    CommandEntry {
                        id: format!("subject:{sid}"),
                        title: subject.display_title().to_owned(),
                        subtitle: format!("在线检索 · {} · ★ {:.1}", subject.name, subject.score),
                        category: "Bangumi 在线搜索",
                        shortcut: None,
                        kind: CommandKind::Anime,
                    },
                );
            }
        }
        matched.push(CommandEntry {
            id: format!("search_bangumi:{trimmed_query}"),
            title: format!("在 Bangumi 搜索「{trimmed_query}」"),
            subtitle: "前往「找番」分类索引查看更多结果与筛选条件".into(),
            category: "Bangumi 在线搜索",
            shortcut: Some("Enter"),
            kind: CommandKind::Action,
        });
        matched
    }

    // -------------------------------------------------------------------------
    // Internal Helpers
    // -------------------------------------------------------------------------
}

/// Progress from which an episode counts as finished (the rest is the ending and previews).
const FINISHED_RATIO: f32 = 0.95;

/// The first aired, unwatched episode after `number`, ready to start from the beginning.
fn next_unwatched_after(subject: &BangumiSubject, number: f32) -> Option<ContinueWatchingItem> {
    let next = subject.episodes.iter().find(|ep| {
        ep.number > number && !matches!(ep.status, EpisodeStatus::Watched | EpisodeStatus::Unaired)
    })?;
    Some(ContinueWatchingItem {
        subject_id: subject.id,
        title: subject.display_title().to_owned(),
        episode_id: next.id,
        episode_number: next.number,
        episode_title: next.display_title().to_owned(),
        position_secs: 0.0,
        duration_secs: f64::from(next.duration_secs.unwrap_or(1440)),
        progress_ratio: 0.0,
        source_label: "下一话".into(),
        file_path: next.local_path.clone(),
    })
}

/// Next unwatched aired episode of one followed subject, or `None` when the user is caught up.
fn pending_update_for(subject: &BangumiSubject) -> Option<PendingUpdateItem> {
    let pending =
        |status: EpisodeStatus| !matches!(status, EpisodeStatus::Watched | EpisodeStatus::Unaired);
    if let Some(next) = subject.episodes.iter().find(|ep| pending(ep.status)) {
        let backlog = subject
            .episodes
            .iter()
            .filter(|ep| pending(ep.status))
            .count() as u32;
        return Some(PendingUpdateItem {
            subject_id: subject.id,
            title: subject.display_title().to_owned(),
            episode_id: Some(next.id),
            episode_number: next.number,
            episode_title: next.display_title().to_owned(),
            backlog,
            status: next.status,
        });
    }
    // Episode lists load lazily; fall back to the aggregate counters until they arrive.
    let backlog = subject.unwatched_aired_count();
    (subject.episodes.is_empty() && backlog > 0).then(|| PendingUpdateItem {
        subject_id: subject.id,
        title: subject.display_title().to_owned(),
        episode_id: None,
        episode_number: (subject.watched_episodes + 1) as f32,
        episode_title: String::new(),
        backlog,
        status: EpisodeStatus::Unwatched,
    })
}

/// Shortcut label for a palette command, looked up in [`crate::keymap`] by the action it runs.
fn shortcut_for_command(id: &str) -> Option<&'static str> {
    let action = match id {
        "route:tracking" => AppAction::Shell(ShellAction::Navigate(Route::Tracking)),
        "route:schedule" => AppAction::Shell(ShellAction::Navigate(Route::Schedule)),
        "route:discover" => AppAction::Shell(ShellAction::Navigate(Route::Discover)),
        "route:library" => AppAction::Shell(ShellAction::Navigate(Route::Library)),
        "route:settings" => AppAction::Shell(ShellAction::Navigate(Route::Settings)),
        "action:new_download" => AppAction::Download(DownloadAction::OpenNewDownloadDialog(None)),
        "action:toggle_theme" => AppAction::Settings(SettingsAction::CycleTheme),
        "action:toggle_page_fullscreen" => {
            AppAction::Playback(PlaybackAction::TogglePageFullscreen)
        }
        "action:toggle_monitor_fullscreen" => {
            AppAction::Playback(PlaybackAction::ToggleMonitorFullscreen)
        }
        "action:toggle_pip" => AppAction::Playback(PlaybackAction::TogglePip),
        _ => return None,
    };
    crate::keymap::label_for(&action)
}
