//! Episode numbering across seasons and aired / unaired state.
//!
//! Bangumi gives every season its own subject and numbers its episodes from 1, while fansubs often
//! keep counting (`葬送的芙莉莲 - 29` is episode 1 of season 2). [`SeasonContext`] converts between
//! the two so every other part of the app only deals with the subject's own numbers.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::{AirDay, BangumiSubject, EpisodeInfo, EpisodeStatus};

const SAME_EPISODE: f32 = 0.05;

/// Specials share the `f32` episode number with regular episodes, shifted up by this much, so that
/// `SP1` never collides with episode 1 in downloads, local files or history.
pub const SPECIAL_EPISODE_BASE: f32 = 100_000.0;

/// Number under which a subject's `n`th special is stored.
#[must_use]
pub fn special_episode_number(n: f32) -> f32 {
    SPECIAL_EPISODE_BASE + n
}

/// The `n` of a special's stored number, or `None` for a regular episode.
#[must_use]
pub fn special_episode_index(number: f32) -> Option<f32> {
    (number >= SPECIAL_EPISODE_BASE).then_some(number - SPECIAL_EPISODE_BASE)
}

/// What the user can do with an episode right now; the one status every page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EpisodeState {
    Unaired,
    /// Aired, but no release is known yet.
    Waiting,
    Downloading,
    Ready,
    Watched,
}

impl EpisodeState {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Unaired => "未放送",
            Self::Waiting => "等资源",
            Self::Downloading => "下载中",
            Self::Ready => "可以看",
            Self::Watched => "已看",
        }
    }
}

/// How a subject's own episode numbers relate to the numbers used in release titles.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SeasonContext {
    /// Season stated in the subject's title; `None` for a first season or a subtitled sequel.
    pub season: Option<u32>,
    /// Episodes that came before this subject when releases count continuously (`0` = none known).
    pub offset: u32,
    /// Regular episodes in this subject (`0` = unknown).
    pub episode_count: u32,
    /// The subject itself is an OVA or special, so releases marked `SP`/`OVA` are its episodes.
    pub special_subject: bool,
}

/// A release's episode expressed in the subject's own numbering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalEpisode {
    pub number: f32,
    /// `false` when the release does not say enough to rule out another season.
    pub certain: bool,
}

impl SeasonContext {
    /// Converts a release's episode number, or returns `None` when it belongs to another season.
    #[must_use]
    pub fn local_episode(&self, episode: f32, release_season: Option<u32>) -> Option<LocalEpisode> {
        if let Some(index) = special_episode_index(episode) {
            if release_season.is_some_and(|s| s != self.season.unwrap_or(1)) {
                return None;
            }
            return Some(LocalEpisode {
                number: if self.special_subject { index } else { episode },
                certain: self.season.is_none() || release_season.is_some(),
            });
        }
        let offset = self.offset as f32;
        let continued = self.offset > 0 && episode > offset;
        let beyond_season = self.episode_count == 0 || episode > self.episode_count as f32;
        let at = |number: f32, certain: bool| Some(LocalEpisode { number, certain });

        match (self.season, release_season) {
            // `S01E29`: the first season's numbering continued into this one.
            (Some(own), Some(1)) if own > 1 => {
                if continued {
                    at(episode - offset, true)
                } else {
                    None
                }
            }
            (Some(own), Some(other)) if own != other => None,
            (Some(_), Some(_)) => {
                if continued && self.episode_count > 0 && beyond_season {
                    at(episode - offset, true)
                } else {
                    at(episode, true)
                }
            }
            (None, Some(other)) if other > 1 => {
                if continued && beyond_season {
                    at(episode - offset, true)
                } else {
                    at(episode, self.offset > 0)
                }
            }
            (own, _) => {
                if continued {
                    at(episode - offset, true)
                } else {
                    at(episode, own.is_none() && self.offset == 0)
                }
            }
        }
    }

