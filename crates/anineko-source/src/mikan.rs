//! Mikan Project (`mikanani.me`) RSS search provider and pure-Rust feed parser.

use anineko_core::{MediaSourceItem, SourceProtocol, parse_anime_title};
use url::Url;

use crate::http::default_source_agent;
use crate::xml::{extract_info_hash_from_url, extract_rss_items};
use crate::{DEFAULT_SOURCE_USER_AGENT, MediaSourceProvider, SourceError, SourceQuery};

/// Default Mikan Project origin.
pub const DEFAULT_MIKAN_BASE: &str = "https://mikanani.me";

/// Mikan Project RSS provider (`GET /RSS/Search?searchstr=<keyword>`).
#[derive(Clone)]
pub struct MikanProvider {
    id: String,
    name: String,
    agent: ureq::Agent,
    base_url: String,
    tier: u8,
    tags: Vec<String>,
    user_agent: String,
}

impl std::fmt::Debug for MikanProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MikanProvider")
            .field("id", &self.id)
            .field("base_url", &self.base_url)
            .finish()
    }
}

impl Default for MikanProvider {
    fn default() -> Self {
        Self::new(DEFAULT_MIKAN_BASE)
    }
}

impl MikanProvider {
    #[must_use]
    pub fn new(base_url: impl Into<String>) -> Self {
        Self::with_meta("mikan", "mikan", base_url, 2, Vec::new())
    }

    #[must_use]
    pub fn with_meta(
        id: impl Into<String>,
        name: impl Into<String>,
        base_url: impl Into<String>,
        tier: u8,
        tags: Vec<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            agent: default_source_agent(),
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            tier,
            tags,
            user_agent: DEFAULT_SOURCE_USER_AGENT.to_owned(),
        }
    }

    #[must_use]
    pub fn with_agent(mut self, agent: ureq::Agent) -> Self {
        self.agent = agent;
        self
    }

    /// Builds the Mikan RSS search URL for `keyword`.
    pub fn build_search_url(&self, keyword: &str) -> Result<String, SourceError> {
        let mut url = Url::parse(&format!("{}/RSS/Search", self.base_url))
            .map_err(|err| SourceError::Network(err.to_string()))?;
        url.query_pairs_mut().append_pair("searchstr", keyword);
        Ok(url.into())
    }
}

impl MediaSourceProvider for MikanProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let url = self.build_search_url(&query.keyword)?;
        let mut resp = self
            .agent
            .get(&url)
            .header("User-Agent", &self.user_agent)
            .header("Accept", "application/rss+xml, application/xml, text/xml")
            .call()
            .map_err(|err| SourceError::Network(err.to_string()))?;
        let xml = resp
            .body_mut()
            .read_to_string()
            .map_err(|err| SourceError::Network(err.to_string()))?;
        let mut items = parse_mikan_rss(&xml)?;
        for (idx, item) in items.iter_mut().enumerate() {
            item.provider = self.name.clone();
            item.tier = Some(self.tier);
            item.tags = self.tags.clone();
            item.id = item
                .info_hash
                .as_ref()
                .map(|h| format!("{}:{h}", self.id))
                .unwrap_or_else(|| format!("{}:{idx}", self.id));
        }
        Ok(items)
    }
}

/// Parses a Mikan Project RSS XML feed into structured [`MediaSourceItem`] candidates.
pub fn parse_mikan_rss(xml: &str) -> Result<Vec<MediaSourceItem>, SourceError> {
    let items = extract_rss_items(xml)?;
    let mut results = Vec::with_capacity(items.len());

    for (idx, item) in items.iter().enumerate() {
        let Some(title) = item.child_text("title") else {
            continue;
        };

        let enclosure = item.child("enclosure");
        let torrent_node = item.child("torrent");

        let enclosure_url = enclosure.and_then(|e| e.attr("url")).map(str::trim);
        let torrent_link = torrent_node
            .and_then(|t| t.child_text("link"))
            .map(|s| s.trim().to_owned());
        let item_link = item.child_text("link");
        let guid = item.child_text("guid");

        let uri = enclosure_url
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| torrent_link.filter(|s| !s.is_empty()))
            .or_else(|| item_link.clone())
            .unwrap_or_default();

        if uri.is_empty() {
            continue;
        }

        let info_hash = extract_info_hash_from_url(&uri)
            .or_else(|| guid.as_deref().and_then(extract_info_hash_from_url))
            .or_else(|| item_link.as_deref().and_then(extract_info_hash_from_url));

        let enclosure_len = enclosure
            .and_then(|e| e.attr("length"))
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|&n| n > 0);
        let torrent_len = torrent_node
            .and_then(|t| t.child_text("contentLength"))
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&n| n > 0);
        let file_size_bytes = enclosure_len.or(torrent_len);

        let published_at = torrent_node
            .and_then(|t| t.child_text("pubDate"))
            .or_else(|| item.child_text("pubDate"));

        let parsed = parse_anime_title(&title);

        let id = info_hash
            .as_ref()
            .map(|h| format!("mikan:{h}"))
            .unwrap_or_else(|| format!("mikan:{idx}"));

        results.push(MediaSourceItem {
            id,
            provider: "mikan".to_owned(),
            title,
            protocol: SourceProtocol::BitTorrent,
            uri,
            info_hash,
            fansub_group: parsed.fansub_group,
            episode: parsed.episode,
            resolution: parsed.resolution,
            video_codec: parsed.video_codec,
            subtitle_tags: parsed.subtitle_tags,
            file_size_bytes,
            seeders: None,
            leechers: None,
            published_at,
            quality_score: 0,
            score_reasons: Vec::new(),
            referer: None,
            user_agent: None,
            http_headers: Vec::new(),
            tier: Some(2),
            tags: Vec::new(),
        });
    }

    Ok(results)
}
