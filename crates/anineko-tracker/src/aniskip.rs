//! 3-tier Skip OP/ED helpers: MKV chapter matching (L1) and ARM + AniSkip API lookup with
//! persistent caching (`aniskip_cache.json`) via unified proxy settings (L2).

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ureq::unversioned::transport::DefaultConnector;

use crate::bangumi::{Ipv4PreferredResolver, build_ureq_proxy};

/// Whether a skippable window represents an opening (OP) or ending (ED) theme sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipSegmentKind {
    Op,
    Ed,
}

impl SkipSegmentKind {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Op => "片头曲 (OP)",
            Self::Ed => "片尾曲 (ED)",
        }
    }

    #[must_use]
    pub const fn skip_button_label_zh(self) -> &'static str {
        match self {
            Self::Op => "跳过片头 (K)",
            Self::Ed => "跳过片尾 (K)",
        }
    }
}

/// Discovery source tier for a [`SkipSegment`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipSegmentSource {
    /// Tier 1: Embedded MKV / MP4 chapter markers.
    Chapter,
    /// Tier 2: ARM (Bangumi -> MAL ID) + AniSkip crowdsourced timestamps.
    AniSkip,
    /// Tier 3: Fixed fallback duration (e.g. 85 seconds).
    FixedFallback,
}

/// Skippable OP or ED time interval in seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkipSegment {
    pub kind: SkipSegmentKind,
    pub start_secs: f64,
    pub end_secs: f64,
    pub source: SkipSegmentSource,
}

/// Persisted cache mapping Bangumi subject IDs to MAL IDs and AniSkip episode skip times.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AniSkipCacheStore {
    pub bangumi_to_mal: BTreeMap<u64, u64>,
    /// Keyed by `"{bangumi_id}:{ep_int}"`.
    pub episodes: BTreeMap<String, Vec<SkipSegment>>,
}

/// Extracts L1 OP/ED [`SkipSegment`]s from container chapters (`(start_secs, title)`).
#[must_use]
pub fn extract_skip_segments_from_chapters(
    chapters: &[(f64, String)],
    duration_secs: f64,
) -> Vec<SkipSegment> {
    if chapters.is_empty() {
        return Vec::new();
    }
    let mut sorted = chapters.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut out = Vec::new();
    for idx in 0..sorted.len() {
        let (start, ref raw_title) = sorted[idx];
        if !start.is_finite() || start < 0.0 {
            continue;
        }
        let lower = raw_title.trim().to_ascii_lowercase();
        let kind = if is_op_chapter(&lower, raw_title) {
            Some(SkipSegmentKind::Op)
        } else if is_ed_chapter(&lower, raw_title) {
            Some(SkipSegmentKind::Ed)
        } else {
            None
        };
        let Some(kind) = kind else {
            continue;
        };

        let fallback_end = if duration_secs > start {
            duration_secs
        } else {
            start + 90.0
        };
        let next_start = sorted
            .get(idx + 1)
            .map(|(t, _)| *t)
            .filter(|t| t.is_finite() && *t > start)
            .unwrap_or(fallback_end);
        let end = next_start.min(start + 180.0);
        if end - start >= 15.0 {
            out.push(SkipSegment {
                kind,
                start_secs: start,
                end_secs: end,
                source: SkipSegmentSource::Chapter,
            });
        }
    }
    out
}

fn is_op_chapter(lower: &str, raw: &str) -> bool {
    let trimmed = lower.trim();
    trimmed == "op"
        || trimmed.starts_with("op ")
        || trimmed.starts_with("op:")
        || trimmed.contains("opening")
        || trimmed.contains("intro")
        || raw.contains("片头")
        || raw.contains("主題歌")
        || raw.contains("主题曲")
        || raw.contains("オープニング")
}

fn is_ed_chapter(lower: &str, raw: &str) -> bool {
    let trimmed = lower.trim();
    trimmed == "ed"
        || trimmed.starts_with("ed ")
        || trimmed.starts_with("ed:")
        || trimmed.contains("ending")
        || trimmed.contains("outro")
        || trimmed.contains("credits")
        || raw.contains("片尾")
        || raw.contains("エンディング")
}

/// Parses an ARM (`arm.haglund.dev`) JSON payload to extract `mal` ID.
#[must_use]
pub fn parse_arm_mal_id(body: &str) -> Option<u64> {
    let val: Value = serde_json::from_str(body).ok()?;
    if let Some(id) = val.get("mal").and_then(Value::as_u64) {
        return Some(id);
    }
    if let Some(arr) = val.as_array() {
        for entry in arr {
            if let Some(id) = entry.get("mal").and_then(Value::as_u64) {
                return Some(id);
            }
        }
    }
    None
}