    /// Whether a release of `episode` is the subject's episode `target`.
    /// `Some(false)` means the numbers agree but the season is unconfirmed.
    #[must_use]
    pub fn matches_episode(
        &self,
        target: f32,
        episode: f32,
        release_season: Option<u32>,
    ) -> Option<bool> {
        self.local_episode(episode, release_season)
            .filter(|local| (local.number - target).abs() < SAME_EPISODE)
            .map(|local| local.certain)
    }

    /// Batch counterpart of [`Self::matches_episode`] for releases covering `first..=last`.
    #[must_use]
    pub fn matches_range(
        &self,
        target: f32,
        (first, last): (u32, u32),
        release_season: Option<u32>,
    ) -> Option<bool> {
        let last = last as f32;
        let local_last = self.local_episode(last, release_season)?;
        let shift = last - local_last.number;
        (target >= first as f32 - shift && target <= local_last.number)
            .then_some(local_last.certain)
    }
}

impl BangumiSubject {
    /// Numbering context read from the title's season marker and the loaded episode list.
    #[must_use]
    pub fn season_context(&self) -> SeasonContext {
        let offset = self
            .episodes
            .iter()
            .find(|ep| ep.number >= 1.0 && ep.number.fract() == 0.0)
            .map_or(0, |ep| ep.sort_order.saturating_sub(ep.number as u32));
        SeasonContext {
            season: season_from_titles(&self.name_cn, &self.name).filter(|&n| n > 1),
            offset,
            episode_count: self
                .episodes
                .iter()
                .map(|ep| ep.number as u32)
                .max()
                .unwrap_or(0),
            special_subject: [&self.name_cn, &self.name]
                .into_iter()
                .any(|title| names_special(title)),
        }
    }

    /// Keeps `previous`' specials and related anime when this copy was fetched without them, and
    /// carries local progress over to the specials.
    pub fn keep_extras_of(&mut self, previous: &Self) {
        if self.related.is_empty() {
            self.related.clone_from(&previous.related);
        }
        if self.specials.is_empty() {
            self.specials.clone_from(&previous.specials);
            return;
        }
        for ep in &mut self.specials {
            let Some(old) = previous.specials.iter().find(|old| old.id == ep.id) else {
                continue;
            };
            if ep.local_path.is_none() {
                ep.local_path.clone_from(&old.local_path);
            }
            if ep.resume_position_secs.is_none() {
                ep.resume_position_secs = old.resume_position_secs;
            }
            if ep.status == EpisodeStatus::Unwatched && old.status != EpisodeStatus::Unaired {
                ep.status = old.status;
            }
        }
    }

    /// Regular episodes followed by specials.
    pub fn all_episodes(&self) -> impl Iterator<Item = &EpisodeInfo> {
        self.episodes.iter().chain(&self.specials)
    }

    /// Finds a regular or special episode by its Bangumi ID.
    #[must_use]
    pub fn episode(&self, episode_id: u64) -> Option<&EpisodeInfo> {
        self.all_episodes().find(|ep| ep.id == episode_id)
    }

    pub fn episode_mut(&mut self, episode_id: u64) -> Option<&mut EpisodeInfo> {
        self.episodes
            .iter_mut()
            .chain(&mut self.specials)
            .find(|ep| ep.id == episode_id)
    }

    /// Finds a regular or special episode by its stored number.
    #[must_use]
    pub fn episode_by_number(&self, number: f32) -> Option<&EpisodeInfo> {
        self.all_episodes()
            .find(|ep| (ep.number - number).abs() < SAME_EPISODE)
    }

    /// First aired episode the user has not watched.
    #[must_use]
    pub fn next_episode(&self) -> Option<&EpisodeInfo> {
        self.episodes
            .iter()
            .find(|ep| !matches!(ep.status, EpisodeStatus::Watched | EpisodeStatus::Unaired))
    }

