//! Animeko-protocol (`open-ani/animeko`) media source subscription importer and runtime
//! providers (`json-api` v2/v1, `rss`, `jellyfin`, `emby`, `webdav`, `alist`, `mikan`, `dmhy`).

use std::collections::HashMap;

use anineko_core::{
    MediaSourceItem, SourceProtocol, StreamingSourceConfig, StreamingSourceKind, parse_anime_title,
};
use regex::Regex;
use serde_json::Value;

use crate::http::{
    clean_search_keyword, default_source_agent, default_source_agent_with_proxy,
    expand_url_template, http_get_text, http_post_text, title_loosely_matches,
};
use crate::{DEFAULT_SOURCE_USER_AGENT, MediaSourceProvider, SourceError, SourceQuery};

const MAX_EPISODE_PLAY_FETCHES: usize = 4;

/// Fetches and parses an Animeko subscription URL (`schemaVersion: 2`, `mediaSources: [...]`)
/// into [`StreamingSourceConfig`] items.
pub fn fetch_animeko_subscription(url: &str) -> Result<Vec<StreamingSourceConfig>, SourceError> {
    fetch_animeko_subscription_with_proxy(url, None)
}

/// Fetches and parses an Animeko subscription URL using an optional HTTP/SOCKS5 proxy.
pub fn fetch_animeko_subscription_with_proxy(
    url: &str,
    proxy_url: Option<&str>,
) -> Result<Vec<StreamingSourceConfig>, SourceError> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(SourceError::Parse("订阅地址不能为空".into()));
    }
    let agent = default_source_agent_with_proxy(proxy_url);
    let body = http_get_text(&agent, trimmed, DEFAULT_SOURCE_USER_AGENT, None, &[])?;
    parse_animeko_sources_json(&body, Some(trimmed))
}

/// Parses Animeko `mediaSources` subscription JSON or a single Animeko source entry
/// into [`StreamingSourceConfig`] entries.
pub fn parse_animeko_sources_json(
    raw: &str,
    subscription_url: Option<&str>,
) -> Result<Vec<StreamingSourceConfig>, SourceError> {
    let val: Value = serde_json::from_str(raw.trim())
        .map_err(|err| SourceError::Parse(format!("JSON 格式无效: {err}")))?;

    let mut out = Vec::new();
    match &val {
        Value::Object(map) => {
            if let Some(arr) = map
                .get("mediaSources")
                .or_else(|| map.get("sources"))
                .or_else(|| map.get("instances"))
                .and_then(Value::as_array)
            {
                for (idx, item) in arr.iter().enumerate() {
                    if let Some(cfg) = parse_single_entry(item, idx, subscription_url) {
                        out.push(cfg);
                    }
                }
            } else if let Some(cfg) = parse_single_entry(&val, 0, subscription_url) {
                out.push(cfg);
            }
        }
        Value::Array(arr) => {
            for (idx, item) in arr.iter().enumerate() {
                if let Some(cfg) = parse_single_entry(item, idx, subscription_url) {
                    out.push(cfg);
                }
            }
        }
        _ => {
            return Err(SourceError::Parse(
                "JSON 根节点必须是 Animeko 订阅对象、数据源对象或数组".into(),
            ));
        }
    }

    if out.is_empty() {
        return Err(SourceError::Parse(
            "未识别到受支持的数据源条目（支持 Animeko json-api/rss/jellyfin/emby/webdav/alist/mikan/dmhy 等标准接口源）".into(),
        ));
    }

    Ok(out)
}