/// Parses an AniSkip v2 `/skip-times/{mal_id}/{ep}` JSON response into [`SkipSegment`]s.
#[must_use]
pub fn parse_aniskip_response(body: &str) -> Vec<SkipSegment> {
    let Ok(val) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    if !val.get("found").and_then(Value::as_bool).unwrap_or(false) {
        return Vec::new();
    }
    let Some(results) = val.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in results {
        let skip_type = item.get("skipType").and_then(Value::as_str).unwrap_or("");
        let kind = match skip_type {
            "op" => SkipSegmentKind::Op,
            "ed" => SkipSegmentKind::Ed,
            _ => continue,
        };
        let Some(interval) = item.get("interval") else {
            continue;
        };
        let start = interval
            .get("startTime")
            .and_then(Value::as_f64)
            .unwrap_or(-1.0);
        let end = interval
            .get("endTime")
            .and_then(Value::as_f64)
            .unwrap_or(-1.0);
        if start.is_finite() && end.is_finite() && start >= 0.0 && end - start >= 10.0 {
            out.push(SkipSegment {
                kind,
                start_secs: start,
                end_secs: end,
                source: SkipSegmentSource::AniSkip,
            });
        }
    }
    out
}

/// Fetches AniSkip OP/ED segments for `(bangumi_id, episode_number)` via ARM + AniSkip,
/// reusing and updating `cache` and routing outbound HTTP through `proxy_url`.
pub fn fetch_aniskip_segments(
    bangumi_id: u64,
    episode_number: f32,
    proxy_url: Option<&str>,
    cache: &mut AniSkipCacheStore,
) -> Result<Vec<SkipSegment>, String> {
    let ep_int = episode_number.max(1.0).round() as u32;
    let cache_key = format!("{bangumi_id}:{ep_int}");
    if let Some(cached) = cache.episodes.get(&cache_key) {
        return Ok(cached.clone());
    }

    let agent_cfg = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(10)))
        .proxy(proxy_url.and_then(build_ureq_proxy))
        .build();
    let agent = ureq::Agent::with_parts(
        agent_cfg,
        DefaultConnector::default(),
        Ipv4PreferredResolver::default(),
    );

    let mal_id = if let Some(&cached_mal) = cache.bangumi_to_mal.get(&bangumi_id) {
        cached_mal
    } else {
        let arm_url = format!("https://arm.haglund.dev/api/v2/ids?source=bangumi&id={bangumi_id}");
        let mut resp = agent
            .get(&arm_url)
            .header("User-Agent", crate::DEFAULT_USER_AGENT)
            .call()
            .map_err(|e| format!("ARM ID 映射请求失败: {e}"))?;
        let arm_body = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| format!("读取 ARM 响应失败: {e}"))?;
        let mal = parse_arm_mal_id(&arm_body)
            .ok_or_else(|| format!("ARM 未收录 Bangumi #{bangumi_id} 的 MAL 映射"))?;
        cache.bangumi_to_mal.insert(bangumi_id, mal);
        mal
    };

    let skip_url = format!(
        "https://api.aniskip.com/v2/skip-times/{mal_id}/{ep_int}?types[]=op&types[]=ed&episodeLength=0"
    );
    let resp = agent
        .get(&skip_url)
        .header("User-Agent", crate::DEFAULT_USER_AGENT)
        .call();
    let segments = match resp {
        Ok(mut r) => {
            let body = r
                .body_mut()
                .read_to_string()
                .map_err(|e| format!("读取 AniSkip 响应失败: {e}"))?;
            parse_aniskip_response(&body)
        }
        Err(ureq::Error::StatusCode(404)) => Vec::new(),
        Err(err) => return Err(format!("AniSkip 查询失败: {err}")),
    };
    cache.episodes.insert(cache_key, segments.clone());
    Ok(segments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_op_and_ed_from_chapters() {
        let chapters = vec![
            (0.0, "Prologue".to_owned()),
            (92.0, "Opening".to_owned()),
            (182.0, "Part A".to_owned()),
            (1310.0, "片尾曲 ED".to_owned()),
        ];
        let segs = extract_skip_segments_from_chapters(&chapters, 1420.0);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].kind, SkipSegmentKind::Op);
        assert!((segs[0].start_secs - 92.0).abs() < 1e-6);
        assert!((segs[0].end_secs - 182.0).abs() < 1e-6);
        assert_eq!(segs[0].source, SkipSegmentSource::Chapter);
        assert_eq!(segs[1].kind, SkipSegmentKind::Ed);
        assert!((segs[1].start_secs - 1310.0).abs() < 1e-6);
        assert!((segs[1].end_secs - 1420.0).abs() < 1e-6);
    }

    #[test]
    fn parses_arm_and_aniskip_payloads() {
        let arm_json = r#"{"bangumi":400602,"mal":52991,"anilist":154587}"#;
        assert_eq!(parse_arm_mal_id(arm_json), Some(52991));

        let skip_json = r#"{
            "found": true,
            "results": [
                {"skipType":"op","interval":{"startTime":85.5,"endTime":175.5}},
                {"skipType":"ed","interval":{"startTime":1320.0,"endTime":1410.0}},
                {"skipType":"recap","interval":{"startTime":0.0,"endTime":30.0}}
            ]
        }"#;
        let segs = parse_aniskip_response(skip_json);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].kind, SkipSegmentKind::Op);
        assert!((segs[0].start_secs - 85.5).abs() < 1e-6);
        assert!((segs[0].end_secs - 175.5).abs() < 1e-6);
        assert_eq!(segs[1].kind, SkipSegmentKind::Ed);
        assert_eq!(segs[1].source, SkipSegmentSource::AniSkip);
    }
}
