//! Global token-bucket bandwidth throttling and time-of-day speed-limit schedule evaluation.

use anineko_core::{AirDay, DownloadSettings, SpeedLimitMode, SpeedLimitSchedule};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// High-level speed limit preset selectable from the UI or download manager.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SpeedLimitPreset {
    /// No download or upload bandwidth cap.
    Unlimited,
    /// Fixed work/daytime bandwidth cap in KiB/s (`0` means uncapped for that direction).
    WorkLimit {
        max_download_kib_s: u32,
        max_upload_kib_s: u32,
    },
    /// Time-of-day scheduled bandwidth cap (e.g. off-peak/night or evening throttling).
    NightSchedule(SpeedLimitSchedule),
}

impl SpeedLimitPreset {
    /// Converts this preset into `(SpeedLimitMode, manual_dl_kib_s, manual_ul_kib_s, Option<SpeedLimitSchedule>)`.
    #[must_use]
    pub fn to_settings_fields(self) -> (SpeedLimitMode, u32, u32, Option<SpeedLimitSchedule>) {
        match self {
            Self::Unlimited => (SpeedLimitMode::Unlimited, 0, 0, None),
            Self::WorkLimit {
                max_download_kib_s,
                max_upload_kib_s,
            } => (
                SpeedLimitMode::Manual,
                max_download_kib_s,
                max_upload_kib_s,
                None,
            ),
            Self::NightSchedule(mut sched) => {
                sched.enabled = true;
                (SpeedLimitMode::Scheduled, 0, 0, Some(sched))
            }
        }
    }
}

/// Effective byte-per-second rate limits produced after evaluating mode + schedule.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveRateLimit {
    /// Maximum download speed in bytes/sec (`None` = unlimited).
    pub download_bps: Option<u64>,
    /// Maximum upload speed in bytes/sec (`None` = unlimited).
    pub upload_bps: Option<u64>,
}

impl EffectiveRateLimit {
    /// Unlimited in both directions.
    #[must_use]
    pub const fn unlimited() -> Self {
        Self {
            download_bps: None,
            upload_bps: None,
        }
    }

    /// Creates an effective limit from KiB/s values (`0` = unlimited).
    #[must_use]
    pub const fn from_kib_s(download_kib_s: u32, upload_kib_s: u32) -> Self {
        let download_bps = if download_kib_s == 0 {
            None
        } else {
            Some(download_kib_s as u64 * 1024)
        };
        let upload_bps = if upload_kib_s == 0 {
            None
        } else {
            Some(upload_kib_s as u64 * 1024)
        };
        Self {
            download_bps,
            upload_bps,
        }
    }

    /// Converts download limit to `Option<NonZeroU32>` for `librqbit::limits::Limits`.
    #[must_use]
    pub fn librqbit_download_bps(self) -> Option<NonZeroU32> {
        self.download_bps
            .and_then(|bps| NonZeroU32::new(bps.min(u64::from(u32::MAX)) as u32))
    }

    /// Converts upload limit to `Option<NonZeroU32>` for `librqbit::limits::Limits`.
    #[must_use]
    pub fn librqbit_upload_bps(self) -> Option<NonZeroU32> {
        self.upload_bps
            .and_then(|bps| NonZeroU32::new(bps.min(u64::from(u32::MAX)) as u32))
    }
}

/// Evaluates whether a `SpeedLimitSchedule` is active at the given `(day, hour)` where `hour` is `0..=23`.
///
/// Supports midnight-wrapping windows (e.g. `start_hour = 22, end_hour = 6`).
/// When `start_hour == end_hour`, the schedule covers all 24 hours on active days.
#[must_use]
pub fn is_schedule_active_at(schedule: &SpeedLimitSchedule, day: AirDay, hour: u8) -> bool {
    if !schedule.enabled || hour > 23 {
        return false;
    }
    if !schedule.active_days.is_empty() && !schedule.active_days.contains(&day) {
        return false;
    }
    let start = schedule.start_hour % 24;
    let end = schedule.end_hour % 24;
    if start == end {
        true
    } else if start < end {
        hour >= start && hour < end
    } else {
        // Wraps past midnight: active during [start..24) or [0..end).
        hour >= start || hour < end
    }
}

