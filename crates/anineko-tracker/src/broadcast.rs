//! Weekly broadcast times from [bangumi-data](https://github.com/bangumi-data/bangumi-data)
//! (CC BY 4.0). Bangumi itself only knows the weekday.

use std::collections::BTreeMap;

use anineko_core::parse_iso_day;
use serde::{Deserialize, Serialize};

use crate::TrackerError;

/// Mirrors of the published npm package, tried in order.
const SOURCES: [&str; 2] = [
    "https://cdn.jsdelivr.net/npm/bangumi-data@0.3/dist/data.json",
    "https://unpkg.com/bangumi-data@0.3/dist/data.json",
];
/// The data set covers decades and is about 8 MB.
const MAX_BODY_BYTES: u64 = 40 * 1024 * 1024;
const MINUTES_PER_DAY: i64 = 24 * 60;

/// Broadcast slots kept on disk between refreshes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BroadcastCache {
    pub fetched_at_unix: u64,
    /// Bangumi subject → minute of the week in UTC+8 (Monday 00:00 = 0).
    pub slots: BTreeMap<u64, u16>,
}

#[derive(Deserialize)]
struct Data {
    #[serde(default)]
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    #[serde(default)]
    begin: String,
    #[serde(default)]
    end: String,
    #[serde(default)]
    broadcast: String,
    #[serde(default)]
    sites: Vec<Site>,
}

#[derive(Deserialize)]
struct Site {
    site: String,
    #[serde(default)]
    id: String,
}

/// Reads the weekly slots of shows that have not ended as of `today` (days since 1970-01-01).
pub fn parse_broadcast_slots(json: &str, today: i64) -> Result<BTreeMap<u64, u16>, TrackerError> {
    let data: Data =
        serde_json::from_str(json).map_err(|err| TrackerError::InvalidResponse(err.to_string()))?;
    let mut slots = BTreeMap::new();
    for item in data.items {
        // `end` stays empty for years on some old entries, hence the second bound.
        let ended = utc_day(&item.end).is_some_and(|day| day < today - 14);
        let stale = utc_day(&item.begin).is_none_or(|day| day < today - 730);
        if ended || (stale && item.broadcast.is_empty()) {
            continue;
        }
        let start = match item.broadcast.strip_prefix("R/") {
            Some(rule) => rule.strip_suffix("/P7D"),
            None => item.broadcast.is_empty().then_some(item.begin.as_str()),
        };
        let Some(slot) = start.and_then(week_slot) else {
            continue;
        };
        for site in item.sites.iter().filter(|s| s.site == "bangumi") {
            if let Ok(id) = site.id.parse() {
                slots.insert(id, slot);
            }
        }
    }
    Ok(slots)
}

/// Day of a timestamp like `2026-12-27T09:00:00.000Z`.
fn utc_day(utc: &str) -> Option<i64> {
    parse_iso_day(utc.split_once('T')?.0)
}

/// Minute of the week in UTC+8 of a timestamp like `2026-12-27T09:00:00.000Z`.
fn week_slot(utc: &str) -> Option<u16> {
    let (date, time) = utc.split_once('T')?;
    let mut parts = time.split(':');
    let hour: i64 = parts.next()?.parse().ok()?;
    let minute: i64 = parts.next()?.parse().ok()?;
    let absolute = parse_iso_day(date)? * MINUTES_PER_DAY + (hour + 8) * 60 + minute;
    // 1970-01-01 was a Thursday.
    u16::try_from((absolute + 3 * MINUTES_PER_DAY).rem_euclid(7 * MINUTES_PER_DAY)).ok()
}

/// Downloads and parses the data set from the first mirror that answers.
pub fn fetch_broadcast_slots(
    agent: &ureq::Agent,
    today: i64,
) -> Result<BTreeMap<u64, u16>, TrackerError> {
    let mut last = TrackerError::Network("no mirror configured".into());
    for url in SOURCES {
        let body = agent
            .get(url)
            .call()
            .and_then(|mut resp| {
                resp.body_mut()
                    .with_config()
                    .limit(MAX_BODY_BYTES)
                    .read_to_string()
            })
            .map_err(|err| TrackerError::Network(err.to_string()));
        match body.and_then(|json| parse_broadcast_slots(&json, today)) {
            Ok(slots) if !slots.is_empty() => return Ok(slots),
            Ok(_) => last = TrackerError::InvalidResponse("no broadcast times".into()),
            Err(err) => last = err,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_weekly_slots_in_china_time_and_skips_ended_shows() {
        let json = r#"{"siteMeta":{},"items":[
            {"begin":"2026-12-27T09:00:00.000Z","broadcast":"R/2026-12-27T09:00:00.000Z/P7D","end":"",
             "sites":[{"site":"bangumi","id":"1"},{"site":"unext","id":"x","begin":""}]},
            {"begin":"2026-10-02T15:30:00.000Z","broadcast":"R/2026-10-02T15:30:00.000Z/P7D",
             "end":"2026-12-18T15:30:00.000Z","sites":[{"site":"bangumi","id":"2"}]},
            {"begin":"2026-10-02T17:00:00.000Z","end":"","sites":[{"site":"bangumi","id":"3"}]},
            {"begin":"2026-10-02T17:00:00.000Z","broadcast":"R/2026-10-02T17:00:00.000Z/P1D",
             "end":"","sites":[{"site":"bangumi","id":"4"}]}
        ]}"#;
        let slots = parse_broadcast_slots(json, parse_iso_day("2026-12-23").unwrap()).unwrap();
        // Sunday 17:00, Friday 23:30, Saturday 01:00; daily shows have no weekly slot.
        assert_eq!(slots.get(&1), Some(&(6 * 1440 + 17 * 60)));
        assert_eq!(slots.get(&2), Some(&(4 * 1440 + 23 * 60 + 30)));
        assert_eq!(slots.get(&3), Some(&(5 * 1440 + 60)));
        assert_eq!(slots.get(&4), None);

        let later = parse_broadcast_slots(json, parse_iso_day("2027-01-20").unwrap()).unwrap();
        assert_eq!(later.get(&2), None);
    }
}