    /// The next episode that has not aired yet.
    #[must_use]
    pub fn upcoming_episode(&self) -> Option<&EpisodeInfo> {
        self.episodes
            .iter()
            .find(|ep| ep.status == EpisodeStatus::Unaired)
    }

    /// Weekly broadcast slot in UTC+8, known only together with an exact air time.
    fn weekly_slot(&self) -> Option<i64> {
        week_minute(self.air_day?, self.air_time.as_deref()?)
    }

    /// When a dated episode airs, as UTC+8 minutes since 1970-01-01 (midnight without an air time).
    #[must_use]
    pub fn air_minute(&self, ep: &EpisodeInfo) -> Option<i64> {
        let day = parse_iso_day(ep.air_date.as_deref()?)?;
        Some(air_minute_on(day, self.weekly_slot()))
    }

    /// Re-derives which episodes have aired as of `now` (UTC+8 minutes since 1970-01-01) and
    /// returns whether anything changed. Without a known air time an episode airs at midnight.
    ///
    /// Bangumi lists future episodes up front, and often without a date. A missing date is
    /// projected one week after the previous episode; with no date to go on the episode counts as
    /// aired. Watched, cached and downloading episodes keep their status.
    pub fn refresh_aired_state(&mut self, now: i64) -> bool {
        let today = now.div_euclid(MINUTES_PER_DAY);
        let slot = self.weekly_slot();
        let has_aired = |day: i64| air_minute_on(day, slot) <= now;
        let before = self.aired_episodes;
        let mut changed = false;
        // Specials follow no weekly rhythm: only a stated future date makes one unaired.
        for ep in &mut self.specials {
            let future = ep
                .air_date
                .as_deref()
                .and_then(parse_iso_day)
                .is_some_and(|day| day > today);
            match ep.status {
                EpisodeStatus::Unwatched if future => ep.status = EpisodeStatus::Unaired,
                EpisodeStatus::Unaired if !future => ep.status = EpisodeStatus::Unwatched,
                _ => continue,
            }
            changed = true;
        }
        let premiere = parse_iso_day(&self.air_date);
        if self.episodes.is_empty() {
            if let Some(premiere) = premiere
                && self.total_episodes > 0
            {
                let weeks = if premiere > today {
                    0
                } else {
                    (today - premiere) / 7 + 1
                };
                self.aired_episodes = u32::try_from(weeks)
                    .unwrap_or(u32::MAX)
                    .min(self.total_episodes)
                    .max(self.watched_episodes);
            }
            return self.aired_episodes != before;
        }

        let mut projected = premiere;
        for ep in &mut self.episodes {
            let day = ep.air_date.as_deref().and_then(parse_iso_day).or(projected);
            projected = day.map(|d| d + 7);
            let aired = day.is_none_or(has_aired);
            match ep.status {
                EpisodeStatus::Unwatched if !aired => ep.status = EpisodeStatus::Unaired,
                EpisodeStatus::Unaired if aired => ep.status = EpisodeStatus::Unwatched,
                _ => continue,
            }
            changed = true;
        }
        self.aired_episodes = self
            .episodes
            .iter()
            .filter(|ep| ep.status != EpisodeStatus::Unaired)
            .count() as u32;
        changed || self.aired_episodes != before
    }
}

const MINUTES_PER_DAY: i64 = 24 * 60;

/// Now as minutes since 1970-01-01 in UTC+8, the time zone Bangumi's audience uses.
#[must_use]
pub fn now_unix_minute() -> i64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    (secs / 60) as i64 + 8 * 60
}

/// Today as days since 1970-01-01 in UTC+8.
#[must_use]
pub fn today_unix_day() -> i64 {
    now_unix_minute().div_euclid(MINUTES_PER_DAY)
}

