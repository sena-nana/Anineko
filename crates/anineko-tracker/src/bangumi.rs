//! Typed Bangumi (`api.bgm.tv`) HTTP client and JSON payload mappers.
//!
//! Uses `ureq` (`=3.4.2`) with the required `User-Agent` header and optional OAuth2 /
//! Personal Access Token (`Authorization: Bearer <token>`).

use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anineko_core::{
    AirDay, BangumiAccountConfig, BangumiSubject, CollectionStatus, EpisodeInfo, EpisodeStatus,
    RelatedSubject, ScheduleDay, ScheduleEntry, SubjectImages, season_from_titles,
    special_episode_number,
};
use serde::{Deserialize, Serialize};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use url::Url;

use crate::TrackerError;
use crate::token_store::StoredToken;

/// Default Bangumi REST API base URL.
pub const DEFAULT_API_BASE: &str = "https://api.bgm.tv";

/// Default Bangumi OAuth2 web origin.
pub const DEFAULT_OAUTH_BASE: &str = "https://bgm.tv";

/// Required User-Agent string per Bangumi API guidelines.
pub const DEFAULT_USER_AGENT: &str = "Anineko/0.1 (Windows; https://github.com/sena-nana/Anineko)";

/// Bangumi anime subject type identifier (`2 = Anime`).
pub const BANGUMI_SUBJECT_TYPE_ANIME: u8 = 2;

/// Configuration for [`BangumiClient`].
#[derive(Debug, Clone)]
pub struct BangumiClientConfig {
    pub api_base: String,
    pub user_agent: String,
    pub access_token: Option<String>,
    pub timeout: Duration,
    pub proxy_url: Option<String>,
}

impl Default for BangumiClientConfig {
    fn default() -> Self {
        Self {
            api_base: DEFAULT_API_BASE.to_owned(),
            user_agent: DEFAULT_USER_AGENT.to_owned(),
            access_token: None,
            timeout: Duration::from_secs(15),
            proxy_url: None,
        }
    }
}

/// Bangumi OAuth2 application configuration for constructing authorization URLs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthConfig {
    pub client_id: String,
    pub redirect_uri: String,
    pub oauth_base: String,
}

impl OAuthConfig {
    #[must_use]
    pub fn new(client_id: impl Into<String>, redirect_uri: impl Into<String>) -> Self {
        Self {
            client_id: client_id.into(),
            redirect_uri: redirect_uri.into(),
            oauth_base: DEFAULT_OAUTH_BASE.to_owned(),
        }
    }

    /// Builds the browser authorization URL for Bangumi OAuth2 login.
    pub fn authorize_url(&self, state: Option<&str>) -> Result<String, TrackerError> {
        let mut url = Url::parse(&format!(
            "{}/oauth/authorize",
            self.oauth_base.trim_end_matches('/')
        ))
        .map_err(|err| TrackerError::InvalidRequest(err.to_string()))?;

        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("client_id", &self.client_id);
            pairs.append_pair("response_type", "code");
            pairs.append_pair("redirect_uri", &self.redirect_uri);
            if let Some(s) = state
                && !s.is_empty()
            {
                pairs.append_pair("state", s);
            }
        }
        Ok(url.into())
    }
}

/// Sort ordering for `POST /v0/search/subjects`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchSort {
    #[default]
    Match,
    Heat,
    Rank,
    Score,
}

/// Alias matching Bangumi search/seasonal sorting terminology.
pub type BangumiSort = SearchSort;

/// Filter options for `POST /v0/search/subjects`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchFilter {
    #[serde(rename = "type", skip_serializing_if = "Vec::is_empty", default)]
    pub subject_types: Vec<u8>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub meta_tags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub tag: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub air_date: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nsfw: Option<bool>,
}

impl Default for SearchFilter {
    fn default() -> Self {
        Self {
            subject_types: vec![BANGUMI_SUBJECT_TYPE_ANIME],
            meta_tags: Vec::new(),
            tag: Vec::new(),
            air_date: Vec::new(),
            nsfw: None,
        }
    }
}

/// Computes Bangumi `/v0/search/subjects` `filter.air_date` bounds for a specific year & quarter
/// (`quarter`: `1` = Jan/Winter, `2` = Apr/Spring, `3` = Jul/Summer, `4` = Oct/Autumn).
#[must_use]
pub fn season_air_date_bounds(year: u16, quarter: u8) -> Option<Vec<String>> {
    match quarter {
        1 => Some(vec![
            format!(">={year:04}-01-01"),
            format!("<{year:04}-04-01"),
        ]),
        2 => Some(vec![
            format!(">={year:04}-04-01"),
            format!("<{year:04}-07-01"),
        ]),
        3 => Some(vec![
            format!(">={year:04}-07-01"),
            format!("<{year:04}-10-01"),
        ]),
        4 => Some(vec![
            format!(">={year:04}-10-01"),
            format!("<{:04}-01-01", year.saturating_add(1)),
        ]),
        _ => None,
    }
}

/// Computes Bangumi `/v0/search/subjects` `filter.air_date` bounds for a full calendar year.
#[must_use]
pub fn year_air_date_bounds(year: u16) -> Vec<String> {
    vec![
        format!(">={year:04}-01-01"),
        format!("<{:04}-01-01", year.saturating_add(1)),
    ]
}

/// Evaluates whether an ISO `air_date` string (e.g. `"2026-10-02"`) satisfies all Bangumi
/// `filter.air_date` bound expressions (`>=YYYY-MM-DD`, `<=YYYY-MM-DD`, `>YYYY-MM-DD`, `<YYYY-MM-DD`).
#[must_use]
pub fn matches_air_date_bounds(air_date: &str, bounds: &[String]) -> bool {
    if bounds.is_empty() {
        return true;
    }
    let date = air_date.trim();
    if date.len() < 4 {
        return false;
    }
    // Pad partial dates like "2026-10" or "2026" for reliable lexicographical comparison.
    let normalized = match date.len() {
        4 => format!("{date}-01-01"),
        7 => format!("{date}-01"),
        _ => date.get(0..10).unwrap_or(date).to_owned(),
    };
    bounds.iter().all(|expr| {
        let trimmed = expr.trim();
        if let Some(bound) = trimmed.strip_prefix(">=") {
            normalized.as_str() >= bound.trim()
        } else if let Some(bound) = trimmed.strip_prefix("<=") {
            normalized.as_str() <= bound.trim()
        } else if let Some(bound) = trimmed.strip_prefix('>') {
            normalized.as_str() > bound.trim()
        } else if let Some(bound) = trimmed.strip_prefix('<') {
            normalized.as_str() < bound.trim()
        } else if trimmed.is_empty() {
            true
        } else {
            normalized.starts_with(trimmed)
        }
    })
}

/// Request body for `POST /v0/search/subjects`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchSubjectsRequest {
    pub keyword: String,
    pub sort: SearchSort,
    pub filter: SearchFilter,
}

impl SearchSubjectsRequest {
    /// Creates an anime-only search request matching `keyword`.
    #[must_use]
    pub fn anime(keyword: impl Into<String>) -> Self {
        Self {
            keyword: keyword.into(),
            sort: SearchSort::Match,
            filter: SearchFilter::default(),
        }
    }

    /// Creates a seasonal anime query for `(year, quarter)` (`quarter`: `1..=4`) with `sort`.
    #[must_use]
    pub fn for_season(year: u16, quarter: u8, sort: BangumiSort) -> Self {
        let mut req = Self::anime("").with_sort(sort);
        if let Some(bounds) = season_air_date_bounds(year, quarter) {
            req.filter.air_date = bounds;
        }
        req
    }

