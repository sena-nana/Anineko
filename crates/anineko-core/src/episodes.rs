//! Episode numbering across seasons and aired / unaired state.
//!
//! Bangumi gives every season its own subject and numbers its episodes from 1, while fansubs often
//! keep counting (`葬送的芙莉莲 - 29` is episode 1 of season 2). [`SeasonContext`] converts between
//! the two so every other part of the app only deals with the subject's own numbers.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::{BangumiSubject, EpisodeStatus};

const SAME_EPISODE: f32 = 0.05;

/// How a subject's own episode numbers relate to the numbers used in release titles.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SeasonContext {
    /// Season stated in the subject's title; `None` for a first season or a subtitled sequel.
    pub season: Option<u32>,
    /// Episodes that came before this subject when releases count continuously (`0` = none known).
    pub offset: u32,
    /// Regular episodes in this subject (`0` = unknown).
    pub episode_count: u32,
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
        }
    }

    /// Re-derives which episodes have aired as of `today` (days since 1970-01-01).
    ///
    /// Bangumi lists future episodes up front, and often without a date. A missing date is
    /// projected one week after the previous episode; with no date to go on the episode counts as
    /// aired. Watched, cached and downloading episodes keep their status.
    pub fn refresh_aired_state(&mut self, today: i64) {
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
            return;
        }

        let mut projected = premiere;
        for ep in &mut self.episodes {
            let day = ep.air_date.as_deref().and_then(parse_iso_day).or(projected);
            projected = day.map(|d| d + 7);
            let aired = day.is_none_or(|d| d <= today);
            match ep.status {
                EpisodeStatus::Unwatched if !aired => ep.status = EpisodeStatus::Unaired,
                EpisodeStatus::Unaired if aired => ep.status = EpisodeStatus::Unwatched,
                _ => {}
            }
        }
        self.aired_episodes = self
            .episodes
            .iter()
            .filter(|ep| ep.status != EpisodeStatus::Unaired)
            .count() as u32;
    }
}

/// Today as days since 1970-01-01 in UTC+8, the time zone Bangumi's audience and calendar use.
#[must_use]
pub fn today_unix_day() -> i64 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    ((secs + 8 * 3600) / 86_400) as i64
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
        };
        assert_eq!(longer.matches_episode(13.0, 13.0, Some(2)), Some(true));
    }

    #[test]
    fn future_episodes_are_unaired_until_their_date() {
        assert_eq!(parse_iso_day("1970-01-01"), Some(0));
        assert_eq!(parse_iso_day("2024-02-29"), Some(19_782));
        assert_eq!(parse_iso_day("2026"), None);

        let mut subject = demo_catalog().subjects.remove(0);
        subject.air_date = "2026-10-02".into();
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

        subject.refresh_aired_state(parse_iso_day("2026-10-16").unwrap());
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

        subject.refresh_aired_state(parse_iso_day("2026-10-23").unwrap());
        assert_eq!(subject.aired_episodes, 4);

        // Without an episode list the count follows the premiere, one episode a week.
        subject.episodes.clear();
        subject.total_episodes = 12;
        subject.refresh_aired_state(parse_iso_day("2026-10-16").unwrap());
        assert_eq!(subject.aired_episodes, 3);
        subject.refresh_aired_state(parse_iso_day("2026-09-30").unwrap());
        assert_eq!(subject.aired_episodes, 0);
    }
}
