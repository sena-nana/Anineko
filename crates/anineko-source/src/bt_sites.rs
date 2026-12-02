//! Dedicated BitTorrent / magnet anime source providers complementing Mikan and DMHY:
//! - [`AcgRipProvider`] (`https://acg.rip/.xml?term=...`)
//! - [`NyaaProvider`] (`https://nyaa.si/?page=rss&q=...` with `nyaa:*` seeders/leechers/size/infoHash)
//! - [`BangumiMoeProvider`] (`https://bangumi.moe/api/v2/torrent/search`)
//! - [`AnimesGardenProvider`] (`https://api.animes.garden/resources?search=...&tracker=true`)
//! - [`KisssubProvider`] (`https://www.kisssub.org/rss-...xml` / `https://www.comicat.org/rss-...xml`)

use anineko_core::{MediaSourceItem, SourceProtocol, parse_anime_title};
use serde_json::{Value, json};
use url::Url;

use crate::http::{default_source_agent, encode_url_component, http_get_text, http_post_text};
use crate::rss::parse_generic_rss_or_atom;
use crate::xml::{
    extract_info_hash_from_magnet, extract_info_hash_from_url, parse_human_size_bytes,
};
use crate::{DEFAULT_SOURCE_USER_AGENT, MediaSourceProvider, SourceError, SourceQuery};

/// Default ACG.RIP base URL.
pub const DEFAULT_ACGRIP_BASE: &str = "https://acg.rip";
/// Default Nyaa base URL.
pub const DEFAULT_NYAA_BASE: &str = "https://nyaa.si";
/// Default Bangumi.moe base URL.
pub const DEFAULT_BANGUMI_MOE_BASE: &str = "https://bangumi.moe";
/// Default Animes.Garden API base URL.
pub const DEFAULT_ANIMES_GARDEN_BASE: &str = "https://api.animes.garden";
/// Default Kisssub base URL.
pub const DEFAULT_KISSSUB_BASE: &str = "https://www.kisssub.org";
/// Default Comicat mirror base URL.
pub const DEFAULT_COMICAT_BASE: &str = "https://www.comicat.org";

#[allow(clippy::too_many_arguments)]
fn make_bt_item(
    provider_id: &str,
    provider_name: &str,
    idx: usize,
    title: String,
    uri: String,
    info_hash: Option<String>,
    file_size_bytes: Option<u64>,
    seeders: Option<u32>,
    leechers: Option<u32>,
    published_at: Option<String>,
    tier: u8,
    extra_tags: Vec<String>,
) -> MediaSourceItem {
    let parsed = parse_anime_title(&title);
    let id = info_hash
        .as_ref()
        .map(|h| format!("{provider_id}:{h}"))
        .unwrap_or_else(|| format!("{provider_id}:{idx}"));
    MediaSourceItem {
        id,
        provider: provider_name.to_owned(),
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
        seeders,
        leechers,
        published_at,
        quality_score: 0,
        score_reasons: Vec::new(),
        referer: None,
        user_agent: None,
        http_headers: Vec::new(),
        tier: Some(tier),
        tags: extra_tags,
    }
}

fn normalize_hex_hash(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (trimmed.len() == 40 && trimmed.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| trimmed.to_ascii_lowercase())
}

fn magnet_from_hash(hash: &str, title: &str) -> String {
    format!(
        "magnet:?xt=urn:btih:{hash}&dn={}",
        encode_url_component(title)
    )
}

fn parse_size_value(val: &Value) -> Option<u64> {
    if let Some(n) = val.as_u64() {
        return (n > 0).then_some(n);
    }
    val.as_str().and_then(parse_human_size_bytes)
}

// ---------------------------------------------------------------------------
// 1. ACG.RIP (`/.xml?term=<keyword>`)
// ---------------------------------------------------------------------------

/// ACG.RIP RSS search provider.
#[derive(Clone)]
pub struct AcgRipProvider {
    id: String,
    name: String,
    base_url: String,
    tier: u8,
    tags: Vec<String>,
    agent: ureq::Agent,
}

impl std::fmt::Debug for AcgRipProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcgRipProvider")
            .field("id", &self.id)
            .field("base_url", &self.base_url)
            .finish()
    }
}