    #[must_use]
    pub fn with_sort(mut self, sort: SearchSort) -> Self {
        self.sort = sort;
        self
    }

    #[must_use]
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        let tag = tag.into();
        if !tag.trim().is_empty() {
            self.filter.tag.push(tag);
        }
        self
    }

    #[must_use]
    pub fn with_tags<I, S>(mut self, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for tag in tags {
            let tag = tag.into();
            if !tag.trim().is_empty() {
                self.filter.tag.push(tag);
            }
        }
        self
    }

    #[must_use]
    pub fn with_meta_tags<I, S>(mut self, meta_tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for tag in meta_tags {
            let tag = tag.into();
            if !tag.trim().is_empty() {
                self.filter.meta_tags.push(tag);
            }
        }
        self
    }

    #[must_use]
    pub fn with_air_date_bounds(mut self, bounds: Vec<String>) -> Self {
        self.filter.air_date = bounds
            .into_iter()
            .filter(|b| !b.trim().is_empty())
            .collect();
        self
    }

    #[must_use]
    pub fn with_air_date_range(
        mut self,
        start_inclusive: impl Into<String>,
        end_exclusive: impl Into<String>,
    ) -> Self {
        self.filter.air_date = vec![
            format!(">={}", start_inclusive.into().trim()),
            format!("<{}", end_exclusive.into().trim()),
        ];
        self
    }
}

/// Paginated subject search response mapped into domain subjects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResult {
    pub items: Vec<BangumiSubject>,
    pub total: u32,
    pub limit: u32,
    pub offset: u32,
}

/// Paginated user anime collections response from `GET /v0/users/{username}/collections`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserCollectionsPage {
    pub items: Vec<BangumiSubject>,
    pub total: u32,
    pub limit: u32,
    pub offset: u32,
}

/// OAuth2 token response returned by `POST {oauth_base}/oauth/access_token`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthTokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub token_type: Option<String>,
    #[serde(default)]
    pub expires_in: Option<u64>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub user_id: Option<u64>,
}

impl OAuthTokenResponse {
    /// Converts this OAuth token payload into a persistable [`StoredToken`].
    pub fn into_stored_token(self) -> Result<StoredToken, TrackerError> {
        let access_token = self.access_token.trim().to_owned();
        if access_token.is_empty() {
            return Err(TrackerError::InvalidResponse(
                "OAuth token response contained an empty access_token".into(),
            ));
        }
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let expires_at_unix = self
            .expires_in
            .filter(|&secs| secs > 0)
            .and_then(|secs| now_unix.checked_add(secs));
        let refresh_token = self
            .refresh_token
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        Ok(StoredToken {
            access_token,
            refresh_token,
            expires_at_unix,
            username: None,
            oauth_client_id: None,
            oauth_client_secret: None,
            oauth_redirect_uri: None,
        })
    }
}

/// Payload for `POST /v0/users/-/collections/{subject_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionUpdateRequest {
    #[serde(rename = "type")]
    pub collection_type: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
}

impl CollectionUpdateRequest {
    #[must_use]
    pub const fn status(status: CollectionStatus) -> Self {
        Self {
            collection_type: status.bangumi_type_id(),
            rate: None,
            comment: None,
            private: None,
            tags: None,
        }
    }

    #[must_use]
    pub fn review(
        status: CollectionStatus,
        rate: Option<u8>,
        comment: Option<String>,
        tags: Option<Vec<String>>,
    ) -> Self {
        Self {
            collection_type: status.bangumi_type_id(),
            rate: rate.map(|r| r.clamp(0, 10)),
            comment,
            private: None,
            tags,
        }
    }
}

/// Bangumi v0 episode collection type (`0=Unwatched, 1=Wish, 2=Watched, 3=Dropped`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum EpisodeCollectionType {
    Unwatched = 0,
    Wish = 1,
    Watched = 2,
    Dropped = 3,
}

impl EpisodeCollectionType {
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    #[must_use]
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Unwatched),
            1 => Some(Self::Wish),
            2 => Some(Self::Watched),
            3 => Some(Self::Dropped),
            _ => None,
        }
    }

    #[must_use]
    pub const fn from_episode_status(status: EpisodeStatus) -> Self {
        match status {
            EpisodeStatus::Watched => Self::Watched,
            EpisodeStatus::Cached
            | EpisodeStatus::Downloading
            | EpisodeStatus::Unwatched
            | EpisodeStatus::Unaired => Self::Unwatched,
        }
    }

    #[must_use]
    pub const fn to_episode_status(self) -> EpisodeStatus {
        match self {
            Self::Watched => EpisodeStatus::Watched,
            Self::Unwatched | Self::Wish | Self::Dropped => EpisodeStatus::Unwatched,
        }
    }
}

/// Payload for `PUT /v0/users/-/collections/-/episodes/{episode_id}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeCollectionUpdateRequest {
    #[serde(rename = "type")]
    pub collection_type: u8,
}

impl EpisodeCollectionUpdateRequest {
    #[must_use]
    pub const fn new(ep_type: EpisodeCollectionType) -> Self {
        Self {
            collection_type: ep_type.as_u8(),
        }
    }
}

/// Episode progress entry returned by `GET /v0/users/-/collections/{subject_id}/episodes`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserEpisodeCollection {
    pub episode: EpisodeInfo,
    pub collection_type: EpisodeCollectionType,
}

/// Authenticated user profile returned by `GET /v0/me`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BangumiUserProfile {
    pub id: u64,
    pub username: String,
    pub nickname: String,
    pub avatar_url: Option<String>,
}

impl From<&BangumiUserProfile> for BangumiAccountConfig {
    fn from(profile: &BangumiUserProfile) -> Self {
        Self {
            user_id: Some(profile.id),
            username: Some(profile.username.clone()),
            nickname: Some(profile.nickname.clone()),
            avatar_url: profile.avatar_url.clone(),
            connected: true,
        }
    }
}

/// Resolver that orders IPv4 addresses ahead of IPv6 while retaining IPv6 fallback.
/// This avoids slow or stalled TLS handshakes on dual-stack / fake-IPv6 setups.
#[derive(Debug, Default)]
pub(crate) struct Ipv4PreferredResolver(DefaultResolver);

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

/// Builds a `ureq::Proxy` bypassing loopback addresses (`localhost`, `127.0.0.1`, `::1`).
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

fn build_bangumi_agent(timeout: Duration, proxy_url: Option<&str>) -> ureq::Agent {
    let agent_config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(6)))
        .timeout_global(Some(timeout))
        .max_idle_connections_per_host(8)
        .proxy(proxy_url.and_then(build_ureq_proxy))
        .build();
    ureq::Agent::with_parts(
        agent_config,
        DefaultConnector::default(),
        Ipv4PreferredResolver::default(),
    )
}

/// Blocking HTTP client for Bangumi REST API (`api.bgm.tv`).
#[derive(Clone)]
pub struct BangumiClient {
    agent: ureq::Agent,
    api_base: String,
    user_agent: String,
    access_token: Option<String>,
    timeout: Duration,
    proxy_url: Option<String>,
}

impl std::fmt::Debug for BangumiClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BangumiClient")
            .field("api_base", &self.api_base)
            .field("user_agent", &self.user_agent)
            .field("has_token", &self.access_token.is_some())
            .field("has_proxy", &self.proxy_url.is_some())
            .finish()
    }
}

impl Default for BangumiClient {
    fn default() -> Self {
        Self::new(BangumiClientConfig::default())
    }
}