fn parse_single_entry(
    entry: &Value,
    idx: usize,
    subscription_url: Option<&str>,
) -> Option<StreamingSourceConfig> {
    let obj = entry.as_object()?;

    // Animeko `MediaSourceConfig` entry (`factoryId`, `arguments`, `tags`, `id`)
    let factory_id = obj
        .get("factoryId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if factory_id.is_empty() {
        return None;
    }

    let arguments = obj
        .get("arguments")
        .or_else(|| obj.get("config").and_then(|c| c.get("serializedArguments")))
        .cloned()
        .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    let args_obj = arguments.as_object();

    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| args_obj.and_then(|a| a.get("name")).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(factory_id)
        .to_owned();

    let id = obj
        .get("id")
        .or_else(|| obj.get("mediaSourceId"))
        .or_else(|| obj.get("instanceId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            format!(
                "animeko-{}-{}",
                slugify_id(factory_id, idx),
                slugify_id(&name, idx)
            )
        });

    let explicit_enabled = obj
        .get("enabled")
        .or_else(|| obj.get("isEnabled"))
        .and_then(Value::as_bool);

    let tier = args_obj
        .and_then(|a| a.get("tier"))
        .and_then(Value::as_u64)
        .or_else(|| obj.get("tier").and_then(Value::as_u64))
        .map(|t| t.min(9) as u8)
        .unwrap_or(2);

    let tags: Vec<String> = obj
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let enabled = explicit_enabled.unwrap_or_else(|| {
        if subscription_url.is_some() {
            should_enable_subscription_source(&id, &name, tier, &tags)
        } else {
            true
        }
    });

    let kind = match factory_id.to_ascii_lowercase().as_str() {
        "json-api" | "jsonapi" => StreamingSourceKind::AnimekoJsonApi { arguments },
        "rss" => {
            let feed_url = args_obj
                .and_then(|a| {
                    a.get("feedUrl")
                        .or_else(|| a.get("searchUrl"))
                        .or_else(|| a.get("url"))
                        .or_else(|| a.get("sourceUrl"))
                        .or_else(|| {
                            a.get("searchConfig")
                                .and_then(Value::as_object)
                                .and_then(|sc| sc.get("searchUrl").or_else(|| sc.get("feedUrl")))
                        })
                })
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            if feed_url.is_empty() {
                return None;
            }
            StreamingSourceKind::GenericRss { feed_url }
        }
        "mikan" => {
            let base_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("url")))
                .and_then(Value::as_str)
                .unwrap_or("https://mikanani.me")
                .trim()
                .to_owned();
            StreamingSourceKind::Mikan { base_url }
        }
        "mikan-cn" | "mikan-china" | "mikanime" => {
            let base_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("url")))
                .and_then(Value::as_str)
                .unwrap_or("https://mikanime.tv")
                .trim()
                .to_owned();
            StreamingSourceKind::Mikan { base_url }
        }
        "dmhy" => {
            let base_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("url")))
                .and_then(Value::as_str)
                .unwrap_or("https://share.dmhy.org")
                .trim()
                .to_owned();
            StreamingSourceKind::Dmhy { base_url }
        }
        "animes-garden" | "animes.garden" | "dmhy-animesgarden" | "animegarden" => {
            let base_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("url")))
                .and_then(Value::as_str)
                .unwrap_or("https://api.animes.garden")
                .trim()
                .to_owned();
            StreamingSourceKind::AnimesGarden { base_url }
        }
        "acg.rip" | "acgrip" | "acg-rip" => {
            let base_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("url")))
                .and_then(Value::as_str)
                .unwrap_or("https://acg.rip")
                .trim()
                .to_owned();
            StreamingSourceKind::AcgRip { base_url }
        }
        "nyaa" | "nyaa.si" => {
            let base_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("url")))
                .and_then(Value::as_str)
                .unwrap_or("https://nyaa.si")
                .trim()
                .to_owned();
            StreamingSourceKind::Nyaa { base_url }
        }
        "bangumi.moe" | "bangumi-moe" | "bangumimoe" => {
            let base_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("url")))
                .and_then(Value::as_str)
                .unwrap_or("https://bangumi.moe")
                .trim()
                .to_owned();
            StreamingSourceKind::BangumiMoe { base_url }
        }
        "kisssub" | "kisssub.org" => {
            let base_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("url")))
                .and_then(Value::as_str)
                .unwrap_or("https://www.kisssub.org")
                .trim()
                .to_owned();
            StreamingSourceKind::Kisssub { base_url }
        }
        "comicat" | "comicat.org" => {
            let base_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("url")))
                .and_then(Value::as_str)
                .unwrap_or("https://www.comicat.org")
                .trim()
                .to_owned();
            StreamingSourceKind::Kisssub { base_url }
        }
        "jellyfin" => {
            let server_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("serverUrl")))
                .and_then(Value::as_str)?
                .trim()
                .to_owned();
            let api_key = args_obj
                .and_then(|a| a.get("apiKey").or_else(|| a.get("token")))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            let user_id = args_obj
                .and_then(|a| a.get("userId"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            StreamingSourceKind::Jellyfin {
                server_url,
                api_key,
                user_id,
            }
        }
        "emby" => {
            let server_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("serverUrl")))
                .and_then(Value::as_str)?
                .trim()
                .to_owned();
            let api_key = args_obj
                .and_then(|a| a.get("apiKey").or_else(|| a.get("token")))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            let user_id = args_obj
                .and_then(|a| a.get("userId"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            StreamingSourceKind::Emby {
                server_url,
                api_key,
                user_id,
            }
        }
        "webdav" => {
            let base_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("url")))
                .and_then(Value::as_str)?
                .trim()
                .to_owned();
            let username = args_obj
                .and_then(|a| a.get("username"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            let password = args_obj
                .and_then(|a| a.get("password"))
                .and_then(Value::as_str)
                .map(|s| s.to_owned())
                .filter(|s| !s.is_empty());
            let root_path = args_obj
                .and_then(|a| a.get("rootPath"))
                .and_then(Value::as_str)
                .unwrap_or("/")
                .trim()
                .to_owned();
            StreamingSourceKind::WebDav {
                base_url,
                username,
                password,
                root_path,
            }
        }
        "alist" => {
            let server_url = args_obj
                .and_then(|a| a.get("baseUrl").or_else(|| a.get("serverUrl")))
                .and_then(Value::as_str)?
                .trim()
                .to_owned();
            let token = args_obj
                .and_then(|a| a.get("token"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            let root_path = args_obj
                .and_then(|a| a.get("rootPath"))
                .and_then(Value::as_str)
                .unwrap_or("/")
                .trim()
                .to_owned();
            StreamingSourceKind::Alist {
                server_url,
                token,
                root_path,
            }
        }
        _ => return None,
    };

    Some(StreamingSourceConfig {
        id,
        name,
        enabled,
        tier,
        tags,
        subscription_url: subscription_url.map(str::to_owned),
        kind,
    })
}

fn should_enable_subscription_source(id: &str, name: &str, tier: u8, tags: &[String]) -> bool {
    if tier > 2 {
        return false;
    }
    let has_blocked_tag = tags.iter().any(|t| {
        let lower = t.trim().to_ascii_lowercase();
        matches!(lower.as_str(), "hls-ads" | "r18" | "nsfw")
    });
    if has_blocked_tag {
        return false;
    }
    let id_lower = id.to_ascii_lowercase();
    let name_lower = name.to_ascii_lowercase();
    !id_lower.contains("hanime") && !name_lower.contains("hanime")
}

fn slugify_id(raw: &str, fallback_idx: usize) -> String {
    let s: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if s.is_empty() {
        format!("src-{fallback_idx}")
    } else {
        s
    }
}

fn parse_channel_tiers(arguments: &Value) -> HashMap<String, u8> {
    let mut map = HashMap::new();
    if let Some(obj) = arguments.get("channelTiers").and_then(Value::as_object) {
        for (k, v) in obj {
            if let Some(t) = v.as_u64() {
                map.insert(k.clone(), t.min(9) as u8);
            }
        }
    }
    map
}

pub(crate) fn extract_episode_number(label: &str) -> Option<f32> {
    if let Some(ep) = parse_anime_title(label).episode {
        return Some(ep);
    }

    // Fallback: extract first number inside strings like "第01集" / "EP12" / "09"
    if let Ok(re_num) = Regex::new(r"(\d+(?:\.\d+)?)")
        && let Some(caps) = re_num.captures(label)
        && let Some(m) = caps.get(1)
        && let Ok(num) = m.as_str().parse::<f32>()
    {
        return Some(num);
    }
    None
}

/// Runtime provider implementing Animeko `factoryId: "json-api"` (v2) with strict header
/// isolation (API keys stay on API requests; only `videoHeaders`/`referer` go to video hosts).
#[derive(Clone)]
pub struct AnimekoJsonApiProvider {
    id: String,
    name: String,
    tier: u8,
    tags: Vec<String>,
    arguments: Value,
    agent: ureq::Agent,
}

impl std::fmt::Debug for AnimekoJsonApiProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnimekoJsonApiProvider")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish()
    }
}

