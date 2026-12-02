//! Self-hosted media server providers: Jellyfin, Emby, WebDAV, and Alist.

use anineko_core::{MediaSourceItem, SourceProtocol, parse_anime_title};
use base64::Engine as _;
use serde_json::{Value, json};
use url::Url;

use crate::http::{
    default_source_agent, encode_url_component, http_get_text, http_post_text,
    title_loosely_matches,
};
use crate::xml::parse_xml;
use crate::{DEFAULT_SOURCE_USER_AGENT, MediaSourceProvider, SourceError, SourceQuery};

const VIDEO_EXTS: &[&str] = &[
    ".mkv", ".mp4", ".avi", ".webm", ".ts", ".m2ts", ".mov", ".flv",
];

/// Jellyfin / Emby self-hosted media server provider.
#[derive(Clone)]
pub struct JellyfinEmbyProvider {
    id: String,
    name: String,
    tier: u8,
    is_emby: bool,
    server_url: String,
    api_key: String,
    user_id: Option<String>,
    agent: ureq::Agent,
}

impl std::fmt::Debug for JellyfinEmbyProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JellyfinEmbyProvider")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("is_emby", &self.is_emby)
            .field("server_url", &self.server_url)
            .finish()
    }
}

impl JellyfinEmbyProvider {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        tier: u8,
        is_emby: bool,
        server_url: impl Into<String>,
        api_key: impl Into<String>,
        user_id: Option<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            tier,
            is_emby,
            server_url: server_url.into().trim_end_matches('/').to_owned(),
            api_key: api_key.into(),
            user_id,
            agent: default_source_agent(),
        }
    }

    #[must_use]
    pub fn with_agent(mut self, agent: ureq::Agent) -> Self {
        self.agent = agent;
        self
    }
}

impl MediaSourceProvider for JellyfinEmbyProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let base = if self.is_emby && !self.server_url.ends_with("/emby") {
            format!("{}/emby", self.server_url)
        } else {
            self.server_url.clone()
        };
        let headers = vec![("X-Emby-Token".into(), self.api_key.clone())];
        let search_url = format!(
            "{base}/Items?SearchTerm={}&IncludeItemTypes=Series&Recursive=true&Fields=Path,MediaSources",
            encode_url_component(&query.keyword)
        );
        let search_body = http_get_text(
            &self.agent,
            &search_url,
            DEFAULT_SOURCE_USER_AGENT,
            None,
            &headers,
        )?;
        let search_json: Value = serde_json::from_str(&search_body)
            .map_err(|err| SourceError::Parse(format!("{}: 响应 JSON 无效: {err}", self.name)))?;

        let series_items = search_json
            .get("Items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let matched_series = series_items
            .iter()
            .find(|it| {
                it.get("Name")
                    .and_then(Value::as_str)
                    .is_some_and(|n| title_loosely_matches(n, &query.keyword))
            })
            .or_else(|| series_items.first());

        let Some(series) = matched_series else {
            return Ok(Vec::new());
        };
        let Some(series_id) = series.get("Id").and_then(Value::as_str) else {
            return Ok(Vec::new());
        };
        let series_name = series
            .get("Name")
            .and_then(Value::as_str)
            .unwrap_or(&query.keyword);

        let mut eps_url = format!(
            "{base}/Shows/{}/Episodes?Fields=MediaSources,Path",
            encode_url_component(series_id)
        );
        if let Some(uid) = self
            .user_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            eps_url.push_str(&format!("&UserId={}", encode_url_component(uid)));
        }

        let eps_body = http_get_text(
            &self.agent,
            &eps_url,
            DEFAULT_SOURCE_USER_AGENT,
            None,
            &headers,
        )?;
        let eps_json: Value = serde_json::from_str(&eps_body)
            .map_err(|err| SourceError::Parse(format!("{}: 剧集 JSON 无效: {err}", self.name)))?;

        let episodes = eps_json
            .get("Items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut out = Vec::new();
        for ep in episodes {
            let Some(ep_id) = ep.get("Id").and_then(Value::as_str) else {
                continue;
            };
            let ep_num = ep
                .get("IndexNumber")
                .and_then(Value::as_f64)
                .map(|n| n as f32);
            if query
                .episode
                .is_some_and(|t| ep_num.is_some_and(|n| (n - t).abs() >= 0.05))
            {
                continue;
            }
            let ep_name = ep.get("Name").and_then(Value::as_str).unwrap_or("Episode");
            let ep_label = ep_num.map_or_else(
                || ep_name.to_owned(),
                |n| format!("{:02} - {ep_name}", n.round() as u32),
            );
            let title = format!("[{}] {} - {}", self.name, series_name, ep_label);

            let (resolution, video_codec, size_bytes) = extract_jellyfin_stream_meta(&ep);
            let stream_url = format!(
                "{base}/Videos/{}/stream?static=true&api_key={}",
                encode_url_component(ep_id),
                encode_url_component(&self.api_key)
            );

            out.push(MediaSourceItem {
                id: format!("{}:{}", self.id, ep_id),
                provider: self.name.clone(),
                title,
                protocol: SourceProtocol::Http,
                uri: stream_url,
                info_hash: None,
                fansub_group: Some(self.name.clone()),
                episode: ep_num,
                resolution: resolution.or_else(|| Some("1080p".into())),
                video_codec: video_codec.or_else(|| Some("HEVC".into())),
                subtitle_tags: Vec::new(),
                file_size_bytes: size_bytes,
                seeders: None,
                leechers: None,
                published_at: None,
                quality_score: 0,
                score_reasons: Vec::new(),
                referer: None,
                user_agent: None,
                http_headers: headers.clone(),
                tier: Some(self.tier),
                tags: Vec::new(),
            });
        }

        Ok(out)
    }
}