impl BangumiClient {
    /// Constructs a new [`BangumiClient`] from explicit configuration.
    #[must_use]
    pub fn new(config: BangumiClientConfig) -> Self {
        let agent = build_bangumi_agent(config.timeout, config.proxy_url.as_deref());
        Self {
            agent,
            api_base: config.api_base.trim_end_matches('/').to_owned(),
            user_agent: config.user_agent,
            access_token: config.access_token,
            timeout: config.timeout,
            proxy_url: config.proxy_url,
        }
    }

    /// Updates the outbound HTTP/SOCKS5 proxy URL and rebuilds the underlying HTTP agent.
    pub fn set_proxy(&mut self, proxy_url: Option<String>) {
        if self.proxy_url == proxy_url {
            return;
        }
        self.proxy_url = proxy_url;
        self.agent = build_bangumi_agent(self.timeout, self.proxy_url.as_deref());
    }

    /// Returns the currently configured proxy URL, if any.
    #[must_use]
    pub fn proxy_url(&self) -> Option<&str> {
        self.proxy_url.as_deref()
    }

    /// Returns a cloned reference to the underlying `ureq::Agent` (for auxiliary endpoints such as AniSkip/ARM).
    #[must_use]
    pub fn http_agent(&self) -> &ureq::Agent {
        &self.agent
    }

    /// Creates a client with default settings and an optional Bearer token.
    #[must_use]
    pub fn with_token(access_token: Option<String>) -> Self {
        Self::new(BangumiClientConfig {
            access_token,
            ..BangumiClientConfig::default()
        })
    }

    /// Returns a cloned client with an updated Bearer token.
    #[must_use]
    pub fn with_updated_token(&self, access_token: Option<String>) -> Self {
        let mut cloned = self.clone();
        cloned.access_token = access_token;
        cloned
    }

    /// Updates the Bearer token in place.
    pub fn set_access_token(&mut self, access_token: Option<String>) {
        self.access_token = access_token;
    }