/// Evaluates the effective download/upload limits from `DownloadSettings` at `(day, hour)`.
#[must_use]
pub fn evaluate_speed_settings(
    settings: &DownloadSettings,
    day: AirDay,
    hour: u8,
) -> EffectiveRateLimit {
    evaluate_speed_mode(
        settings.speed_limit_mode,
        settings.manual_max_download_kib_s,
        settings.manual_max_upload_kib_s,
        &settings.schedule,
        day,
        hour,
    )
}

/// Evaluates effective rate limits for explicit mode, manual limits, and schedule at `(day, hour)`.
#[must_use]
pub fn evaluate_speed_mode(
    mode: SpeedLimitMode,
    manual_max_download_kib_s: u32,
    manual_max_upload_kib_s: u32,
    schedule: &SpeedLimitSchedule,
    day: AirDay,
    hour: u8,
) -> EffectiveRateLimit {
    match mode {
        SpeedLimitMode::Unlimited => EffectiveRateLimit::unlimited(),
        SpeedLimitMode::Manual => {
            EffectiveRateLimit::from_kib_s(manual_max_download_kib_s, manual_max_upload_kib_s)
        }
        SpeedLimitMode::Scheduled => {
            if is_schedule_active_at(schedule, day, hour) {
                EffectiveRateLimit::from_kib_s(
                    schedule.max_download_kib_s,
                    schedule.max_upload_kib_s,
                )
            } else {
                EffectiveRateLimit::unlimited()
            }
        }
    }
}

/// Evaluates a high-level `SpeedLimitPreset` at `(day, hour)`.
#[must_use]
pub fn evaluate_preset(preset: &SpeedLimitPreset, day: AirDay, hour: u8) -> EffectiveRateLimit {
    match preset {
        SpeedLimitPreset::Unlimited => EffectiveRateLimit::unlimited(),
        SpeedLimitPreset::WorkLimit {
            max_download_kib_s,
            max_upload_kib_s,
        } => EffectiveRateLimit::from_kib_s(*max_download_kib_s, *max_upload_kib_s),
        SpeedLimitPreset::NightSchedule(schedule) => {
            if is_schedule_active_at(schedule, day, hour) {
                EffectiveRateLimit::from_kib_s(
                    schedule.max_download_kib_s,
                    schedule.max_upload_kib_s,
                )
            } else {
                EffectiveRateLimit::unlimited()
            }
        }
    }
}

/// Returns the current `(AirDay, hour)` in the user's local time zone, which is what the schedule's
/// hours are expressed in.
#[must_use]
pub fn current_day_and_hour() -> (AirDay, u8) {
    local_day_and_hour(&chrono::Local::now())
}

fn local_day_and_hour<Tz: chrono::TimeZone>(now: &chrono::DateTime<Tz>) -> (AirDay, u8) {
    use chrono::{Datelike, Timelike};
    let weekday = now.weekday().number_from_monday() as u8;
    (
        AirDay::from_iso_weekday(weekday).unwrap_or(AirDay::Monday),
        now.hour() as u8,
    )
}

#[derive(Debug)]
struct TokenBucket {
    rate_bps: Option<u64>,
    tokens: f64,
    capacity: f64,
    last_refill: Instant,
}

impl TokenBucket {
    fn new(rate_bps: Option<u64>) -> Self {
        let cap = rate_bps.map(Self::burst_capacity).unwrap_or(0.0);
        Self {
            rate_bps,
            tokens: cap,
            capacity: cap,
            last_refill: Instant::now(),
        }
    }

    fn burst_capacity(bps: u64) -> f64 {
        // Allow up to 1 second of burst (minimum 64 KiB so normal read chunks never stall forever).
        (bps as f64).max(64.0 * 1024.0)
    }

    fn set_rate(&mut self, rate_bps: Option<u64>) {
        self.refill(Instant::now());
        self.rate_bps = rate_bps;
        match rate_bps {
            Some(bps) => {
                self.capacity = Self::burst_capacity(bps);
                self.tokens = self.tokens.min(self.capacity);
            }
            None => {
                self.capacity = 0.0;
                self.tokens = 0.0;
            }
        }
    }

