//! Danmaku providers: Dandanplay v2 HTTP client (`ureq` 3.4.2), offline demo fallback,
//! and multi-provider composition.

use std::time::Duration;

use anineko_core::{DanmakuComment, DanmakuMode, demo_catalog};
use serde::{Deserialize, Serialize};

use crate::parser::{parse_dandanplay_comments_json, sort_comments_by_time};
use crate::{DanmakuError, DanmakuMatchQuery, DanmakuProvider};

const DEFAULT_DANDANPLAY_BASE_URL: &str = "https://api.dandanplay.net";
const DEFAULT_USER_AGENT: &str = "Anineko/0.1 (Windows; NanaUI)";

/// Candidate episode returned by Dandanplay `/api/v2/match`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DandanplayMatchCandidate {
    pub episode_id: u64,
    #[serde(default)]
    pub anime_id: u64,
    #[serde(default)]
    pub anime_title: String,
    #[serde(default)]
    pub episode_title: String,
    #[serde(default)]
    pub shift: f64,
}

/// Response from Dandanplay `POST /api/v2/match`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DandanplayMatchResponse {
    #[serde(default)]
    pub is_matched: bool,
    #[serde(default)]
    pub matches: Vec<DandanplayMatchCandidate>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DandanplayMatchRequest<'a> {
    file_name: &'a str,
    file_hash: &'a str,
    file_size: u64,
    video_duration: u64,
    match_mode: &'a str,
}

/// Configuration for [`DandanplayClient`].
#[derive(Debug, Clone)]
pub struct DandanplayConfig {
    pub base_url: String,
    pub user_agent: String,
    pub with_related: bool,
    pub timeout: Duration,
}

impl Default for DandanplayConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_DANDANPLAY_BASE_URL.to_string(),
            user_agent: DEFAULT_USER_AGENT.to_string(),
            with_related: true,
            timeout: Duration::from_secs(12),
        }
    }
}

/// Dandanplay v2 API client powered by `ureq` 3.4.2.
///
/// Supports:
/// - `POST /api/v2/match` (using 16 MiB MD5 hash + filename + file size)
/// - `GET /api/v2/comment/{episodeId}?withRelated=true`
pub struct DandanplayClient {
    config: DandanplayConfig,
    agent: ureq::Agent,
}

impl DandanplayClient {
    #[must_use]
    pub fn new(config: DandanplayConfig) -> Self {
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .timeout_global(Some(config.timeout))
                .http_status_as_error(false)
                .build(),
        );
        Self { config, agent }
    }

    #[must_use]
    pub fn with_default_config() -> Self {
        Self::new(DandanplayConfig::default())
    }

    #[must_use]
    pub fn comment_endpoint_url(&self, episode_id: u64) -> String {
        let base = self.config.base_url.trim_end_matches('/');
        let related = if self.config.with_related {
            "true"
        } else {
            "false"
        };
        format!("{base}/api/v2/comment/{episode_id}?withRelated={related}")
    }

    #[must_use]
    pub fn match_endpoint_url(&self) -> String {
        let base = self.config.base_url.trim_end_matches('/');
        format!("{base}/api/v2/match")
    }

    /// Parses a raw `/api/v2/match` JSON response (usable in offline unit tests).
    pub fn parse_match_response(json: &str) -> Result<DandanplayMatchResponse, DanmakuError> {
        serde_json::from_str(json).map_err(|e| DanmakuError::Parse(e.to_string()))
    }

    /// Queries `POST /api/v2/match` to resolve a Dandanplay `episodeId`.
    pub fn match_episode(
        &self,
        query: &DanmakuMatchQuery,
    ) -> Result<DandanplayMatchResponse, DanmakuError> {
        let file_hash = query
            .head_16mb_md5
            .as_deref()
            .filter(|h| h.len() == 32)
            .unwrap_or("00000000000000000000000000000000");
        let match_mode = if query
            .head_16mb_md5
            .as_deref()
            .is_some_and(|h| h.len() == 32)
        {
            "hashAndFileName"
        } else {
            "fileNameOnly"
        };
        let payload = DandanplayMatchRequest {
            file_name: &query.file_name,
            file_hash,
            file_size: query.file_size_bytes.unwrap_or(0),
            video_duration: 0,
            match_mode,
        };
        let body =
            serde_json::to_string(&payload).map_err(|e| DanmakuError::Parse(e.to_string()))?;

        let url = self.match_endpoint_url();
        let mut response = self
            .agent
            .post(&url)
            .header("User-Agent", &self.config.user_agent)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .send(body.as_bytes())
            .map_err(|e| DanmakuError::Network(e.to_string()))?;

        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(DanmakuError::Network(format!(
                "POST {url} returned HTTP {status}"
            )));
        }

        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|e| DanmakuError::Network(e.to_string()))?;
        Self::parse_match_response(&text)
    }

    /// Fetches comments from `GET /api/v2/comment/{episodeId}?withRelated=true`.
    pub fn fetch_episode_comments(
        &self,
        episode_id: u64,
    ) -> Result<Vec<DanmakuComment>, DanmakuError> {
        let url = self.comment_endpoint_url(episode_id);
        let mut response = self
            .agent
            .get(&url)
            .header("User-Agent", &self.config.user_agent)
            .header("Accept", "application/json")
            .call()
            .map_err(|e| DanmakuError::Network(e.to_string()))?;

        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(DanmakuError::Network(format!(
                "GET {url} returned HTTP {status}"
            )));
        }

        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|e| DanmakuError::Network(e.to_string()))?;
        parse_dandanplay_comments_json(&text)
    }
}