/// Minute of the week (Monday 00:00 = 0) of a weekly `HH:MM` slot.
fn week_minute(day: AirDay, air_time: &str) -> Option<i64> {
    let (hour, minute) = air_time.trim().split_once(':')?;
    let (hour, minute): (i64, i64) = (hour.parse().ok()?, minute.parse().ok()?);
    ((0..24).contains(&hour) && (0..60).contains(&minute))
        .then(|| i64::from(day.iso_weekday() - 1) * MINUTES_PER_DAY + hour * 60 + minute)
}

/// The weekly slot that falls closest to the middle of `day`.
///
/// Late-night shows are listed under either of two dates (`24:30` or the next day's `00:30`, and
/// Japan is an hour ahead), so the date alone says which week it is, not the exact day.
fn air_minute_on(day: i64, slot: Option<i64>) -> i64 {
    const WEEK: i64 = 7 * MINUTES_PER_DAY;
    let midnight = day * MINUTES_PER_DAY;
    let Some(slot) = slot else { return midnight };
    let noon = midnight + MINUTES_PER_DAY / 2;
    // 1970-01-01 was a Thursday.
    let delta = (slot - (noon + 3 * MINUTES_PER_DAY)).rem_euclid(WEEK);
    let delta = if delta > WEEK / 2 {
        delta - WEEK
    } else {
        delta
    };
    // An episode moved to another weekday no longer follows the slot.
    if delta.abs() <= 36 * 60 {
        noon + delta
    } else {
        midnight
    }
}

/// Parses `YYYY-MM-DD` into days since 1970-01-01.
#[must_use]
pub fn parse_iso_day(date: &str) -> Option<i64> {
    let mut parts = date.trim().splitn(3, '-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days-from-civil with the year starting in March, so leap days fall at the end.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y / 400;
    let year_of_era = y % 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

/// Formats days since 1970-01-01 as `YYYY-MM-DD`.
#[must_use]
pub fn format_iso_day(day: i64) -> String {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{:02}", doy - (153 * mp + 2) / 5 + 1)
}

/// Whether a title names an OVA or special rather than a regular series.
fn names_special(title: &str) -> bool {
    title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| ["ova", "oad", "sp"].contains(&word.to_ascii_lowercase().as_str()))
        || ["特别篇", "特別篇", "特别编", "番外"]
            .iter()
            .any(|mark| title.contains(mark))
}

/// Season stated by either title, the localized one first.
#[must_use]
pub fn season_from_titles(name_cn: &str, name: &str) -> Option<u32> {
    season_from_title(name_cn).or_else(|| season_from_title(name))
}

/// Season number stated in a title: `第二季`, `第2期`, `2nd Season`, `Season 2`, `S2` or `Ⅱ`.
#[must_use]
pub fn season_from_title(title: &str) -> Option<u32> {
    find_season_marker(title).map(|(_, season)| season)
}

/// The series name in front of the season marker, for searching releases that omit the season.
#[must_use]
pub fn title_before_season(title: &str) -> Option<&str> {
    let (start, _) = find_season_marker(title)?;
    let base = title[..start]
        .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '-' | ':' | '：' | '/' | '~'));
    (base.chars().count() >= 2).then_some(base)
}