impl AcgRipProvider {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        base_url: impl Into<String>,
        tier: u8,
        tags: Vec<String>,
    ) -> Self {
        let base = base_url.into();
        let clean = base.trim().trim_end_matches('/');
        Self {
            id: id.into(),
            name: name.into(),
            base_url: if clean.is_empty() {
                DEFAULT_ACGRIP_BASE.to_owned()
            } else {
                clean.to_owned()
            },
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

    pub fn build_search_url(&self, keyword: &str) -> Result<String, SourceError> {
        let mut url = Url::parse(&format!("{}/.xml", self.base_url))
            .map_err(|err| SourceError::Network(err.to_string()))?;
        url.query_pairs_mut().append_pair("term", keyword.trim());
        Ok(url.into())
    }
}

impl MediaSourceProvider for AcgRipProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let url = self.build_search_url(&query.keyword)?;
        let xml = http_get_text(&self.agent, &url, DEFAULT_SOURCE_USER_AGENT, None, &[])?;
        parse_acgrip_rss(&xml, &self.id, &self.name, self.tier, &self.tags)
    }
}

/// Parses an ACG.RIP RSS XML document into structured [`MediaSourceItem`] entries.
pub fn parse_acgrip_rss(
    xml: &str,
    provider_id: &str,
    provider_name: &str,
    tier: u8,
    tags: &[String],
) -> Result<Vec<MediaSourceItem>, SourceError> {
    parse_generic_rss_or_atom(xml, provider_id, provider_name, tier, tags)
}

// ---------------------------------------------------------------------------
// 2. Nyaa (`/?page=rss&q=<keyword>&c=1_0&f=0`)
// ---------------------------------------------------------------------------

/// Nyaa RSS search provider with `<nyaa:seeders>`, `<nyaa:leechers>`, `<nyaa:size>`,
/// and `<nyaa:infoHash>` metadata extraction.
#[derive(Clone)]
pub struct NyaaProvider {
    id: String,
    name: String,
    base_url: String,
    tier: u8,
    tags: Vec<String>,
    agent: ureq::Agent,
}

impl std::fmt::Debug for NyaaProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NyaaProvider")
            .field("id", &self.id)
            .field("base_url", &self.base_url)
            .finish()
    }
}

impl NyaaProvider {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        base_url: impl Into<String>,
        tier: u8,
        tags: Vec<String>,
    ) -> Self {
        let base = base_url.into();
        let clean = base.trim().trim_end_matches('/');
        Self {
            id: id.into(),
            name: name.into(),
            base_url: if clean.is_empty() {
                DEFAULT_NYAA_BASE.to_owned()
            } else {
                clean.to_owned()
            },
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

    pub fn build_search_url(&self, keyword: &str) -> Result<String, SourceError> {
        let mut url = Url::parse(&format!("{}/", self.base_url))
            .map_err(|err| SourceError::Network(err.to_string()))?;
        url.query_pairs_mut()
            .append_pair("page", "rss")
            .append_pair("q", keyword.trim())
            .append_pair("c", "1_0")
            .append_pair("f", "0");
        Ok(url.into())
    }
}

impl MediaSourceProvider for NyaaProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let url = self.build_search_url(&query.keyword)?;
        let xml = http_get_text(&self.agent, &url, DEFAULT_SOURCE_USER_AGENT, None, &[])?;
        parse_nyaa_rss(&xml, &self.id, &self.name, self.tier, &self.tags)
    }
}

/// Parses a Nyaa RSS XML feed including `nyaa:infoHash`, `nyaa:seeders`, `nyaa:leechers`, and `nyaa:size`.
pub fn parse_nyaa_rss(
    xml: &str,
    provider_id: &str,
    provider_name: &str,
    tier: u8,
    tags: &[String],
) -> Result<Vec<MediaSourceItem>, SourceError> {
    parse_generic_rss_or_atom(xml, provider_id, provider_name, tier, tags)
}

// ---------------------------------------------------------------------------
// 3. Bangumi.moe (`POST /api/v2/torrent/search`)
// ---------------------------------------------------------------------------

/// Bangumi.moe JSON search API provider (`POST /api/v2/torrent/search`).
#[derive(Clone)]
pub struct BangumiMoeProvider {
    id: String,
    name: String,
    base_url: String,
    tier: u8,
    tags: Vec<String>,
    agent: ureq::Agent,
}

impl std::fmt::Debug for BangumiMoeProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BangumiMoeProvider")
            .field("id", &self.id)
            .field("base_url", &self.base_url)
            .finish()
    }
}

impl BangumiMoeProvider {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        base_url: impl Into<String>,
        tier: u8,
        tags: Vec<String>,
    ) -> Self {
        let base = base_url.into();
        let clean = base.trim().trim_end_matches('/');
        Self {
            id: id.into(),
            name: name.into(),
            base_url: if clean.is_empty() {
                DEFAULT_BANGUMI_MOE_BASE.to_owned()
            } else {
                clean.to_owned()
            },
            tier,
            tags,
            agent: default_source_agent(),
        }
    }
}