    fn refill(&mut self, now: Instant) {
        let Some(bps) = self.rate_bps else {
            self.last_refill = now;
            return;
        };
        let elapsed = now
            .saturating_duration_since(self.last_refill)
            .as_secs_f64();
        if elapsed > 0.0 {
            self.tokens = (self.tokens + elapsed * bps as f64).min(self.capacity);
            self.last_refill = now;
        }
    }

    /// Attempts to consume `bytes` tokens immediately.
    /// Returns `Duration::ZERO` if allowed immediately, or the wait duration needed before retrying.
    fn try_acquire(&mut self, bytes: u64, now: Instant) -> Duration {
        let Some(bps) = self.rate_bps else {
            return Duration::ZERO;
        };
        if bytes == 0 || bps == 0 {
            return Duration::ZERO;
        }
        self.refill(now);
        let needed = (bytes as f64).min(self.capacity);
        if self.tokens >= needed {
            self.tokens -= needed;
            Duration::ZERO
        } else {
            let deficit = needed - self.tokens;
            self.tokens = 0.0;
            let wait_secs = (deficit / bps as f64).clamp(0.001, 2.0);
            Duration::from_secs_f64(wait_secs)
        }
    }
}

#[derive(Debug)]
struct LimiterInner {
    download: TokenBucket,
    upload: TokenBucket,
}

/// Thread-safe global download/upload token-bucket rate limiter shared across HTTP/HLS and BT tasks.
#[derive(Debug, Clone)]
pub struct SpeedLimiter {
    inner: Arc<Mutex<LimiterInner>>,
}

impl Default for SpeedLimiter {
    fn default() -> Self {
        Self::new(EffectiveRateLimit::unlimited())
    }
}

impl SpeedLimiter {
    /// Creates a new global speed limiter initialized with `limits`.
    #[must_use]
    pub fn new(limits: EffectiveRateLimit) -> Self {
        Self {
            inner: Arc::new(Mutex::new(LimiterInner {
                download: TokenBucket::new(limits.download_bps),
                upload: TokenBucket::new(limits.upload_bps),
            })),
        }
    }