impl AnimekoJsonApiProvider {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        tier: u8,
        tags: Vec<String>,
        arguments: Value,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            tier,
            tags,
            arguments,
            agent: default_source_agent(),
        }
    }

    #[must_use]
    pub fn with_agent(mut self, agent: ureq::Agent) -> Self {
        self.agent = agent;
        self
    }
}

impl MediaSourceProvider for AnimekoJsonApiProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let cfg = self
            .arguments
            .get("searchConfig")
            .and_then(Value::as_object)
            .or_else(|| self.arguments.as_object())
            .ok_or_else(|| SourceError::Parse(format!("{}: json-api 缺少配置对象", self.name)))?;

        if let Some(search_obj) = cfg.get("search").and_then(Value::as_object)
            && search_obj
                .get("request")
                .and_then(Value::as_object)
                .is_some()
        {
            return self.search_nested_v1(cfg, query);
        }

        let search_url_tmpl = cfg
            .get("searchUrl")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if search_url_tmpl.is_empty() {
            return Err(SourceError::Parse(format!(
                "{}: missing searchUrl",
                self.name
            )));
        }

        let api_headers = parse_header_pairs(cfg.get("headers").or_else(|| cfg.get("apiHeaders")));
        let video_headers = parse_header_pairs(cfg.get("videoHeaders"));
        let ua = cfg
            .get("userAgent")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_SOURCE_USER_AGENT);
        let referer = cfg
            .get("referer")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let search_url = expand_url_template(
            search_url_tmpl,
            &query.keyword,
            query.episode,
            query.subject_id,
        );
        let method = cfg
            .get("searchMethod")
            .and_then(Value::as_str)
            .unwrap_or("GET")
            .to_ascii_uppercase();

        let search_body = if method == "POST" {
            let body_tmpl = cfg
                .get("searchBody")
                .and_then(Value::as_str)
                .unwrap_or("{}");
            let body =
                expand_url_template(body_tmpl, &query.keyword, query.episode, query.subject_id);
            http_post_text(
                &self.agent,
                &search_url,
                ua,
                "application/json",
                &body,
                &api_headers,
            )?
        } else {
            http_get_text(&self.agent, &search_url, ua, None, &api_headers)?
        };

        let search_json: Value = serde_json::from_str(&search_body)
            .map_err(|err| SourceError::Parse(format!("{}: JSON 解析失败: {err}", self.name)))?;

        let name_path = cfg
            .get("selectNames")
            .or_else(|| cfg.get("selectSubjectNames"))
            .and_then(Value::as_str)
            .unwrap_or("$[*].name");
        let id_path = cfg
            .get("selectIds")
            .or_else(|| cfg.get("selectSubjectIds"))
            .or_else(|| cfg.get("selectLinks"))
            .and_then(Value::as_str)
            .unwrap_or("$[*].id");

        let subj_names = eval_simple_json_path(&search_json, name_path);
        let subj_ids = eval_simple_json_path(&search_json, id_path);
        let Some((subj_name, subj_id)) = subj_names.into_iter().zip(subj_ids).next() else {
            return Ok(Vec::new());
        };

        let ep_url_tmpl = cfg
            .get("episodesUrl")
            .or_else(|| cfg.get("detailUrl"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if ep_url_tmpl.is_empty() {
            // Direct single-stage JSON API returning playable URLs directly from search
            let video_path = cfg
                .get("selectVideoUrls")
                .or_else(|| cfg.get("selectVideoUrl"))
                .and_then(Value::as_str)
                .unwrap_or("$[*].url");
            let urls = eval_simple_json_path(&search_json, video_path);
            let mut items = Vec::new();
            for (idx, u) in urls.into_iter().enumerate() {
                let protocol = if u.to_ascii_lowercase().contains(".m3u8") {
                    SourceProtocol::Hls
                } else {
                    SourceProtocol::Http
                };
                items.push(MediaSourceItem {
                    id: format!("{}:{}", self.id, idx),
                    provider: self.name.clone(),
                    title: format!("[{}] {}", self.name, subj_name),
                    protocol,
                    uri: u,
                    info_hash: None,
                    fansub_group: Some(self.name.clone()),
                    episode: query.episode,
                    resolution: None,
                    video_codec: Some("AVC".into()),
                    subtitle_tags: Vec::new(),
                    file_size_bytes: None,
                    seeders: None,
                    leechers: None,
                    published_at: None,
                    quality_score: 0,
                    score_reasons: Vec::new(),
                    referer: referer.clone(),
                    user_agent: Some(ua.to_owned()),
                    http_headers: video_headers.clone(),
                    tier: Some(self.tier),
                    tags: self.tags.clone(),
                });
            }
            return Ok(items);
        }

        let ep_url = ep_url_tmpl
            .replace("{id}", &subj_id)
            .replace("{subjectId}", &subj_id);
        let ep_body = http_get_text(&self.agent, &ep_url, ua, None, &api_headers)?;
        let ep_json: Value = serde_json::from_str(&ep_body).map_err(|err| {
            SourceError::Parse(format!("{}: 剧集 JSON 解析失败: {err}", self.name))
        })?;

        let ep_names = eval_simple_json_path(
            &ep_json,
            cfg.get("selectEpisodeNames")
                .and_then(Value::as_str)
                .unwrap_or("$[*].name"),
        );
        let ep_urls = eval_simple_json_path(
            &ep_json,
            cfg.get("selectVideoUrl")
                .or_else(|| cfg.get("selectEpisodeUrls"))
                .and_then(Value::as_str)
                .unwrap_or("$[*].url"),
        );

        let mut items = Vec::new();
        for (idx, (ep_name, stream_url)) in ep_names.into_iter().zip(ep_urls).enumerate() {
            let ep_num = extract_episode_number(&ep_name);
            if query
                .episode
                .is_some_and(|t| ep_num.is_some_and(|n| (n - t).abs() >= 0.05))
            {
                continue;
            }
            let protocol = if stream_url.to_ascii_lowercase().contains(".m3u8") {
                SourceProtocol::Hls
            } else {
                SourceProtocol::Http
            };
            items.push(MediaSourceItem {
                id: format!("{}:{idx}", self.id),
                provider: self.name.clone(),
                title: format!("[{}] {} - {}", self.name, subj_name, ep_name),
                protocol,
                uri: stream_url,
                info_hash: None,
                fansub_group: Some(self.name.clone()),
                episode: ep_num,
                resolution: None,
                video_codec: Some("AVC".into()),
                subtitle_tags: Vec::new(),
                file_size_bytes: None,
                seeders: None,
                leechers: None,
                published_at: None,
                quality_score: 0,
                score_reasons: Vec::new(),
                referer: referer.clone(),
                user_agent: Some(ua.to_owned()),
                http_headers: video_headers.clone(),
                tier: Some(self.tier),
                tags: self.tags.clone(),
            });
        }
        Ok(items)
    }
}

