//! Deterministic media source quality scorer (`0..=100`) driven by
//! `anineko_core::parser::parse_anime_title` and user [`SourcePreference`].

use anineko_core::{
    AppSettings, MediaSourceItem, ParsedAnimeTitle, SourceProtocol, SubjectSourceMemory,
    parse_anime_title,
};
use serde::{Deserialize, Serialize};

/// User preferences controlling deterministic source ranking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcePreference {
    /// Ordered list of preferred fansub groups (earlier entries get a slight tier bonus).
    pub preferred_groups: Vec<String>,
    /// Fansub groups to heavily penalize.
    pub blocked_groups: Vec<String>,
    /// Target resolution (e.g. `"1080p"` or `"2160p"`).
    pub preferred_resolution: String,
    /// Whether modern HEVC/AV1 codecs receive extra preference over AVC.
    pub prefer_hevc_or_av1: bool,
    /// Preferred subtitle language tags in priority order (e.g. `["CHS", "CHT", "JP"]`).
    pub preferred_subtitles: Vec<String>,
    /// Whether softsub releases (MKV ASS/SRT) are preferred over hardsub releases.
    pub prefer_softsub: bool,
}

impl Default for SourcePreference {
    fn default() -> Self {
        Self {
            preferred_groups: vec![
                "LoliHouse".to_owned(),
                "ANi".to_owned(),
                "VCB-Studio".to_owned(),
                "喵萌奶茶屋".to_owned(),
                "Nekomoe kissaten".to_owned(),
            ],
            blocked_groups: Vec::new(),
            preferred_resolution: "1080p".to_owned(),
            prefer_hevc_or_av1: true,
            preferred_subtitles: vec!["CHS".to_owned(), "CHT".to_owned(), "JP".to_owned()],
            prefer_softsub: true,
        }
    }
}

impl SourcePreference {
    /// Builds [`SourcePreference`] from persisted [`AppSettings`].
    #[must_use]
    pub fn from_app_settings(settings: &AppSettings) -> Self {
        let mut pref = Self::default();
        if !settings.preferred_fansub_groups.is_empty() {
            pref.preferred_groups = settings.preferred_fansub_groups.clone();
        }
        if !settings.preferred_subtitle_langs.is_empty() {
            pref.preferred_subtitles = settings.preferred_subtitle_langs.clone();
        }
        pref
    }
}

/// Output of [`score_source_item`], containing the clamped `0..=100` score, human-readable
/// score reasons, and parsed release title metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct ScoreBreakdown {
    pub score: i32,
    pub reasons: Vec<String>,
    pub parsed: ParsedAnimeTitle,
}

