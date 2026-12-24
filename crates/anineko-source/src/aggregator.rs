//! Multi-provider [`SourceAggregator`] coordinating Mikan, DMHY, and online HLS providers
//! with deduplication, optional episode filtering, and deterministic quality ranking.

use std::collections::HashMap;

use anineko_core::{
    MediaSourceItem, SourceProtocol, StreamingSourceConfig, StreamingSourceKind, parse_anime_title,
};

use crate::animeko::AnimekoJsonApiProvider;
use crate::bt_sites::{
    AcgRipProvider, AnimesGardenProvider, BangumiMoeProvider, KisssubProvider, NyaaProvider,
};
use crate::custom_api::CustomHttpApiProvider;
use crate::dmhy::DmhyProvider;
use crate::media_server::{AlistProvider, JellyfinEmbyProvider, WebDavProvider};
use crate::mikan::MikanProvider;
use crate::rss::GenericRssProvider;
use crate::scorer::{SourcePreference, rank_source_items};
use crate::{MediaSourceProvider, SourceError, SourceQuery};

/// Non-fatal failure from a single provider during multi-source aggregation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderFailure {
    pub provider_id: String,
    pub error: String,
}

/// Full aggregation outcome including ranked items and per-provider diagnostics.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AggregatedSources {
    pub items: Vec<MediaSourceItem>,
    pub failures: Vec<ProviderFailure>,
}

/// Coordinates multiple [`MediaSourceProvider`] implementations, deduplicating candidates
/// by BitTorrent info hash / URI and ranking them with [`rank_source_items`].
pub struct SourceAggregator {
    providers: Vec<Box<dyn MediaSourceProvider>>,
}

impl std::fmt::Debug for SourceAggregator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceAggregator")
            .field("providers", &self.provider_ids())
            .finish()
    }
}

impl Default for SourceAggregator {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceAggregator {
    /// Creates an empty [`SourceAggregator`] with no registered providers.
    #[must_use]
    pub fn new() -> Self {
        Self {
            providers: Vec::new(),
        }
    }

    /// Creates an aggregator pre-populated with all default enabled built-in BitTorrent providers.
    #[must_use]
    pub fn with_default_providers() -> Self {
        Self::from_configs(&anineko_core::default_streaming_sources())
    }

    /// Instantiates a [`SourceAggregator`] from persisted [`StreamingSourceConfig`] entries,
    /// registering every enabled source in configuration order.
    #[must_use]
    pub fn from_configs(configs: &[StreamingSourceConfig]) -> Self {
        Self::from_configs_with_proxy(configs, None)
    }