    #[must_use]
    pub fn has_token(&self) -> bool {
        self.access_token
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty())
    }

    #[must_use]
    pub fn api_base(&self) -> &str {
        &self.api_base
    }

    #[must_use]
    pub fn user_agent(&self) -> &str {
        &self.user_agent
    }

    /// `GET /calendar` — fetches the 7-day airing calendar grouped by [`AirDay`].
    pub fn fetch_calendar(&self) -> Result<Vec<(AirDay, Vec<BangumiSubject>)>, TrackerError> {
        let url = format!("{}/calendar", self.api_base);
        let body = self.get_text(&url, None)?;
        parse_calendar_json(&body)
    }

    /// `POST /v0/search/subjects` — searches anime subjects with pagination.
    pub fn search_subjects(
        &self,
        request: &SearchSubjectsRequest,
        limit: usize,
        offset: usize,
    ) -> Result<SearchResult, TrackerError> {
        let url = format!(
            "{}/v0/search/subjects?limit={}&offset={}",
            self.api_base,
            limit.clamp(1, 50),
            offset
        );
        let body = self.post_json_text(&url, request)?;
        parse_search_response_json(&body)
    }

    /// `POST /v0/search/subjects` sorted by `heat` — fetches popular/trending Bangumi anime.
    pub fn fetch_trending(&self, limit: usize) -> Result<Vec<BangumiSubject>, TrackerError> {
        let req = SearchSubjectsRequest::anime("").with_sort(SearchSort::Heat);
        Ok(self.search_subjects(&req, limit, 0)?.items)
    }

    /// `POST /v0/search/subjects` with `filter.air_date` bounds — fetches anime airing in a
    /// specific `(year, quarter)` (`1` = Jan, `2` = Apr, `3` = Jul, `4` = Oct).
    pub fn fetch_season(
        &self,
        year: u16,
        quarter: u8,
        sort: BangumiSort,
        limit: usize,
    ) -> Result<Vec<BangumiSubject>, TrackerError> {
        let req = SearchSubjectsRequest::for_season(year, quarter, sort);
        Ok(self.search_subjects(&req, limit, 0)?.items)
    }

    /// `GET /v0/subjects/{id}` — fetches full metadata for a single Bangumi subject.
    pub fn fetch_subject(&self, subject_id: u64) -> Result<BangumiSubject, TrackerError> {
        let url = format!("{}/v0/subjects/{subject_id}", self.api_base);
        let body = self.get_text(&url, Some(subject_id))?;
        parse_subject_json(&body)
    }

    /// `GET /v0/episodes?subject_id={id}` — fetches main-story episodes for a subject.
    pub fn fetch_episodes(
        &self,
        subject_id: u64,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<EpisodeInfo>, TrackerError> {
        self.fetch_episodes_of_type(subject_id, 0, limit, offset)
    }

    /// Specials (`type=1`), numbered apart from regular episodes.
    pub fn fetch_specials(&self, subject_id: u64) -> Result<Vec<EpisodeInfo>, TrackerError> {
        let mut specials = self.fetch_episodes_of_type(subject_id, 1, 100, 0)?;
        number_specials(&mut specials);
        Ok(specials)
    }

    fn fetch_episodes_of_type(
        &self,
        subject_id: u64,
        episode_type: u8,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<EpisodeInfo>, TrackerError> {
        let url = format!(
            "{}/v0/episodes?subject_id={subject_id}&type={episode_type}&limit={}&offset={offset}",
            self.api_base,
            limit.clamp(1, 200)
        );
        let body = self.get_text(&url, Some(subject_id))?;
        parse_episodes_json(&body)
    }

    /// `GET /v0/subjects/{id}/subjects` — other anime tied to this one, story order first.
    pub fn fetch_related_subjects(
        &self,
        subject_id: u64,
    ) -> Result<Vec<RelatedSubject>, TrackerError> {
        let url = format!("{}/v0/subjects/{subject_id}/subjects", self.api_base);
        let body = self.get_text(&url, Some(subject_id))?;
        parse_related_subjects_json(&body)
    }

    /// Fetches a subject's detail along with its episode list (and user episode progress if authenticated).
    pub fn fetch_subject_with_episodes(
        &self,
        subject_id: u64,
    ) -> Result<BangumiSubject, TrackerError> {
        let mut subject = self.fetch_subject(subject_id)?;
        let mut episodes = self.fetch_episodes(subject_id, 100, 0)?;
        // Extras never keep the main episodes from showing.
        subject.specials = self.fetch_specials(subject_id).unwrap_or_default();
        subject.related = self.fetch_related_subjects(subject_id).unwrap_or_default();

        if self.has_token()
            && let Ok(user_eps) = self.fetch_user_episode_collections(subject_id)
        {
            apply_user_episode_collections(&mut episodes, &user_eps);
            apply_user_episode_collections(&mut subject.specials, &user_eps);
        }

        recalculate_subject_episode_counts(&mut subject, &episodes);
        subject.episodes = episodes;
        Ok(subject)
    }

    /// `GET /v0/users/{username}/collections` — fetches a single page of a user's anime collections.
    pub fn fetch_user_collections_page(
        &self,
        username: &str,
        status: Option<CollectionStatus>,
        limit: usize,
        offset: usize,
    ) -> Result<UserCollectionsPage, TrackerError> {
        let trimmed_user = username.trim();
        if trimmed_user.is_empty() {
            return Err(TrackerError::InvalidRequest(
                "Bangumi username cannot be empty".into(),
            ));
        }
        let mut url = Url::parse(&format!("{}/v0/users", self.api_base))
            .map_err(|err| TrackerError::InvalidRequest(err.to_string()))?;
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|()| TrackerError::InvalidRequest("invalid api_base URL".into()))?;
            segs.pop_if_empty();
            segs.push(trimmed_user);
            segs.push("collections");
        }
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("subject_type", &BANGUMI_SUBJECT_TYPE_ANIME.to_string());
            if let Some(st) = status {
                pairs.append_pair("type", &st.bangumi_type_id().to_string());
            }
            pairs.append_pair("limit", &limit.clamp(1, 50).to_string());
            pairs.append_pair("offset", &offset.to_string());
        }

        let body = self.get_text(url.as_str(), None)?;
        parse_user_collections_page_json(&body)
    }

    /// `GET /v0/users/{username}/collections` — lists a single page of a user's anime collections.
    pub fn fetch_user_collections(
        &self,
        username: &str,
        status: Option<CollectionStatus>,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<BangumiSubject>, TrackerError> {
        Ok(self
            .fetch_user_collections_page(username, status, limit, offset)?
            .items)
    }

    /// Paginates `GET /v0/users/{username}/collections?subject_type=2&limit=50&offset=...` until
    /// all real anime collections are retrieved (safely bounded by `max_items`).
    pub fn fetch_all_user_collections(
        &self,
        username: &str,
        status: Option<CollectionStatus>,
        max_items: usize,
    ) -> Result<Vec<BangumiSubject>, TrackerError> {
        if max_items == 0 {
            return Ok(Vec::new());
        }
        const PAGE_SIZE: usize = 50;
        const CONCURRENT_PAGE_WORKERS: usize = 4;

        let first_limit = max_items.min(PAGE_SIZE);
        let first_page = self.fetch_user_collections_page(username, status, first_limit, 0)?;
        let first_count = first_page.items.len();

        let mut all = Vec::new();
        let mut seen_ids = HashSet::new();
        for item in first_page.items {
            if seen_ids.insert(item.id) {
                all.push(item);
                if all.len() >= max_items {
                    return Ok(all);
                }
            }
        }

        if first_count == 0
            || first_count < first_limit
            || (first_page.total > 0 && first_count >= first_page.total as usize)
        {
            return Ok(all);
        }

        if first_page.total == 0 {
            // Mock/minimal responses without `total`: preserve sequential pagination until short page.
            let mut offset = first_count;
            while all.len() < max_items {
                let remaining = max_items.saturating_sub(all.len());
                let req_limit = remaining.min(PAGE_SIZE);
                let page = self.fetch_user_collections_page(username, status, req_limit, offset)?;
                let page_count = page.items.len();
                if page_count == 0 {
                    break;
                }
                for item in page.items {
                    if seen_ids.insert(item.id) {
                        all.push(item);
                        if all.len() >= max_items {
                            break;
                        }
                    }
                }
                offset = offset.saturating_add(page_count);
                if page_count < req_limit {
                    break;
                }
            }
            return Ok(all);
        }

        let target_total = (first_page.total as usize).min(max_items);
        let mut remaining_pages = VecDeque::new();
        let mut offset = first_count;
        let mut idx = 0usize;
        while offset < target_total {
            let lim = (target_total - offset).min(PAGE_SIZE);
            remaining_pages.push_back((idx, offset, lim));
            offset += lim;
            idx += 1;
        }
        if remaining_pages.is_empty() {
            return Ok(all);
        }

        let page_count_total = remaining_pages.len();
        let worker_count = page_count_total.min(CONCURRENT_PAGE_WORKERS);
        let jobs = Mutex::new(remaining_pages);
        let results: Vec<Mutex<Option<Result<UserCollectionsPage, TrackerError>>>> =
            (0..page_count_total).map(|_| Mutex::new(None)).collect();

        std::thread::scope(|scope| {
            for _ in 0..worker_count {
                scope.spawn(|| {
                    loop {
                        let next = jobs.lock().ok().and_then(|mut q| q.pop_front());
                        let Some((slot, page_offset, page_limit)) = next else {
                            break;
                        };
                        let res = self.fetch_user_collections_page(
                            username,
                            status,
                            page_limit,
                            page_offset,
                        );
                        if let Ok(mut guard) = results[slot].lock() {
                            *guard = Some(res);
                        }
                    }
                });
            }
        });

        for slot_res in results {
            let Some(res) = slot_res.into_inner().ok().flatten() else {
                continue;
            };
            let page = res?;
            for item in page.items {
                if seen_ids.insert(item.id) {
                    all.push(item);
                    if all.len() >= max_items {
                        return Ok(all);
                    }
                }
            }
        }

        Ok(all)
    }

    /// `POST {oauth_base}/oauth/access_token` (`grant_type=authorization_code`) — exchanges an
    /// OAuth2 authorization code for a Bangumi access & refresh token pair.
    pub fn exchange_oauth_code(
        &self,
        oauth: &OAuthConfig,
        client_secret: &str,
        code: &str,
    ) -> Result<StoredToken, TrackerError> {
        let client_id = oauth.client_id.trim();
        let redirect_uri = oauth.redirect_uri.trim();
        let client_secret = client_secret.trim();
        let code = code.trim();
        if client_id.is_empty()
            || redirect_uri.is_empty()
            || client_secret.is_empty()
            || code.is_empty()
        {
            return Err(TrackerError::InvalidRequest(
                "OAuth client_id, client_secret, redirect_uri, and code are required".into(),
            ));
        }

        let url = format!(
            "{}/oauth/access_token",
            oauth.oauth_base.trim_end_matches('/')
        );
        let payload = OAuthCodeExchangeRequest {
            grant_type: "authorization_code",
            client_id,
            client_secret,
            code,
            redirect_uri,
        };
        let body = self.post_oauth_json_text(&url, &payload)?;
        parse_oauth_token_response_json(&body)?.into_stored_token()
    }

    /// `POST {oauth_base}/oauth/access_token` (`grant_type=refresh_token`) — exchanges a refresh
    /// token for a fresh Bangumi access token.
    pub fn refresh_oauth_token(
        &self,
        oauth: &OAuthConfig,
        client_secret: &str,
        refresh_token: &str,
    ) -> Result<StoredToken, TrackerError> {
        let client_id = oauth.client_id.trim();
        let redirect_uri = oauth.redirect_uri.trim();
        let client_secret = client_secret.trim();
        let refresh_token = refresh_token.trim();
        if client_id.is_empty()
            || redirect_uri.is_empty()
            || client_secret.is_empty()
            || refresh_token.is_empty()
        {
            return Err(TrackerError::InvalidRequest(
                "OAuth client_id, client_secret, redirect_uri, and refresh_token are required"
                    .into(),
            ));
        }

        let url = format!(
            "{}/oauth/access_token",
            oauth.oauth_base.trim_end_matches('/')
        );
        let payload = OAuthRefreshRequest {
            grant_type: "refresh_token",
            client_id,
            client_secret,
            refresh_token,
            redirect_uri,
        };
        let body = self.post_oauth_json_text(&url, &payload)?;
        let mut token = parse_oauth_token_response_json(&body)?.into_stored_token()?;
        if token.refresh_token.is_none() {
            token.refresh_token = Some(refresh_token.to_owned());
        }
        Ok(token)
    }

    /// `GET /v0/users/-/collections/{subject_id}/episodes` — fetches authenticated user's episode states.
    pub fn fetch_user_episode_collections(
        &self,
        subject_id: u64,
    ) -> Result<Vec<UserEpisodeCollection>, TrackerError> {
        self.require_token()?;
        let url = format!(
            "{}/v0/users/-/collections/{subject_id}/episodes?limit=100&offset=0",
            self.api_base
        );
        let body = self.get_text(&url, Some(subject_id))?;
        parse_user_episodes_json(&body)
    }

    /// `POST /v0/users/-/collections/{subject_id}` — creates or updates a subject's collection status.
    pub fn update_collection(
        &self,
        subject_id: u64,
        request: &CollectionUpdateRequest,
    ) -> Result<(), TrackerError> {
        self.require_token()?;
        let url = format!("{}/v0/users/-/collections/{subject_id}", self.api_base);
        self.post_json(&url, request, Some(subject_id))
    }

    /// `PUT /v0/users/-/collections/-/episodes/{episode_id}` — checks in or updates a single episode.
    pub fn update_episode_collection(
        &self,
        episode_id: u64,
        ep_type: EpisodeCollectionType,
    ) -> Result<(), TrackerError> {
        self.require_token()?;
        let url = format!(
            "{}/v0/users/-/collections/-/episodes/{episode_id}",
            self.api_base
        );
        let req = EpisodeCollectionUpdateRequest::new(ep_type);
        self.put_json(&url, &req, None)
    }

    /// `GET /v0/me` — returns the authenticated Bangumi user's profile.
    pub fn fetch_me(&self) -> Result<BangumiUserProfile, TrackerError> {
        self.require_token()?;
        let url = format!("{}/v0/me", self.api_base);
        let body = self.get_text(&url, None)?;
        parse_user_profile_json(&body)
    }

    fn require_token(&self) -> Result<&str, TrackerError> {
        self.access_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or(TrackerError::Unauthorized)
    }

    fn get_text(&self, url: &str, subject_id: Option<u64>) -> Result<String, TrackerError> {
        let mut req = self
            .agent
            .get(url)
            .header("User-Agent", &self.user_agent)
            .header("Accept", "application/json");
        if let Some(token) = self
            .access_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            req = req.header("Authorization", &format!("Bearer {token}"));
        }

        let mut resp = req.call().map_err(|err| map_ureq_error(err, subject_id))?;
        resp.body_mut()
            .read_to_string()
            .map_err(|err| TrackerError::Network(err.to_string()))
    }

    fn post_json_text<T: Serialize>(&self, url: &str, payload: &T) -> Result<String, TrackerError> {
        let body_bytes = serde_json::to_vec(payload)
            .map_err(|err| TrackerError::InvalidRequest(err.to_string()))?;
        let mut req = self
            .agent
            .post(url)
            .header("User-Agent", &self.user_agent)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json");
        if let Some(token) = self
            .access_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            req = req.header("Authorization", &format!("Bearer {token}"));
        }

        let mut resp = req
            .send(body_bytes.as_slice())
            .map_err(|err| map_ureq_error(err, None))?;
        resp.body_mut()
            .read_to_string()
            .map_err(|err| TrackerError::Network(err.to_string()))
    }

    fn post_json<T: Serialize>(
        &self,
        url: &str,
        payload: &T,
        subject_id: Option<u64>,
    ) -> Result<(), TrackerError> {
        let body_bytes = serde_json::to_vec(payload)
            .map_err(|err| TrackerError::InvalidRequest(err.to_string()))?;
        let mut req = self
            .agent
            .post(url)
            .header("User-Agent", &self.user_agent)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json");
        if let Some(token) = self
            .access_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            req = req.header("Authorization", &format!("Bearer {token}"));
        }

        let _resp = req
            .send(body_bytes.as_slice())
            .map_err(|err| map_ureq_error(err, subject_id))?;
        Ok(())
    }

    fn post_oauth_json_text<T: Serialize>(
        &self,
        url: &str,
        payload: &T,
    ) -> Result<String, TrackerError> {
        let body_bytes = serde_json::to_vec(payload)
            .map_err(|err| TrackerError::InvalidRequest(err.to_string()))?;
        let req = self
            .agent
            .post(url)
            .header("User-Agent", &self.user_agent)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json");

        let mut resp = req.send(body_bytes.as_slice()).map_err(|err| match err {
            ureq::Error::StatusCode(400) => {
                TrackerError::InvalidRequest("OAuth token request rejected (HTTP 400)".into())
            }
            other => map_ureq_error(other, None),
        })?;
        resp.body_mut()
            .read_to_string()
            .map_err(|err| TrackerError::Network(err.to_string()))
    }

    fn put_json<T: Serialize>(
        &self,
        url: &str,
        payload: &T,
        subject_id: Option<u64>,
    ) -> Result<(), TrackerError> {
        let body_bytes = serde_json::to_vec(payload)
            .map_err(|err| TrackerError::InvalidRequest(err.to_string()))?;
        let mut req = self
            .agent
            .put(url)
            .header("User-Agent", &self.user_agent)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json");
        if let Some(token) = self
            .access_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            req = req.header("Authorization", &format!("Bearer {token}"));
        }

        let _resp = req
            .send(body_bytes.as_slice())
            .map_err(|err| map_ureq_error(err, subject_id))?;
        Ok(())
    }
}

