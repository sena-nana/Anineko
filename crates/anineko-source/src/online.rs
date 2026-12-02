//! Extensible online HLS streaming source adapter contract and deterministic mock provider.

use anineko_core::{MediaSourceItem, SourceProtocol, parse_anime_title};
use serde::{Deserialize, Serialize};

use crate::{MediaSourceProvider, SourceError, SourceQuery};

/// Stream candidate returned by an [`OnlineSourceAdapter`] (typically HLS `.m3u8`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OnlineStreamCandidate {
    pub id: String,
    pub title: String,
    pub stream_url: String,
    pub episode: Option<f32>,
    pub resolution: Option<String>,
    pub subtitle_tags: Vec<String>,
    pub referer: Option<String>,
    pub headers: Vec<(String, String)>,
}

/// Pluggable adapter contract for online anime streaming sites exposing HLS/HTTP streams.
pub trait OnlineSourceAdapter: Send + Sync {
    /// Machine-readable identifier (e.g. `"mock-hls"`, `"kazumi-rule-x"`).
    fn adapter_id(&self) -> &'static str;

    /// Human-readable display name shown in the source selector.
    fn display_name(&self) -> &'static str;

    /// Searches for playable stream candidates matching `query`.
    fn search_streams(
        &self,
        query: &SourceQuery,
    ) -> Result<Vec<OnlineStreamCandidate>, SourceError>;

    /// Resolves a candidate into its final playable HLS/HTTP stream URL.
    fn resolve_playback_url(
        &self,
        candidate: &OnlineStreamCandidate,
    ) -> Result<String, SourceError> {
        Ok(candidate.stream_url.clone())
    }
}

/// Bridges any [`OnlineSourceAdapter`] into the unified [`MediaSourceProvider`] trait.
#[derive(Debug)]
pub struct OnlineSourceProvider<A: OnlineSourceAdapter> {
    adapter: A,
}

impl<A: OnlineSourceAdapter> OnlineSourceProvider<A> {
    #[must_use]
    pub fn new(adapter: A) -> Self {
        Self { adapter }
    }

    #[must_use]
    pub fn adapter(&self) -> &A {
        &self.adapter
    }
}

impl<A: OnlineSourceAdapter> MediaSourceProvider for OnlineSourceProvider<A> {
    fn provider_id(&self) -> &str {
        self.adapter.adapter_id()
    }

    fn search(&self, query: &SourceQuery) -> Result<Vec<MediaSourceItem>, SourceError> {
        let candidates = self.adapter.search_streams(query)?;
        let mut items = Vec::with_capacity(candidates.len());

        for candidate in candidates {
            let resolved_url = self.adapter.resolve_playback_url(&candidate)?;
            let parsed = parse_anime_title(&candidate.title);

            let protocol = if resolved_url.to_ascii_lowercase().contains(".m3u8") {
                SourceProtocol::Hls
            } else {
                SourceProtocol::Http
            };

            let subtitle_tags = if !candidate.subtitle_tags.is_empty() {
                candidate.subtitle_tags
            } else {
                parsed.subtitle_tags
            };

            items.push(MediaSourceItem {
                id: format!("{}:{}", self.adapter.adapter_id(), candidate.id),
                provider: self.adapter.adapter_id().to_owned(),
                title: candidate.title,
                protocol,
                uri: resolved_url,
                info_hash: None,
                fansub_group: parsed
                    .fansub_group
                    .or_else(|| Some(self.adapter.display_name().to_owned())),
                episode: candidate.episode.or(parsed.episode),
                resolution: candidate.resolution.or(parsed.resolution),
                video_codec: parsed.video_codec.or_else(|| Some("AVC".to_owned())),
                subtitle_tags,
                file_size_bytes: None,
                seeders: None,
                leechers: None,
                published_at: None,
                quality_score: 0,
                score_reasons: Vec::new(),
                referer: candidate.referer,
                user_agent: None,
                http_headers: candidate.headers,
                tier: Some(1),
                tags: Vec::new(),
            });
        }

        Ok(items)
    }
}

/// Deterministic mock/stub online HLS adapter for tests and offline UI development.
#[derive(Debug, Clone)]
pub struct MockHlsAdapter {
    cdn_base: String,
}

impl Default for MockHlsAdapter {
    fn default() -> Self {
        Self {
            cdn_base: "https://stream.anineko.local/hls".to_owned(),
        }
    }
}

impl MockHlsAdapter {
    #[must_use]
    pub fn new(cdn_base: impl Into<String>) -> Self {
        Self {
            cdn_base: cdn_base.into().trim_end_matches('/').to_owned(),
        }
    }
}

impl OnlineSourceAdapter for MockHlsAdapter {
    fn adapter_id(&self) -> &'static str {
        "online-hls-mock"
    }

    fn display_name(&self) -> &'static str {
        "Anineko HLS (Stub)"
    }

    fn search_streams(
        &self,
        query: &SourceQuery,
    ) -> Result<Vec<OnlineStreamCandidate>, SourceError> {
        let keyword = query.keyword.trim();
        if keyword.is_empty() {
            return Ok(Vec::new());
        }

        let ep_num = query.episode.unwrap_or(1.0);
        let ep_label = if (ep_num.fract()).abs() < f32::EPSILON {
            format!("{:02}", ep_num as u32)
        } else {
            format!("{ep_num:.1}")
        };
        let slug: String = keyword
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let slug = if slug.is_empty() {
            query
                .subject_id
                .map_or_else(|| "anime".to_owned(), |id| format!("bgm-{id}"))
        } else {
            slug
        };

        Ok(vec![
            OnlineStreamCandidate {
                id: format!("{slug}-ep{ep_label}-1080p"),
                title: format!("[Online-HLS] {keyword} - {ep_label} [WebRip 1080p AVC AAC][简中]"),
                stream_url: format!("{}/{slug}/ep{ep_label}/1080p/index.m3u8", self.cdn_base),
                episode: Some(ep_num),
                resolution: Some("1080p".to_owned()),
                subtitle_tags: vec!["CHS".to_owned()],
                referer: Some(format!("{}/", self.cdn_base)),
                headers: Vec::new(),
            },
            OnlineStreamCandidate {
                id: format!("{slug}-ep{ep_label}-720p"),
                title: format!("[Online-HLS] {keyword} - {ep_label} [720p AVC AAC][CHS]"),
                stream_url: format!("{}/{slug}/ep{ep_label}/720p/index.m3u8", self.cdn_base),
                episode: Some(ep_num),
                resolution: Some("720p".to_owned()),
                subtitle_tags: vec!["CHS".to_owned()],
                referer: Some(format!("{}/", self.cdn_base)),
                headers: Vec::new(),
            },
        ])
    }
}