fn extract_jellyfin_stream_meta(ep: &Value) -> (Option<String>, Option<String>, Option<u64>) {
    let first_source = ep
        .get("MediaSources")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first());
    let size = first_source
        .and_then(|s| s.get("Size"))
        .and_then(Value::as_u64);
    let streams = first_source
        .and_then(|s| s.get("MediaStreams"))
        .and_then(Value::as_array);
    let video_stream = streams.and_then(|arr| {
        arr.iter()
            .find(|st| st.get("Type").and_then(Value::as_str) == Some("Video"))
    });
    let height = video_stream
        .and_then(|v| v.get("Height"))
        .and_then(Value::as_u64);
    let resolution = height.map(|h| {
        if h >= 2000 {
            "2160p".into()
        } else if h >= 1000 {
            "1080p".into()
        } else if h >= 700 {
            "720p".into()
        } else {
            format!("{h}p")
        }
    });
    let codec = video_stream
        .and_then(|v| v.get("Codec"))
        .and_then(Value::as_str)
        .map(|c| c.to_ascii_uppercase());
    (resolution, codec, size)
}

/// WebDAV directory media source (`PROPFIND Depth: 1` with optional HTTP Basic Auth).
#[derive(Clone)]
pub struct WebDavProvider {
    id: String,
    name: String,
    tier: u8,
    base_url: String,
    username: Option<String>,
    password: Option<String>,
    root_path: String,
    agent: ureq::Agent,
}

impl std::fmt::Debug for WebDavProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebDavProvider")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("base_url", &self.base_url)
            .finish()
    }
}

impl WebDavProvider {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        tier: u8,
        base_url: impl Into<String>,
        username: Option<String>,
        password: Option<String>,
        root_path: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            tier,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            username,
            password,
            root_path: root_path.into(),
            agent: default_source_agent(),
        }
    }

    #[must_use]
    pub fn with_agent(mut self, agent: ureq::Agent) -> Self {
        self.agent = agent;
        self
    }

    fn auth_header(&self) -> Option<(String, String)> {
        let user = self.username.as_deref().unwrap_or("");
        let pass = self.password.as_deref().unwrap_or("");
        if user.is_empty() && pass.is_empty() {
            return None;
        }
        let token = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
        Some(("Authorization".into(), format!("Basic {token}")))
    }

    fn propfind(&self, url: &str) -> Result<Vec<WebDavEntry>, SourceError> {
        let mut builder = ureq::http::Request::builder()
            .method("PROPFIND")
            .uri(url)
            .header("User-Agent", DEFAULT_SOURCE_USER_AGENT)
            .header("Depth", "1")
            .header("Content-Type", "application/xml; charset=utf-8");
        if let Some((k, v)) = self.auth_header() {
            builder = builder.header(&k, &v);
        }
        let body = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:displayname/><d:getcontentlength/><d:resourcetype/></d:prop></d:propfind>"#;
        let req = builder
            .body(body)
            .map_err(|err| SourceError::Network(format!("{url}: {err}")))?;
        let req = self
            .agent
            .configure_request(req)
            .allow_non_standard_methods(true)
            .build();
        let mut resp = self
            .agent
            .run(req)
            .map_err(|err| SourceError::Network(format!("{url}: {err}")))?;
        let xml = resp
            .body_mut()
            .read_to_string()
            .map_err(|err| SourceError::Network(format!("{url}: {err}")))?;

        parse_webdav_propfind(&xml, url)
    }
}