fn map_ureq_error(err: ureq::Error, subject_id: Option<u64>) -> TrackerError {
    match err {
        ureq::Error::StatusCode(401 | 403) => TrackerError::Unauthorized,
        ureq::Error::StatusCode(404) => match subject_id {
            Some(id) => TrackerError::NotFound(id),
            None => TrackerError::Network("HTTP 404 Not Found".into()),
        },
        other => TrackerError::Network(other.to_string()),
    }
}

/// Converts a grouped airing calendar into UI-ready [`ScheduleDay`] buckets.
#[must_use]
pub fn calendar_to_schedule_days(calendar: &[(AirDay, Vec<BangumiSubject>)]) -> Vec<ScheduleDay> {
    calendar
        .iter()
        .map(|(day, subjects)| ScheduleDay {
            day: *day,
            items: subjects
                .iter()
                .map(|sub| ScheduleEntry {
                    subject_id: sub.id,
                    title: sub.name.clone(),
                    title_cn: sub.name_cn.clone(),
                    poster_url: sub.images.poster_url.clone(),
                    air_time: sub.air_time.clone().unwrap_or_default(),
                    latest_episode: sub.aired_episodes.max(1),
                    score: sub.score,
                    has_source: false,
                    best_fansub: None,
                })
                .collect(),
        })
        .collect()
}

/// Moves specials to their own number range. A special without a usable number gets its position.
fn number_specials(specials: &mut [EpisodeInfo]) {
    let distinct = |eps: &[EpisodeInfo]| {
        eps.iter()
            .enumerate()
            .all(|(i, ep)| ep.number > 0.0 && eps[..i].iter().all(|prev| prev.number != ep.number))
    };
    let keep = distinct(specials);
    for (i, ep) in specials.iter_mut().enumerate() {
        let n = if keep { ep.number } else { (i + 1) as f32 };
        ep.number = special_episode_number(n);
    }
}

/// Relations worth showing, in display order. Character cameos and crossovers are noise.
const SHOWN_RELATIONS: [&str; 9] = [
    "前传",
    "续集",
    "主线故事",
    "番外篇",
    "衍生",
    "总集篇",
    "全集",
    "不同演绎",
    "相同世界观",
];

/// Parses `GET /v0/subjects/{id}/subjects`, keeping related anime only.
pub fn parse_related_subjects_json(json: &str) -> Result<Vec<RelatedSubject>, TrackerError> {
    #[derive(Deserialize)]
    struct Raw {
        id: u64,
        #[serde(rename = "type", default)]
        subject_type: u8,
        #[serde(default)]
        name: String,
        #[serde(default)]
        name_cn: String,
        #[serde(default)]
        relation: String,
        #[serde(default)]
        images: Option<RawImages>,
    }
    let raw: Vec<Raw> =
        serde_json::from_str(json).map_err(|err| TrackerError::InvalidResponse(err.to_string()))?;
    let mut related: Vec<(usize, RelatedSubject)> = raw
        .into_iter()
        .filter(|item| item.subject_type == BANGUMI_SUBJECT_TYPE_ANIME)
        .filter_map(|item| {
            let order = SHOWN_RELATIONS.iter().position(|r| *r == item.relation)?;
            Some((
                order,
                RelatedSubject {
                    id: item.id,
                    name: item.name,
                    name_cn: item.name_cn,
                    relation: item.relation,
                    images: item.images.unwrap_or_default().into_domain(None),
                },
            ))
        })
        .collect();
    related.sort_by_key(|(order, _)| *order);
    Ok(related.into_iter().map(|(_, item)| item).collect())
}