    /// Updates the active download and upload rate limits at runtime.
    pub fn set_limits(&self, limits: EffectiveRateLimit) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.download.set_rate(limits.download_bps);
            guard.upload.set_rate(limits.upload_bps);
        }
    }

    /// Returns the currently configured effective limits.
    #[must_use]
    pub fn current_limits(&self) -> EffectiveRateLimit {
        self.inner
            .lock()
            .map(|guard| EffectiveRateLimit {
                download_bps: guard.download.rate_bps,
                upload_bps: guard.upload.rate_bps,
            })
            .unwrap_or_default()
    }

    /// Asynchronously waits until `bytes` of download bandwidth budget are available.
    pub async fn acquire_download(&self, bytes: u64) {
        let wait = self
            .inner
            .lock()
            .map(|mut g| g.download.try_acquire(bytes, Instant::now()))
            .unwrap_or(Duration::ZERO);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    /// Asynchronously waits until `bytes` of upload bandwidth budget are available.
    pub async fn acquire_upload(&self, bytes: u64) {
        let wait = self
            .inner
            .lock()
            .map(|mut g| g.upload.try_acquire(bytes, Instant::now()))
            .unwrap_or(Duration::ZERO);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    /// Blocking variant for synchronous I/O workers (`ureq` HTTP/HLS threads).
    pub fn acquire_download_blocking(&self, bytes: u64) {
        let wait = self
            .inner
            .lock()
            .map(|mut g| g.download.try_acquire(bytes, Instant::now()))
            .unwrap_or(Duration::ZERO);
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_unlimited_manual_and_daytime_schedule() {
        let schedule = SpeedLimitSchedule {
            enabled: true,
            start_hour: 9,
            end_hour: 18,
            max_download_kib_s: 2048,
            max_upload_kib_s: 256,
            active_days: vec![AirDay::Monday, AirDay::Tuesday, AirDay::Wednesday],
        };

        assert_eq!(
            evaluate_speed_mode(
                SpeedLimitMode::Unlimited,
                1024,
                128,
                &schedule,
                AirDay::Monday,
                10
            ),
            EffectiveRateLimit::unlimited()
        );
        assert_eq!(
            evaluate_speed_mode(
                SpeedLimitMode::Manual,
                1024,
                128,
                &schedule,
                AirDay::Sunday,
                3
            ),
            EffectiveRateLimit::from_kib_s(1024, 128)
        );
        assert_eq!(
            evaluate_speed_mode(
                SpeedLimitMode::Scheduled,
                0,
                0,
                &schedule,
                AirDay::Monday,
                9
            ),
            EffectiveRateLimit::from_kib_s(2048, 256)
        );
        // End hour is exclusive.
        assert_eq!(
            evaluate_speed_mode(
                SpeedLimitMode::Scheduled,
                0,
                0,
                &schedule,
                AirDay::Monday,
                18
            ),
            EffectiveRateLimit::unlimited()
        );
        // Inactive day.
        assert_eq!(
            evaluate_speed_mode(
                SpeedLimitMode::Scheduled,
                0,
                0,
                &schedule,
                AirDay::Saturday,
                12
            ),
            EffectiveRateLimit::unlimited()
        );
    }

    #[test]
    fn evaluates_midnight_wrapping_night_schedule() {
        let night = SpeedLimitSchedule {
            enabled: true,
            start_hour: 22,
            end_hour: 6,
            max_download_kib_s: 10240,
            max_upload_kib_s: 1024,
            active_days: AirDay::all().to_vec(),
        };

        assert!(is_schedule_active_at(&night, AirDay::Friday, 22));
        assert!(is_schedule_active_at(&night, AirDay::Friday, 23));
        assert!(is_schedule_active_at(&night, AirDay::Saturday, 0));
        assert!(is_schedule_active_at(&night, AirDay::Saturday, 5));
        assert!(!is_schedule_active_at(&night, AirDay::Saturday, 6));
        assert!(!is_schedule_active_at(&night, AirDay::Saturday, 15));

        let preset = SpeedLimitPreset::NightSchedule(night);
        assert_eq!(
            evaluate_preset(&preset, AirDay::Sunday, 2),
            EffectiveRateLimit::from_kib_s(10240, 1024)
        );
    }

    #[test]
    fn disabled_schedule_never_throttles() {
        let schedule = SpeedLimitSchedule {
            enabled: false,
            start_hour: 0,
            end_hour: 0,
            max_download_kib_s: 512,
            max_upload_kib_s: 128,
            active_days: AirDay::all().to_vec(),
        };
        assert!(!is_schedule_active_at(&schedule, AirDay::Monday, 12));
    }

    #[test]
    fn schedule_clock_follows_the_local_offset_not_utc() {
        use chrono::TimeZone;
        // 1970-01-01 (Thursday) 20:00 UTC is already Friday 04:00 in UTC+8.
        let utc = chrono::Utc.timestamp_opt(20 * 3600, 0).unwrap();
        assert_eq!(local_day_and_hour(&utc), (AirDay::Thursday, 20));
        let east = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
        assert_eq!(
            local_day_and_hour(&utc.with_timezone(&east)),
            (AirDay::Friday, 4)
        );
    }

    #[tokio::test]
    async fn token_bucket_throttles_when_exceeding_burst() {
        let limiter = SpeedLimiter::new(EffectiveRateLimit {
            download_bps: Some(512 * 1024),
            upload_bps: None,
        });
        // First 512 KiB fits in initial burst immediately.
        let t0 = Instant::now();
        limiter.acquire_download(512 * 1024).await;
        assert!(t0.elapsed() < Duration::from_millis(80));

        // Next 64 KiB should pause ~125ms at 512 KiB/s.
        let t1 = Instant::now();
        limiter.acquire_download(64 * 1024).await;
        assert!(t1.elapsed() >= Duration::from_millis(60));
    }
}