impl AnimekoJsonApiProvider {
    fn search_nested_v1(
        &self,
        cfg: &serde_json::Map<String, Value>,
        query: &SourceQuery,
    ) -> Result<Vec<MediaSourceItem>, SourceError> {
        let auto_match = cfg.get("autoMatch").and_then(Value::as_object);
        if auto_match
            .and_then(|am| am.get("enabled"))
            .and_then(Value::as_bool)
            == Some(false)
        {
            return Ok(Vec::new());
        }

        let search_obj = cfg
            .get("search")
            .and_then(Value::as_object)
            .ok_or_else(|| SourceError::Parse(format!("{}: missing search object", self.name)))?;
        let search_req = search_obj
            .get("request")
            .and_then(Value::as_object)
            .ok_or_else(|| SourceError::Parse(format!("{}: missing search.request", self.name)))?;

        let base_headers = parse_header_pairs(cfg.get("headers").or_else(|| cfg.get("apiHeaders")));
        let video_headers = parse_header_pairs(cfg.get("videoHeaders"));
        let ua = cfg
            .get("userAgent")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SOURCE_USER_AGENT);
        let default_res = cfg
            .get("defaultResolution")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let default_sub = cfg
            .get("defaultSubtitleLanguage")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let channel_tiers = parse_channel_tiers(&self.arguments);
        let request_interval_ms = cfg
            .get("requestInterval")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(3000);

