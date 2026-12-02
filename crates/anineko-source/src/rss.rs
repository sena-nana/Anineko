//! Generic RSS / Atom media source provider (supporting Animeko `factoryId: "rss"`
//! feeds, template search URLs, and static RSS feeds with keyword filtering).

use anineko_core::{MediaSourceItem, SourceProtocol, parse_anime_title};

use crate::http::{
    default_source_agent, encode_url_component, expand_url_template, http_get_text,
    title_loosely_matches,
};
use crate::xml::{
    extract_info_hash_from_magnet, extract_info_hash_from_url, extract_rss_items,
    parse_human_size_bytes, parse_xml,
};
use crate::{DEFAULT_SOURCE_USER_AGENT, MediaSourceProvider, SourceError, SourceQuery};

/// Generic RSS / Atom source supporting both parameterized search templates
/// (`{keyword}` / `@keyword`) and static subscription feeds.
#[derive(Clone)]
pub struct GenericRssProvider {
    id: String,
    name: String,
    feed_url: String,
    tier: u8,
    tags: Vec<String>,
    agent: ureq::Agent,
}

impl std::fmt::Debug for GenericRssProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GenericRssProvider")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("feed_url", &self.feed_url)
            .finish()
    }
}

impl GenericRssProvider {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        feed_url: impl Into<String>,
        tier: u8,
        tags: Vec<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            feed_url: feed_url.into(),
            tier,
            tags,
            agent: default_source_agent(),
        }
    }

    #[must_use]
    pub fn with_agent(mut self, agent: ureq::Agent) -> Self {
        self.agent = agent;
        self
    }

    fn is_templated(&self) -> bool {
        self.feed_url.contains("{keyword}")
            || self.feed_url.contains("@keyword")
            || self.feed_url.contains("{searchKey}")
    }
}

impl MediaSourceProvider for GenericRssProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let templated = self.is_templated();
        let target_url = if templated {
            expand_url_template(
                &self.feed_url,
                &query.keyword,
                query.episode,
                query.subject_id,
            )
        } else {
            self.feed_url.clone()
        };

        let xml = http_get_text(
            &self.agent,
            &target_url,
            DEFAULT_SOURCE_USER_AGENT,
            None,
            &[],
        )?;

        let mut items =
            parse_generic_rss_or_atom(&xml, &self.id, &self.name, self.tier, &self.tags)?;
        if !templated && !query.keyword.trim().is_empty() {
            items.retain(|item| title_loosely_matches(&item.title, &query.keyword));
        }
        Ok(items)
    }
}

/// Fetches and parses an RSS/Atom feed directly without keyword filtering (used by auto-follow rules).
pub fn fetch_rss_feed_with_agent(
    feed_url: &str,
    provider_id: &str,
    provider_name: &str,
    agent: &ureq::Agent,
) -> Result<Vec<MediaSourceItem>, SourceError> {
    let xml = http_get_text(agent, feed_url, DEFAULT_SOURCE_USER_AGENT, None, &[])?;
    parse_generic_rss_or_atom(&xml, provider_id, provider_name, 2, &[])
}

