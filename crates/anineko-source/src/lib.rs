//! Media source aggregation (Mikan, DMHY, Nyaa, online streams) and deterministic
//! quality ranking based on parsed release attributes and user preferences.

use anineko_core::{MediaSourceItem, ParsedAnimeTitle, parse_anime_title};
use thiserror::Error;

/// Errors returned while querying or parsing external media sources.
#[derive(Debug, Error)]
pub enum SourceError {
    #[error("source request failed: {0}")]
    Network(String),
    #[error("failed to parse source feed: {0}")]
    Parse(String),
}

/// Query parameters for searching anime release sources.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceQuery {
    pub keyword: String,
    pub subject_id: Option<u64>,
    pub episode: Option<f32>,
}

/// Pluggable media source provider contract (Mikan, DMHY, Nyaa, online streams).
pub trait MediaSourceProvider: Send + Sync {
    fn provider_id(&self) -> &'static str;
    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError>;
}

/// Evaluates a parsed anime release title into a baseline quality score and human-readable reasons.
#[must_use]
pub fn evaluate_release_title(
    title: &str,
    preferred_groups: &[String],
) -> (ParsedAnimeTitle, i32, Vec<String>) {
    let parsed = parse_anime_title(title);
    let mut score = 0;
    let mut reasons = Vec::new();

    if let Some(group) = &parsed.fansub_group
        && preferred_groups.iter().any(|pref| {
            group
                .to_ascii_lowercase()
                .contains(&pref.to_ascii_lowercase())
        })
    {
        score += 30;
        reasons.push(format!("偏好字幕组 ({group}) +30"));
    }

    match parsed.resolution.as_deref() {
        Some("2160p") => {
            score += 22;
            reasons.push("2160p UHD +22".into());
        }
        Some("1080p") => {
            score += 20;
            reasons.push("1080p FHD +20".into());
        }
        Some("720p") => {
            score += 10;
            reasons.push("720p HD +10".into());
        }
        _ => {}
    }

    if parsed.video_codec.as_deref() == Some("HEVC") && parsed.bit_depth == Some(10) {
        score += 12;
        reasons.push("HEVC 10-bit +12".into());
    }

    if parsed.subtitle_tags.iter().any(|t| t == "CHS") {
        score += 15;
        reasons.push("简体字幕 +15".into());
    } else if parsed.subtitle_tags.iter().any(|t| t == "CHT") {
        score += 12;
        reasons.push("繁体字幕 +12".into());
    }

    (parsed, score, reasons)
}