/// Merges authenticated episode collection progress into a subject's episode list.
pub fn apply_user_episode_collections(
    episodes: &mut [EpisodeInfo],
    user_eps: &[UserEpisodeCollection],
) {
    for ep in episodes {
        if let Some(found) = user_eps.iter().find(|u| u.episode.id == ep.id) {
            if found.collection_type == EpisodeCollectionType::Watched {
                ep.status = EpisodeStatus::Watched;
            } else if ep.status == EpisodeStatus::Watched {
                ep.status = EpisodeStatus::Unwatched;
            }
        }
    }
}

/// Recalculates `total_episodes`, `aired_episodes`, and `watched_episodes` from `episodes`.
pub fn recalculate_subject_episode_counts(subject: &mut BangumiSubject, episodes: &[EpisodeInfo]) {
    if episodes.is_empty() {
        return;
    }
    if subject.total_episodes == 0 {
        subject.total_episodes = episodes.len() as u32;
    }
    let watched = episodes
        .iter()
        .filter(|e| e.status == EpisodeStatus::Watched)
        .count() as u32;
    let aired = episodes
        .iter()
        .filter(|e| e.status != EpisodeStatus::Unaired)
        .count() as u32;
    subject.watched_episodes = watched;
    subject.aired_episodes = aired.max(watched);
}

// ============================================================================
// Pure JSON Parsers (unit-testable with realistic Bangumi v0 fixtures)
// ============================================================================

/// Parses the JSON payload of `GET /calendar`.
pub fn parse_calendar_json(json: &str) -> Result<Vec<(AirDay, Vec<BangumiSubject>)>, TrackerError> {
    let raw: Vec<RawCalendarDay> =
        serde_json::from_str(json).map_err(|err| TrackerError::InvalidResponse(err.to_string()))?;

    let mut days = Vec::with_capacity(raw.len());
    for entry in raw {
        let Some(air_day) = AirDay::from_iso_weekday(entry.weekday.id) else {
            continue;
        };
        let subjects = entry
            .items
            .into_iter()
            .map(|item| item.into_domain(Some(air_day)))
            .collect();
        days.push((air_day, subjects));
    }
    days.sort_by_key(|(day, _)| day.iso_weekday());
    Ok(days)
}

/// Parses the JSON payload of `POST /v0/search/subjects`.
pub fn parse_search_response_json(json: &str) -> Result<SearchResult, TrackerError> {
    let raw: RawPaginated<RawSubject> =
        serde_json::from_str(json).map_err(|err| TrackerError::InvalidResponse(err.to_string()))?;
    Ok(SearchResult {
        items: raw
            .data
            .into_iter()
            .map(|item| item.into_domain(None))
            .collect(),
        total: raw.total,
        limit: raw.limit,
        offset: raw.offset,
    })
}

/// Parses the JSON payload of `GET /v0/subjects/{id}`.
pub fn parse_subject_json(json: &str) -> Result<BangumiSubject, TrackerError> {
    let raw: RawSubject =
        serde_json::from_str(json).map_err(|err| TrackerError::InvalidResponse(err.to_string()))?;
    Ok(raw.into_domain(None))
}

/// Parses the JSON payload of `GET /v0/episodes?subject_id={id}`.
pub fn parse_episodes_json(json: &str) -> Result<Vec<EpisodeInfo>, TrackerError> {
    let raw: RawPaginated<RawEpisode> =
        serde_json::from_str(json).map_err(|err| TrackerError::InvalidResponse(err.to_string()))?;
    let mut episodes: Vec<EpisodeInfo> = raw
        .data
        .into_iter()
        .enumerate()
        .map(|(idx, ep)| ep.into_domain(idx as u32 + 1))
        .collect();
    episodes.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.number.total_cmp(&b.number))
    });
    Ok(episodes)
}

/// Parses the paginated JSON payload of `GET /v0/users/{username}/collections`.
pub fn parse_user_collections_page_json(json: &str) -> Result<UserCollectionsPage, TrackerError> {
    let raw: RawPaginated<RawUserCollection> =
        serde_json::from_str(json).map_err(|err| TrackerError::InvalidResponse(err.to_string()))?;
    let items: Vec<BangumiSubject> = raw
        .data
        .into_iter()
        .filter_map(RawUserCollection::into_domain)
        .collect();
    Ok(UserCollectionsPage {
        items,
        total: raw.total,
        limit: raw.limit,
        offset: raw.offset,
    })
}

/// Parses the JSON payload of `GET /v0/users/{username}/collections`.
pub fn parse_user_collections_json(json: &str) -> Result<Vec<BangumiSubject>, TrackerError> {
    Ok(parse_user_collections_page_json(json)?.items)
}

/// Parses the JSON payload of `POST {oauth_base}/oauth/access_token`.
pub fn parse_oauth_token_response_json(json: &str) -> Result<OAuthTokenResponse, TrackerError> {
    let parsed: OAuthTokenResponse =
        serde_json::from_str(json).map_err(|err| TrackerError::InvalidResponse(err.to_string()))?;
    if parsed.access_token.trim().is_empty() {
        return Err(TrackerError::InvalidResponse(
            "OAuth token response missing access_token".into(),
        ));
    }
    Ok(parsed)
}

/// Parses the JSON payload of `GET /v0/users/-/collections/{subject_id}/episodes`.
pub fn parse_user_episodes_json(json: &str) -> Result<Vec<UserEpisodeCollection>, TrackerError> {
    let raw: RawPaginated<RawUserEpisodeCollection> =
        serde_json::from_str(json).map_err(|err| TrackerError::InvalidResponse(err.to_string()))?;
    Ok(raw
        .data
        .into_iter()
        .enumerate()
        .map(|(idx, item)| {
            let collection_type = EpisodeCollectionType::from_u8(item.collection_type)
                .unwrap_or(EpisodeCollectionType::Unwatched);
            let mut ep = item.episode.into_domain(idx as u32 + 1);
            ep.status = collection_type.to_episode_status();
            UserEpisodeCollection {
                episode: ep,
                collection_type,
            }
        })
        .collect())
}

/// Parses the JSON payload of `GET /v0/me`.
pub fn parse_user_profile_json(json: &str) -> Result<BangumiUserProfile, TrackerError> {
    let raw: RawUserProfile =
        serde_json::from_str(json).map_err(|err| TrackerError::InvalidResponse(err.to_string()))?;
    Ok(BangumiUserProfile {
        id: raw.id,
        username: raw.username,
        nickname: raw.nickname,
        avatar_url: raw
            .avatar
            .and_then(|a| a.large.or(a.medium).or(a.small))
            .filter(|s| !s.is_empty()),
    })
}

// ============================================================================
// Raw Bangumi Wire DTOs
// ============================================================================

#[derive(Debug, Serialize)]
struct OAuthCodeExchangeRequest<'a> {
    grant_type: &'a str,
    client_id: &'a str,
    client_secret: &'a str,
    code: &'a str,
    redirect_uri: &'a str,
}