        let cleaned_kw = clean_search_keyword(&query.keyword, true, false);
        if cleaned_kw.is_empty() {
            return Ok(Vec::new());
        }
        let page_size = search_obj
            .get("pageSize")
            .and_then(Value::as_u64)
            .unwrap_or(20);

        let search_json = self.execute_json_api_request(
            search_req,
            &base_headers,
            ua,
            &cleaned_kw,
            1,
            page_size,
            "",
            query.subject_id,
            query.episode,
        )?;
        if request_interval_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(request_interval_ms));
        }

        let select_items = search_obj
            .get("selectItems")
            .and_then(Value::as_str)
            .unwrap_or("$[*]");
        let select_name = search_obj
            .get("selectName")
            .or_else(|| search_obj.get("selectNames"))
            .and_then(Value::as_str)
            .unwrap_or("$.title");
        let select_id = search_obj
            .get("selectId")
            .or_else(|| search_obj.get("selectIds"))
            .and_then(Value::as_str)
            .unwrap_or("$.id");

        let mut subjects: Vec<(String, String)> = Vec::new();
        for item_val in eval_json_path_values(&search_json, select_items) {
            let Some(name) = eval_simple_json_path(item_val, select_name)
                .into_iter()
                .next()
            else {
                continue;
            };
            let Some(id) = eval_simple_json_path(item_val, select_id)
                .into_iter()
                .next()
            else {
                continue;
            };
            subjects.push((name, id));
        }
        if subjects.is_empty() {
            return Ok(Vec::new());
        }

        let matched: Vec<_> = subjects
            .iter()
            .filter(|(t, _)| title_loosely_matches(t, &query.keyword))
            .cloned()
            .collect();
        let mut chosen = if matched.is_empty() {
            subjects
        } else {
            matched
        };
        chosen.sort_by_key(|(title, _)| title.chars().count());
        let (subj_name, subj_id) = chosen.into_iter().next().unwrap();

        let Some(subject_obj) = cfg.get("subject").and_then(Value::as_object) else {
            return Ok(Vec::new());
        };
        let Some(subject_req) = subject_obj.get("request").and_then(Value::as_object) else {
            return Ok(Vec::new());
        };
        let subject_json = self.execute_json_api_request(
            subject_req,
            &base_headers,
            ua,
            &cleaned_kw,
            1,
            page_size,
            &subj_id,
            Some(subj_id.parse::<u64>().unwrap_or(0)),
            query.episode,
        )?;

        let channel_scopes: Vec<(Option<String>, &Value)> =
            if subject_obj.get("channelFormatId").and_then(Value::as_str) == Some("grouped")
                && let Some(grouped) = subject_obj
                    .get("channelFormatGrouped")
                    .and_then(Value::as_object)
            {
                let sel_ch = grouped
                    .get("selectChannels")
                    .and_then(Value::as_str)
                    .unwrap_or("$.sources[*]");
                let sel_ch_name = grouped
                    .get("selectChannelName")
                    .and_then(Value::as_str)
                    .unwrap_or("$.name");
                let chs = eval_json_path_values(&subject_json, sel_ch);
                if chs.is_empty() {
                    vec![(None, &subject_json)]
                } else {
                    chs.into_iter()
                        .map(|ch_val| {
                            let ch_name = eval_simple_json_path(ch_val, sel_ch_name)
                                .into_iter()
                                .next();
                            (ch_name, ch_val)
                        })
                        .collect()
                }
            } else {
                vec![(None, &subject_json)]
            };

        let Some(ep_cfg) = subject_obj.get("episodes").and_then(Value::as_object) else {
            return Ok(Vec::new());
        };
        let sel_eps = ep_cfg
            .get("selectEpisodes")
            .and_then(Value::as_str)
            .unwrap_or("$.episodes[*]");
        let sel_ep_name = ep_cfg
            .get("selectName")
            .and_then(Value::as_str)
            .unwrap_or("$.title");
        let sel_ep_id = ep_cfg
            .get("selectId")
            .and_then(Value::as_str)
            .unwrap_or("$.id");
        let sel_ep_sort = ep_cfg
            .get("selectSort")
            .and_then(Value::as_str)
            .unwrap_or("$.episode_number");
        let sel_ep_type = ep_cfg
            .get("selectType")
            .and_then(Value::as_str)
            .unwrap_or("");
        let type_mapping = parse_type_mapping(
            ep_cfg
                .get("typeMapping")
                .and_then(Value::as_str)
                .unwrap_or(""),
        );

        struct NestedEpisodeTarget {
            channel: Option<String>,
            ep_name: String,
            ep_id: String,
            ep_num: Option<f32>,
            is_main_story: bool,
        }

        let mut ep_targets = Vec::new();
        for (ch_name, scope_val) in channel_scopes {
            for ep_val in eval_json_path_values(scope_val, sel_eps) {
                let Some(ep_id) = eval_simple_json_path(ep_val, sel_ep_id).into_iter().next()
                else {
                    continue;
                };
                let ep_name = eval_simple_json_path(ep_val, sel_ep_name)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| format!("EP {ep_id}"));
                let ep_num = eval_simple_json_path(ep_val, sel_ep_sort)
                    .into_iter()
                    .next()
                    .and_then(|s| s.parse::<f32>().ok())
                    .or_else(|| extract_episode_number(&ep_name));

                if query
                    .episode
                    .is_some_and(|t| ep_num.is_some_and(|n| (n - t).abs() >= 0.05))
                {
                    continue;
                }
                if query.episode.is_some() && ep_num.is_none() {
                    continue;
                }

                let is_main_story = if sel_ep_type.is_empty() {
                    true
                } else {
                    eval_simple_json_path(ep_val, sel_ep_type)
                        .into_iter()
                        .next()
                        .is_none_or(|raw_kind| {
                            let mapped = type_mapping
                                .get(&raw_kind.to_ascii_lowercase())
                                .map(String::as_str)
                                .unwrap_or(raw_kind.as_str());
                            mapped.eq_ignore_ascii_case("mainstory")
                                || mapped.eq_ignore_ascii_case("main")
                        })
                };

                ep_targets.push(NestedEpisodeTarget {
                    channel: ch_name.clone(),
                    ep_name,
                    ep_id,
                    ep_num,
                    is_main_story,
                });
            }
        }
        ep_targets.sort_by_key(|t| !t.is_main_story);

        let Some(play_obj) = cfg.get("play").and_then(Value::as_object) else {
            return Ok(Vec::new());
        };
        let Some(play_req) = play_obj.get("request").and_then(Value::as_object) else {
            return Ok(Vec::new());
        };
        let play_referer = play_obj
            .get("referer")
            .and_then(Value::as_str)
            .or_else(|| cfg.get("referer").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let sel_candidates = play_obj
            .get("selectCandidates")
            .and_then(Value::as_str)
            .unwrap_or("$.candidates[*]");
        let sel_cand_channel = play_obj
            .get("selectCandidateChannel")
            .and_then(Value::as_str)
            .unwrap_or("$.source_name");
        let sel_video_url = play_obj
            .get("selectVideoUrl")
            .and_then(Value::as_str)
            .unwrap_or("$.url");

        let mut items = Vec::new();
        let subj_id_num = subj_id.parse::<u64>().ok();
        for target in ep_targets.into_iter().take(MAX_EPISODE_PLAY_FETCHES) {
            if request_interval_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(request_interval_ms));
            }
            let Ok(play_json) = self.execute_json_api_request(
                play_req,
                &base_headers,
                ua,
                &cleaned_kw,
                1,
                page_size,
                &target.ep_id,
                subj_id_num,
                target.ep_num,
            ) else {
                continue;
            };

            let candidates = eval_json_path_values(&play_json, sel_candidates);
            let mut resolved_streams: Vec<(Option<String>, String, Option<u64>)> = Vec::new();
            for cand in candidates {
                let Some(url) = eval_simple_json_path(cand, sel_video_url)
                    .into_iter()
                    .next()
                else {
                    continue;
                };
                let ch = eval_simple_json_path(cand, sel_cand_channel)
                    .into_iter()
                    .next()
                    .or_else(|| target.channel.clone());
                let size_bytes = cand.get("expected_bytes").and_then(Value::as_u64);
                resolved_streams.push((ch, url, size_bytes));
            }

            if resolved_streams.is_empty()
                && let Some(top_url) = eval_simple_json_path(&play_json, sel_video_url)
                    .into_iter()
                    .next()
            {
                resolved_streams.push((target.channel.clone(), top_url, None));
            }

            for (cand_idx, (ch_name, stream_url, size_bytes)) in
                resolved_streams.into_iter().enumerate()
            {
                let effective_tier = ch_name
                    .as_deref()
                    .and_then(|ch| channel_tiers.get(ch).copied())
                    .unwrap_or(self.tier);
                let protocol = if stream_url.to_ascii_lowercase().contains(".m3u8") {
                    SourceProtocol::Hls
                } else {
                    SourceProtocol::Http
                };
                let ep_label = target
                    .ep_num
                    .map(|n| {
                        if (n.fract()).abs() < 0.01 {
                            format!("{:02}", n as u32)
                        } else {
                            format!("{n}")
                        }
                    })
                    .unwrap_or_else(|| target.ep_name.clone());
                let title = if let Some(ch) = &ch_name {
                    format!(
                        "[{}] {} - {} {} [{}]",
                        self.name, subj_name, ep_label, target.ep_name, ch
                    )
                } else {
                    format!(
                        "[{}] {} - {} {}",
                        self.name, subj_name, ep_label, target.ep_name
                    )
                };
                let parsed = parse_anime_title(&title);
                let mut subtitle_tags = parsed.subtitle_tags;
                if subtitle_tags.is_empty()
                    && let Some(sub) = &default_sub
                {
                    subtitle_tags.push(sub.clone());
                }

                items.push(MediaSourceItem {
                    id: format!("{}:{}:{cand_idx}", self.id, target.ep_id),
                    provider: self.name.clone(),
                    title,
                    protocol,
                    uri: stream_url,
                    info_hash: None,
                    fansub_group: ch_name.or_else(|| Some(self.name.clone())),
                    episode: target.ep_num.or(parsed.episode),
                    resolution: parsed.resolution.or_else(|| default_res.clone()),
                    video_codec: parsed.video_codec.or_else(|| Some("AVC".to_owned())),
                    subtitle_tags,
                    file_size_bytes: size_bytes,
                    seeders: None,
                    leechers: None,
                    published_at: None,
                    quality_score: 0,
                    score_reasons: Vec::new(),
                    referer: play_referer.clone(),
                    user_agent: Some(ua.to_owned()),
                    http_headers: video_headers.clone(),
                    tier: Some(effective_tier),
                    tags: self.tags.clone(),
                });
            }
        }

        Ok(items)
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_json_api_request(
        &self,
        req_obj: &serde_json::Map<String, Value>,
        base_headers: &[(String, String)],
        ua: &str,
        keyword: &str,
        page: u64,
        page_size: u64,
        id: &str,
        subject_id: Option<u64>,
        episode: Option<f32>,
    ) -> Result<Value, SourceError> {
        let url_tmpl = req_obj
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if url_tmpl.is_empty() {
            return Err(SourceError::Parse(format!(
                "{}: request.url 不能为空",
                self.name
            )));
        }

        let mut headers = base_headers.to_vec();
        headers.extend(parse_header_pairs(req_obj.get("headers")));

        let url = expand_url_template(url_tmpl, keyword, episode, subject_id)
            .replace("{id}", id)
            .replace("{page}", &page.to_string())
            .replace("{pageSize}", &page_size.to_string());
        let method = req_obj
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("GET")
            .trim()
            .to_ascii_uppercase();

        let body_text = if method == "POST" {
            let body_tmpl = req_obj.get("body").and_then(Value::as_str).unwrap_or("{}");
            let payload = expand_json_body_template(
                body_tmpl, keyword, page, page_size, id, subject_id, episode,
            );
            http_post_text(
                &self.agent,
                &url,
                ua,
                "application/json",
                &payload,
                &headers,
            )?
        } else {
            http_get_text(&self.agent, &url, ua, None, &headers)?
        };

        serde_json::from_str(&body_text)
            .map_err(|err| SourceError::Parse(format!("{}: JSON 解析失败: {err}", self.name)))
    }
}