    /// Instantiates a [`SourceAggregator`] from persisted [`StreamingSourceConfig`] entries,
    /// configuring outbound HTTP requests with an optional HTTP/SOCKS5 proxy URL.
    #[must_use]
    pub fn from_configs_with_proxy(
        configs: &[StreamingSourceConfig],
        proxy_url: Option<&str>,
    ) -> Self {
        let shared_agent = crate::http::default_source_agent_with_proxy(proxy_url);
        let mut agg = Self::new();
        for cfg in configs {
            if !cfg.enabled {
                continue;
            }
            let provider: Box<dyn MediaSourceProvider> = match &cfg.kind {
                StreamingSourceKind::Mikan { base_url } => Box::new(
                    MikanProvider::with_meta(
                        &cfg.id,
                        &cfg.name,
                        base_url,
                        cfg.tier,
                        cfg.tags.clone(),
                    )
                    .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::Dmhy { base_url } => Box::new(
                    DmhyProvider::with_meta(
                        &cfg.id,
                        &cfg.name,
                        base_url,
                        cfg.tier,
                        cfg.tags.clone(),
                    )
                    .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::AcgRip { base_url } => Box::new(
                    AcgRipProvider::new(&cfg.id, &cfg.name, base_url, cfg.tier, cfg.tags.clone())
                        .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::Nyaa { base_url } => Box::new(
                    NyaaProvider::new(&cfg.id, &cfg.name, base_url, cfg.tier, cfg.tags.clone())
                        .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::BangumiMoe { base_url } => Box::new(
                    BangumiMoeProvider::new(
                        &cfg.id,
                        &cfg.name,
                        base_url,
                        cfg.tier,
                        cfg.tags.clone(),
                    )
                    .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::AnimesGarden { base_url } => Box::new(
                    AnimesGardenProvider::new(
                        &cfg.id,
                        &cfg.name,
                        base_url,
                        cfg.tier,
                        cfg.tags.clone(),
                    )
                    .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::Kisssub { base_url } => Box::new(
                    KisssubProvider::new(&cfg.id, &cfg.name, base_url, cfg.tier, cfg.tags.clone())
                        .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::GenericRss { feed_url } => Box::new(
                    GenericRssProvider::new(
                        &cfg.id,
                        &cfg.name,
                        feed_url,
                        cfg.tier,
                        cfg.tags.clone(),
                    )
                    .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::AnimekoJsonApi { arguments } => Box::new(
                    AnimekoJsonApiProvider::new(
                        &cfg.id,
                        &cfg.name,
                        cfg.tier,
                        cfg.tags.clone(),
                        arguments.clone(),
                    )
                    .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::CustomHttpApi {
                    endpoint_url,
                    api_key,
                    headers,
                } => Box::new(
                    CustomHttpApiProvider::new(
                        &cfg.id,
                        &cfg.name,
                        cfg.tier,
                        endpoint_url,
                        api_key.clone(),
                        headers.clone(),
                    )
                    .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::Jellyfin {
                    server_url,
                    api_key,
                    user_id,
                } => Box::new(
                    JellyfinEmbyProvider::new(
                        &cfg.id,
                        &cfg.name,
                        cfg.tier,
                        false,
                        server_url,
                        api_key,
                        user_id.clone(),
                    )
                    .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::Emby {
                    server_url,
                    api_key,
                    user_id,
                } => Box::new(
                    JellyfinEmbyProvider::new(
                        &cfg.id,
                        &cfg.name,
                        cfg.tier,
                        true,
                        server_url,
                        api_key,
                        user_id.clone(),
                    )
                    .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::WebDav {
                    base_url,
                    username,
                    password,
                    root_path,
                } => Box::new(
                    WebDavProvider::new(
                        &cfg.id,
                        &cfg.name,
                        cfg.tier,
                        base_url,
                        username.clone(),
                        password.clone(),
                        root_path,
                    )
                    .with_agent(shared_agent.clone()),
                ),
                StreamingSourceKind::Alist {
                    server_url,
                    token,
                    root_path,
                } => Box::new(
                    AlistProvider::new(
                        &cfg.id,
                        &cfg.name,
                        cfg.tier,
                        server_url,
                        token.clone(),
                        root_path,
                    )
                    .with_agent(shared_agent.clone()),
                ),
            };
            agg.register(provider);
        }
        agg
    }

    /// Registers a provider in place.
    pub fn register(&mut self, provider: Box<dyn MediaSourceProvider>) {
        self.providers.push(provider);
    }

    /// Builder-style helper to register a provider.
    #[must_use]
    pub fn with_provider(mut self, provider: Box<dyn MediaSourceProvider>) -> Self {
        self.providers.push(provider);
        self
    }

    /// Returns the list of registered provider IDs.
    #[must_use]
    pub fn provider_ids(&self) -> Vec<&str> {
        self.providers.iter().map(|p| p.provider_id()).collect()
    }

    /// Queries all registered providers, deduplicates, filters by episode if specified,
    /// scores, and sorts candidates deterministically.
    ///
    /// Succeeds as long as at least one provider succeeds; returns an error only if every
    /// registered provider failed.
    pub fn search(
        &self,
        query: &SourceQuery,
        pref: &SourcePreference,
    ) -> Result<Vec<MediaSourceItem>, SourceError> {
        let report = self.search_with_report(query, pref);
        if report.items.is_empty()
            && !self.providers.is_empty()
            && report.failures.len() == self.providers.len()
        {
            let combined = report
                .failures
                .iter()
                .map(|f| format!("{}: {}", f.provider_id, f.error))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(SourceError::Network(combined));
        }
        Ok(report.items)
    }

    /// Queries all registered providers and returns both ranked items and per-provider failures.
    #[must_use]
    pub fn search_with_report(
        &self,
        query: &SourceQuery,
        pref: &SourcePreference,
    ) -> AggregatedSources {
        let mut failures = Vec::new();
        let mut filtered = self.query_and_filter(query, &mut failures);

        if filtered.is_empty() {
            for fallback in &query.fallback_keywords {
                let mut fb_query = query.clone();
                fb_query.keyword = fallback.clone();
                fb_query.fallback_keywords.clear();
                let items = self.query_and_filter(&fb_query, &mut failures);
                if !items.is_empty() {
                    filtered = items;
                    break;
                }
            }
        }

        if let Some(series) = &query.series_keyword {
            let any_certain = filtered.iter().any(|item| season_is_certain(query, item));
            if !any_certain {
                let mut series_query = query.clone();
                series_query.keyword = series.clone();
                let mut items = self.query_and_filter(&series_query, &mut failures);
                items.retain(|item| season_is_certain(query, item));
                if query.episode.is_some() && !items.is_empty() {
                    filtered = items;
                } else {
                    filtered.extend(items);
                }
            }
        }

        let deduped = deduplicate_items(filtered);
        let ranked = rank_source_items(deduped, pref);

        AggregatedSources {
            items: ranked,
            failures,
        }
    }

    fn query_and_filter(
        &self,
        query: &SourceQuery,
        failures: &mut Vec<ProviderFailure>,
    ) -> Vec<MediaSourceItem> {
        let results: Vec<Result<Vec<MediaSourceItem>, ProviderFailure>> =
            std::thread::scope(|scope| {
                let handles: Vec<_> = self
                    .providers
                    .iter()
                    .map(|provider| {
                        scope.spawn(move || {
                            provider.search(query).map_err(|err| ProviderFailure {
                                provider_id: provider.provider_id().to_owned(),
                                error: err.to_string(),
                            })
                        })
                    })
                    .collect();

                handles
                    .into_iter()
                    .map(|h| {
                        h.join().unwrap_or_else(|_| {
                            Err(ProviderFailure {
                                provider_id: "unknown".into(),
                                error: "provider worker panicked".into(),
                            })
                        })
                    })
                    .collect()
            });

        let mut collected = Vec::new();
        for res in results {
            match res {
                Ok(items) => collected.extend(items),
                Err(failure) => failures.push(failure),
            }
        }

        match query.episode {
            Some(target_ep) => {
                let mut certain = Vec::new();
                let mut unconfirmed = Vec::new();
                for item in collected {
                    match match_release(&item, target_ep, query) {
                        Some(true) => certain.push(item),
                        Some(false) => unconfirmed.push(item),
                        None => {}
                    }
                }
                // A release that may be another season is only offered when nothing better exists.
                if certain.is_empty() {
                    unconfirmed
                } else {
                    certain
                }
            }
            None => collected,
        }
    }
}

/// Whether `item` is the subject's episode `target`; `Some(false)` when its season is unconfirmed.
#[must_use]
pub fn match_release(item: &MediaSourceItem, target: f32, query: &SourceQuery) -> Option<bool> {
    // Online and self-hosted providers already resolved the subject and its own episode number.
    if item.protocol != SourceProtocol::BitTorrent
        && let Some(ep) = item.episode
        && (ep - target).abs() < 0.05
    {
        return Some(true);
    }
    let parsed = parse_anime_title(&item.title);
    if let Some(ep) = item.episode.or(parsed.episode) {
        return query.season.matches_episode(target, ep, parsed.season);
    }
    if let Some(range) = parsed.episode_range {
        return query.season.matches_range(target, range, parsed.season);
    }
    query.allow_unnumbered_episode.then_some(true)
}

/// Whether `item` states enough to place it in the queried season.
fn season_is_certain(query: &SourceQuery, item: &MediaSourceItem) -> bool {
    if let Some(target) = query.episode {
        return match_release(item, target, query) == Some(true);
    }
    let parsed = parse_anime_title(&item.title);
    let last = item
        .episode
        .or(parsed.episode)
        .or(parsed.episode_range.map(|(_, last)| last as f32));
    last.and_then(|ep| query.season.local_episode(ep, parsed.season))
        .is_some_and(|local| local.certain)
}

fn deduplicate_items(items: Vec<MediaSourceItem>) -> Vec<MediaSourceItem> {
    let mut index_by_key: HashMap<String, usize> = HashMap::new();
    let mut unique: Vec<MediaSourceItem> = Vec::with_capacity(items.len());

    for item in items {
        let key = item
            .info_hash
            .as_deref()
            .filter(|h| !h.is_empty())
            .map(|h| format!("btih:{}", h.to_ascii_lowercase()))
            .unwrap_or_else(|| format!("uri:{}", item.uri));

        if let Some(&existing_idx) = index_by_key.get(&key) {
            merge_duplicate(&mut unique[existing_idx], item);
        } else {
            index_by_key.insert(key, unique.len());
            unique.push(item);
        }
    }

    unique
}

fn merge_duplicate(existing: &mut MediaSourceItem, incoming: MediaSourceItem) {
    if existing.file_size_bytes.is_none() {
        existing.file_size_bytes = incoming.file_size_bytes;
    }
    if incoming.seeders.unwrap_or(0) > existing.seeders.unwrap_or(0) {
        existing.seeders = incoming.seeders;
    }
    if existing.leechers.is_none() {
        existing.leechers = incoming.leechers;
    }
    if existing.published_at.is_none() {
        existing.published_at = incoming.published_at;
    }
    if existing.fansub_group.is_none() {
        existing.fansub_group = incoming.fansub_group;
    }
    if existing.episode.is_none() {
        existing.episode = incoming.episode;
    }
    if existing.resolution.is_none() {
        existing.resolution = incoming.resolution;
    }
    if existing.video_codec.is_none() {
        existing.video_codec = incoming.video_codec;
    }
    if existing.subtitle_tags.is_empty() {
        existing.subtitle_tags = incoming.subtitle_tags;
    }
    // Prefer magnet URI over .torrent URL if existing isn't a magnet link yet, since magnets
    // don't require a secondary HTTP fetch.
    if !existing.uri.starts_with("magnet:") && incoming.uri.starts_with("magnet:") {
        existing.uri = incoming.uri;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anineko_core::SeasonContext;

    /// Returns the releases whose title contains the searched keyword, like a BT site does.
    struct TitleSearch(Vec<&'static str>);

    impl MediaSourceProvider for TitleSearch {
        fn provider_id(&self) -> &str {
            "titles"
        }

        fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
            Ok(self
                .0
                .iter()
                .filter(|title| title.contains(&query.keyword))
                .map(|title| MediaSourceItem {
                    id: (*title).into(),
                    provider: "titles".into(),
                    title: (*title).into(),
                    protocol: SourceProtocol::BitTorrent,
                    uri: format!("magnet:?dn={title}"),
                    info_hash: None,
                    fansub_group: None,
                    episode: parse_anime_title(title).episode,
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
                })
                .collect())
        }
    }

    fn found(titles: Vec<&'static str>, query: &SourceQuery) -> Vec<String> {
        let mut found: Vec<_> = SourceAggregator::new()
            .with_provider(Box::new(TitleSearch(titles)))
            .search(query, &SourcePreference::default())
            .unwrap()
            .into_iter()
            .map(|item| item.title)
            .collect();
        found.sort();
        found
    }

    fn second_season() -> SourceQuery {
        let mut query = SourceQuery::new("葬送的芙莉莲 第二季").with_episode(1.0);
        query.season = SeasonContext {
            season: Some(2),
            offset: 28,
            episode_count: 10,
            ..SeasonContext::default()
        };
        query.series_keyword = Some("葬送的芙莉莲".into());
        query
    }

    const S1E01: &str = "[LoliHouse] 葬送的芙莉莲 / Sousou no Frieren - 01 [1080p]";
    const S2E01_CONTINUED: &str = "[LoliHouse] 葬送的芙莉莲 / Sousou no Frieren - 29 [1080p]";
    const S2E01_MARKED: &str = "[ANi] 葬送的芙莉莲 第二季 - 01 [1080P]";

    #[test]
    fn second_season_finds_continued_numbers_and_never_the_first_season() {
        assert_eq!(
            found(vec![S1E01, S2E01_CONTINUED], &second_season()),
            [S2E01_CONTINUED]
        );
        assert_eq!(
            found(vec![S1E01, S2E01_MARKED], &second_season()),
            [S2E01_MARKED]
        );
        assert!(found(vec![S1E01], &second_season()).is_empty());
    }

    #[test]
    fn first_season_prefers_its_own_releases() {
        let query = SourceQuery::new("葬送的芙莉莲").with_episode(1.0);
        assert_eq!(found(vec![S1E01, S2E01_MARKED], &query), [S1E01]);
    }

    #[test]
    fn whole_season_search_adds_continued_releases() {
        let mut query = second_season();
        query.episode = None;
        assert_eq!(
            found(vec![S1E01, S2E01_CONTINUED], &query),
            [S2E01_CONTINUED]
        );
    }
}
