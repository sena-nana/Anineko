//! Animeko-protocol (`open-ani/animeko`) media source subscription importer and runtime
//! providers (`web-selector` v2, `json-api` v2, `rss`, plus Kazumi JSON detection).

use std::collections::{HashMap, HashSet};

use anineko_core::{
    MediaSourceItem, SourceProtocol, StreamingSourceConfig, StreamingSourceKind, parse_anime_title,
};
use regex::Regex;
use serde_json::Value;

use crate::html_dom::{HtmlDoc, extract_playable_urls_from_html};
use crate::http::{
    clean_search_keyword, default_source_agent, default_source_agent_with_proxy,
    expand_url_template, http_get_text, http_post_text, resolve_relative_url,
    title_loosely_matches,
};
use crate::{DEFAULT_SOURCE_USER_AGENT, MediaSourceProvider, SourceError, SourceQuery};

const MAX_EPISODE_PLAY_FETCHES: usize = 4;

/// Fetches and parses an Animeko subscription URL (`schemaVersion: 2`, `mediaSources: [...]`)
/// or Kazumi rule JSON into [`StreamingSourceConfig`] items.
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

/// Parses Animeko `mediaSources` subscription JSON, a single Animeko source entry,
/// or a Kazumi rule JSON (single object or array) into [`StreamingSourceConfig`] entries.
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
            "未识别到受支持的数据源条目（支持 Animeko web-selector/json-api/rss/jellyfin/emby/mikan/dmhy 与 Kazumi 规则）".into(),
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

    // 1. Detect Kazumi rule JSON (`searchURL` + `searchList` / `chapterRoads`)
    if obj.contains_key("searchURL")
        && (obj.contains_key("searchList") || obj.contains_key("chapterRoads"))
    {
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Kazumi 规则")
            .to_owned();
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("kazumi-{}", slugify_id(&name, idx)));
        return Some(StreamingSourceConfig {
            id,
            name,
            enabled: true,
            tier: 1,
            tags: Vec::new(),
            subscription_url: subscription_url.map(str::to_owned),
            kind: StreamingSourceKind::KazumiRule {
                rule: entry.clone(),
            },
        });
    }

    // 2. Animeko `MediaSourceConfig` entry (`factoryId`, `arguments`, `tags`, `id`)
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

    let enabled = obj
        .get("enabled")
        .or_else(|| obj.get("isEnabled"))
        .and_then(Value::as_bool)
        .unwrap_or(true);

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

    let kind = match factory_id.to_ascii_lowercase().as_str() {
        "web-selector" | "selector" => StreamingSourceKind::AnimekoWebSelector { arguments },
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

/// Runtime provider implementing Animeko `factoryId: "web-selector"` (v2).
#[derive(Clone)]
pub struct AnimekoWebSelectorProvider {
    id: String,
    name: String,
    tier: u8,
    tags: Vec<String>,
    arguments: Value,
    agent: ureq::Agent,
}

impl std::fmt::Debug for AnimekoWebSelectorProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnimekoWebSelectorProvider")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("tier", &self.tier)
            .finish()
    }
}

impl AnimekoWebSelectorProvider {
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

impl MediaSourceProvider for AnimekoWebSelectorProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let Some(search_cfg) = self
            .arguments
            .get("searchConfig")
            .and_then(Value::as_object)
        else {
            return Err(SourceError::Parse(format!(
                "{}: missing searchConfig",
                self.name
            )));
        };

        // Respect Animeko v6.2 browse-only flag (`searchConfig.autoMatch.enabled == false`).
        let auto_match = search_cfg.get("autoMatch").and_then(Value::as_object);
        if auto_match
            .and_then(|am| am.get("enabled"))
            .and_then(Value::as_bool)
            == Some(false)
        {
            return Ok(Vec::new());
        }

        let search_url_tmpl = search_cfg
            .get("searchUrl")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if search_url_tmpl.is_empty() {
            return Err(SourceError::Parse(format!(
                "{}: missing searchConfig.searchUrl",
                self.name
            )));
        }

