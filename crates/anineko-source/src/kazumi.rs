//! Kazumi JSON rule provider (`searchURL`, `searchList`, `searchName`, `searchResult`,
//! `chapterRoads`, `chapterResult`, `referer`, `userAgent`) with XPath-subset translation.

use anineko_core::{MediaSourceItem, SourceProtocol, parse_anime_title};
use regex::Regex;
use serde_json::Value;

use crate::animeko::extract_episode_number;
use crate::html_dom::{ElementRef, HtmlDoc, extract_playable_urls_from_html};
use crate::http::{
    default_source_agent, expand_url_template, http_get_text, resolve_relative_url,
    title_loosely_matches,
};
use crate::{DEFAULT_SOURCE_USER_AGENT, MediaSourceProvider, SourceError, SourceQuery};

const MAX_KAZUMI_PLAY_FETCHES: usize = 4;

/// Streaming provider executing Kazumi-format JSON rules.
#[derive(Clone)]
pub struct KazumiRuleProvider {
    id: String,
    name: String,
    tier: u8,
    rule: Value,
    agent: ureq::Agent,
}

impl std::fmt::Debug for KazumiRuleProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KazumiRuleProvider")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish()
    }
}

impl KazumiRuleProvider {
    #[must_use]
    pub fn new(id: impl Into<String>, name: impl Into<String>, tier: u8, rule: Value) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            tier,
            rule,
            agent: default_source_agent(),
        }
    }

    #[must_use]
    pub fn with_agent(mut self, agent: ureq::Agent) -> Self {
        self.agent = agent;
        self
    }
}