impl MediaSourceProvider for WebDavProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let root_suffix = self.root_path.trim().trim_start_matches('/');
        let start_url = if root_suffix.is_empty() {
            format!("{}/", self.base_url)
        } else {
            format!("{}/{}/", self.base_url, root_suffix.trim_end_matches('/'))
        };

        let entries = self.propfind(&start_url)?;
        let mut video_candidates = Vec::new();
        let mut dir_candidates = Vec::new();

        for (label, abs_url, is_dir, size) in entries {
            if abs_url.trim_end_matches('/') == start_url.trim_end_matches('/') {
                continue;
            }
            if is_dir {
                if title_loosely_matches(&label, &query.keyword) {
                    dir_candidates.push(abs_url);
                }
            } else if is_video_name(&label) && title_loosely_matches(&label, &query.keyword) {
                video_candidates.push((label, abs_url, size));
            }
        }

        // Recurse 1 level into matching series directories
        for dir_url in dir_candidates.into_iter().take(3) {
            if let Ok(sub_entries) = self.propfind(&dir_url) {
                for (label, abs_url, is_dir, size) in sub_entries {
                    if !is_dir
                        && abs_url.trim_end_matches('/') != dir_url.trim_end_matches('/')
                        && is_video_name(&label)
                    {
                        video_candidates.push((label, abs_url, size));
                    }
                }
            }
        }

        let auth_headers: Vec<(String, String)> = self.auth_header().into_iter().collect();
        let mut out = Vec::new();
        for (idx, (label, abs_url, size)) in video_candidates.into_iter().enumerate() {
            let parsed = parse_anime_title(&label);
            if query
                .episode
                .is_some_and(|t| parsed.episode.is_some_and(|e| (e - t).abs() >= 0.05))
            {
                continue;
            }
            out.push(MediaSourceItem {
                id: format!("{}:{}", self.id, idx),
                provider: self.name.clone(),
                title: label,
                protocol: SourceProtocol::Http,
                uri: abs_url,
                info_hash: None,
                fansub_group: parsed.fansub_group.or_else(|| Some(self.name.clone())),
                episode: parsed.episode,
                resolution: parsed.resolution,
                video_codec: parsed.video_codec,
                subtitle_tags: parsed.subtitle_tags,
                file_size_bytes: size,
                seeders: None,
                leechers: None,
                published_at: None,
                quality_score: 0,
                score_reasons: Vec::new(),
                referer: None,
                user_agent: None,
                http_headers: auth_headers.clone(),
                tier: Some(self.tier),
                tags: Vec::new(),
            });
        }

        Ok(out)
    }
}

type WebDavEntry = (String, String, bool, Option<u64>);

fn parse_webdav_propfind(xml: &str, base_url: &str) -> Result<Vec<WebDavEntry>, SourceError> {
    let roots = parse_xml(xml)?;
    let parsed_base = Url::parse(base_url).map_err(|err| SourceError::Parse(err.to_string()))?;
    let mut out = Vec::new();

    for root in &roots {
        collect_dav_responses(root, &parsed_base, &mut out);
    }
    Ok(out)
}

fn collect_dav_responses(node: &crate::xml::XmlNode, base: &Url, out: &mut Vec<WebDavEntry>) {
    if node.local_name().eq_ignore_ascii_case("response") {
        if let Some(href) = node.child_text("href")
            && let Ok(abs) = base.join(href.trim())
        {
            let prop = node
                .find_descendant("propstat")
                .and_then(|ps| ps.find_descendant("prop"));
            let display = prop
                .and_then(|p| p.child_text("displayname"))
                .unwrap_or_else(|| {
                    abs.path_segments()
                        .and_then(|mut segs| segs.rfind(|s| !s.is_empty()))
                        .map(|s| {
                            url::form_urlencoded::parse(s.as_bytes())
                                .map(|(k, v)| {
                                    if v.is_empty() {
                                        k.into_owned()
                                    } else {
                                        format!("{k}={v}")
                                    }
                                })
                                .collect::<String>()
                        })
                        .unwrap_or_else(|| href.clone())
                });
            let is_dir = prop
                .and_then(|p| p.find_descendant("resourcetype"))
                .and_then(|rt| rt.find_descendant("collection"))
                .is_some()
                || href.ends_with('/');
            let size = prop
                .and_then(|p| p.child_text("getcontentlength"))
                .and_then(|s| s.parse::<u64>().ok());
            out.push((display, abs.into(), is_dir, size));
        }
        return;
    }
    for child in &node.children {
        collect_dav_responses(child, base, out);
    }
}