impl BangumiMoeProvider {
    #[must_use]
    pub fn with_agent(mut self, agent: ureq::Agent) -> Self {
        self.agent = agent;
        self
    }
}

impl MediaSourceProvider for BangumiMoeProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let payload = json!({
            "query": query.keyword.trim(),
            "p": 1
        })
        .to_string();
        let v2_url = format!("{}/api/v2/torrent/search", self.base_url);
        let raw = match http_post_text(
            &self.agent,
            &v2_url,
            DEFAULT_SOURCE_USER_AGENT,
            "application/json",
            &payload,
            &[],
        ) {
            Ok(body) => body,
            Err(SourceError::Network(msg)) if msg.contains("404") => {
                let v1_url = format!("{}/api/torrent/search", self.base_url);
                http_post_text(
                    &self.agent,
                    &v1_url,
                    DEFAULT_SOURCE_USER_AGENT,
                    "application/json",
                    &payload,
                    &[],
                )?
            }
            Err(err) => return Err(err),
        };
        parse_bangumi_moe_json(&raw, &self.id, &self.name, self.tier, &self.tags)
    }
}

/// Parses Bangumi.moe JSON search response (`{"torrents": [...]}` or array).
pub fn parse_bangumi_moe_json(
    raw: &str,
    provider_id: &str,
    provider_name: &str,
    tier: u8,
    tags: &[String],
) -> Result<Vec<MediaSourceItem>, SourceError> {
    let val: Value =
        serde_json::from_str(raw).map_err(|err| SourceError::Parse(err.to_string()))?;
    let list = val
        .get("torrents")
        .and_then(Value::as_array)
        .or_else(|| val.as_array())
        .ok_or_else(|| SourceError::Parse("Bangumi.moe response missing torrents array".into()))?;

    let mut out = Vec::with_capacity(list.len());
    for (idx, item) in list.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(title) = obj
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
        else {
            continue;
        };

        let magnet_raw = obj
            .get("magnet")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let info_hash = obj
            .get("infoHash")
            .or_else(|| obj.get("info_hash"))
            .and_then(Value::as_str)
            .and_then(normalize_hex_hash)
            .or_else(|| {
                magnet_raw
                    .as_deref()
                    .and_then(extract_info_hash_from_magnet)
            });

        let Some(uri) =
            magnet_raw.or_else(|| info_hash.as_deref().map(|h| magnet_from_hash(h, &title)))
        else {
            continue;
        };

        let file_size_bytes = obj.get("size").and_then(parse_size_value);
        let seeders = obj
            .get("seeders")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok());
        let leechers = obj
            .get("leechers")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok());
        let published_at = obj
            .get("publish_time")
            .or_else(|| obj.get("pubDate"))
            .and_then(Value::as_str)
            .map(str::to_owned);

        out.push(make_bt_item(
            provider_id,
            provider_name,
            idx,
            title,
            uri,
            info_hash,
            file_size_bytes,
            seeders,
            leechers,
            published_at,
            tier,
            tags.to_vec(),
        ));
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// 4. Animes.Garden (`GET /resources?search=<keyword>&page=1&pageSize=40&tracker=true`)
// ---------------------------------------------------------------------------

/// Animes.Garden DMHY/Mikan mirror JSON API provider.
#[derive(Clone)]
pub struct AnimesGardenProvider {
    id: String,
    name: String,
    base_url: String,
    tier: u8,
    tags: Vec<String>,
    agent: ureq::Agent,
}

impl std::fmt::Debug for AnimesGardenProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnimesGardenProvider")
            .field("id", &self.id)
            .field("base_url", &self.base_url)
            .finish()
    }
}

impl AnimesGardenProvider {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        base_url: impl Into<String>,
        tier: u8,
        tags: Vec<String>,
    ) -> Self {
        let base = base_url.into();
        let clean = base.trim().trim_end_matches('/');
        Self {
            id: id.into(),
            name: name.into(),
            base_url: if clean.is_empty() {
                DEFAULT_ANIMES_GARDEN_BASE.to_owned()
            } else {
                clean.to_owned()
            },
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

    pub fn build_search_url(&self, keyword: &str) -> Result<String, SourceError> {
        let mut url = Url::parse(&format!("{}/resources", self.base_url))
            .map_err(|err| SourceError::Network(err.to_string()))?;
        url.query_pairs_mut()
            .append_pair("search", keyword.trim())
            .append_pair("page", "1")
            .append_pair("pageSize", "40")
            .append_pair("tracker", "true");
        Ok(url.into())
    }
}

impl MediaSourceProvider for AnimesGardenProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let url = self.build_search_url(&query.keyword)?;
        let raw = http_get_text(&self.agent, &url, DEFAULT_SOURCE_USER_AGENT, None, &[])?;
        parse_animes_garden_json(&raw, &self.id, &self.name, self.tier, &self.tags)
    }
}