        let remove_special = auto_match
            .and_then(|am| am.get("searchRemoveSpecial"))
            .or_else(|| search_cfg.get("searchRemoveSpecial"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let only_first_word = auto_match
            .and_then(|am| am.get("searchUseOnlyFirstWord"))
            .or_else(|| search_cfg.get("searchUseOnlyFirstWord"))
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let cleaned_kw = clean_search_keyword(&query.keyword, remove_special, only_first_word);
        if cleaned_kw.is_empty() {
            return Ok(Vec::new());
        }

        let search_url = expand_url_template(
            search_url_tmpl,
            &cleaned_kw,
            query.episode,
            query.subject_id,
        );
        let base_override = search_cfg
            .get("rawBaseUrl")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let base_for_resolve = base_override.unwrap_or(&search_url);

        let match_video = search_cfg.get("matchVideo").and_then(Value::as_object);
        let add_headers_to_video = match_video
            .and_then(|mv| mv.get("addHeadersToVideo"))
            .and_then(Value::as_object);

        let ua = search_cfg
            .get("userAgent")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                add_headers_to_video
                    .and_then(|h| h.get("userAgent"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or(DEFAULT_SOURCE_USER_AGENT);

        let mut extra_headers = Vec::new();
        if let Some(cookies) = match_video
            .and_then(|mv| mv.get("cookies"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            extra_headers.push(("Cookie".to_owned(), cookies.to_owned()));
        }

        let custom_video_referer = add_headers_to_video
            .and_then(|h| h.get("referer"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let search_body = http_get_text(&self.agent, &search_url, ua, None, &extra_headers)?;
        let mut subject_links =
            extract_web_selector_subjects(search_cfg, auto_match, &search_body, base_for_resolve);

        if subject_links.is_empty() {
            return Ok(Vec::new());
        }

        let filter_by_name = search_cfg
            .get("filterBySubjectName")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if filter_by_name {
            let matched: Vec<_> = subject_links
                .iter()
                .filter(|(title, _)| title_loosely_matches(title, &query.keyword))
                .cloned()
                .collect();
            if !matched.is_empty() {
                subject_links = matched;
            }
        }

        let prefer_shorter = auto_match
            .and_then(|am| am.get("preferShorterName"))
            .or_else(|| {
                search_cfg
                    .get("selectorSubjectFormatA")
                    .and_then(|s| s.get("preferShorterName"))
            })
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if prefer_shorter {
            subject_links.sort_by_key(|(title, _)| title.chars().count());
        }

        let (subject_title, subject_url) = subject_links.into_iter().next().unwrap();
        let detail_html = http_get_text(
            &self.agent,
            &subject_url,
            ua,
            Some(&search_url),
            &extra_headers,
        )?;
        let detail_doc = HtmlDoc::parse(&detail_html);

        let channel_tiers = parse_channel_tiers(&self.arguments);
        let default_res = search_cfg
            .get("defaultResolution")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let default_sub = search_cfg
            .get("defaultSubtitleLanguage")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let candidates =
            extract_web_selector_episodes(search_cfg, &detail_doc, &subject_url, query.episode);

        let mut items = Vec::new();
        for (idx, ep_cand) in candidates
            .into_iter()
            .take(MAX_EPISODE_PLAY_FETCHES)
            .enumerate()
        {
            let ep_html = match http_get_text(
                &self.agent,
                &ep_cand.url,
                ua,
                Some(&subject_url),
                &extra_headers,
            ) {
                Ok(h) => h,
                Err(_) => continue,
            };
            let stream_urls = extract_playable_urls_from_html(&ep_html, &ep_cand.url);
            let Some(stream_url) = stream_urls.into_iter().next() else {
                continue;
            };

            let effective_tier = ep_cand
                .channel
                .as_deref()
                .and_then(|ch| channel_tiers.get(ch).copied())
                .unwrap_or(self.tier);

            let protocol = if stream_url.to_ascii_lowercase().contains(".m3u8") {
                SourceProtocol::Hls
            } else {
                SourceProtocol::Http
            };
            let title = if let Some(ch) = &ep_cand.channel {
                format!(
                    "[{}] {} - {} [{}]",
                    self.name, subject_title, ep_cand.ep_label, ch
                )
            } else {
                format!("[{}] {} - {}", self.name, subject_title, ep_cand.ep_label)
            };
            let parsed = parse_anime_title(&title);
            let mut subtitle_tags = parsed.subtitle_tags;
            if subtitle_tags.is_empty()
                && let Some(sub) = &default_sub
            {
                subtitle_tags.push(sub.clone());
            }

            items.push(MediaSourceItem {
                id: format!("{}:{}", self.id, idx),
                provider: self.name.clone(),
                title,
                protocol,
                uri: stream_url,
                info_hash: None,
                fansub_group: ep_cand.channel.or_else(|| Some(self.name.clone())),
                episode: ep_cand.episode.or(parsed.episode),
                resolution: parsed.resolution.or_else(|| default_res.clone()),
                video_codec: parsed.video_codec.or_else(|| Some("AVC".to_owned())),
                subtitle_tags,
                file_size_bytes: None,
                seeders: None,
                leechers: None,
                published_at: None,
                quality_score: 0,
                score_reasons: Vec::new(),
                referer: Some(custom_video_referer.clone().unwrap_or(ep_cand.url)),
                user_agent: Some(ua.to_owned()),
                http_headers: Vec::new(),
                tier: Some(effective_tier),
                tags: self.tags.clone(),
            });
        }

        Ok(items)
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

fn extract_web_selector_subjects(
    search_cfg: &serde_json::Map<String, Value>,
    _auto_match: Option<&serde_json::Map<String, Value>>,
    body: &str,
    base_url: &str,
) -> Vec<(String, String)> {
    let format_id = search_cfg
        .get("subjectFormatId")
        .and_then(Value::as_str)
        .unwrap_or("a");

    if format_id == "json-path-indexed"
        && let Some(jp) = search_cfg
            .get("selectorSubjectFormatJsonPathIndexed")
            .and_then(Value::as_object)
        && let Ok(json_val) = serde_json::from_str::<Value>(body)
    {
        let names = eval_simple_json_path(
            &json_val,
            jp.get("selectNames").and_then(Value::as_str).unwrap_or(""),
        );
        let links = eval_simple_json_path(
            &json_val,
            jp.get("selectLinks").and_then(Value::as_str).unwrap_or(""),
        );
        return names
            .into_iter()
            .zip(links)
            .filter_map(|(n, l)| {
                let resolved = resolve_relative_url(base_url, &l)?;
                Some((n, resolved))
            })
            .collect();
    }

    let doc = HtmlDoc::parse(body);

    if format_id == "indexed"
        && let Some(idx_cfg) = search_cfg
            .get("selectorSubjectFormatIndexed")
            .and_then(Value::as_object)
    {
        let sel_names = idx_cfg
            .get("selectNames")
            .and_then(Value::as_str)
            .unwrap_or("");
        let sel_links = idx_cfg
            .get("selectLinks")
            .and_then(Value::as_str)
            .unwrap_or("");
        let names = doc.select(sel_names);
        let links = doc.select(sel_links);
        return names
            .into_iter()
            .zip(links)
            .filter_map(|(n, l)| {
                let title = n.text();
                let href = l.attr("href")?;
                let resolved = resolve_relative_url(base_url, href)?;
                (!title.is_empty()).then_some((title, resolved))
            })
            .collect();
    }

    let sel_a = search_cfg
        .get("selectorSubjectFormatA")
        .and_then(Value::as_object)
        .and_then(|o| o.get("selectLists"))
        .and_then(Value::as_str)
        .unwrap_or("a");

    doc.select(sel_a)
        .into_iter()
        .filter_map(|el| {
            let href = el.attr("href")?;
            let resolved = resolve_relative_url(base_url, href)?;
            let title = el
                .attr("title")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| el.text());
            (!title.is_empty()).then_some((title, resolved))
        })
        .collect()
}

struct WebEpisodeCandidate {
    channel: Option<String>,
    ep_label: String,
    episode: Option<f32>,
    url: String,
}

fn extract_web_selector_episodes(
    search_cfg: &serde_json::Map<String, Value>,
    doc: &HtmlDoc,
    subject_url: &str,
    target_episode: Option<f32>,
) -> Vec<WebEpisodeCandidate> {
    let channel_fmt = search_cfg
        .get("channelFormatId")
        .and_then(Value::as_str)
        .unwrap_or("index-grouped");

    let mut out = Vec::new();

    if channel_fmt == "no-channel"
        && let Some(nc) = search_cfg
            .get("selectorChannelFormatNoChannel")
            .and_then(Value::as_object)
    {
        let sel_eps = nc
            .get("selectEpisodes")
            .and_then(Value::as_str)
            .unwrap_or("a");
        let sel_links = nc
            .get("selectEpisodeLinks")
            .and_then(Value::as_str)
            .unwrap_or("");
        let ep_regex =
            compile_named_regex(nc.get("matchEpisodeSortFromName").and_then(Value::as_str));
        let ep_els = doc.select(sel_eps);
        let link_els = if sel_links.trim().is_empty() {
            Vec::new()
        } else {
            doc.select(sel_links)
        };
        for (i, ep_el) in ep_els.into_iter().enumerate() {
            let label = ep_el.text();
            let href = link_els
                .get(i)
                .and_then(|l| l.attr("href"))
                .or_else(|| ep_el.attr("href"));
            let Some(url) = href.and_then(|h| resolve_relative_url(subject_url, h)) else {
                continue;
            };
            let ep_num = extract_episode_number(&label, ep_regex.as_ref());
            if target_episode.is_some_and(|t| ep_num.is_some_and(|n| (n - t).abs() >= 0.05)) {
                continue;
            }
            if target_episode.is_some() && ep_num.is_none() {
                continue;
            }
            out.push(WebEpisodeCandidate {
                channel: None,
                ep_label: label,
                episode: ep_num,
                url,
            });
        }
        return out;
    }

    if let Some(flat) = search_cfg
        .get("selectorChannelFormatFlattened")
        .and_then(Value::as_object)
    {
        let sel_ch_names = flat
            .get("selectChannelNames")
            .and_then(Value::as_str)
            .unwrap_or("");
        let match_ch = compile_named_regex(flat.get("matchChannelName").and_then(Value::as_str));
        let sel_ep_lists = flat
            .get("selectEpisodeLists")
            .and_then(Value::as_str)
            .unwrap_or("");
        let sel_eps_in_list = flat
            .get("selectEpisodesFromList")
            .and_then(Value::as_str)
            .unwrap_or("a");
        let sel_links_in_list = flat
            .get("selectEpisodeLinksFromList")
            .and_then(Value::as_str)
            .unwrap_or("");
        let ep_regex =
            compile_named_regex(flat.get("matchEpisodeSortFromName").and_then(Value::as_str));

        let channel_names: Vec<String> = if sel_ch_names.trim().is_empty() {
            Vec::new()
        } else {
            doc.select(sel_ch_names)
                .into_iter()
                .map(|el| {
                    let raw = el.text();
                    if let Some(re) = &match_ch
                        && let Some(caps) = re.captures(&raw)
                        && let Some(m) = caps
                            .name("ch")
                            .or_else(|| caps.get(1))
                            .or_else(|| caps.get(0))
                    {
                        return m.as_str().trim().to_owned();
                    }
                    raw
                })
                .collect()
        };

        let lists = if sel_ep_lists.trim().is_empty() {
            vec![doc.root()]
        } else {
            doc.select(sel_ep_lists)
        };

        for (ch_idx, list_el) in lists.into_iter().enumerate() {
            let channel = channel_names.get(ch_idx).cloned().filter(|s| !s.is_empty());
            let ep_els = list_el.select(sel_eps_in_list);
            let link_els = if sel_links_in_list.trim().is_empty() {
                Vec::new()
            } else {
                list_el.select(sel_links_in_list)
            };

            for (i, ep_el) in ep_els.into_iter().enumerate() {
                let label = ep_el.text();
                let href = link_els
                    .get(i)
                    .and_then(|l| l.attr("href"))
                    .or_else(|| ep_el.attr("href"));
                let Some(url) = href.and_then(|h| resolve_relative_url(subject_url, h)) else {
                    continue;
                };
                let ep_num = extract_episode_number(&label, ep_regex.as_ref());
                if target_episode.is_some_and(|t| ep_num.is_some_and(|n| (n - t).abs() >= 0.05)) {
                    continue;
                }
                if target_episode.is_some() && ep_num.is_none() {
                    continue;
                }
                out.push(WebEpisodeCandidate {
                    channel: channel.clone(),
                    ep_label: label,
                    episode: ep_num,
                    url,
                });
            }
        }
    }

    out
}

fn compile_named_regex(pattern: Option<&str>) -> Option<Regex> {
    let raw = pattern?.trim();
    if raw.is_empty() {
        return None;
    }
    // Convert JS/Kotlin `(?<name>...)` named group into standard Rust `(?P<name>...)` if needed
    let normalized = raw.replace("(?<", "(?P<");
    Regex::new(&normalized).ok()
}

pub(crate) fn extract_episode_number(label: &str, custom_regex: Option<&Regex>) -> Option<f32> {
    if let Some(re) = custom_regex
        && let Some(caps) = re.captures(label)
        && let Some(m) = caps
            .name("ep")
            .or_else(|| caps.name("sort"))
            .or_else(|| caps.get(1))
            .or_else(|| caps.get(0))
        && let Ok(num) = m.as_str().trim().parse::<f32>()
    {
        return Some(num);
    }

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
            .unwrap_or_else(|| {
                self.arguments
                    .as_object()
                    .expect("json-api arguments must be object")
            });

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
            let ep_num = extract_episode_number(&ep_name, None);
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

fn parse_header_pairs(val: Option<&Value>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(obj) = val.and_then(Value::as_object) else {
        return out;
    };
    for (k, v) in obj {
        if let Some(vs) = v.as_str() {
            out.push((k.clone(), vs.to_owned()));
        }
    }
    out
}

/// Evaluates lightweight JSONPath expressions like `$.data.list[*].title`, `$[*].url`, or `data.items.url`.
pub(crate) fn eval_simple_json_path(root: &Value, path: &str) -> Vec<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let stripped = trimmed
        .strip_prefix("$.")
        .or_else(|| trimmed.strip_prefix('$'))
        .unwrap_or(trimmed);

    let segments: Vec<&str> = stripped.split('.').filter(|s| !s.is_empty()).collect();
    let mut current: Vec<&Value> = vec![root];

    for seg in segments {
        let mut next = Vec::new();
        let (field, expand_array) = if let Some(prefix) = seg.strip_suffix("[*]") {
            (prefix, true)
        } else if seg == "*" {
            ("", true)
        } else {
            (seg, false)
        };

        for val in current {
            let target = if field.is_empty() {
                Some(val)
            } else {
                val.get(field)
            };
            let Some(t) = target else {
                continue;
            };
            if expand_array {
                if let Some(arr) = t.as_array() {
                    next.extend(arr.iter());
                }
            } else {
                next.push(t);
            }
        }
        current = next;
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for val in current {
        let s = match val {
            Value::String(s) => s.trim().to_owned(),
            Value::Number(n) => n.to_string(),
            _ => continue,
        };
        if !s.is_empty() && seen.insert(s.clone()) {
            out.push(s);
        }
    }
    out
}