fn expand_json_body_template(
    template: &str,
    keyword: &str,
    page: u64,
    page_size: u64,
    id: &str,
    subject_id: Option<u64>,
    episode: Option<f32>,
) -> String {
    let escaped_kw = keyword
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    let ep_str = episode.map_or_else(String::new, |ep| {
        if ep.fract().abs() < f32::EPSILON {
            format!("{}", ep as u32)
        } else {
            format!("{ep}")
        }
    });
    let sid_str = subject_id.map_or_else(String::new, |v| v.to_string());
    template
        .replace("{keyword}", &escaped_kw)
        .replace("@keyword", &escaped_kw)
        .replace("{searchKey}", &escaped_kw)
        .replace("{page}", &page.to_string())
        .replace("{pageSize}", &page_size.to_string())
        .replace("{id}", id)
        .replace("{subjectId}", &sid_str)
        .replace("{subject_id}", &sid_str)
        .replace("{episode}", &ep_str)
        .replace("{episodeSort}", &ep_str)
}

fn parse_type_mapping(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_owned();
            if !key.is_empty() && !val.is_empty() {
                map.insert(key, val);
            }
        }
    }
    map
}

fn parse_header_pairs(val: Option<&Value>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    match val {
        Some(Value::Object(obj)) => {
            for (k, v) in obj {
                if let Some(vs) = v.as_str() {
                    let key = k.trim();
                    if !key.is_empty() {
                        out.push((key.to_owned(), vs.trim().to_owned()));
                    }
                }
            }
        }
        Some(Value::String(raw)) => {
            for line in raw.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some((k, v)) = trimmed.split_once(':') {
                    let key = k.trim();
                    if !key.is_empty() {
                        out.push((key.to_owned(), v.trim().to_owned()));
                    }
                }
            }
        }
        _ => {}
    }
    out
}

