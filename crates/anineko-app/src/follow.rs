//! Following an anime: one status per episode, the follow rule behind each show, the home page's
//! weekly list and broadcast times.

use std::collections::BTreeMap;

use anineko_core::{
    AirDay, BangumiSubject, CollectionStatus, DownloadState, DownloadTaskSnapshot, EpisodeInfo,
    EpisodeState, EpisodeStatus, LocalLibraryGroup, RssRuleAction, RssRuleKind,
    RssSubscriptionRule, SeasonContext, StorageIntent, format_iso_day, now_unix_minute,
    special_episode_index, today_unix_day,
};

use crate::formatters::*;
use crate::queries::FINISHED_RATIO;
use crate::state::AninekoApp;
use crate::types::*;

/// Days after which a regular episode is assumed to have a release somewhere.
const RELEASE_WINDOW_DAYS: i64 = 3;
/// A show whose latest episode is older than this has ended or is on hiatus.
const AIRING_WINDOW_DAYS: i64 = 10;
const MINUTES_PER_DAY: i64 = 24 * 60;

fn episode_key(subject_id: SubjectId, number: f32) -> (SubjectId, i32) {
    (subject_id, (number * 10.0).round() as i32)
}

/// Whether a task holds the subject's episode `number`.
fn task_covers(task: &DownloadTaskSnapshot, season: &SeasonContext, number: f32) -> bool {
    let is_target = |release: f32| {
        (release - number).abs() < 0.05 || season.matches_episode(number, release, None).is_some()
    };
    match task.episode_number {
        Some(release) => is_target(release),
        None => task
            .files
            .iter()
            .any(|f| f.is_video && f.parsed_episode.is_some_and(is_target)),
    }
}

impl AninekoApp {
    // --- Episode state -------------------------------------------------------

    /// What the user can do with an episode right now. Every page and notification uses this.
    #[must_use]
    pub fn episode_state(&self, subject: &BangumiSubject, ep: &EpisodeInfo) -> EpisodeState {
        match ep.status {
            EpisodeStatus::Watched => return EpisodeState::Watched,
            EpisodeStatus::Unaired => return EpisodeState::Unaired,
            EpisodeStatus::Cached => return EpisodeState::Ready,
            _ if ep.local_path.is_some() => return EpisodeState::Ready,
            EpisodeStatus::Downloading => return EpisodeState::Downloading,
            EpisodeStatus::Unwatched => {}
        }
        if self.library.items.iter().any(|item| {
            item.subject_id == Some(subject.id) && (item.episode_number - ep.number).abs() < 0.05
        }) {
            return EpisodeState::Ready;
        }
        let season = subject.season_context();
        let mut downloading = false;
        for task in self.catalog.downloads.iter().filter(|t| {
            t.subject_id == Some(subject.id)
                && t.state != DownloadState::Error
                && task_covers(t, &season, ep.number)
        }) {
            let done = matches!(
                task.state,
                DownloadState::Completed | DownloadState::Seeding
            );
            // A task opened for streaming already plays while it loads.
            if done || task.intent == StorageIntent::StreamCache {
                return EpisodeState::Ready;
            }
            downloading = true;
        }
        if downloading {
            return EpisodeState::Downloading;
        }
        let known = self
            .sources
            .releases
            .get(&episode_key(subject.id, ep.number));
        let feed_key = format!("bg:{}:ep:{:.1}", subject.id, ep.number);
        if known == Some(&true)
            || self
                .rss
                .store
                .seen_episodes
                .iter()
                .any(|seen| seen.episode_key == feed_key)
        {
            return EpisodeState::Ready;
        }
        let fresh = subject
            .air_minute(ep)
            .is_some_and(|aired| now_unix_minute() - aired < RELEASE_WINDOW_DAYS * MINUTES_PER_DAY);
        if fresh || known == Some(&false) {
            EpisodeState::Waiting
        } else {
            EpisodeState::Ready
        }
    }

