//! Custom HTTP JSON aggregation/resolution API provider.

use anineko_core::{MediaSourceItem, SourceProtocol, parse_anime_title};
use serde_json::Value;

use crate::http::{default_source_agent, expand_url_template, http_get_text};
use crate::{DEFAULT_SOURCE_USER_AGENT, MediaSourceProvider, SourceError, SourceQuery};

/// Calls a user-configured HTTP JSON endpoint (`{keyword}`, `{episode}`, `{subject_id}`)
/// and parses standard JSON stream item arrays into [`MediaSourceItem`]s.
#[derive(Clone)]
pub struct CustomHttpApiProvider {
    id: String,
    name: String,
    tier: u8,
    endpoint_url: String,
    api_key: Option<String>,
    headers: Vec<(String, String)>,
    agent: ureq::Agent,
}

impl std::fmt::Debug for CustomHttpApiProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomHttpApiProvider")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("endpoint_url", &self.endpoint_url)
            .finish()
    }
}

impl CustomHttpApiProvider {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        tier: u8,
        endpoint_url: impl Into<String>,
        api_key: Option<String>,
        headers: Vec<(String, String)>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            tier,
            endpoint_url: endpoint_url.into(),
            api_key,
            headers,
            agent: default_source_agent(),
        }
    }

    #[must_use]
    pub fn with_agent(mut self, agent: ureq::Agent) -> Self {
        self.agent = agent;
        self
    }
}

impl MediaSourceProvider for CustomHttpApiProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let url = expand_url_template(
            &self.endpoint_url,
            &query.keyword,
            query.episode,
            query.subject_id,
        );
        let mut req_headers = self.headers.clone();
        if let Some(key) = self
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            && !req_headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("authorization"))
        {
            req_headers.push(("Authorization".into(), format!("Bearer {key}")));
        }

        let body = http_get_text(
            &self.agent,
            &url,
            DEFAULT_SOURCE_USER_AGENT,
            None,
            &req_headers,
        )?;
        parse_custom_api_json(&body, &self.id, &self.name, self.tier)
    }
}

/// Parses flexible JSON payloads (`items` / `data` / `results` / root array) into [`MediaSourceItem`]s.
pub fn parse_custom_api_json(
    raw: &str,
    provider_id: &str,
    provider_name: &str,
    tier: u8,
) -> Result<Vec<MediaSourceItem>, SourceError> {
    let val: Value = serde_json::from_str(raw.trim())
        .map_err(|err| SourceError::Parse(format!("{provider_name}: JSON 解析失败: {err}")))?;

    let arr = match &val {
        Value::Array(a) => a.as_slice(),
        Value::Object(obj) => obj
            .get("items")
            .or_else(|| obj.get("data"))
            .or_else(|| obj.get("results"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        _ => &[],
    };

    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let uri = obj
            .get("stream_url")
            .or_else(|| obj.get("url"))
            .or_else(|| obj.get("uri"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_owned();
        if uri.is_empty() {
            continue;
        }
        let title = obj
            .get("title")
            .or_else(|| obj.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(provider_name)
            .to_owned();

        let lower = uri.to_ascii_lowercase();
        let protocol = if lower.contains(".m3u8") {
            SourceProtocol::Hls
        } else if lower.starts_with("magnet:") || lower.contains(".torrent") {
            SourceProtocol::BitTorrent
        } else {
            SourceProtocol::Http
        };

        let parsed = parse_anime_title(&title);
        let episode = obj
            .get("episode")
            .or_else(|| obj.get("ep"))
            .and_then(Value::as_f64)
            .map(|e| e as f32)
            .or(parsed.episode);
        let resolution = obj
            .get("resolution")
            .or_else(|| obj.get("quality"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or(parsed.resolution);
        let video_codec = obj
            .get("video_codec")
            .or_else(|| obj.get("codec"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or(parsed.video_codec);
        let fansub_group = obj
            .get("fansub_group")
            .or_else(|| obj.get("group"))
            .or_else(|| obj.get("channel"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or(parsed.fansub_group)
            .or_else(|| Some(provider_name.to_owned()));
        let referer = obj
            .get("referer")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let user_agent = obj
            .get("user_agent")
            .or_else(|| obj.get("userAgent"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let http_headers = obj
            .get("headers")
            .and_then(Value::as_object)
            .map(|h| {
                h.iter()
                    .filter_map(|(k, v)| v.as_str().map(|vs| (k.clone(), vs.to_owned())))
                    .collect()
            })
            .unwrap_or_default();

        out.push(MediaSourceItem {
            id: format!("{provider_id}:{idx}"),
            provider: provider_name.to_owned(),
            title,
            protocol,
            uri,
            info_hash: None,
            fansub_group,
            episode,
            resolution,
            video_codec,
            subtitle_tags: parsed.subtitle_tags,
            file_size_bytes: obj.get("size").and_then(Value::as_u64),
            seeders: None,
            leechers: None,
            published_at: None,
            quality_score: 0,
            score_reasons: Vec::new(),
            referer,
            user_agent,
            http_headers,
            tier: Some(tier),
            tags: Vec::new(),
        });
    }

    Ok(out)
}
