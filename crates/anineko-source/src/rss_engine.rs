//! Pure RSS auto-follow matching, episode deduplication, and revision/score washout engine.

use anineko_core::{
    MediaSourceItem, RssRuleKind, RssSeenEpisodeRecord, RssSubscriptionRule, parse_anime_title,
};
use regex::RegexBuilder;

use crate::scorer::{SourcePreference, score_source_item};

/// Decision produced when evaluating a candidate against seen RSS history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RssMatchDecision {
    Skip,
    NewEpisode,
    UpgradeWashout { replaced_title: String },
}

/// Candidate item accepted by an RSS rule together with normalized dedup metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct RssMatchedCandidate {
    pub rule_id: String,
    pub subject_id: Option<u64>,
    pub episode_key: String,
    pub episode_number: Option<f32>,
    pub revision: u8,
    pub score: i32,
    pub decision: RssMatchDecision,
    pub item: MediaSourceItem,
}

fn compile_case_insensitive(pattern: &str) -> Option<regex::Regex> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return None;
    }
    RegexBuilder::new(trimmed)
        .case_insensitive(true)
        .build()
        .ok()
}

/// Computes a deterministic episode key for deduplicating and upgrading releases across polls.
#[must_use]
pub fn normalize_rss_episode_key(
    rule: &RssSubscriptionRule,
    raw_title: &str,
    parsed_title: &str,
    episode: Option<f32>,
) -> String {
    let base = match &rule.kind {
        RssRuleKind::SingleAnime { subject_id, .. } => format!("bg:{subject_id}"),
        RssRuleKind::GlobalFeed => {
            let clean: String = parsed_title
                .chars()
                .filter(|c| !c.is_whitespace())
                .flat_map(char::to_lowercase)
                .collect();
            if clean.is_empty() {
                format!("rule:{}", rule.id)
            } else {
                format!("title:{clean}")
            }
        }
    };
    match episode {
        Some(ep) => format!("{base}:ep:{:.1}", (ep * 10.0).round() / 10.0),
        None => {
            let fallback: String = raw_title
                .chars()
                .filter(|c| !c.is_whitespace())
                .flat_map(char::to_lowercase)
                .take(48)
                .collect();
            format!("{base}:raw:{fallback}")
        }
    }
}