impl DanmakuProvider for DandanplayClient {
    fn provider_name(&self) -> &'static str {
        "DanDanPlay"
    }

    fn fetch_comments(
        &self,
        query: &DanmakuMatchQuery,
    ) -> Result<Vec<DanmakuComment>, DanmakuError> {
        let matched = self.match_episode(query)?;
        let Some(best) = matched.matches.first() else {
            return Err(DanmakuError::NoMatch);
        };
        let mut comments = self.fetch_episode_comments(best.episode_id)?;
        if best.shift.is_finite() && best.shift.abs() > 1e-6 {
            for comment in &mut comments {
                comment.time_secs = (comment.time_secs + best.shift).max(0.0);
            }
            sort_comments_by_time(&mut comments);
        }
        Ok(comments)
    }
}

/// Offline / demo seed danmaku provider so the player and visual tests always have
/// realistic, well-timed comments without network access.
#[derive(Debug, Clone, Default)]
pub struct DemoDanmakuProvider;

impl DemoDanmakuProvider {
    #[must_use]
    pub fn seed_comments() -> Vec<DanmakuComment> {
        let mut comments = demo_catalog().danmaku;
        let extras = [
            (
                "demo-01",
                2.5,
                DanmakuMode::Scroll,
                0xFF_FF_FF,
                "前排打卡！今晚准时追番",
                "u_001",
            ),
            (
                "demo-02",
                4.0,
                DanmakuMode::Scroll,
                0xFD_E0_47,
                "画质太清晰了，HEVC 10bit 绝了",
                "u_002",
            ),
            (
                "demo-03",
                6.2,
                DanmakuMode::Top,
                0x93_C5_FD,
                "欢迎来到新的一话！",
                "u_003",
            ),
            (
                "demo-04",
                18.0,
                DanmakuMode::Scroll,
                0xFF_FF_FF,
                "这个转场丝滑得像电影",
                "u_004",
            ),
            (
                "demo-05",
                25.5,
                DanmakuMode::Bottom,
                0xA7_F3_D0,
                "字幕组双语特效好评！",
                "u_005",
            ),
            (
                "demo-06",
                42.0,
                DanmakuMode::Scroll,
                0xFC_A5_A5,
                "名场面预警！！！",
                "u_006",
            ),
            (
                "demo-07",
                95.0,
                DanmakuMode::Scroll,
                0xFF_FF_FF,
                "OP 响起鸡皮疙瘩起来了",
                "u_007",
            ),
            (
                "demo-08",
                410.0,
                DanmakuMode::Scroll,
                0xFF_FF_FF,
                "接续上次进度继续看～",
                "u_008",
            ),
            (
                "demo-09",
                413.2,
                DanmakuMode::Top,
                0xFD_E6_8A,
                "这一段配乐直接封神",
                "u_009",
            ),
            (
                "demo-10",
                415.0,
                DanmakuMode::Scroll,
                0xC4_B5_FD,
                "每一帧光影都在燃烧经费",
                "u_010",
            ),
        ];

        for (id, time_secs, mode, color_rgb, text, sender) in extras {
            comments.push(DanmakuComment {
                id: id.to_string(),
                time_secs,
                mode,
                color_rgb,
                font_size: 25,
                text: text.to_string(),
                sender_hash: Some(sender.to_string()),
                source: "Demo".to_string(),
            });
        }

        sort_comments_by_time(&mut comments);
        comments
    }
}

impl DanmakuProvider for DemoDanmakuProvider {
    fn provider_name(&self) -> &'static str {
        "Demo"
    }

    fn fetch_comments(
        &self,
        _query: &DanmakuMatchQuery,
    ) -> Result<Vec<DanmakuComment>, DanmakuError> {
        Ok(Self::seed_comments())
    }
}

/// Tries a sequence of providers in order and falls back to [`DemoDanmakuProvider`] if enabled.
pub struct FallbackDanmakuProvider {
    providers: Vec<Box<dyn DanmakuProvider>>,
    use_demo_fallback: bool,
}

impl FallbackDanmakuProvider {
    #[must_use]
    pub fn new(providers: Vec<Box<dyn DanmakuProvider>>, use_demo_fallback: bool) -> Self {
        Self {
            providers,
            use_demo_fallback,
        }
    }
}

impl DanmakuProvider for FallbackDanmakuProvider {
    fn provider_name(&self) -> &'static str {
        "Composite"
    }

    fn fetch_comments(
        &self,
        query: &DanmakuMatchQuery,
    ) -> Result<Vec<DanmakuComment>, DanmakuError> {
        let mut last_err = None;
        for provider in &self.providers {
            match provider.fetch_comments(query) {
                Ok(comments) if !comments.is_empty() => return Ok(comments),
                Ok(_) => last_err = Some(DanmakuError::NoMatch),
                Err(err) => last_err = Some(err),
            }
        }
        if self.use_demo_fallback {
            return DemoDanmakuProvider.fetch_comments(query);
        }
        Err(last_err.unwrap_or(DanmakuError::NoMatch))
    }
}