/// Parses either RSS 2.0 (`<channel><item>`) or Atom (`<feed><entry>`) into [`MediaSourceItem`]s.
pub fn parse_generic_rss_or_atom(
    xml: &str,
    provider_id: &str,
    provider_name: &str,
    tier: u8,
    tags: &[String],
) -> Result<Vec<MediaSourceItem>, SourceError> {
    if let Ok(rss_items) = extract_rss_items(xml) {
        let mut results = Vec::with_capacity(rss_items.len());
        for (idx, item) in rss_items.iter().enumerate() {
            let Some(title) = item.child_text("title") else {
                continue;
            };
            let enclosure = item.child("enclosure");
            let enclosure_url = enclosure
                .and_then(|e| e.attr("url"))
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let item_link = item.child_text("link");
            let torrent_link = item
                .child("torrent")
                .and_then(|t| t.child_text("link"))
                .filter(|s| !s.is_empty());
            let uri = enclosure_url
                .map(str::to_owned)
                .or(torrent_link)
                .or_else(|| item_link.clone())
                .unwrap_or_default();
            if uri.is_empty() {
                continue;
            }
            let explicit_hash = item
                .child_text("infoHash")
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit()));
            let seeders = item
                .child_text("seeders")
                .and_then(|s| s.trim().parse::<u32>().ok());
            let leechers = item
                .child_text("leechers")
                .and_then(|s| s.trim().parse::<u32>().ok());
            let file_size_bytes = enclosure
                .and_then(|e| e.attr("length"))
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|&n| n > 0)
                .or_else(|| {
                    item.child_text("size")
                        .as_deref()
                        .and_then(parse_human_size_bytes)
                })
                .or_else(|| {
                    item.child_text("description")
                        .as_deref()
                        .and_then(parse_human_size_bytes)
                });
            let published_at = item.child_text("pubDate");
            results.push(build_feed_item(
                provider_id,
                provider_name,
                idx,
                title,
                uri,
                explicit_hash,
                file_size_bytes,
                seeders,
                leechers,
                published_at,
                tier,
                tags,
            ));
        }
        return Ok(results);
    }

    // Fallback: Atom <feed><entry>
    let roots = parse_xml(xml)?;
    let mut results = Vec::new();
    for root in &roots {
        if let Some(feed) = root.find_descendant("feed") {
            for (idx, entry) in feed.children_named("entry").enumerate() {
                let Some(title) = entry.child_text("title") else {
                    continue;
                };
                let link_el = entry.children_named("link").find(|l| {
                    l.attr("rel")
                        .is_none_or(|r| r == "enclosure" || r == "alternate")
                });
                let uri = link_el
                    .and_then(|l| l.attr("href"))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .or_else(|| entry.child_text("link"))
                    .unwrap_or_default();
                if uri.is_empty() {
                    continue;
                }
                let size = link_el
                    .and_then(|l| l.attr("length"))
                    .and_then(|v| v.parse::<u64>().ok())
                    .filter(|&n| n > 0);
                let published_at = entry
                    .child_text("updated")
                    .or_else(|| entry.child_text("published"));
                results.push(build_feed_item(
                    provider_id,
                    provider_name,
                    idx,
                    title,
                    uri,
                    None,
                    size,
                    None,
                    None,
                    published_at,
                    tier,
                    tags,
                ));
            }
        }
    }
    Ok(results)
}

#[allow(clippy::too_many_arguments)]
fn build_feed_item(
    provider_id: &str,
    provider_name: &str,
    idx: usize,
    title: String,
    mut uri: String,
    explicit_hash: Option<String>,
    file_size_bytes: Option<u64>,
    seeders: Option<u32>,
    leechers: Option<u32>,
    published_at: Option<String>,
    tier: u8,
    tags: &[String],
) -> MediaSourceItem {
    let lower = uri.to_ascii_lowercase();
    let is_direct_stream = lower.contains(".m3u8")
        || lower.ends_with(".mp4")
        || lower.ends_with(".mkv")
        || lower.ends_with(".webm")
        || lower.contains(".mp4?")
        || lower.contains(".mkv?");
    let is_torrent_or_magnet = lower.starts_with("magnet:") || lower.contains(".torrent");

    let info_hash = if !is_direct_stream {
        explicit_hash
            .or_else(|| extract_info_hash_from_magnet(&uri))
            .or_else(|| extract_info_hash_from_url(&uri))
    } else {
        None
    };

    if !is_direct_stream
        && !is_torrent_or_magnet
        && let Some(hash) = &info_hash
    {
        uri = format!(
            "magnet:?xt=urn:btih:{hash}&dn={}",
            encode_url_component(&title)
        );
    }

    let protocol = if lower.contains(".m3u8") {
        SourceProtocol::Hls
    } else if is_direct_stream {
        SourceProtocol::Http
    } else {
        SourceProtocol::BitTorrent
    };

    let parsed = parse_anime_title(&title);
    let id = info_hash
        .as_ref()
        .map(|h| format!("{provider_id}:{h}"))
        .unwrap_or_else(|| format!("{provider_id}:{idx}"));

    MediaSourceItem {
        id,
        provider: provider_name.to_owned(),
        title,
        protocol,
        uri,
        info_hash,
        fansub_group: parsed.fansub_group,
        episode: parsed.episode,
        resolution: parsed.resolution,
        video_codec: parsed.video_codec,
        subtitle_tags: parsed.subtitle_tags,
        file_size_bytes,
        seeders,
        leechers,
        published_at,
        quality_score: 0,
        score_reasons: Vec::new(),
        referer: None,
        user_agent: None,
        http_headers: Vec::new(),
        tier: Some(tier),
        tags: tags.to_vec(),
    }
}