    /// Remembers whether the last search for an episode found anything to play.
    pub(crate) fn remember_release(&mut self, subject_id: SubjectId, number: f32, found: bool) {
        self.sources
            .releases
            .insert(episode_key(subject_id, number), found);
    }

    // --- Airing --------------------------------------------------------------

    /// Whether new episodes of this anime are still coming out.
    #[must_use]
    pub fn is_airing(&self, subject: &BangumiSubject) -> bool {
        if subject.upcoming_episode().is_some() {
            return true;
        }
        let last = subject.episodes.last();
        match last.and_then(|ep| subject.air_minute(ep)) {
            Some(minute) => {
                today_unix_day() - minute.div_euclid(MINUTES_PER_DAY) <= AIRING_WINDOW_DAYS
            }
            None => {
                (subject.episodes.is_empty() || subject.total_episodes == 0)
                    && self
                        .catalog
                        .schedule
                        .iter()
                        .any(|day| day.items.iter().any(|item| item.subject_id == subject.id))
            }
        }
    }

    /// When the next episode airs, such as `今天 22:30`, `周五` or `10 月 23 日`.
    #[must_use]
    pub fn next_air_label(&self, subject: &BangumiSubject) -> Option<String> {
        let time = subject
            .air_time
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty());
        let minute = subject
            .upcoming_episode()
            .and_then(|ep| subject.air_minute(ep));
        let day = match minute {
            Some(minute) => {
                let day = minute.div_euclid(MINUTES_PER_DAY);
                match day - today_unix_day() {
                    0 => "今天".to_owned(),
                    1 => "明天".to_owned(),
                    2..=6 => AirDay::from_iso_weekday(((day + 3).rem_euclid(7) + 1) as u8)?
                        .label_zh()
                        .to_owned(),
                    _ => {
                        let date = format_iso_day(day);
                        let part = |range: std::ops::Range<usize>| -> Option<u32> {
                            date.get(range)?.parse().ok()
                        };
                        return Some(format!("{} 月 {} 日", part(5..7)?, part(8..10)?));
                    }
                }
            }
            None => subject.air_day?.label_zh().to_owned(),
        };
        Some(match time {
            Some(time) => format!("{day} {time}"),
            None => day,
        })
    }

    /// Weekly broadcast slots (`minute of the week` in UTC+8, Monday 00:00 = 0) by subject.
    pub fn apply_air_times(&mut self, slots: BTreeMap<SubjectId, u16>) {
        self.air_times = slots;
        self.bump_catalog_revision();
        self.place_schedule_by_air_time();
    }

    pub(crate) fn stamp_air_times(&mut self) {
        for subject in &mut self.catalog.subjects {
            if let Some((day, time)) = self.air_times.get(&subject.id).and_then(|&m| slot_time(m)) {
                subject.air_day = Some(day);
                subject.air_time = Some(time);
            }
        }
    }

    /// Moves calendar entries to the day and time they air in UTC+8.
    pub(crate) fn place_schedule_by_air_time(&mut self) {
        if self.air_times.is_empty() || self.catalog.schedule.is_empty() {
            return;
        }
        let entries: Vec<_> = self
            .catalog
            .schedule
            .iter_mut()
            .flat_map(|day| {
                let weekday = day.day;
                std::mem::take(&mut day.items)
                    .into_iter()
                    .map(move |item| (weekday, item))
            })
            .collect();
        for (mut day, mut item) in entries {
            if let Some((actual, time)) = self
                .air_times
                .get(&item.subject_id)
                .and_then(|&m| slot_time(m))
            {
                day = actual;
                item.air_time = time;
            }
            match self.catalog.schedule.iter_mut().find(|d| d.day == day) {
                Some(bucket) => bucket.items.push(item),
                None => self.catalog.schedule.push(anineko_core::ScheduleDay {
                    day,
                    items: vec![item],
                }),
            }
        }
        for day in &mut self.catalog.schedule {
            // Known times first, in order.
            day.items
                .sort_by_key(|item| (item.air_time.is_empty(), item.air_time.clone()));
        }
        self.catalog.schedule.sort_by_key(|d| d.day.iso_weekday());
    }

    /// The episode the calendar talks about: the latest one broadcast this week, else the next.
    #[must_use]
    pub fn week_episode(&self, subject: &BangumiSubject) -> Option<(f32, EpisodeState)> {
        let today = today_unix_day();
        let monday = today - (today + 3).rem_euclid(7);
        let latest = subject
            .episodes
            .iter()
            .rfind(|ep| ep.status != EpisodeStatus::Unaired);
        let this_week = latest.filter(|ep| {
            subject
                .air_minute(ep)
                .is_some_and(|minute| minute.div_euclid(MINUTES_PER_DAY) >= monday)
        });
        let ep = this_week
            .or_else(|| subject.upcoming_episode())
            .or(latest)?;
        Some((ep.number, self.episode_state(subject, ep)))
    }

    /// Changes whenever [`Self::episode_state`] may answer differently because of downloads,
    /// local files or releases; download progress alone leaves it as it is.
    pub(crate) fn episode_state_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hash = std::hash::DefaultHasher::new();
        for task in &self.catalog.downloads {
            let phase = match task.state {
                DownloadState::Completed | DownloadState::Seeding => 0_u8,
                DownloadState::Error => 1,
                _ => 2,
            };
            (&task.id, phase).hash(&mut hash);
        }
        self.library.items.len().hash(&mut hash);
        self.rss.store.seen_episodes.len().hash(&mut hash);
        self.sources.releases.hash(&mut hash);
        self.aired_minute
            .div_euclid(MINUTES_PER_DAY)
            .hash(&mut hash);
        hash.finish()
    }

    /// How far a local show has been watched. Bangumi progress counts when the files belong to a
    /// known anime, otherwise the watch history of the files does.
    #[must_use]
    pub fn library_group_progress(&self, group: &LocalLibraryGroup) -> LibraryProgress {
        let subject = group.subject_id.and_then(|id| self.subject(id));
        let mut progress = LibraryProgress {
            reached: subject.and_then(|s| {
                let seen = |ep: &&EpisodeInfo| ep.status == EpisodeStatus::Watched;
                s.episodes
                    .iter()
                    .filter(seen)
                    .map(|ep| ep.number)
                    .reduce(f32::max)
            }),
            watchable: 0,
        };
        for file in &group.episodes {
            let known = subject.and_then(|s| s.episode_by_number(file.episode_number));
            let seen = match known {
                Some(ep) => ep.status == EpisodeStatus::Watched,
                None => self.watch_history.iter().any(|entry| {
                    entry.local_path.as_deref() == Some(file.path.as_str())
                        && entry.duration_secs > 0.0
                        && entry.position_secs / entry.duration_secs >= f64::from(FINISHED_RATIO)
                }),
            };
            if !seen {
                progress.watchable += 1;
            } else if special_episode_index(file.episode_number).is_none() {
                progress.reached = Some(
                    progress
                        .reached
                        .map_or(file.episode_number, |ep: f32| ep.max(file.episode_number)),
                );
            }
        }
        progress
    }

    // --- Following -----------------------------------------------------------

    #[must_use]
    pub fn follow_rule(&self, subject_id: SubjectId) -> Option<&RssSubscriptionRule> {
        self.rss.store.rules.iter().find(|r| {
            matches!(r.kind, RssRuleKind::SingleAnime { subject_id: sid, .. } if sid == subject_id)
        })
    }

    /// What happens with this anime's new episodes; `None` when nothing does.
    #[must_use]
    pub fn subject_follow_mode(&self, subject_id: SubjectId) -> Option<RssRuleAction> {
        self.follow_rule(subject_id)
            .filter(|rule| rule.enabled)
            .map(|rule| rule.action)
    }

    /// Airing anime in `在看` that nobody watches the releases of yet.
    #[must_use]
    pub fn unfollowed_airing(&self) -> Vec<SubjectId> {
        self.subjects_in_collection(CollectionStatus::Watching)
            .into_iter()
            .filter(|s| self.follow_rule(s.id).is_none() && self.is_airing(s))
            .map(|s| s.id)
            .collect()
    }

    /// Starts watching releases for `target`, asking once what to do with them.
    pub(crate) fn follow(&mut self, target: FollowTarget) {
        let subjects = match target {
            FollowTarget::Subject(id) => {
                let new = self.follow_rule(id).is_none()
                    && !is_synthetic_local_subject_id(id)
                    && self.subject(id).is_some_and(|s| self.is_airing(s));
                if new { vec![id] } else { Vec::new() }
            }
            FollowTarget::AllAiring => self.unfollowed_airing(),
        };
        if subjects.is_empty() {
            return;
        }
        let Some(mode) = self.settings.follow_mode else {
            self.tracking.follow_prompt = Some(target);
            return;
        };
        for &id in &subjects {
            self.create_follow_rule(id, mode);
        }
        self.save_rss_store();
        self.trigger_rss_poll_now(false);
        let what = match mode {
            RssRuleAction::NotifyOnly => "新一话有资源时会提醒你",
            RssRuleAction::AutoDownload => "新一话有资源时会自动下载，下完提醒你",
        };
        let title = match subjects.as_slice() {
            &[id] => format!(
                "已在追《{}》",
                self.subject(id).map_or("", |s| s.display_title())
            ),
            many => format!("已在追 {} 部连载番剧", many.len()),
        };
        self.push_toast(title, Some(what.into()), ToastSeverity::Success);
    }

    /// Changes what happens with one anime's new episodes, without touching the default.
    pub(crate) fn set_subject_follow_mode(
        &mut self,
        subject_id: SubjectId,
        mode: Option<RssRuleAction>,
    ) {
        if self.follow_rule(subject_id).is_none()
            && let Some(mode) = mode
        {
            self.create_follow_rule(subject_id, mode);
        }
        for rule in self.rules_for(subject_id) {
            rule.enabled = mode.is_some();
            rule.paused_by_collection = false;
            if let Some(mode) = mode {
                rule.action = mode;
            }
        }
        self.save_rss_store();
        if mode.is_some() {
            self.trigger_rss_poll_now(false);
        }
        self.push_toast(
            match mode {
                None => "不再留意这部番的新一话",
                Some(RssRuleAction::NotifyOnly) => "新一话有资源时会提醒你",
                Some(RssRuleAction::AutoDownload) => "新一话有资源时会自动下载",
            },
            None,
            ToastSeverity::Success,
        );
    }

    fn rules_for(
        &mut self,
        subject_id: SubjectId,
    ) -> impl Iterator<Item = &mut RssSubscriptionRule> {
        self.rss.store.rules.iter_mut().filter(move |r| {
            matches!(r.kind, RssRuleKind::SingleAnime { subject_id: sid, .. } if sid == subject_id)
        })
    }

    fn create_follow_rule(&mut self, subject_id: SubjectId, mode: RssRuleAction) {
        let Some(subject) = self.subject(subject_id) else {
            return;
        };
        let title = subject.display_title().trim().to_owned();
        if subject_id == 0 || title.is_empty() {
            return;
        }
        let memory = self.source_memory.subjects.get(&subject_id);
        let now = now_unix_secs();
        let rule = RssSubscriptionRule {
            id: format!("rss-bg-{subject_id}-{now}"),
            name: title.clone(),
            kind: RssRuleKind::SingleAnime {
                subject_id,
                title,
                min_episode: first_followed_episode(subject),
            },
            preferred_fansub: memory.and_then(|m| m.preferred_fansub.clone()),
            preferred_resolution: memory
                .and_then(|m| m.preferred_resolution.clone())
                .or_else(|| Some("1080p".into())),
            action: mode,
            created_at_unix: now,
            season: subject.season_context(),
            ..RssSubscriptionRule::default()
        };
        self.rss.store.rules.insert(0, rule);
    }

    /// Leaving `在看` pauses a show's rule; coming back resumes it. A rule the user switched off
    /// by hand stays off.
    pub(crate) fn sync_follow_rule(
        &mut self,
        subject_id: SubjectId,
        before: Option<CollectionStatus>,
        after: Option<CollectionStatus>,
    ) {
        let watching = after == Some(CollectionStatus::Watching);
        if watching == (before == Some(CollectionStatus::Watching)) {
            return;
        }
        let mut changed = false;
        for rule in self.rules_for(subject_id) {
            if watching && rule.paused_by_collection {
                rule.enabled = true;
                rule.paused_by_collection = false;
                changed = true;
            } else if !watching && rule.enabled {
                rule.enabled = false;
                rule.paused_by_collection = true;
                changed = true;
            }
        }
        if changed {
            self.save_rss_store();
        }
    }

    // --- Home ----------------------------------------------------------------

    /// The one episode the home page puts first: what was being watched, unless it still waits for
    /// a release, else the first episode ready to play.
    #[must_use]
    pub fn home_focus_item(&self) -> Option<ContinueWatchingItem> {
        let playable = |item: &ContinueWatchingItem| {
            item.position_secs > 1.0
                || item.file_path.is_some()
                || self
                    .subject(item.subject_id)
                    .and_then(|s| Some((s, s.episode(item.episode_id)?)))
                    .is_none_or(|(s, ep)| self.episode_state(s, ep) != EpisodeState::Waiting)
        };
        self.continue_watching_items().into_iter().find(playable)
    }

    /// `本周更新`: other half-watched episodes, then every airing anime in `在看`, playable first.
    #[must_use]
    pub fn home_update_items(&self) -> Vec<HomeUpdateItem> {
        let focus = self.home_focus_item();
        let mut out: Vec<HomeUpdateItem> = self
            .continue_watching_items()
            .into_iter()
            .filter(|item| item.position_secs > 1.0 && Some(item) != focus.as_ref())
            .map(|item| HomeUpdateItem {
                subject_id: item.subject_id,
                title: item.title.clone(),
                episode_id: (item.episode_id > 0).then_some(item.episode_id),
                episode_number: Some(item.episode_number),
                state: EpisodeState::Ready,
                backlog: 1,
                air_label: None,
                resume: Some(item),
            })
            .collect();

        let mut airing: Vec<HomeUpdateItem> = self
            .subjects_in_collection(CollectionStatus::Watching)
            .into_iter()
            .filter(|s| {
                focus.as_ref().is_none_or(|item| item.subject_id != s.id)
                    && !out.iter().any(|item| item.subject_id == s.id)
                    && self.is_airing(s)
            })
            .map(|s| match self.pending_update_for(s) {
                Some(next) => HomeUpdateItem {
                    subject_id: s.id,
                    title: next.title,
                    episode_id: next.episode_id,
                    episode_number: Some(next.episode_number),
                    state: next.state,
                    backlog: next.backlog,
                    air_label: None,
                    resume: None,
                },
                None => HomeUpdateItem {
                    subject_id: s.id,
                    title: s.display_title().to_owned(),
                    episode_id: None,
                    episode_number: s.upcoming_episode().map(|ep| ep.number),
                    state: EpisodeState::Unaired,
                    backlog: 0,
                    air_label: self.next_air_label(s),
                    resume: None,
                },
            })
            .collect();
        airing.sort_by_key(|item| {
            let order = match item.state {
                EpisodeState::Ready => 0,
                EpisodeState::Downloading => 1,
                EpisodeState::Waiting => 2,
                EpisodeState::Unaired | EpisodeState::Watched => 3,
            };
            let airs_at = self
                .subject(item.subject_id)
                .and_then(|s| s.air_minute(s.upcoming_episode()?))
                .filter(|_| order == 3)
                .unwrap_or(0);
            (order, item.backlog, airs_at)
        });
        out.append(&mut airing);
        out
    }

    /// Next unwatched aired episode of one subject, or `None` when the user is caught up.
    pub(crate) fn pending_update_for(&self, subject: &BangumiSubject) -> Option<PendingUpdateItem> {
        if let Some(next) = subject.next_episode() {
            let backlog = subject
                .episodes
                .iter()
                .filter(|ep| !matches!(ep.status, EpisodeStatus::Watched | EpisodeStatus::Unaired))
                .count() as u32;
            return Some(PendingUpdateItem {
                subject_id: subject.id,
                title: subject.display_title().to_owned(),
                episode_id: Some(next.id),
                episode_number: next.number,
                backlog,
                state: self.episode_state(subject, next),
            });
        }
        // Episode lists load lazily; fall back to the aggregate counters until they arrive.
        let backlog = subject.unwatched_aired_count();
        (subject.episodes.is_empty() && backlog > 0).then(|| PendingUpdateItem {
            subject_id: subject.id,
            title: subject.display_title().to_owned(),
            episode_id: None,
            episode_number: (subject.watched_episodes + 1) as f32,
            backlog,
            state: EpisodeState::Ready,
        })
    }
}