impl MediaSourceProvider for KazumiRuleProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let obj = self.rule.as_object().ok_or_else(|| {
            SourceError::Parse(format!("{}: Kazumi 规则必须是 JSON 对象", self.name))
        })?;

        let search_url_tmpl = obj
            .get("searchURL")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if search_url_tmpl.is_empty() {
            return Err(SourceError::Parse(format!("{}: 缺少 searchURL", self.name)));
        }

        let base_url = obj
            .get("baseURL")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(search_url_tmpl);

        let ua = obj
            .get("userAgent")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SOURCE_USER_AGENT);
        let custom_referer = obj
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
        let search_html =
            http_get_text(&self.agent, &search_url, ua, custom_referer.as_deref(), &[])?;
        let search_doc = HtmlDoc::parse(&search_html);

        let search_list_xp = obj.get("searchList").and_then(Value::as_str).unwrap_or("");
        let search_name_xp = obj.get("searchName").and_then(Value::as_str).unwrap_or("");
        let search_res_xp = obj
            .get("searchResult")
            .and_then(Value::as_str)
            .unwrap_or("");

        let list_css = xpath_to_css(search_list_xp);
        let list_els = if list_css.is_empty() {
            search_doc.select("a")
        } else {
            search_doc.select(&list_css)
        };

        let mut matched_subjects: Vec<(String, String)> = Vec::new();
        for item_el in list_els {
            let name = extract_xpath_text(item_el, search_name_xp);
            let href = extract_xpath_href(item_el, search_res_xp);
            let Some(url) = href.and_then(|h| resolve_relative_url(base_url, &h)) else {
                continue;
            };
            let title = if name.is_empty() {
                item_el.text()
            } else {
                name
            };
            if !title.is_empty() {
                matched_subjects.push((title, url));
            }
        }

        if matched_subjects.is_empty() {
            return Ok(Vec::new());
        }

        let name_filtered: Vec<_> = matched_subjects
            .iter()
            .filter(|(t, _)| title_loosely_matches(t, &query.keyword))
            .cloned()
            .collect();
        let chosen_list = if name_filtered.is_empty() {
            matched_subjects
        } else {
            name_filtered
        };
        let (subject_title, detail_url) = chosen_list.into_iter().next().unwrap();

        let detail_html = http_get_text(
            &self.agent,
            &detail_url,
            ua,
            Some(custom_referer.as_deref().unwrap_or(&search_url)),
            &[],
        )?;
        let detail_doc = HtmlDoc::parse(&detail_html);

        let roads_css = xpath_to_css(
            obj.get("chapterRoads")
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
        let ch_res_css = xpath_to_css(
            obj.get("chapterResult")
                .and_then(Value::as_str)
                .unwrap_or("//a"),
        );

        let road_containers = if roads_css.is_empty() {
            vec![detail_doc.root()]
        } else {
            detail_doc.select(&roads_css)
        };

        let mut episode_links: Vec<(String, String, Option<f32>, String)> = Vec::new();
        for (road_idx, road_el) in road_containers.into_iter().enumerate() {
            let road_label = format!("线路 {}", road_idx + 1);
            let links = if ch_res_css.is_empty() {
                road_el.select("a")
            } else {
                road_el.select(&ch_res_css)
            };
            for a_el in links {
                let label = a_el.text();
                let Some(href) = a_el.attr("href").or_else(|| a_el.attr("data-url")) else {
                    continue;
                };
                let Some(play_url) = resolve_relative_url(&detail_url, href) else {
                    continue;
                };
                let ep_num = extract_episode_number(&label, None);
                if query
                    .episode
                    .is_some_and(|t| ep_num.is_some_and(|n| (n - t).abs() >= 0.05))
                {
                    continue;
                }
                if query.episode.is_some() && ep_num.is_none() {
                    continue;
                }
                episode_links.push((road_label.clone(), label, ep_num, play_url));
            }
        }

        let mut items = Vec::new();
        for (idx, (road_label, ep_label, ep_num, play_url)) in episode_links
            .into_iter()
            .take(MAX_KAZUMI_PLAY_FETCHES)
            .enumerate()
        {
            let Ok(play_html) = http_get_text(
                &self.agent,
                &play_url,
                ua,
                Some(custom_referer.as_deref().unwrap_or(&detail_url)),
                &[],
            ) else {
                continue;
            };
            let streams = extract_playable_urls_from_html(&play_html, &play_url);
            let Some(stream_url) = streams.into_iter().next() else {
                continue;
            };

            let protocol = if stream_url.to_ascii_lowercase().contains(".m3u8") {
                SourceProtocol::Hls
            } else {
                SourceProtocol::Http
            };
            let title = format!(
                "[{}] {} - {} [{}]",
                self.name, subject_title, ep_label, road_label
            );
            let parsed = parse_anime_title(&title);

            items.push(MediaSourceItem {
                id: format!("{}:{}", self.id, idx),
                provider: self.name.clone(),
                title,
                protocol,
                uri: stream_url,
                info_hash: None,
                fansub_group: Some(format!("{} · {road_label}", self.name)),
                episode: ep_num.or(parsed.episode),
                resolution: parsed.resolution.or_else(|| Some("1080p".into())),
                video_codec: parsed.video_codec.or_else(|| Some("AVC".into())),
                subtitle_tags: parsed.subtitle_tags,
                file_size_bytes: None,
                seeders: None,
                leechers: None,
                published_at: None,
                quality_score: 0,
                score_reasons: Vec::new(),
                referer: Some(custom_referer.clone().unwrap_or(play_url)),
                user_agent: Some(ua.to_owned()),
                http_headers: Vec::new(),
                tier: Some(self.tier),
                tags: Vec::new(),
            });
        }

        Ok(items)
    }
}

fn extract_xpath_text(scope: ElementRef<'_>, xpath: &str) -> String {
    let cleaned = xpath
        .trim()
        .trim_end_matches("/text()")
        .trim_end_matches("text()");
    let css = xpath_to_css(cleaned);
    if css.is_empty() {
        scope.text()
    } else {
        scope
            .select(&css)
            .into_iter()
            .next()
            .map(|el| el.text())
            .unwrap_or_default()
    }
}