enum JsonPathStep {
    Field(String),
    MultiField(Vec<String>),
    Wildcard,
    Index(usize),
}

fn parse_json_path_steps(path: &str) -> Vec<JsonPathStep> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let rest = trimmed.strip_prefix('$').unwrap_or(trimmed);
    let chars: Vec<char> = rest.chars().collect();
    let mut steps = Vec::new();
    let mut i = 0usize;

    while i < chars.len() {
        if chars[i] == '.' {
            i += 1;
            continue;
        }
        if chars[i] == '[' {
            i += 1;
            let start = i;
            while i < chars.len() && chars[i] != ']' {
                i += 1;
            }
            let inner: String = chars[start..i].iter().collect();
            if i < chars.len() && chars[i] == ']' {
                i += 1;
            }
            let inner_trimmed = inner.trim();
            if inner_trimmed == "*" {
                steps.push(JsonPathStep::Wildcard);
            } else if let Ok(idx) = inner_trimmed.parse::<usize>() {
                steps.push(JsonPathStep::Index(idx));
            } else if !inner_trimmed.is_empty() {
                let keys: Vec<String> = inner_trimmed
                    .split(',')
                    .map(|part| {
                        part.trim()
                            .trim_matches(|c| c == '\'' || c == '"')
                            .trim()
                            .to_owned()
                    })
                    .filter(|s| !s.is_empty())
                    .collect();
                if keys.len() == 1 {
                    steps.push(JsonPathStep::Field(keys.into_iter().next().unwrap()));
                } else if keys.len() > 1 {
                    steps.push(JsonPathStep::MultiField(keys));
                }
            }
        } else {
            let start = i;
            while i < chars.len() && chars[i] != '.' && chars[i] != '[' {
                i += 1;
            }
            let seg: String = chars[start..i].iter().collect();
            let seg_trimmed = seg.trim();
            if seg_trimmed == "*" {
                steps.push(JsonPathStep::Wildcard);
            } else if !seg_trimmed.is_empty() {
                steps.push(JsonPathStep::Field(seg_trimmed.to_owned()));
            }
        }
    }

    steps
}