/// Alist media drive provider (`POST /api/fs/search` + `POST /api/fs/get`).
#[derive(Clone)]
pub struct AlistProvider {
    id: String,
    name: String,
    tier: u8,
    server_url: String,
    token: Option<String>,
    root_path: String,
    agent: ureq::Agent,
}

impl std::fmt::Debug for AlistProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlistProvider")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("server_url", &self.server_url)
            .finish()
    }
}

impl AlistProvider {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        tier: u8,
        server_url: impl Into<String>,
        token: Option<String>,
        root_path: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            tier,
            server_url: server_url.into().trim_end_matches('/').to_owned(),
            token,
            root_path: {
                let r = root_path.into();
                if r.trim().is_empty() { "/".into() } else { r }
            },
            agent: default_source_agent(),
        }
    }

    #[must_use]
    pub fn with_agent(mut self, agent: ureq::Agent) -> Self {
        self.agent = agent;
        self
    }
}

impl MediaSourceProvider for AlistProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let mut headers = Vec::new();
        if let Some(tok) = self
            .token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            headers.push(("Authorization".into(), tok.to_owned()));
        }

        let search_url = format!("{}/api/fs/search", self.server_url);
        let req_body = json!({
            "parent": self.root_path,
            "keywords": query.keyword,
            "scope": 1,
            "page": 1,
            "per_page": 50,
            "password": ""
        })
        .to_string();

        let search_resp = http_post_text(
            &self.agent,
            &search_url,
            DEFAULT_SOURCE_USER_AGENT,
            "application/json",
            &req_body,
            &headers,
        )?;
        let search_json: Value = serde_json::from_str(&search_resp).map_err(|err| {
            SourceError::Parse(format!("{}: Alist 搜索 JSON 无效: {err}", self.name))
        })?;

        let content = search_json
            .get("data")
            .and_then(|d| d.get("content"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut out = Vec::new();
        for (idx, item) in content.into_iter().enumerate() {
            if item.get("is_dir").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let Some(name) = item.get("name").and_then(Value::as_str) else {
                continue;
            };
            if !is_video_name(name) {
                continue;
            }
            let parsed = parse_anime_title(name);
            if query
                .episode
                .is_some_and(|t| parsed.episode.is_some_and(|e| (e - t).abs() >= 0.05))
            {
                continue;
            }
            let parent = item
                .get("parent")
                .and_then(Value::as_str)
                .unwrap_or(&self.root_path);
            let full_path = if parent == "/" {
                format!("/{name}")
            } else {
                format!("{}/{}", parent.trim_end_matches('/'), name)
            };

            let get_url = format!("{}/api/fs/get", self.server_url);
            let get_body = json!({ "path": full_path, "password": "" }).to_string();
            let Ok(get_resp) = http_post_text(
                &self.agent,
                &get_url,
                DEFAULT_SOURCE_USER_AGENT,
                "application/json",
                &get_body,
                &headers,
            ) else {
                continue;
            };
            let Ok(get_json) = serde_json::from_str::<Value>(&get_resp) else {
                continue;
            };
            let Some(raw_url) = get_json
                .get("data")
                .and_then(|d| d.get("raw_url"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };

            let protocol = if raw_url.to_ascii_lowercase().contains(".m3u8") {
                SourceProtocol::Hls
            } else {
                SourceProtocol::Http
            };

            out.push(MediaSourceItem {
                id: format!("{}:{}", self.id, idx),
                provider: self.name.clone(),
                title: name.to_owned(),
                protocol,
                uri: raw_url.to_owned(),
                info_hash: None,
                fansub_group: parsed.fansub_group.or_else(|| Some(self.name.clone())),
                episode: parsed.episode,
                resolution: parsed.resolution,
                video_codec: parsed.video_codec,
                subtitle_tags: parsed.subtitle_tags,
                file_size_bytes: item.get("size").and_then(Value::as_u64),
                seeders: None,
                leechers: None,
                published_at: None,
                quality_score: 0,
                score_reasons: Vec::new(),
                referer: None,
                user_agent: None,
                http_headers: Vec::new(),
                tier: Some(self.tier),
                tags: Vec::new(),
            });
        }

        Ok(out)
    }
}

fn is_video_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    VIDEO_EXTS.iter().any(|ext| lower.ends_with(ext))
}
