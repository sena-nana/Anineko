//! Animeko-protocol (`open-ani/animeko`) media source subscription importer and runtime
//! providers (`web-selector` v2, `json-api` v2, `rss`, plus Kazumi JSON detection).

use std::collections::HashMap;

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
    match parse_animeko_sources_json(&body, Some(trimmed)) {
        Ok(list) => Ok(list),
        Err(err) => {
            if let Some(kazumi_list) = try_fetch_kazumi_index(&agent, trimmed, &body)? {
                Ok(kazumi_list)
            } else {
                Err(err)
            }
        }
    }
}

fn try_fetch_kazumi_index(
    agent: &ureq::Agent,
    index_url: &str,
    raw_body: &str,
) -> Result<Option<Vec<StreamingSourceConfig>>, SourceError> {
    let Ok(Value::Array(entries)) = serde_json::from_str::<Value>(raw_body.trim()) else {
        return Ok(None);
    };
    let looks_like_kazumi_index = !entries.is_empty()
        && entries.iter().all(|item| {
            let Some(obj) = item.as_object() else {
                return false;
            };
            obj.get("name").and_then(Value::as_str).is_some()
                && (obj.contains_key("version") || obj.contains_key("useNativePlayer"))
                && !obj.contains_key("searchURL")
                && !obj.contains_key("factoryId")
        });
    if !looks_like_kazumi_index {
        return Ok(None);
    }

    let mut out = Vec::new();
    for entry in entries
        .iter()
        .filter(|e| e.get("deprecated").and_then(Value::as_bool) != Some(true))
        .take(16)
    {
        let Some(name) = entry
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let rule_rel = format!("{name}.json");
        let Some(rule_url) = resolve_relative_url(index_url, &rule_rel) else {
            continue;
        };
        let Ok(rule_body) = http_get_text(agent, &rule_url, DEFAULT_SOURCE_USER_AGENT, None, &[])
        else {
            continue;
        };
        if let Ok(mut parsed) = parse_animeko_sources_json(&rule_body, Some(index_url)) {
            for cfg in &mut parsed {
                cfg.tier = 2;
            }
            out.extend(parsed);
        }
    }

    if out.is_empty() {
        return Err(SourceError::Parse("Kazumi 索引中未解析到有效规则".into()));
    }
    Ok(Some(out))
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
        let link_template = jp
            .get("linkTemplate")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        return names
            .into_iter()
            .zip(links)
            .filter_map(|(n, l)| {
                let raw_link = match link_template {
                    Some(tmpl) => tmpl.replace("{value}", &l),
                    None => l,
                };
                let resolved = resolve_relative_url(base_url, &raw_link)?;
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
                    .or_else(|| extract_episode_number(&ep_name, None));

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