#[derive(Debug, Serialize)]
struct OAuthRefreshRequest<'a> {
    grant_type: &'a str,
    client_id: &'a str,
    client_secret: &'a str,
    refresh_token: &'a str,
    redirect_uri: &'a str,
}

#[derive(Debug, Deserialize)]
struct RawPaginated<T> {
    #[serde(default = "Vec::new")]
    data: Vec<T>,
    #[serde(default)]
    total: u32,
    #[serde(default)]
    limit: u32,
    #[serde(default)]
    offset: u32,
}

#[derive(Debug, Deserialize)]
struct RawCalendarDay {
    weekday: RawWeekday,
    #[serde(default)]
    items: Vec<RawSubject>,
}

#[derive(Debug, Deserialize)]
struct RawWeekday {
    id: u8,
}

#[derive(Debug, Default, Deserialize)]
struct RawImages {
    #[serde(default)]
    large: Option<String>,
    #[serde(default)]
    common: Option<String>,
    #[serde(default)]
    medium: Option<String>,
    #[serde(default)]
    small: Option<String>,
    #[serde(default)]
    grid: Option<String>,
}

impl RawImages {
    fn into_domain(self, fallback_image: Option<String>) -> SubjectImages {
        let large = self.large.map(normalize_bgm_cover_url);
        let common = self.common.map(normalize_bgm_cover_url);
        let medium = self.medium.map(normalize_bgm_cover_url);
        let small = self.small.map(normalize_bgm_cover_url);
        let grid = self.grid.map(normalize_bgm_cover_url);
        let fallback = fallback_image.map(normalize_bgm_cover_url);

        // On Bangumi v0 search API, `common` is `/r/400/pic/cover/l/...` (fast & crisp 400px),
        // whereas on `/calendar`, `large` is full-res `/pic/cover/l/...` and `common` is 150px.
        let fast_hd_common = common.as_ref().filter(|u| u.contains("/r/400/")).cloned();

        let poster_url = fast_hd_common
            .or_else(|| large.clone())
            .or_else(|| common.clone())
            .or_else(|| medium.clone())
            .or(fallback)
            .or_else(|| small.clone())
            .or(grid)
            .unwrap_or_default();
        let thumbnail_url = medium.or(small).or(common);
        SubjectImages {
            poster_url,
            backdrop_url: large,
            thumbnail_url,
        }
    }
}

fn normalize_bgm_cover_url(url: String) -> String {
    if let Some(rest) = url.strip_prefix("http://lain.bgm.tv/") {
        format!("https://lain.bgm.tv/{rest}")
    } else if let Some(rest) = url.strip_prefix("http://")
        && rest.starts_with("bgm.tv/")
    {
        format!("https://{rest}")
    } else {
        url
    }
}