/// Byte offset and value of the first season marker.
fn find_season_marker(title: &str) -> Option<(usize, u32)> {
    for (start, _) in title.match_indices('第') {
        let rest = title[start + '第'.len_utf8()..].trim_start();
        let digits: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || chinese_digit(*c).is_some())
            .collect();
        let unit = rest[digits.len()..].trim_start();
        if (unit.starts_with('季') || unit.starts_with('期'))
            && let Some(season) = parse_season_number(&digits)
        {
            return Some((start, season));
        }
    }
    for (glyph, season) in [('Ⅱ', 2), ('Ⅲ', 3), ('Ⅳ', 4), ('Ⅴ', 5)] {
        if let Some(start) = title.find(glyph) {
            return Some((start, season));
        }
    }

    let mut words = Vec::new();
    let mut word_start = None;
    for (idx, c) in title.char_indices() {
        if c.is_ascii_alphanumeric() {
            word_start.get_or_insert(idx);
        } else if let Some(start) = word_start.take() {
            words.push((start, &title[start..idx]));
        }
    }
    if let Some(start) = word_start {
        words.push((start, &title[start..]));
    }
    for (idx, &(start, word)) in words.iter().enumerate() {
        let lower = word.to_ascii_lowercase();
        if lower == "season" {
            if let Some(season) = words.get(idx + 1).and_then(|w| parse_season_number(w.1)) {
                return Some((start, season));
            }
            if let Some(&(ordinal_start, ordinal)) = idx.checked_sub(1).and_then(|i| words.get(i)) {
                let ordinal = ordinal.to_ascii_lowercase();
                let digits = ordinal.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                if matches!(&ordinal[digits.len()..], "st" | "nd" | "rd" | "th")
                    && let Some(season) = parse_season_number(digits)
                {
                    return Some((ordinal_start, season));
                }
            }
        }
        // A leading `S2` would be the whole name rather than a marker.
        if start > 0
            && let Some(digits) = lower.strip_prefix('s')
            && digits.len() <= 2
            && let Some(season) = parse_season_number(digits)
        {
            return Some((start, season));
        }
    }
    None
}

fn chinese_digit(c: char) -> Option<u32> {
    "一二三四五六七八九十"
        .chars()
        .position(|d| d == c)
        .map(|i| i as u32 + 1)
}

