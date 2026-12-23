//! Danmaku providers: Dandanplay v2 HTTP client (`ureq` 3.4.2), offline demo fallback,
//! and multi-provider composition.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anineko_core::{DanmakuComment, DanmakuMode};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::parser::{
    parse_bilibili_json, parse_bilibili_xml, parse_dandanplay_comments_json, sort_comments_by_time,
};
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
    pub proxy_url: Option<String>,
    pub app_id: Option<String>,
    pub app_secret: Option<String>,
}

impl Default for DandanplayConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_DANDANPLAY_BASE_URL.to_string(),
            user_agent: DEFAULT_USER_AGENT.to_string(),
            with_related: true,
            timeout: Duration::from_secs(12),
            proxy_url: None,
            app_id: None,
            app_secret: None,
        }
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn parse_proxy(proxy_url: &str) -> Option<ureq::Proxy> {
    let trimmed = proxy_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("http://{trimmed}")
    };
    let parsed = Url::parse(&normalized).ok()?;
    let proto = match parsed.scheme().to_ascii_lowercase().as_str() {
        "http" => ureq::ProxyProtocol::Http,
        "https" => ureq::ProxyProtocol::Https,
        "socks4" => ureq::ProxyProtocol::Socks4,
        "socks4a" => ureq::ProxyProtocol::Socks4A,
        "socks5" | "socks" => ureq::ProxyProtocol::Socks5,
        "socks5h" => ureq::ProxyProtocol::Socks5h,
        _ => return None,
    };
    let host = parsed.host_str()?;
    let port = parsed.port_or_known_default().unwrap_or(match proto {
        ureq::ProxyProtocol::Http => 80,
        ureq::ProxyProtocol::Https => 443,
        _ => 1080,
    });
    let mut builder = ureq::Proxy::builder(proto)
        .host(host)
        .port(port)
        .no_proxy("localhost")
        .no_proxy("127.0.0.1")
        .no_proxy("::1");
    if !parsed.username().is_empty() {
        builder = builder.username(parsed.username());
    }
    if let Some(pass) = parsed.password() {
        builder = builder.password(pass);
    }
    builder.build().ok()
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
                .proxy(config.proxy_url.as_deref().and_then(parse_proxy))
                .build(),
        );
        Self { config, agent }
    }

    #[must_use]
    pub fn with_default_config() -> Self {
        Self::new(DandanplayConfig::default())
    }

    /// Open-platform authentication for a request to `url`. With both credentials the request is
    /// signed, so the secret itself never leaves this machine.
    fn auth_headers(&self, url: &str, unix_secs: u64) -> Vec<(&'static str, String)> {
        let credential = |value: &Option<String>| {
            let value = value.as_deref()?.trim();
            (!value.is_empty()).then(|| value.to_owned())
        };
        let Some(app_id) = credential(&self.config.app_id) else {
            return Vec::new();
        };
        let mut headers = vec![("X-AppId", app_id.clone())];
        if let Some(secret) = credential(&self.config.app_secret)
            && let Ok(url) = Url::parse(url)
        {
            let digest = Sha256::digest(format!("{app_id}{unix_secs}{}{secret}", url.path()));
            headers.push(("X-Timestamp", unix_secs.to_string()));
            headers.push(("X-Signature", BASE64.encode(digest)));
        }
        headers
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
        let mut req = self
            .agent
            .post(&url)
            .header("User-Agent", &self.config.user_agent)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json");
        for (name, value) in self.auth_headers(&url, now_unix_secs()) {
            req = req.header(name, value);
        }
        let mut response = req
            .send(body.as_bytes())
            .map_err(|e| DanmakuError::Network(e.to_string()))?;

        let status = response.status().as_u16();
        if matches!(status, 401 | 403) {
            return Err(DanmakuError::Unauthorized);
        }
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
        let mut req = self
            .agent
            .get(&url)
            .header("User-Agent", &self.config.user_agent)
            .header("Accept", "application/json");
        for (name, value) in self.auth_headers(&url, now_unix_secs()) {
            req = req.header(name, value);
        }
        let mut response = req
            .call()
            .map_err(|e| DanmakuError::Network(e.to_string()))?;

        let status = response.status().as_u16();
        if matches!(status, 401 | 403) {
            return Err(DanmakuError::Unauthorized);
        }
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
        let mut comments = Vec::new();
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

/// Loads local Bilibili XML or DandanPlay/Bilibili JSON danmaku files from disk.
pub fn load_local_danmaku_file(path: &Path) -> Result<Vec<DanmakuComment>, DanmakuError> {
    let raw = fs::read_to_string(path)?;
    let trimmed = raw.trim_start();
    if trimmed.starts_with('<')
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
    {
        return parse_bilibili_xml(&raw);
    }
    if let Ok(comments) = parse_dandanplay_comments_json(&raw)
        && !comments.is_empty()
    {
        return Ok(comments);
    }
    parse_bilibili_json(&raw)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    use super::*;

    /// Answers one request per response and returns each request's lower-cased headers.
    fn serve(
        responses: Vec<(u16, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            responses
                .into_iter()
                .map(|(status, body)| {
                    let (stream, _) = listener.accept().unwrap();
                    let mut reader = BufReader::new(stream);
                    let mut head = String::new();
                    let mut body_len = 0;
                    loop {
                        let mut line = String::new();
                        reader.read_line(&mut line).unwrap();
                        if line.trim().is_empty() {
                            break;
                        }
                        let is_length = line.to_ascii_lowercase().starts_with("content-length:");
                        if is_length && let Some((_, len)) = line.split_once(':') {
                            body_len = len.trim().parse().unwrap();
                        }
                        head.push_str(&line);
                    }
                    reader.read_exact(&mut vec![0; body_len]).unwrap();
                    write!(
                        reader.get_mut(),
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .unwrap();
                    head.to_ascii_lowercase()
                })
                .collect()
        });
        (base, handle)
    }

    fn client(base_url: String) -> DandanplayClient {
        DandanplayClient::new(DandanplayConfig {
            base_url,
            app_id: Some("my-app".into()),
            app_secret: Some(" my-secret ".into()),
            ..DandanplayConfig::default()
        })
    }

    #[test]
    fn every_request_is_signed_without_sending_the_secret() {
        let (base, server) = serve(vec![
            (200, r#"{"isMatched":false}"#),
            (200, r#"{"comments":[]}"#),
        ]);
        let client = client(base);
        let query = DanmakuMatchQuery {
            file_name: "Frieren - 01".into(),
            file_size_bytes: None,
            head_16mb_md5: None,
            subject_id: None,
            episode: Some(1.0),
        };
        client.match_episode(&query).unwrap();
        client.fetch_episode_comments(1).unwrap();
        for head in server.join().unwrap() {
            assert!(head.contains("x-appid: my-app\r\n"), "{head}");
            assert!(head.contains("x-timestamp: "), "{head}");
            assert!(head.contains("x-signature: "), "{head}");
            assert!(!head.contains("my-secret"), "{head}");
        }
    }

    #[test]
    fn signature_follows_the_published_formula() {
        let client = client("https://api.dandanplay.net".into());
        let url = client.comment_endpoint_url(123_450_001);
        assert_eq!(
            client.auth_headers(&url, 1_735_660_800),
            [
                ("X-AppId", "my-app".to_owned()),
                ("X-Timestamp", "1735660800".to_owned()),
                (
                    "X-Signature",
                    "nybQAxuiPxbKEeDVD4IJg40rpcDJurnMdXDe+0qBi9o=".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn rejected_credentials_are_reported_as_such() {
        let (base, server) = serve(vec![(403, "")]);
        assert!(matches!(
            client(base).fetch_episode_comments(1),
            Err(DanmakuError::Unauthorized)
        ));
        server.join().unwrap();
    }
}
