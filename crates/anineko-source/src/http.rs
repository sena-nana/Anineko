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

/// Parses a proxy URL (`http://...`, `https://...`, `socks5://...`, etc.) into a `ureq::Proxy`
/// that automatically bypasses `localhost`, `127.0.0.1`, and `::1`.
#[must_use]
pub fn build_ureq_proxy(proxy_url: &str) -> Option<ureq::Proxy> {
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

/// Builds a shared `ureq::Agent` configured with IPv4-preferred DNS, connection pooling,
/// optional HTTP/SOCKS5 proxy (bypassing loopback), and bounded connect/global timeouts.
#[must_use]
pub fn build_source_agent_with_proxy(
    connect_timeout: Duration,
    global_timeout: Duration,
    proxy_url: Option<&str>,
) -> ureq::Agent {
    let cfg = ureq::Agent::config_builder()
        .timeout_connect(Some(connect_timeout))
        .timeout_global(Some(global_timeout))
        .max_idle_connections_per_host(6)
        .proxy(proxy_url.and_then(build_ureq_proxy))
        .build();
    ureq::Agent::with_parts(
        cfg,
        DefaultConnector::default(),
        Ipv4PreferredResolver::default(),
    )
}

/// Builds a shared `ureq::Agent` configured with IPv4-preferred DNS, connection pooling,
/// and bounded connect/global timeouts.
#[must_use]
pub fn build_source_agent(connect_timeout: Duration, global_timeout: Duration) -> ureq::Agent {
    build_source_agent_with_proxy(connect_timeout, global_timeout, None)
}

/// Default source agent (6s connect, 12s global timeout).
#[must_use]
pub fn default_source_agent() -> ureq::Agent {
    build_source_agent(Duration::from_secs(6), Duration::from_secs(12))
}

/// Default source agent with optional proxy URL (6s connect, 12s global timeout).
#[must_use]
pub fn default_source_agent_with_proxy(proxy_url: Option<&str>) -> ureq::Agent {
    build_source_agent_with_proxy(Duration::from_secs(6), Duration::from_secs(12), proxy_url)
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

/// Normalizes an outbound HTTP URL so non-ASCII characters, quotes, and JSON brackets in the
/// query string (`[`, `]`, `{`, `}`) are percent-encoded into a valid `http::Uri`.
#[must_use]
pub fn normalize_request_url(raw: &str) -> String {
    let trimmed = raw.trim();
    let parsed_str = Url::parse(trimmed)
        .map(String::from)
        .unwrap_or_else(|_| trimmed.to_owned());
    let Some((base_and_path, query_and_frag)) = parsed_str.split_once('?') else {
        return parsed_str;
    };
    let encoded_query = query_and_frag
        .replace('[', "%5B")
        .replace(']', "%5D")
        .replace('{', "%7B")
        .replace('}', "%7D");
    format!("{base_and_path}?{encoded_query}")
}

/// Performs an HTTP GET returning UTF-8 text with optional custom headers.
pub fn http_get_text(
    agent: &ureq::Agent,
    url: &str,
    user_agent: &str,
    referer: Option<&str>,
    extra_headers: &[(String, String)],
) -> Result<String, SourceError> {
    let normalized_url = normalize_request_url(url);
    let mut req = agent
        .get(&normalized_url)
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
        .map_err(|err| SourceError::Network(format!("{normalized_url}: {err}")))?;
    resp.body_mut()
        .read_to_string()
        .map_err(|err| SourceError::Network(format!("{normalized_url}: {err}")))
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
    let normalized_url = normalize_request_url(url);
    let mut req = agent
        .post(&normalized_url)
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
        .map_err(|err| SourceError::Network(format!("{normalized_url}: {err}")))?;
    resp.body_mut()
        .read_to_string()
        .map_err(|err| SourceError::Network(format!("{normalized_url}: {err}")))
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
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    '：' | ':'
                        | '!'
                        | '！'
                        | '?'
                        | '？'
                        | '·'
                        | '・'
                        | '-'
                        | '_'
                        | '/'
                        | '「'
                        | '」'
                        | '『'
                        | '』'
                        | '['
                        | ']'
                        | '('
                        | ')'
                )
        })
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
            if c.is_alphanumeric()
                || !c.is_ascii_punctuation()
                    && !matches!(
                        c,
                        '：' | '！' | '？' | '·' | '・' | '「' | '」' | '『' | '』' | '（' | '）'
                    )
            {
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