/// Deterministically scores a [`MediaSourceItem`] on a `0..=100` scale using
/// `anineko_core::parser::parse_anime_title` and [`SourcePreference`].
#[must_use]
pub fn score_source_item(item: &MediaSourceItem, pref: &SourcePreference) -> ScoreBreakdown {
    let parsed = parse_anime_title(&item.title);
    let mut score: i32 = 0;
    let mut reasons = Vec::new();

    // 1. Fansub group preference / blocklist (up to +28, blocked -40)
    let fansub = parsed
        .fansub_group
        .as_deref()
        .or(item.fansub_group.as_deref());
    if let Some(group) = fansub {
        let group_lower = group.to_ascii_lowercase();
        let is_blocked = pref
            .blocked_groups
            .iter()
            .any(|b| !b.trim().is_empty() && group_lower.contains(&b.to_ascii_lowercase()));

        if is_blocked {
            score -= 40;
            reasons.push(format!("屏蔽字幕组 ({group}) -40"));
        } else if let Some((rank_idx, _)) =
            pref.preferred_groups.iter().enumerate().find(|(_, p)| {
                !p.trim().is_empty() && group_lower.contains(&p.to_ascii_lowercase())
            })
        {
            // Earlier preferred groups get a deterministic tie-break bonus (28 down to 22).
            let bonus = (28 - (rank_idx as i32 * 2)).max(22);
            score += bonus;
            reasons.push(format!("偏好字幕组 ({group}) +{bonus}"));
        }
    }

    // 2. Resolution (up to +20)
    let resolution = parsed.resolution.as_deref().or(item.resolution.as_deref());
    let pref_res = pref.preferred_resolution.to_ascii_lowercase();
    if let Some(res) = resolution {
        let res_lower = res.to_ascii_lowercase();
        let base = match res_lower.as_str() {
            "2160p" => 17,
            "1080p" => 16,
            "720p" => 8,
            "576p" | "480p" => 2,
            _ => 0,
        };
        let exact_match_bonus = if res_lower == pref_res { 3 } else { 0 };
        let res_points = base + exact_match_bonus;
        if res_points > 0 {
            score += res_points;
            reasons.push(format!("分辨率 {res} +{res_points}"));
        }
    }

    // 3. Video codec & bit depth (up to +14)
    let codec = parsed
        .video_codec
        .as_deref()
        .or(item.video_codec.as_deref());
    let is_10bit = parsed.bit_depth == Some(10);
    if let Some(codec_name) = codec {
        let codec_upper = codec_name.to_ascii_uppercase();
        let codec_points = match codec_upper.as_str() {
            "AV1" => {
                if pref.prefer_hevc_or_av1 {
                    if is_10bit { 14 } else { 12 }
                } else {
                    8
                }
            }
            "HEVC" => {
                if pref.prefer_hevc_or_av1 {
                    if is_10bit { 12 } else { 9 }
                } else if is_10bit {
                    8
                } else {
                    6
                }
            }
            "AVC" => {
                if is_10bit {
                    6
                } else {
                    4
                }
            }
            _ => 0,
        };
        if codec_points > 0 {
            score += codec_points;
            if is_10bit {
                reasons.push(format!("{codec_upper} 10-bit +{codec_points}"));
            } else {
                reasons.push(format!("{codec_upper} +{codec_points}"));
            }
        }
    }

    // 4. Release source quality (BDRip / WEB-DL / WebRip / TVRip) (up to +10)
    if let Some(source) = parsed.source.as_deref() {
        let source_points = match source {
            "BDRip" => 10,
            "WEB-DL" => 7,
            "WebRip" => 6,
            "TVRip" => 3,
            "DVDRip" => 1,
            _ => 0,
        };
        if source_points > 0 {
            score += source_points;
            reasons.push(format!("片源 {source} +{source_points}"));
        }
    }

    // 5. Revision bonus (v2 / v3 fixes) (up to +4)
    if let Some(rev) = parsed.revision
        && rev >= 2
    {
        let rev_points = if rev >= 3 { 4 } else { 2 };
        score += rev_points;
        reasons.push(format!("修订版 v{rev} +{rev_points}"));
    }

    // 6. Subtitle language & softsub preference (up to +15)
    let subs: Vec<&str> = if !parsed.subtitle_tags.is_empty() {
        parsed.subtitle_tags.iter().map(String::as_str).collect()
    } else {
        item.subtitle_tags.iter().map(String::as_str).collect()
    };

    let has_chs = subs.contains(&"CHS");
    let has_cht = subs.contains(&"CHT");
    let has_jp = subs.contains(&"JP");
    let has_soft = subs.contains(&"SOFT");
    let has_hard = subs.contains(&"HARD");

    let prefers_chs = pref
        .preferred_subtitles
        .iter()
        .any(|t| t.eq_ignore_ascii_case("CHS"));
    let prefers_cht = pref
        .preferred_subtitles
        .iter()
        .any(|t| t.eq_ignore_ascii_case("CHT"));

    if has_chs && prefers_chs {
        score += 8;
        reasons.push("简体字幕 +8".into());
    } else if has_cht && prefers_cht {
        score += 6;
        reasons.push("繁体字幕 +6".into());
    } else if has_chs {
        score += 5;
        reasons.push("简体字幕 +5".into());
    } else if has_cht {
        score += 4;
        reasons.push("繁体字幕 +4".into());
    }

    let is_dual = (has_chs && has_cht) || (has_chs && has_jp) || (has_cht && has_jp);
    if is_dual {
        score += 4;
        reasons.push("双语/多语字幕 +4".into());
    }

    if has_soft && pref.prefer_softsub {
        score += 3;
        reasons.push("内封软字幕 +3".into());
    } else if has_hard && pref.prefer_softsub {
        score -= 2;
        reasons.push("内嵌硬字幕 -2".into());
    }

    // 7. Audio bonus (tie-breaker, up to +2)
    if let Some(audio) = parsed.audio_codec.as_deref()
        && audio == "FLAC"
    {
        score += 2;
        reasons.push("FLAC 无损音轨 +2".into());
    }

    // 8. BitTorrent swarm health vs direct streaming & Animeko tier bonus
    if matches!(item.protocol, SourceProtocol::Http | SourceProtocol::Hls) {
        score += 14;
        reasons.push("流媒体直连秒播 +14".to_owned());
    }
    match item.tier {
        Some(0) => {
            score += 16;
            reasons.push("Animeko T0 高优源 +16".to_owned());
        }
        Some(1) => {
            score += 8;
            reasons.push("Animeko T1 优先源 +8".to_owned());
        }
        _ => {}
    }

    if let Some(seeders) = item.seeders {
        let (seeder_pts, label) = match seeders {
            0 => (-10, "无做种 -10"),
            1..=9 => (2, "做种数 1-9 +2"),
            10..=29 => (5, "做种数 10+ +5"),
            30..=99 => (8, "做种数 30+ +8"),
            _ => (10, "做种数 100+ +10"),
        };
        score += seeder_pts;
        reasons.push(label.to_owned());
    }

    ScoreBreakdown {
        score: score.clamp(0, 100),
        reasons,
        parsed,
    }
}