fn eval_json_path_values<'a>(root: &'a Value, path: &str) -> Vec<&'a Value> {
    let steps = parse_json_path_steps(path);
    if steps.is_empty() {
        return Vec::new();
    }
    let mut current: Vec<&'a Value> = vec![root];

    for step in steps {
        let mut next = Vec::new();
        match step {
            JsonPathStep::Field(key) => {
                for val in current {
                    if let Some(target) = val.get(&key)
                        && !target.is_null()
                    {
                        next.push(target);
                    }
                }
            }
            JsonPathStep::MultiField(keys) => {
                for val in current {
                    for key in &keys {
                        if let Some(target) = val.get(key)
                            && !target.is_null()
                        {
                            next.push(target);
                            break;
                        }
                    }
                }
            }
            JsonPathStep::Wildcard => {
                for val in current {
                    if let Some(arr) = val.as_array() {
                        next.extend(arr.iter());
                    } else if let Some(map) = val.as_object() {
                        next.extend(map.values());
                    }
                }
            }
            JsonPathStep::Index(idx) => {
                for val in current {
                    if let Some(target) = val.as_array().and_then(|arr| arr.get(idx))
                        && !target.is_null()
                    {
                        next.push(target);
                    }
                }
            }
        }
        current = next;
    }

    current
}

fn json_value_to_string(val: &Value) -> Option<String> {
    let s = match val {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    (!s.is_empty()).then_some(s)
}

/// Evaluates lightweight JSONPath expressions like `$.data.list[*].title`, `$[*].url`,
/// `$.list[*]['id']`, `$[*]['url', 'link']`, or `data.items.url`.
pub(crate) fn eval_simple_json_path(root: &Value, path: &str) -> Vec<String> {
    eval_json_path_values(root, path)
        .into_iter()
        .filter_map(json_value_to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::eval_simple_json_path;

    #[test]
    fn json_path_supports_brackets_multi_key_and_preserves_duplicates() {
        let json = serde_json::json!({
            "list": [
                { "id": 101, "name": "Item A", "url": "https://a.invalid/1" },
                { "id": 102, "name": "Item A", "link": "https://b.invalid/2" }
            ]
        });

        assert_eq!(
            eval_simple_json_path(&json, "$.list[*]['id']"),
            vec!["101", "102"]
        );
        // Preserves duplicates ("Item A", "Item A") for positional zip alignment
        assert_eq!(
            eval_simple_json_path(&json, "$.list[*]['name']"),
            vec!["Item A", "Item A"]
        );
        assert_eq!(
            eval_simple_json_path(&json, "$.list[*]['url', 'link']"),
            vec!["https://a.invalid/1", "https://b.invalid/2"]
        );
    }
}