/// Evaluates raw candidate releases for `rule`, filtering by regex/fansub/resolution/`min_episode`
/// and deciding whether each item is new, skipped as duplicate, or qualifies as a v2 / +10 score washout.
#[must_use]
pub fn evaluate_rss_candidates(
    rule: &RssSubscriptionRule,
    candidates: &[MediaSourceItem],
    existing_seen: &[RssSeenEpisodeRecord],
    base_prefs: &SourcePreference,
) -> Vec<RssMatchedCandidate> {
    if !rule.enabled {
        return Vec::new();
    }

    let include_re = compile_case_insensitive(&rule.include_regex);
    if !rule.include_regex.trim().is_empty() && include_re.is_none() {
        return Vec::new();
    }
    let exclude_re = compile_case_insensitive(&rule.exclude_regex);

    let mut rule_prefs = base_prefs.clone();
    if let Some(fansub) = rule
        .preferred_fansub
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        rule_prefs.preferred_groups.insert(0, fansub.to_owned());
    }
    if let Some(res) = rule
        .preferred_resolution
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        res.clone_into(&mut rule_prefs.preferred_resolution);
    }

    let (subject_id_opt, min_episode) = match &rule.kind {
        RssRuleKind::SingleAnime {
            subject_id,
            min_episode,
            ..
        } => (Some(*subject_id), *min_episode),
        RssRuleKind::GlobalFeed => (None, 0.0),
    };

    // Keep best candidate per normalized episode_key within the same batch first.
    let mut best_by_key: std::collections::HashMap<String, (RssMatchedCandidate, bool)> =
        std::collections::HashMap::new();

    let has_certain = candidates.iter().any(|item| {
        let parsed = parse_anime_title(&item.title);
        parsed
            .episode
            .or(item.episode)
            .and_then(|ep| rule.season.local_episode(ep, parsed.season))
            .is_some_and(|local| local.certain)
    });

    for item in candidates {
        if item.uri.trim().is_empty() {
            continue;
        }
        if let Some(re) = &include_re
            && !re.is_match(&item.title)
        {
            continue;
        }
        if let Some(re) = &exclude_re
            && re.is_match(&item.title)
        {
            continue;
        }

        let parsed = parse_anime_title(&item.title);
        if let Some(req_fansub) = rule
            .preferred_fansub
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let got = parsed
                .fansub_group
                .as_deref()
                .or(item.fansub_group.as_deref())
                .unwrap_or("");
            if !got.is_empty()
                && !got
                    .to_ascii_lowercase()
                    .contains(&req_fansub.to_ascii_lowercase())
                && !item
                    .title
                    .to_ascii_lowercase()
                    .contains(&req_fansub.to_ascii_lowercase())
            {
                // Soft filter if rule also has no explicit fansub regex; allow if item omits fansub,
                // skip mismatches when another fansub is explicitly tagged.
                continue;
            }
        }
        if let Some(req_res) = rule
            .preferred_resolution
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let got_res = parsed
                .resolution
                .as_deref()
                .or(item.resolution.as_deref())
                .unwrap_or("");
            if !got_res.is_empty() && !got_res.eq_ignore_ascii_case(req_res) {
                continue;
            }
        }

        let mut ep = parsed.episode.or(item.episode);
        if subject_id_opt.is_some()
            && let Some(release_ep) = ep
        {
            match rule.season.local_episode(release_ep, parsed.season) {
                // A later season's release may belong to a subtitled sequel, whose title has no
                // number, but never when this subject's own releases are there as well.
                Some(local)
                    if local.certain || !has_certain || parsed.season.is_none_or(|s| s <= 1) =>
                {
                    ep = Some(local.number);
                }
                _ => continue,
            }
        }
        if min_episode > 0.0
            && let Some(ep_num) = ep
            && ep_num + 0.01 < min_episode
        {
            continue;
        }

        let episode_key = normalize_rss_episode_key(rule, &item.title, &parsed.title, ep);
        let revision = parsed.revision.unwrap_or(1);
        let breakdown = score_source_item(item, &rule_prefs);

        // Compare against previously seen records for the same episode_key (or exact hash/magnet).
        let same_uri_seen = existing_seen
            .iter()
            .any(|s| s.magnet_or_url == item.uri || s.title == item.title);
        if same_uri_seen {
            continue;
        }

        let existing_for_ep = existing_seen
            .iter()
            .filter(|s| s.episode_key == episode_key)
            .max_by_key(|s| (s.revision, s.score));

        let decision = match existing_for_ep {
            None => RssMatchDecision::NewEpisode,
            Some(prev) => {
                if revision > prev.revision || breakdown.score >= prev.score + 10 {
                    RssMatchDecision::UpgradeWashout {
                        replaced_title: prev.title.clone(),
                    }
                } else {
                    RssMatchDecision::Skip
                }
            }
        };
        if decision == RssMatchDecision::Skip {
            continue;
        }

        let candidate = RssMatchedCandidate {
            rule_id: rule.id.clone(),
            subject_id: subject_id_opt,
            episode_key: episode_key.clone(),
            episode_number: ep,
            revision,
            score: breakdown.score,
            decision,
            item: item.clone(),
        };

        let replace = match best_by_key.get(&episode_key) {
            None => true,
            Some((cur, _)) => (revision, breakdown.score) > (cur.revision, cur.score),
        };
        if replace {
            best_by_key.insert(episode_key, (candidate, true));
        }
    }

    let mut out: Vec<RssMatchedCandidate> = best_by_key.into_values().map(|(c, _)| c).collect();
    out.sort_by(|a, b| {
        a.episode_number
            .unwrap_or(0.0)
            .total_cmp(&b.episode_number.unwrap_or(0.0))
    });
    out
}

#[cfg(test)]
mod tests {
    use anineko_core::SeasonContext;

    use super::*;
    use anineko_core::SourceProtocol;

    fn make_item(title: &str, uri: &str, seeders: u32) -> MediaSourceItem {
        let parsed = parse_anime_title(title);
        MediaSourceItem {
            id: uri.to_owned(),
            provider: "Mikan".to_owned(),
            title: title.to_owned(),
            protocol: SourceProtocol::BitTorrent,
            uri: uri.to_owned(),
            info_hash: None,
            fansub_group: parsed.fansub_group,
            episode: parsed.episode,
            resolution: parsed.resolution,
            video_codec: parsed.video_codec,
            subtitle_tags: parsed.subtitle_tags,
            file_size_bytes: Some(700_000_000),
            seeders: Some(seeders),
            leechers: Some(5),
            published_at: None,
            quality_score: 0,
            score_reasons: Vec::new(),
            referer: None,
            user_agent: None,
            http_headers: Vec::new(),
            tier: Some(2),
            tags: Vec::new(),
        }
    }