#[derive(Debug, Default, Deserialize)]
struct RawRating {
    #[serde(default)]
    score: Option<f32>,
    #[serde(default)]
    rank: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct RawTag {
    name: String,
    #[serde(default)]
    count: u32,
}

#[derive(Debug, Deserialize)]
struct RawInfoboxItem {
    key: String,
    value: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct RawSubject {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    name_cn: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    short_summary: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    air_date: Option<String>,
    #[serde(default)]
    air_weekday: Option<u8>,
    #[serde(default)]
    eps: Option<u32>,
    #[serde(default)]
    eps_count: Option<u32>,
    #[serde(default)]
    total_episodes: Option<u32>,
    #[serde(default)]
    score: Option<f32>,
    #[serde(default)]
    rank: Option<u32>,
    #[serde(default)]
    rating: Option<RawRating>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    images: Option<RawImages>,
    #[serde(default)]
    tags: Vec<RawTag>,
    #[serde(default)]
    meta_tags: Vec<String>,
    #[serde(default)]
    infobox: Vec<RawInfoboxItem>,
}

impl RawSubject {
    fn into_domain(self, default_air_day: Option<AirDay>) -> BangumiSubject {
        let summary = if !self.summary.trim().is_empty() {
            self.summary
        } else {
            self.short_summary
        };

        let score = self
            .score
            .or_else(|| self.rating.as_ref().and_then(|r| r.score))
            .unwrap_or(0.0);
        let rank = self
            .rank
            .or_else(|| self.rating.as_ref().and_then(|r| r.rank))
            .filter(|&r| r > 0);

        let air_date = self
            .date
            .or(self.air_date)
            .map(|d| d.trim().to_owned())
            .unwrap_or_default();
        let air_day = default_air_day
            .or_else(|| self.air_weekday.and_then(AirDay::from_iso_weekday))
            .or_else(|| extract_air_day_from_infobox(&self.infobox));
        let studio = extract_studio_from_infobox(&self.infobox);

        let total_episodes = self
            .total_episodes
            .filter(|&n| n > 0)
            .or_else(|| self.eps.filter(|&n| n > 0))
            .or(self.eps_count)
            .unwrap_or(0);

        let mut tags = self.tags;
        tags.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
        let mut tag_names: Vec<String> = Vec::with_capacity(14);
        for t in tags {
            let trimmed = t.name.trim();
            if !trimmed.is_empty() && !tag_names.iter().any(|existing| existing == trimmed) {
                tag_names.push(trimmed.to_owned());
                if tag_names.len() >= 12 {
                    break;
                }
            }
        }
        for mt in self.meta_tags {
            let trimmed = mt.trim();
            if !trimmed.is_empty() && !tag_names.iter().any(|existing| existing == trimmed) {
                tag_names.push(trimmed.to_owned());
                if tag_names.len() >= 16 {
                    break;
                }
            }
        }

        let images = self.images.unwrap_or_default().into_domain(self.image);

        let season_number = season_from_titles(&self.name_cn, &self.name).unwrap_or(1);

        BangumiSubject {
            id: self.id,
            name: self.name,
            name_cn: self.name_cn,
            summary,
            score,
            rank,
            air_date,
            air_day,
            air_time: None,
            total_episodes,
            aired_episodes: total_episodes,
            watched_episodes: 0,
            season_number,
            studio,
            tags: tag_names,
            images,
            collection: None,
            user_rate: None,
            user_comment: None,
            user_tags: Vec::new(),
            specials: Vec::new(),
            related: Vec::new(),
            episodes: Vec::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawEpisode {
    id: u64,
    #[serde(default)]
    subject_id: u64,
    #[serde(default)]
    ep: Option<f32>,
    #[serde(default)]
    sort: Option<f32>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    name_cn: String,
    #[serde(default)]
    airdate: String,
    #[serde(default)]
    duration: String,
    #[serde(default)]
    duration_seconds: Option<u32>,
}

impl RawEpisode {
    fn into_domain(self, fallback_order: u32) -> EpisodeInfo {
        let number = self
            .ep
            .filter(|&n| n > 0.0)
            .or(self.sort)
            .unwrap_or(fallback_order as f32);
        let sort_order = self
            .sort
            .filter(|&s| s >= 0.0)
            .map(|s| s.round() as u32)
            .filter(|&s| s > 0)
            .unwrap_or(fallback_order);

        let duration_secs = self
            .duration_seconds
            .filter(|&s| s > 0)
            .or_else(|| parse_duration_secs(&self.duration));

        let air_date = (!self.airdate.trim().is_empty()).then_some(self.airdate);

        EpisodeInfo {
            id: self.id,
            subject_id: self.subject_id,
            number,
            sort_order,
            name: self.name,
            name_cn: self.name_cn,
            air_date,
            duration_secs,
            thumbnail_url: None,
            status: EpisodeStatus::Unwatched,
            download_progress: None,
            local_path: None,
            resume_position_secs: None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawUserCollection {
    subject_id: u64,
    #[serde(rename = "type")]
    collection_type: u8,
    #[serde(default)]
    ep_status: u32,
    #[serde(default)]
    rate: u8,
    #[serde(default)]
    comment: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    subject: Option<RawSubject>,
}

impl RawUserCollection {
    fn into_domain(self) -> Option<BangumiSubject> {
        let status = CollectionStatus::from_bangumi_type_id(self.collection_type)?;
        let mut subject = match self.subject {
            Some(raw) => raw.into_domain(None),
            None => BangumiSubject {
                id: self.subject_id,
                name: format!("Subject #{}", self.subject_id),
                name_cn: String::new(),
                summary: String::new(),
                score: 0.0,
                rank: None,
                air_date: String::new(),
                air_day: None,
                air_time: None,
                total_episodes: 0,
                aired_episodes: self.ep_status,
                watched_episodes: self.ep_status,
                season_number: 1,
                studio: None,
                tags: Vec::new(),
                images: SubjectImages::default(),
                collection: Some(status),
                user_rate: None,
                user_comment: None,
                user_tags: Vec::new(),
                specials: Vec::new(),
                related: Vec::new(),
                episodes: Vec::new(),
            },
        };
        subject.id = self.subject_id;
        subject.collection = Some(status);
        subject.watched_episodes = self.ep_status;
        subject.user_rate = (self.rate > 0).then_some(self.rate);
        subject.user_comment = self.comment.filter(|c| !c.trim().is_empty());
        subject.user_tags = self.tags;
        if subject.aired_episodes < self.ep_status {
            subject.aired_episodes = self.ep_status;
        }
        Some(subject)
    }
}

#[derive(Debug, Deserialize)]
struct RawUserEpisodeCollection {
    episode: RawEpisode,
    #[serde(rename = "type")]
    collection_type: u8,
}

#[derive(Debug, Deserialize)]
struct RawUserProfile {
    id: u64,
    username: String,
    #[serde(default)]
    nickname: String,
    #[serde(default)]
    avatar: Option<RawImages>,
}

fn extract_studio_from_infobox(infobox: &[RawInfoboxItem]) -> Option<String> {
    const STUDIO_KEYS: &[&str] = &["动画制作", "動畫製作", "制作", "Studio"];
    for key in STUDIO_KEYS {
        if let Some(item) = infobox.iter().find(|i| i.key == *key)
            && let Some(val) = infobox_value_to_string(&item.value)
        {
            return Some(val);
        }
    }
    None
}

fn extract_air_day_from_infobox(infobox: &[RawInfoboxItem]) -> Option<AirDay> {
    let item = infobox
        .iter()
        .find(|i| matches!(i.key.as_str(), "放送星期" | "播放星期" | "Weekday"))?;
    let text = infobox_value_to_string(&item.value)?;
    if text.contains("一") || text.eq_ignore_ascii_case("monday") {
        Some(AirDay::Monday)
    } else if text.contains("二") || text.eq_ignore_ascii_case("tuesday") {
        Some(AirDay::Tuesday)
    } else if text.contains("三") || text.eq_ignore_ascii_case("wednesday") {
        Some(AirDay::Wednesday)
    } else if text.contains("四") || text.eq_ignore_ascii_case("thursday") {
        Some(AirDay::Thursday)
    } else if text.contains("五") || text.eq_ignore_ascii_case("friday") {
        Some(AirDay::Friday)
    } else if text.contains("六") || text.eq_ignore_ascii_case("saturday") {
        Some(AirDay::Saturday)
    } else if text.contains("日") || text.contains("天") || text.eq_ignore_ascii_case("sunday") {
        Some(AirDay::Sunday)
    } else {
        None
    }
}

fn infobox_value_to_string(val: &serde_json::Value) -> Option<String> {
    match val {
        serde_json::Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        serde_json::Value::Array(arr) => {
            let joined: Vec<String> = arr
                .iter()
                .filter_map(|elem| match elem {
                    serde_json::Value::String(s) => Some(s.trim().to_owned()),
                    serde_json::Value::Object(map) => map
                        .get("v")
                        .and_then(serde_json::Value::as_str)
                        .map(|s| s.trim().to_owned()),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .collect();
            (!joined.is_empty()).then(|| joined.join(" / "))
        }
        _ => None,
    }
}

fn parse_duration_secs(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains(':') {
        let parts: Vec<u32> = trimmed
            .split(':')
            .filter_map(|p| p.trim().parse::<u32>().ok())
            .collect();
        return match parts.as_slice() {
            [h, m, s] => Some(h * 3600 + m * 60 + s),
            [m, s] => Some(m * 60 + s),
            _ => None,
        };
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(mins) = lower
        .strip_suffix("min")
        .or_else(|| lower.strip_suffix('m'))
        .and_then(|n| n.trim().parse::<u32>().ok())
    {
        return Some(mins * 60);
    }
    if let Some(secs) = lower
        .strip_suffix('s')
        .and_then(|n| n.trim().parse::<u32>().ok())
    {
        return Some(secs);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener};

    #[test]
    fn ipv4_preferred_resolver_orders_ipv4_before_ipv6_preserving_fallback() {
        let mut input =
            ResolvedSocketAddrs::from_fn(|_| SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0));
        let v6_a = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 443);
        let v4_a = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(28, 0, 3, 217)), 443);
        let v6_b = SocketAddr::new(IpAddr::V6("fc00::3bf".parse().unwrap()), 443);
        let v4_b = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 443);
        input.push(v6_a);
        input.push(v4_a);
        input.push(v6_b);
        input.push(v4_b);

        let resolver = Ipv4PreferredResolver::default();
        let ordered = prioritize_ipv4_addrs(&input, resolver.empty());
        let ordered_vec: Vec<SocketAddr> = ordered.iter().copied().collect();
        assert_eq!(ordered_vec, vec![v4_a, v4_b, v6_a, v6_b]);
    }

    #[test]
    fn fetch_all_user_collections_concurrent_pagination_preserves_order_and_dedups() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let addr = listener.local_addr().expect("local addr");

        let server = std::thread::spawn(move || {
            // Expect 3 pages: offset 0 (50 items), offset 50 (50 items), offset 100 (20 items) => total 120.
            for _ in 0..3 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                std::thread::spawn(move || {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let offset: usize = req
                        .split("offset=")
                        .nth(1)
                        .and_then(|s| s.split(['&', ' ', '\r', '\n']).next())
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    let total = 120usize;
                    let count = total.saturating_sub(offset).min(50);
                    let mut items = Vec::with_capacity(count);
                    for i in 0..count {
                        let id = if offset == 50 && i == 0 {
                            1 // intentional duplicate of first item to verify dedup
                        } else {
                            offset + i + 1
                        };
                        items.push(format!(
                            r#"{{"subject_id":{id},"type":3,"ep_status":1,"subject":{{"id":{id},"name":"Anime {id}","name_cn":"动画 {id}","eps":12}}}}"#
                        ));
                    }
                    let body = format!(
                        r#"{{"data":[{}],"total":{total},"limit":50,"offset":{offset}}}"#,
                        items.join(",")
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                });
            }
        });

        let client = BangumiClient::new(BangumiClientConfig {
            api_base: format!("http://{addr}"),
            access_token: Some("test-token".into()),
            ..BangumiClientConfig::default()
        });
        let items = client
            .fetch_all_user_collections("test_user", None, 500)
            .expect("fetch paginated collections");
        let _ = server.join();

        assert_eq!(items.len(), 119);
        assert_eq!(items[0].id, 1);
        assert_eq!(items[49].id, 50);
        assert_eq!(items[50].id, 52);
        assert_eq!(items[118].id, 120);
    }
}