fn extract_xpath_href(scope: ElementRef<'_>, xpath: &str) -> Option<String> {
    let trimmed = xpath.trim();
    let (elem_xp, attr_name) = if let Some((left, attr)) = trimmed.rsplit_once("/@") {
        (left, attr)
    } else {
        (trimmed, "href")
    };
    let css = xpath_to_css(elem_xp);
    let target = if css.is_empty() {
        Some(scope)
    } else {
        scope.select(&css).into_iter().next()
    }?;
    target
        .attr(attr_name)
        .or_else(|| target.attr("href"))
        .map(str::to_owned)
}

/// Translates the common Kazumi XPath subset (`//div[@class='foo']//li/a`,
/// `//div[contains(@class, 'bar')]`, `/h2/a/text()`, etc.) into CSS selectors.
#[must_use]
pub fn xpath_to_css(raw_xpath: &str) -> String {
    let mut xp = raw_xpath.trim();
    if xp.is_empty() || xp == "." || xp == "./" {
        return String::new();
    }
    xp = xp.trim_end_matches("/text()").trim_end_matches("text()");
    if let Some((left, _)) = xp.rsplit_once("/@") {
        xp = left;
    }
    if let Some(rest) = xp.strip_prefix(".//") {
        xp = rest;
    } else if let Some(rest) = xp.strip_prefix("./") {
        xp = rest;
    } else if let Some(rest) = xp.strip_prefix("//") {
        xp = rest;
    } else if let Some(rest) = xp.strip_prefix('/') {
        xp = rest;
    }

    if xp.is_empty() {
        return String::new();
    }

    // Tokenize by `//` (descendant) and `/` (child) while preserving `[...]` predicates.
    let mut out = String::new();
    let mut i = 0usize;
    let bytes = xp.as_bytes();
    let mut bracket = 0usize;
    let mut quote: Option<u8> = None;
    let mut seg_start = 0usize;

    let push_seg = |seg: &str, comb: Option<&str>, buf: &mut String| {
        let css_seg = translate_xpath_step(seg);
        if css_seg.is_empty() {
            return;
        }
        if !buf.is_empty()
            && let Some(c) = comb
        {
            buf.push_str(c);
        }
        buf.push_str(&css_seg);
    };

    let mut pending_comb: Option<&str> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'[' | b'(' => bracket += 1,
            b']' | b')' => bracket = bracket.saturating_sub(1),
            b'/' if bracket == 0 => {
                let seg = &xp[seg_start..i];
                push_seg(seg, pending_comb, &mut out);
                if i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    pending_comb = Some(" ");
                    i += 2;
                } else {
                    pending_comb = Some(" > ");
                    i += 1;
                }
                seg_start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }

    let tail = &xp[seg_start..];
    push_seg(tail, pending_comb, &mut out);
    out
}

fn translate_xpath_step(step: &str) -> String {
    let s = step.trim();
    if s.is_empty() || s == "." || s == "text()" {
        return String::new();
    }
    let re_contains =
        Regex::new(r#"\[contains\(@([a-zA-Z0-9_-]+)\s*,\s*['"]([^'"]+)['"]\)\]"#).ok();
    let re_attr_eq = Regex::new(r#"\[@([a-zA-Z0-9_-]+)\s*=\s*['"]([^'"]+)['"]\]"#).ok();
    let re_index = Regex::new(r#"\[(\d+)\]$"#).ok();

    let mut working = s.to_owned();
    if let Some(re) = re_contains {
        working = re.replace_all(&working, "[$1*=\"$2\"]").into_owned();
    }
    if let Some(re) = re_attr_eq {
        working = re
            .replace_all(&working, |caps: &regex::Captures<'_>| {
                let attr = &caps[1];
                let val = &caps[2];
                if attr.eq_ignore_ascii_case("id") {
                    format!("#{val}")
                } else {
                    format!("[{attr}=\"{val}\"]")
                }
            })
            .into_owned();
    }
    if let Some(re) = re_index {
        working = re.replace(&working, ":nth-child($1)").into_owned();
    }
    working
}
