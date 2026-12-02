//! Media source aggregation (Mikan, DMHY, online HLS streams) and deterministic
//! quality ranking (`0..=100`) based on parsed release attributes and user preferences.

pub mod aggregator;
pub mod animeko;
pub mod bt_sites;
pub mod custom_api;
pub mod dmhy;
pub mod html_dom;
pub mod http;
pub mod kazumi;
pub mod media_server;
pub mod mikan;
pub mod online;
pub mod rss;
pub mod rss_engine;
pub mod scorer;
pub mod xml;

use anineko_core::{MediaSourceItem, ParsedAnimeTitle, SourceProtocol};
use thiserror::Error;

pub use aggregator::{AggregatedSources, ProviderFailure, SourceAggregator};
pub use animeko::{
    AnimekoJsonApiProvider, AnimekoWebSelectorProvider, fetch_animeko_subscription,
    fetch_animeko_subscription_with_proxy, parse_animeko_sources_json,
};
pub use bt_sites::{
    AcgRipProvider, AnimesGardenProvider, BangumiMoeProvider, DEFAULT_ACGRIP_BASE,
    DEFAULT_ANIMES_GARDEN_BASE, DEFAULT_BANGUMI_MOE_BASE, DEFAULT_COMICAT_BASE,
    DEFAULT_KISSSUB_BASE, DEFAULT_NYAA_BASE, KisssubProvider, NyaaProvider, parse_acgrip_rss,
    parse_animes_garden_json, parse_bangumi_moe_json, parse_kisssub_rss, parse_nyaa_rss,
};
pub use custom_api::{CustomHttpApiProvider, parse_custom_api_json};
pub use dmhy::{DEFAULT_DMHY_BASE, DmhyProvider, parse_dmhy_rss};
pub use http::default_source_agent_with_proxy;
pub use kazumi::{KazumiRuleProvider, xpath_to_css};
pub use media_server::{AlistProvider, JellyfinEmbyProvider, WebDavProvider};
pub use mikan::{DEFAULT_MIKAN_BASE, MikanProvider, parse_mikan_rss};
pub use online::{
    MockHlsAdapter, OnlineSourceAdapter, OnlineSourceProvider, OnlineStreamCandidate,
};
pub use rss::{GenericRssProvider, fetch_rss_feed_with_agent, parse_generic_rss_or_atom};
pub use rss_engine::{
    RssMatchDecision, RssMatchedCandidate, evaluate_rss_candidates, normalize_rss_episode_key,
};
pub use scorer::{
    ScoreBreakdown, SourcePreference, apply_score, rank_source_items, score_source_item,
    score_source_item_with_memory,
};

/// Default User-Agent used for external RSS/feed HTTP requests.
pub const DEFAULT_SOURCE_USER_AGENT: &str =
    "Anineko/0.1 (Windows; https://github.com/sena-nana/Anineko)";

/// Errors returned while querying or parsing external media sources.
#[derive(Debug, Error)]
pub enum SourceError {
    #[error("source request failed: {0}")]
    Network(String),
    #[error("failed to parse source feed: {0}")]
    Parse(String),
}

/// Query parameters for searching anime release sources.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceQuery {
    pub keyword: String,
    pub fallback_keywords: Vec<String>,
    pub subject_id: Option<u64>,
    pub episode: Option<f32>,
    pub allow_unnumbered_episode: bool,
}

impl SourceQuery {
    #[must_use]
    pub fn new(keyword: impl Into<String>) -> Self {
        Self {
            keyword: keyword.into(),
            fallback_keywords: Vec::new(),
            subject_id: None,
            episode: None,
            allow_unnumbered_episode: false,
        }
    }

    #[must_use]
    pub fn with_fallback_keyword(mut self, keyword: impl Into<String>) -> Self {
        let kw = keyword.into();
        let trimmed = kw.trim();
        if !trimmed.is_empty()
            && trimmed != self.keyword.trim()
            && !self.fallback_keywords.iter().any(|k| k == trimmed)
        {
            self.fallback_keywords.push(trimmed.to_owned());
        }
        self
    }

    #[must_use]
    pub fn with_subject(mut self, subject_id: u64) -> Self {
        self.subject_id = Some(subject_id);
        self
    }

    #[must_use]
    pub fn with_episode(mut self, episode: f32) -> Self {
        self.episode = Some(episode);
        self
    }

    #[must_use]
    pub fn with_allow_unnumbered_episode(mut self, allow: bool) -> Self {
        self.allow_unnumbered_episode = allow;
        self
    }
}

/// Pluggable media source provider contract (Mikan, DMHY, Animeko, Kazumi, media servers, online streams).
pub trait MediaSourceProvider: Send + Sync {
    fn provider_id(&self) -> &str;
    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError>;
}

/// Convenience helper evaluating a raw anime release title into parsed metadata, a `0..=100`
/// deterministic score, and human-readable scoring reasons.
#[must_use]
pub fn evaluate_release_title(
    title: &str,
    preferred_groups: &[String],
) -> (ParsedAnimeTitle, i32, Vec<String>) {
    let pref = SourcePreference {
        preferred_groups: preferred_groups.to_vec(),
        ..SourcePreference::default()
    };
    let probe = MediaSourceItem {
        id: String::new(),
        provider: String::new(),
        title: title.to_owned(),
        protocol: SourceProtocol::BitTorrent,
        uri: String::new(),
        info_hash: None,
        fansub_group: None,
        episode: None,
        resolution: None,
        video_codec: None,
        subtitle_tags: Vec::new(),
        file_size_bytes: None,
        seeders: None,
        leechers: None,
        published_at: None,
        quality_score: 0,
        score_reasons: Vec::new(),
        referer: None,
        user_agent: None,
        http_headers: Vec::new(),
        tier: None,
        tags: Vec::new(),
    };
    let breakdown = score_source_item(&probe, &pref);
    (breakdown.parsed, breakdown.score, breakdown.reasons)
}