/// The newest aired episode if it is still unwatched, otherwise the one after it. Older episodes
/// are left alone: following a show mid-season should not download its whole backlog.
fn first_followed_episode(subject: &BangumiSubject) -> f32 {
    let latest = subject
        .episodes
        .iter()
        .rfind(|ep| ep.status != EpisodeStatus::Unaired);
    match latest {
        Some(ep) if ep.status == EpisodeStatus::Watched => ep.number + 1.0,
        Some(ep) => ep.number,
        None if subject.watched_episodes >= subject.aired_episodes => {
            (subject.watched_episodes + 1) as f32
        }
        None => subject.aired_episodes.max(1) as f32,
    }
}

fn slot_time(minute_of_week: u16) -> Option<(AirDay, String)> {
    let day = AirDay::from_iso_weekday(u8::try_from(minute_of_week / 1440 + 1).ok()?)?;
    let minute = minute_of_week % 1440;
    Some((day, format!("{:02}:{:02}", minute / 60, minute % 60)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use anineko_core::{ScheduleDay, ScheduleEntry};

    use super::*;
    use crate::actions::TrackingAction;
    use crate::services::NoopServiceHooks;

    const SID: SubjectId = 77;

    /// One followed show with four episodes: watched, aired long ago, aired today, tomorrow.
    fn app_with_show(name: &str) -> AninekoApp {
        let root = std::env::temp_dir().join(format!("anineko-follow-{name}-{}", now_unix_secs()));
        let paths = anineko_core::AppPaths {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
        };
        let mut app = AninekoApp::new(paths, Arc::new(NoopServiceHooks));
        app.watch_history.clear();
        app.catalog.downloads.clear();
        app.catalog.schedule.clear();
        app.library.items.clear();
        let mut show = app.catalog.subjects[0].clone();
        app.catalog.subjects.clear();
        show.id = SID;
        show.name = "Show".into();
        show.name_cn = "番剧".into();
        show.collection = None;
        show.total_episodes = 4;
        show.air_time = None;
        show.episodes.truncate(4);
        let today = today_unix_day();
        for (i, (day, status)) in [
            (today - 14, EpisodeStatus::Watched),
            (today - 7, EpisodeStatus::Unwatched),
            (today, EpisodeStatus::Unwatched),
            (today + 1, EpisodeStatus::Unaired),
        ]
        .into_iter()
        .enumerate()
        {
            let ep = &mut show.episodes[i];
            ep.id = i as u64 + 1;
            ep.number = (i + 1) as f32;
            ep.air_date = Some(format_iso_day(day));
            ep.status = status;
            ep.local_path = None;
            ep.resume_position_secs = None;
        }
        show.watched_episodes = 1;
        show.aired_episodes = 3;
        app.push_subject(show);
        app.rebuild_subject_index();
        app
    }

    fn state(app: &AninekoApp, episode: u64) -> EpisodeState {
        let show = app.subject(SID).unwrap();
        app.episode_state(show, show.episode(episode).unwrap())
    }

    fn set_status(app: &mut AninekoApp, status: CollectionStatus) {
        app.dispatch(TrackingAction::SetSubjectCollection {
            subject_id: SID,
            status,
        });
    }

    #[test]
    fn an_episode_waits_until_a_release_is_known() {
        let mut app = app_with_show("states");
        assert_eq!(
            [1, 2, 3, 4].map(|id| state(&app, id)),
            [
                EpisodeState::Watched,
                EpisodeState::Ready,
                EpisodeState::Waiting,
                EpisodeState::Unaired
            ]
        );
        app.remember_release(SID, 3.0, true);
        assert_eq!(state(&app, 3), EpisodeState::Ready);
        app.remember_release(SID, 2.0, false);
        assert_eq!(state(&app, 2), EpisodeState::Waiting);
    }

    #[test]
    fn following_asks_once_and_starts_at_the_newest_episode() {
        let mut app = app_with_show("ask");
        set_status(&mut app, CollectionStatus::Watching);
        assert_eq!(app.tracking.follow_prompt, Some(FollowTarget::Subject(SID)));
        assert!(app.follow_rule(SID).is_none());

        app.dispatch(TrackingAction::SetFollowMode(RssRuleAction::NotifyOnly));
        assert_eq!(app.tracking.follow_prompt, None);
        let rule = app.follow_rule(SID).unwrap();
        assert_eq!(rule.action, RssRuleAction::NotifyOnly);
        assert!(matches!(
            rule.kind,
            RssRuleKind::SingleAnime { min_episode, .. } if min_episode == 3.0
        ));

        // The answer is remembered for the next show.
        app.rss.store.rules.clear();
        assert_eq!(app.unfollowed_airing(), [SID]);
        app.dispatch(TrackingAction::FollowAllAiring);
        assert_eq!(app.tracking.follow_prompt, None);
        assert_eq!(
            app.subject_follow_mode(SID),
            Some(RssRuleAction::NotifyOnly)
        );
    }

    #[test]
    fn a_finished_show_is_collected_without_a_rule() {
        let mut app = app_with_show("finished");
        let today = today_unix_day();
        for ep in &mut app.subject_mut(SID).unwrap().episodes {
            ep.air_date = Some(format_iso_day(today - 100));
            ep.status = EpisodeStatus::Unwatched;
        }
        set_status(&mut app, CollectionStatus::Watching);
        assert_eq!(app.tracking.follow_prompt, None);
        assert!(app.follow_rule(SID).is_none());
    }

    #[test]
    fn leaving_watching_pauses_the_rule_and_coming_back_resumes_it() {
        let mut app = app_with_show("pause");
        app.settings.follow_mode = Some(RssRuleAction::AutoDownload);
        set_status(&mut app, CollectionStatus::Watching);
        assert!(app.follow_rule(SID).unwrap().enabled);

        set_status(&mut app, CollectionStatus::OnHold);
        assert!(!app.follow_rule(SID).unwrap().enabled);
        set_status(&mut app, CollectionStatus::Watching);
        assert!(app.follow_rule(SID).unwrap().enabled);

        // Watching the last episode marks the show done.
        for id in 1..=4 {
            app.mutate_episode_status(SID, id, EpisodeStatus::Watched);
        }
        assert_eq!(
            app.subject(SID).unwrap().collection,
            Some(CollectionStatus::Done)
        );
        assert!(!app.follow_rule(SID).unwrap().enabled);

        // Switched off by hand, it stays off.
        set_status(&mut app, CollectionStatus::Watching);
        app.dispatch(TrackingAction::SetSubjectFollowMode {
            subject_id: SID,
            mode: None,
        });
        set_status(&mut app, CollectionStatus::Dropped);
        set_status(&mut app, CollectionStatus::Watching);
        assert_eq!(app.subject_follow_mode(SID), None);
    }

    #[test]
    fn home_puts_a_playable_episode_first_and_shows_when_the_next_one_airs() {
        let mut app = app_with_show("home");
        app.subject_mut(SID).unwrap().collection = Some(CollectionStatus::Watching);
        assert_eq!(app.home_focus_item().unwrap().episode_id, 2);
        assert!(app.home_update_items().is_empty());

        // Only the episode without a release is left: nothing to put first.
        app.mutate_episode_status(SID, 2, EpisodeStatus::Watched);
        assert_eq!(app.home_focus_item(), None);
        let items = app.home_update_items();
        assert_eq!((items.len(), items[0].state), (1, EpisodeState::Waiting));

        app.mutate_episode_status(SID, 3, EpisodeStatus::Watched);
        let items = app.home_update_items();
        assert_eq!(items[0].state, EpisodeState::Unaired);
        assert_eq!(items[0].episode_number, Some(4.0));
        assert_eq!(items[0].air_label.as_deref(), Some("明天"));
    }

    #[test]
    fn broadcast_times_move_calendar_entries_to_the_right_day() {
        let mut app = app_with_show("air-times");
        app.catalog.schedule = vec![ScheduleDay {
            day: AirDay::Saturday,
            items: vec![ScheduleEntry {
                subject_id: SID,
                title: "Show".into(),
                title_cn: String::new(),
                poster_url: String::new(),
                air_time: String::new(),
                latest_episode: 1,
                score: 0.0,
                has_source: false,
                best_fansub: None,
            }],
        }];
        app.apply_air_times(BTreeMap::from([(SID, 4 * 1440 + 23 * 60 + 30)]));
        let friday = app.schedule_for_day(AirDay::Friday);
        assert_eq!(friday[0].air_time, "23:30");
        assert!(app.schedule_for_day(AirDay::Saturday).is_empty());
    }

    #[test]
    fn the_calendar_and_the_library_show_where_the_user_is() {
        let mut app = app_with_show("week");
        // Episode 3 airs today; without a release for it the week still waits for that one.
        assert_eq!(
            app.week_episode(app.subject(SID).unwrap()),
            Some((3.0, EpisodeState::Waiting))
        );
        let file = |number| anineko_core::LocalEpisodeFile {
            path: format!("{number}.mkv"),
            episode_number: number,
            resolution: None,
            codec: None,
            fansub_group: None,
            size_bytes: 1,
            origin: anineko_core::LocalLibraryOrigin::UserAdded,
        };
        let group = LocalLibraryGroup {
            subject_id: Some(SID),
            title: "番剧".into(),
            origin: anineko_core::LocalLibraryOrigin::UserAdded,
            episode_count: 3,
            total_size_bytes: 3,
            directory: String::new(),
            episodes: [1.0, 2.0, 3.0].map(file).to_vec(),
        };
        let progress = app.library_group_progress(&group);
        assert_eq!((progress.reached, progress.watchable), (Some(1.0), 2));
        app.catalog.subjects.clear();
        app.rebuild_subject_index();
        assert_eq!(app.library_group_progress(&group).reached, None);
    }

    #[test]
    fn another_source_walks_the_ranking_and_wraps_around() {
        let mut app = app_with_show("sources");
        let mut template = crate::seed::rich_demo_catalog().sources[0].clone();
        template.episode = Some(2.0);
        app.catalog.sources = [("best", 30), ("second", 20)]
            .map(|(id, score)| {
                let mut source = template.clone();
                source.id = id.into();
                source.quality_score = score;
                source
            })
            .to_vec();
        app.playback.subject_id = SID;
        app.playback.episode_id = 2;
        app.playback.episode_number = 2.0;
        let mut next_after = |id: Option<&str>| {
            app.player.current_source_id = id.map(Into::into);
            app.next_source().map(|s| s.id.clone())
        };
        assert_eq!(next_after(None).as_deref(), Some("best"));
        assert_eq!(next_after(Some("best")).as_deref(), Some("second"));
        assert_eq!(next_after(Some("second")).as_deref(), Some("best"));
        app.catalog.sources.truncate(1);
        app.player.current_source_id = Some("best".into());
        assert!(app.next_source().is_none());
    }
}