/// Deterministically scores a [`MediaSourceItem`] with optional per-subject [`SubjectSourceMemory`]
/// bonus points (`+12` provider, `+10` fansub, `+6` resolution, `+4` subtitle tag).
#[must_use]
pub fn score_source_item_with_memory(
    item: &MediaSourceItem,
    pref: &SourcePreference,
    memory: Option<&SubjectSourceMemory>,
) -> ScoreBreakdown {
    let mut breakdown = score_source_item(item, pref);
    let Some(mem) = memory else {
        return breakdown;
    };
    let mut bonus: i32 = 0;

    if let Some(prov) = mem
        .preferred_provider_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && item.provider.eq_ignore_ascii_case(prov)
    {
        bonus += 12;
        breakdown.reasons.push(format!("记忆首选源 ({prov}) +12"));
    }

    let fansub = breakdown
        .parsed
        .fansub_group
        .as_deref()
        .or(item.fansub_group.as_deref());
    if let (Some(mem_fansub), Some(got_fansub)) = (
        mem.preferred_fansub
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        fansub,
    ) && got_fansub
        .to_ascii_lowercase()
        .contains(&mem_fansub.to_ascii_lowercase())
    {
        bonus += 10;
        breakdown
            .reasons
            .push(format!("记忆字幕组 ({mem_fansub}) +10"));
    }

    let res = breakdown
        .parsed
        .resolution
        .as_deref()
        .or(item.resolution.as_deref());
    if let (Some(mem_res), Some(got_res)) = (
        mem.preferred_resolution
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        res,
    ) && got_res.eq_ignore_ascii_case(mem_res)
    {
        bonus += 6;
        breakdown.reasons.push(format!("记忆清晰度 ({mem_res}) +6"));
    }

    if let Some(mem_sub) = mem
        .preferred_subtitle_tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let matched = item
            .subtitle_tags
            .iter()
            .chain(breakdown.parsed.subtitle_tags.iter())
            .any(|t| t.eq_ignore_ascii_case(mem_sub));
        if matched {
            bonus += 4;
            breakdown.reasons.push(format!("记忆字幕 ({mem_sub}) +4"));
        }
    }

    if bonus > 0 {
        breakdown.score = (breakdown.score + bonus).clamp(0, 100);
    }
    breakdown
}

/// Applies [`score_source_item`] to `item` in place, hydrating missing parsed metadata fields.
pub fn apply_score(item: &mut MediaSourceItem, pref: &SourcePreference) {
    let breakdown = score_source_item(item, pref);
    if item.fansub_group.is_none() {
        item.fansub_group = breakdown.parsed.fansub_group;
    }
    if item.episode.is_none() {
        item.episode = breakdown.parsed.episode;
    }
    if item.resolution.is_none() {
        item.resolution = breakdown.parsed.resolution;
    }
    if item.video_codec.is_none() {
        item.video_codec = breakdown.parsed.video_codec;
    }
    if item.subtitle_tags.is_empty() {
        item.subtitle_tags = breakdown.parsed.subtitle_tags;
    }
    item.quality_score = breakdown.score;
    item.score_reasons = breakdown.reasons;
}

/// Scores every candidate with [`score_source_item`] and returns them sorted deterministically
/// (highest `quality_score` first, then highest `seeders`, then lexicographical `title`).
#[must_use]
pub fn rank_source_items(
    mut items: Vec<MediaSourceItem>,
    pref: &SourcePreference,
) -> Vec<MediaSourceItem> {
    for item in &mut items {
        apply_score(item, pref);
    }
    items.sort_by(|a, b| {
        b.quality_score
            .cmp(&a.quality_score)
            .then_with(|| a.tier.unwrap_or(2).cmp(&b.tier.unwrap_or(2)))
            .then_with(|| b.seeders.unwrap_or(0).cmp(&a.seeders.unwrap_or(0)))
            .then_with(|| a.title.cmp(&b.title))
    });
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_memory_boosts_matching_provider_fansub_res_and_sub() {
        let item = MediaSourceItem {
            id: "s1".into(),
            provider: "Mikan".into(),
            title: "[ANi] Test Show - 01 [1080p][AVC][CHS].mp4".into(),
            protocol: SourceProtocol::BitTorrent,
            uri: "magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            info_hash: None,
            fansub_group: Some("ANi".into()),
            episode: Some(1.0),
            resolution: Some("1080p".into()),
            video_codec: Some("AVC".into()),
            subtitle_tags: vec!["CHS".into()],
            file_size_bytes: None,
            seeders: Some(25),
            leechers: Some(2),
            published_at: None,
            quality_score: 0,
            score_reasons: Vec::new(),
            referer: None,
            user_agent: None,
            http_headers: Vec::new(),
            tier: Some(2),
            tags: Vec::new(),
        };
        let pref = SourcePreference::default();
        let base = score_source_item(&item, &pref);
        let mem = SubjectSourceMemory {
            subject_id: 400_602,
            preferred_provider_id: Some("Mikan".into()),
            preferred_fansub: Some("ANi".into()),
            preferred_resolution: Some("1080p".into()),
            preferred_subtitle_tag: Some("CHS".into()),
            custom_search_aliases: Vec::new(),
        };
        let boosted = score_source_item_with_memory(&item, &pref, Some(&mem));
        assert!(boosted.score > base.score);
        assert!(boosted.reasons.iter().any(|r| r.contains("记忆首选源")));
    }
}