/// Parses Animes.Garden `GET /resources` JSON response (`{"resources": [...]}`).
pub fn parse_animes_garden_json(
    raw: &str,
    provider_id: &str,
    provider_name: &str,
    tier: u8,
    tags: &[String],
) -> Result<Vec<MediaSourceItem>, SourceError> {
    let val: Value =
        serde_json::from_str(raw).map_err(|err| SourceError::Parse(err.to_string()))?;
    let list = val
        .get("resources")
        .and_then(Value::as_array)
        .or_else(|| val.as_array())
        .ok_or_else(|| {
            SourceError::Parse("Animes.Garden response missing resources array".into())
        })?;

    let mut out = Vec::with_capacity(list.len());
    for (idx, item) in list.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(title) = obj
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
        else {
            continue;
        };
        let Some(magnet) = obj
            .get("magnet")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
        else {
            continue;
        };

        let info_hash = extract_info_hash_from_magnet(&magnet).or_else(|| {
            obj.get("href")
                .and_then(Value::as_str)
                .and_then(extract_info_hash_from_url)
        });
        let file_size_bytes = obj.get("size").and_then(parse_size_value);
        let published_at = obj
            .get("pubDate")
            .and_then(Value::as_str)
            .map(str::to_owned);

        let mut item_tags = tags.to_vec();
        if let Some(upstream) = obj
            .get("provider")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let tag = format!("mirror:{upstream}");
            if !item_tags.contains(&tag) {
                item_tags.push(tag);
            }
        }

        out.push(make_bt_item(
            provider_id,
            provider_name,
            idx,
            title,
            magnet,
            info_hash,
            file_size_bytes,
            None,
            None,
            published_at,
            tier,
            item_tags,
        ));
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// 5. Kisssub / Comicat (`/rss-<keyword>.xml`)
// ---------------------------------------------------------------------------

/// Kisssub / Comicat RSS search provider (`/rss-<keyword>.xml`), converting
/// `show-<40-hex-hash>.html` entry links into `magnet:?xt=urn:btih:...` URIs.
#[derive(Clone)]
pub struct KisssubProvider {
    id: String,
    name: String,
    base_url: String,
    tier: u8,
    tags: Vec<String>,
    agent: ureq::Agent,
}

impl std::fmt::Debug for KisssubProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KisssubProvider")
            .field("id", &self.id)
            .field("base_url", &self.base_url)
            .finish()
    }
}

impl KisssubProvider {
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        base_url: impl Into<String>,
        tier: u8,
        tags: Vec<String>,
    ) -> Self {
        let base = base_url.into();
        let clean = base.trim().trim_end_matches('/');
        Self {
            id: id.into(),
            name: name.into(),
            base_url: if clean.is_empty() {
                DEFAULT_KISSSUB_BASE.to_owned()
            } else {
                clean.to_owned()
            },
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

    pub fn build_search_url(&self, keyword: &str) -> Result<String, SourceError> {
        let trimmed = keyword.trim();
        let url_str = if trimmed.is_empty() {
            format!("{}/rss.xml", self.base_url)
        } else {
            // Kisssub / Comicat use `/rss-<percent-encoded keyword>.xml`
            let encoded = encode_url_component(trimmed).replace('+', "%20");
            format!("{}/rss-{encoded}.xml", self.base_url)
        };
        Url::parse(&url_str).map_err(|err| SourceError::Network(err.to_string()))?;
        Ok(url_str)
    }
}

impl MediaSourceProvider for KisssubProvider {
    fn provider_id(&self) -> &str {
        &self.id
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let url = self.build_search_url(&query.keyword)?;
        let xml = http_get_text(&self.agent, &url, DEFAULT_SOURCE_USER_AGENT, None, &[])?;
        parse_kisssub_rss(&xml, &self.id, &self.name, self.tier, &self.tags)
    }
}

/// Parses Kisssub / Comicat RSS XML feeds into structured [`MediaSourceItem`]s.
pub fn parse_kisssub_rss(
    xml: &str,
    provider_id: &str,
    provider_name: &str,
    tier: u8,
    tags: &[String],
) -> Result<Vec<MediaSourceItem>, SourceError> {
    parse_generic_rss_or_atom(xml, provider_id, provider_name, tier, tags)
}
