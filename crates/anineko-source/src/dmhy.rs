//! DMHY (`share.dmhy.org`) RSS search provider and pure-Rust feed parser.

use std::time::Duration;

use anineko_core::{MediaSourceItem, SourceProtocol, parse_anime_title};
use url::Url;

use crate::xml::{
    extract_info_hash_from_magnet, extract_info_hash_from_url, extract_rss_items,
    parse_human_size_bytes,
};
use crate::{DEFAULT_SOURCE_USER_AGENT, MediaSourceProvider, SourceError, SourceQuery};

/// Default DMHY origin.
pub const DEFAULT_DMHY_BASE: &str = "https://share.dmhy.org";

/// DMHY RSS provider (`GET /topics/rss/rss.xml?keyword=<keyword>`).
#[derive(Clone)]
pub struct DmhyProvider {
    agent: ureq::Agent,
    base_url: String,
    user_agent: String,
}

impl std::fmt::Debug for DmhyProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DmhyProvider")
            .field("base_url", &self.base_url)
            .finish()
    }
}

impl Default for DmhyProvider {
    fn default() -> Self {
        Self::new(DEFAULT_DMHY_BASE)
    }
}

impl DmhyProvider {
    #[must_use]
    pub fn new(base_url: impl Into<String>) -> Self {
        let cfg = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .build();
        Self {
            agent: ureq::Agent::new_with_config(cfg),
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            user_agent: DEFAULT_SOURCE_USER_AGENT.to_owned(),
        }
    }

    /// Builds the DMHY RSS search URL for `keyword`.
    pub fn build_search_url(&self, keyword: &str) -> Result<String, SourceError> {
        let mut url = Url::parse(&format!("{}/topics/rss/rss.xml", self.base_url))
            .map_err(|err| SourceError::Network(err.to_string()))?;
        url.query_pairs_mut().append_pair("keyword", keyword);
        Ok(url.into())
    }
}

impl MediaSourceProvider for DmhyProvider {
    fn provider_id(&self) -> &'static str {
        "dmhy"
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
        parse_dmhy_rss(&xml)
    }
}

/// Parses a DMHY RSS XML feed into structured [`MediaSourceItem`] candidates.
pub fn parse_dmhy_rss(xml: &str) -> Result<Vec<MediaSourceItem>, SourceError> {
    let items = extract_rss_items(xml)?;
    let mut results = Vec::with_capacity(items.len());

    for (idx, item) in items.iter().enumerate() {
        let Some(title) = item.child_text("title") else {
            continue;
        };

        let enclosure = item.child("enclosure");
        let enclosure_url = enclosure
            .and_then(|e| e.attr("url"))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let item_link = item.child_text("link");

        let uri = enclosure_url
            .map(str::to_owned)
            .or_else(|| item_link.clone())
            .unwrap_or_default();

        if uri.is_empty() {
            continue;
        }

        let info_hash =
            extract_info_hash_from_magnet(&uri).or_else(|| extract_info_hash_from_url(&uri));

        let enclosure_len = enclosure
            .and_then(|e| e.attr("length"))
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|&n| n > 0);
        let desc_size = item
            .child_text("description")
            .as_deref()
            .and_then(parse_human_size_bytes);
        let file_size_bytes = enclosure_len.or(desc_size);

        let published_at = item.child_text("pubDate");
        let parsed = parse_anime_title(&title);

        let id = info_hash
            .as_ref()
            .map(|h| format!("dmhy:{h}"))
            .unwrap_or_else(|| format!("dmhy:{idx}"));

        results.push(MediaSourceItem {
            id,
            provider: "dmhy".to_owned(),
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
        });
    }

    Ok(results)
}