fn parse_season_number(text: &str) -> Option<u32> {
    if let Ok(n) = text.parse::<u32>() {
        return (1..=20).contains(&n).then_some(n);
    }
    let mut chars = text.chars();
    let digit = chinese_digit(chars.next()?)?;
    chars.next().is_none().then_some(digit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::demo_catalog;

    #[test]
    fn reads_season_markers_in_every_common_form() {
        for (title, season) in [
            ("葬送的芙莉莲 第二季", Some(2)),
            ("葬送のフリーレン 第2期", Some(2)),
            ("【我推的孩子】 第 3 季", Some(3)),
            ("Re:Zero kara Hajimeru 3rd season", Some(3)),
            ("Spy x Family Season 2", Some(2)),
            ("Mushoku Tensei S2", Some(2)),
            ("无职转生Ⅱ ～到了异世界就拿出真本事～", Some(2)),
            ("葬送的芙莉莲", None),
            ("86 -不存在的战区- 第2部分", None),
            ("第一神拳", None),
            ("Season of Love", None),
        ] {
            assert_eq!(season_from_title(title), season, "{title}");
        }
        assert_eq!(
            title_before_season("葬送的芙莉莲 第二季"),
            Some("葬送的芙莉莲")
        );
        assert_eq!(title_before_season("Re:Zero 3rd season"), Some("Re:Zero"));
        assert_eq!(title_before_season("葬送的芙莉莲"), None);
    }

    #[test]
    fn converts_release_numbers_to_the_subjects_own() {
        let second = SeasonContext {
            season: Some(2),
            offset: 28,
            episode_count: 10,
            ..SeasonContext::default()
        };
        assert_eq!(second.matches_episode(1.0, 29.0, None), Some(true));
        assert_eq!(second.matches_episode(1.0, 29.0, Some(1)), Some(true));
        assert_eq!(second.matches_episode(1.0, 1.0, Some(2)), Some(true));
        assert_eq!(second.matches_episode(1.0, 1.0, None), Some(false));
        assert_eq!(second.matches_episode(1.0, 1.0, Some(1)), None);
        assert_eq!(second.matches_episode(1.0, 1.0, Some(3)), None);
        assert_eq!(second.matches_range(3.0, (29, 38), None), Some(true));
        assert_eq!(second.matches_range(3.0, (1, 28), Some(1)), None);

        let first = SeasonContext {
            episode_count: 28,
            ..SeasonContext::default()
        };
        assert_eq!(first.matches_episode(1.0, 1.0, None), Some(true));
        assert_eq!(first.matches_episode(1.0, 1.0, Some(1)), Some(true));
        assert_eq!(first.matches_episode(1.0, 1.0, Some(2)), Some(false));

        // A second season longer than the first keeps its own `S02E13`.
        let longer = SeasonContext {
            season: Some(2),
            offset: 12,
            episode_count: 24,
            ..SeasonContext::default()
        };
        assert_eq!(longer.matches_episode(13.0, 13.0, Some(2)), Some(true));

        // A special is never taken for the regular episode of the same number.
        let sp1 = special_episode_number(1.0);
        assert_eq!(first.matches_episode(1.0, sp1, None), None);
        assert_eq!(first.matches_episode(sp1, sp1, None), Some(true));
        assert_eq!(first.matches_episode(sp1, 1.0, None), None);
        let ova = SeasonContext {
            special_subject: true,
            ..SeasonContext::default()
        };
        assert_eq!(ova.matches_episode(1.0, sp1, None), Some(true));
    }

    #[test]
    fn future_episodes_are_unaired_until_their_date() {
        assert_eq!(parse_iso_day("1970-01-01"), Some(0));
        assert_eq!(parse_iso_day("2024-02-29"), Some(19_782));
        assert_eq!(format_iso_day(19_782), "2024-02-29");
        assert_eq!(parse_iso_day("2026"), None);

        let mut subject = demo_catalog().subjects.remove(0);
        subject.air_date = "2026-10-02".into();
        subject.air_time = None;
        subject.watched_episodes = 0;
        subject.episodes.truncate(4);
        for (ep, date) in
            subject
                .episodes
                .iter_mut()
                .zip([Some("2026-10-02"), Some("2026-10-09"), None, None])
        {
            ep.air_date = date.map(str::to_owned);
            ep.status = EpisodeStatus::Unwatched;
        }
        let statuses = |s: &BangumiSubject| s.episodes.iter().map(|e| e.status).collect::<Vec<_>>();

        subject.refresh_aired_state(parse_iso_day("2026-10-16").unwrap() * 1440);
        assert_eq!(
            statuses(&subject),
            [
                EpisodeStatus::Unwatched,
                EpisodeStatus::Unwatched,
                EpisodeStatus::Unwatched,
                EpisodeStatus::Unaired
            ]
        );
        assert_eq!(subject.aired_episodes, 3);

        subject.refresh_aired_state(parse_iso_day("2026-10-23").unwrap() * 1440);
        assert_eq!(subject.aired_episodes, 4);

        // With an air time, today's episode stays unaired until then.
        let day = parse_iso_day("2026-10-23").unwrap() * 1440;
        subject.air_day = Some(AirDay::Friday);
        subject.air_time = Some("22:30".into());
        assert!(subject.refresh_aired_state(day + 22 * 60));
        assert_eq!(subject.aired_episodes, 3);
        assert!(subject.refresh_aired_state(day + 22 * 60 + 30));
        assert!(!subject.refresh_aired_state(day + 22 * 60 + 31));
        // 00:30 in Japan is 23:30 the evening before.
        subject.air_day = Some(AirDay::Thursday);
        subject.air_time = Some("23:30".into());
        assert!(!subject.refresh_aired_state(day - 30));
        assert!(subject.refresh_aired_state(day - 31));
        // An episode moved to another weekday airs on its own date.
        subject.air_day = Some(AirDay::Monday);
        assert!(subject.refresh_aired_state(day));
        subject.air_time = None;

        // Without an episode list the count follows the premiere, one episode a week.
        subject.episodes.clear();
        subject.total_episodes = 12;
        subject.refresh_aired_state(parse_iso_day("2026-10-16").unwrap() * 1440);
        assert_eq!(subject.aired_episodes, 3);
        subject.refresh_aired_state(parse_iso_day("2026-09-30").unwrap() * 1440);
        assert_eq!(subject.aired_episodes, 0);
    }
}