    #[test]
    fn rss_engine_filters_min_episode_regex_and_dedups() {
        let rule = RssSubscriptionRule {
            id: "r1".into(),
            name: "Frieren".into(),
            enabled: true,
            kind: RssRuleKind::SingleAnime {
                subject_id: 400_602,
                title: "葬送的芙莉莲".into(),
                min_episode: 10.0,
            },
            include_regex: "1080p".into(),
            exclude_regex: "CAM|720p".into(),
            ..Default::default()
        };

        let candidates = vec![
            make_item(
                "[LoliHouse] Sousou no Frieren - 09 [WebRip 1080p HEVC-10bit AAC].mkv",
                "magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                50,
            ),
            make_item(
                "[LoliHouse] Sousou no Frieren - 10 [WebRip 720p AVC].mkv",
                "magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                50,
            ),
            make_item(
                "[LoliHouse] Sousou no Frieren - 10 [WebRip 1080p HEVC-10bit AAC CHS].mkv",
                "magnet:?xt=urn:btih:cccccccccccccccccccccccccccccccccccccccc",
                50,
            ),
        ];

        let hits = evaluate_rss_candidates(&rule, &candidates, &[], &SourcePreference::default());
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].episode_number, Some(10.0));
        assert_eq!(hits[0].decision, RssMatchDecision::NewEpisode);

        // Seen record suppresses identical or lower-score candidate
        let seen = vec![RssSeenEpisodeRecord {
            rule_id: "r1".into(),
            subject_id: Some(400_602),
            episode_key: hits[0].episode_key.clone(),
            title: hits[0].item.title.clone(),
            magnet_or_url: hits[0].item.uri.clone(),
            revision: hits[0].revision,
            score: hits[0].score,
            matched_at_unix: 100,
            download_id: None,
        }];
        let second =
            evaluate_rss_candidates(&rule, &candidates, &seen, &SourcePreference::default());
        assert!(second.is_empty());
    }

    #[test]
    fn rss_engine_upgrades_on_v2_or_plus_10_score_washout() {
        let rule = RssSubscriptionRule {
            id: "r1".into(),
            name: "Frieren".into(),
            enabled: true,
            kind: RssRuleKind::SingleAnime {
                subject_id: 400_602,
                title: "葬送的芙莉莲".into(),
                min_episode: 1.0,
            },
            ..Default::default()
        };

        let initial = make_item(
            "[ANi] Sousou no Frieren - 12 [1080P][Baha][WEB-DL][AVC AAC][CHT].mp4",
            "magnet:?xt=urn:btih:1111111111111111111111111111111111111111",
            10,
        );
        let first_hits =
            evaluate_rss_candidates(&rule, &[initial], &[], &SourcePreference::default());
        assert_eq!(first_hits.len(), 1);

        let seen = vec![RssSeenEpisodeRecord {
            rule_id: "r1".into(),
            subject_id: Some(400_602),
            episode_key: first_hits[0].episode_key.clone(),
            title: first_hits[0].item.title.clone(),
            magnet_or_url: first_hits[0].item.uri.clone(),
            revision: 1,
            score: first_hits[0].score,
            matched_at_unix: 100,
            download_id: None,
        }];

        // v2 release washes out v1
        let v2_release = make_item(
            "[ANi] Sousou no Frieren - 12v2 [1080P][Baha][WEB-DL][AVC AAC][CHT].mp4",
            "magnet:?xt=urn:btih:2222222222222222222222222222222222222222",
            10,
        );
        let washout_v2 =
            evaluate_rss_candidates(&rule, &[v2_release], &seen, &SourcePreference::default());
        assert_eq!(washout_v2.len(), 1);
        assert!(matches!(
            washout_v2[0].decision,
            RssMatchDecision::UpgradeWashout { .. }
        ));
        assert_eq!(washout_v2[0].revision, 2);

        // Significantly higher-score release (+10) also washes out old low-score seen item
        let low_seen = vec![RssSeenEpisodeRecord {
            rule_id: "r1".into(),
            subject_id: Some(400_602),
            episode_key: first_hits[0].episode_key.clone(),
            title: "Raw 480p".into(),
            magnet_or_url: "magnet:?xt=urn:btih:3333333333333333333333333333333333333333".into(),
            revision: 1,
            score: 20,
            matched_at_unix: 100,
            download_id: None,
        }];
        let better_release = make_item(
            "[LoliHouse] Sousou no Frieren - 12 [WebRip 1080p HEVC-10bit AAC CHS].mkv",
            "magnet:?xt=urn:btih:4444444444444444444444444444444444444444",
            200,
        );
        let washout_score = evaluate_rss_candidates(
            &rule,
            &[better_release],
            &low_seen,
            &SourcePreference::default(),
        );
        assert_eq!(washout_score.len(), 1);
        assert!(matches!(
            washout_score[0].decision,
            RssMatchDecision::UpgradeWashout { .. }
        ));
    }

    #[test]
    fn rss_engine_reports_the_subjects_own_episode_numbers() {
        let rule = RssSubscriptionRule {
            id: "r2".into(),
            kind: RssRuleKind::SingleAnime {
                subject_id: 515_759,
                title: "葬送的芙莉莲 第二季".into(),
                min_episode: 1.0,
            },
            season: SeasonContext {
                season: Some(2),
                offset: 28,
                episode_count: 10,
                ..SeasonContext::default()
            },
            ..Default::default()
        };
        let continued = make_item(
            "[LoliHouse] Sousou no Frieren - 29 [WebRip 1080p HEVC-10bit AAC].mkv",
            "magnet:?xt=urn:btih:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            50,
        );
        let restarted = make_item(
            "[ANi] Sousou no Frieren S02E01 [1080P][WEB-DL].mp4",
            "magnet:?xt=urn:btih:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            50,
        );
        let hits = evaluate_rss_candidates(
            &rule,
            &[continued, restarted],
            &[],
            &SourcePreference::default(),
        );
        assert_eq!(hits.len(), 1, "both numberings are the same episode");
        assert_eq!(hits[0].episode_number, Some(1.0));
    }
}
