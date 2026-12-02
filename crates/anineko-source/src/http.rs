//! Shared HTTP client with IPv4-preferred DNS resolution and URL template helpers
//! for all `anineko-source` providers.

use std::time::Duration;

use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use url::Url;

use crate::SourceError;

/// Resolver that orders IPv4 addresses ahead of IPv6 while retaining IPv6 fallback.
/// Avoids stalled TLS handshakes on dual-stack / Fake-IP setups.
#[derive(Debug, Default)]
pub struct Ipv4PreferredResolver(DefaultResolver);

fn prioritize_ipv4_addrs(
    addrs: &ResolvedSocketAddrs,
    mut out: ResolvedSocketAddrs,
) -> ResolvedSocketAddrs {
    for &addr in addrs.iter() {
        if addr.is_ipv4() {
            out.push(addr);
        }
    }
    for &addr in addrs.iter() {
        if !addr.is_ipv4() {
            out.push(addr);
        }
    }
    out
}

impl Resolver for Ipv4PreferredResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let resolved = self.0.resolve(uri, config, timeout)?;
        Ok(prioritize_ipv4_addrs(&resolved, self.empty()))
    }
}

/// Builds a shared `ureq::Agent` configured with IPv4-preferred DNS, connection pooling,
/// and bounded connect/global timeouts.
#[must_use]
pub fn build_source_agent(connect_timeout: Duration, global_timeout: Duration) -> ureq::Agent {
    let cfg = ureq::Agent::config_builder()
        .timeout_connect(Some(connect_timeout))
        .timeout_global(Some(global_timeout))
        .max_idle_connections_per_host(6)
        .build();
    ureq::Agent::with_parts(
        cfg,
        DefaultConnector::default(),
        Ipv4PreferredResolver::default(),
    )
}

/// Default source agent (6s connect, 12s global timeout).
#[must_use]
pub fn default_source_agent() -> ureq::Agent {
    build_source_agent(Duration::from_secs(6), Duration::from_secs(12))
}

/// Percent-encodes a query parameter value for URL template substitution.
#[must_use]
pub fn encode_url_component(raw: &str) -> String {
    url::form_urlencoded::byte_serialize(raw.as_bytes()).collect()
}

/// Expands common Animeko / Kazumi / custom API placeholders inside a URL or string template.
#[must_use]
pub fn expand_url_template(
    template: &str,
    keyword: &str,
    episode: Option<f32>,
    subject_id: Option<u64>,
) -> String {
    let encoded_kw = encode_url_component(keyword);
    let ep_str = episode.map_or_else(String::new, |ep| {
        if ep.fract().abs() < f32::EPSILON {
            format!("{}", ep as u32)
        } else {
            format!("{ep}")
        }
    });
    let sid_str = subject_id.map_or_else(String::new, |id| id.to_string());

    template
        .replace("{keyword}", &encoded_kw)
        .replace("@keyword", &encoded_kw)
        .replace("{searchKey}", &encoded_kw)
        .replace("{episode}", &encode_url_component(&ep_str))
        .replace("{episodeSort}", &encode_url_component(&ep_str))
        .replace("{subjectId}", &sid_str)
        .replace("{subject_id}", &sid_str)
}

/// Resolves a potentially relative URL or protocol-relative URL (`//cdn...`) against `base`.
#[must_use]
pub fn resolve_relative_url(base: &str, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with("javascript:") || trimmed.starts_with('#') {
        return None;
    }
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("magnet:")
    {
        return Some(trimmed.to_owned());
    }
    if let Ok(base_url) = Url::parse(base)
        && let Ok(joined) = base_url.join(trimmed)
    {
        return Some(joined.into());
    }
    if trimmed.starts_with("//") {
        return Some(format!("https:{trimmed}"));
    }
    None
}

/// Performs an HTTP GET returning UTF-8 text with optional custom headers.
pub fn http_get_text(
    agent: &ureq::Agent,
    url: &str,
    user_agent: &str,
    referer: Option<&str>,
    extra_headers: &[(String, String)],
) -> Result<String, SourceError> {
    let mut req = agent
        .get(url)
        .header("User-Agent", user_agent)
        .header("Accept", "*/*");
    if let Some(ref_url) = referer
        && !ref_url.trim().is_empty()
    {
        req = req.header("Referer", ref_url.trim());
    }
    for (k, v) in extra_headers {
        let key = k.trim();
        if !key.is_empty() {
            req = req.header(key, v.trim());
        }
    }
    let mut resp = req
        .call()
        .map_err(|err| SourceError::Network(format!("{url}: {err}")))?;
    resp.body_mut()
        .read_to_string()
        .map_err(|err| SourceError::Network(format!("{url}: {err}")))
}

/// Performs an HTTP POST with a JSON or text body returning UTF-8 text.
pub fn http_post_text(
    agent: &ureq::Agent,
    url: &str,
    user_agent: &str,
    content_type: &str,
    body: &str,
    extra_headers: &[(String, String)],
) -> Result<String, SourceError> {
    let mut req = agent
        .post(url)
        .header("User-Agent", user_agent)
        .header("Accept", "application/json, */*")
        .header("Content-Type", content_type);
    for (k, v) in extra_headers {
        let key = k.trim();
        if !key.is_empty() {
            req = req.header(key, v.trim());
        }
    }
    let mut resp = req
        .send(body)
        .map_err(|err| SourceError::Network(format!("{url}: {err}")))?;
    resp.body_mut()
        .read_to_string()
        .map_err(|err| SourceError::Network(format!("{url}: {err}")))
}

/// Extracts a concise title-matching check: returns `true` when `haystack` loosely matches
/// `keyword` (case-insensitive substring or all significant tokens matched).
#[must_use]
pub fn title_loosely_matches(haystack: &str, keyword: &str) -> bool {
    let h = normalize_search_text(haystack);
    let k = normalize_search_text(keyword);
    if k.is_empty() {
        return true;
    }
    if h.contains(&k) || k.contains(&h) && !h.is_empty() {
        return true;
    }
    let tokens: Vec<&str> = keyword
        .split(|c: char| c.is_whitespace() || matches!(c, '/' | ':' | '：' | '-' | '_'))
        .map(str::trim)
        .filter(|t| t.chars().count() >= 2)
        .collect();
    !tokens.is_empty()
        && tokens
            .iter()
            .all(|tok| h.contains(&normalize_search_text(tok)))
}

/// Normalizes title text for fuzzy comparison (lowercase, strips common punctuation).
#[must_use]
pub fn normalize_search_text(input: &str) -> String {
    input
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '：' | ':' | '!' | '！' | '?' | '？' | '·' | '・' | '-' | '_' | '/' | '「' | '」' | '『' | '』' | '[' | ']' | '(' | ')'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Strips special punctuation from a search keyword when `searchRemoveSpecial` is enabled.
#[must_use]
pub fn clean_search_keyword(keyword: &str, remove_special: bool, only_first_word: bool) -> String {
    let working = if only_first_word {
        keyword.split_whitespace().next().unwrap_or(keyword)
    } else {
        keyword
    };
    if !remove_special {
        return working.trim().to_owned();
    }
    working
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || !c.is_ascii_punctuation() && !matches!(c, '：' | '！' | '？' | '·' | '・' | '「' | '」' | '『' | '』' | '（' | '）') {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
