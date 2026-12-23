//! Multi-source danmaku engine for Anineko:
//! - Dandanplay 16 MiB MD5 file hasher ([`compute_dandanplay_hash`])
//! - [`DanmakuProvider`] + [`DandanplayClient`] (`/api/v2/match` & `/api/v2/comment/{episodeId}?withRelated=true`)
//! - Dandanplay JSON + Bilibili XML/JSON comment parsers
//! - [`DemoDanmakuProvider`] offline seed fallback
//! - [`DanmakuFilter`] with keyword blocklist, compiled regex rules, sender blocking, and mode toggles
//! - Collision-free [`DanmakuLayoutEngine`] producing normalized [`PositionedDanmaku`] items

pub mod filter;
pub mod hasher;
pub mod layout;
pub mod parser;
pub mod provider;

use anineko_core::DanmakuComment;
use thiserror::Error;

pub use filter::{DanmakuFilter, filter_comments};
pub use hasher::{
    DANDANPLAY_HASH_LIMIT_BYTES, FileFingerprint, compute_dandanplay_hash,
    compute_dandanplay_hash_from_reader, compute_md5_hex,
};
pub use layout::{
    DanmakuLayoutConfig, DanmakuLayoutEngine, PositionedDanmaku, format_positioned_danmaku_as_ass,
};
pub use parser::{parse_bilibili_json, parse_bilibili_xml, parse_dandanplay_comments_json};
pub use provider::{
    DandanplayClient, DandanplayConfig, DandanplayMatchCandidate, DandanplayMatchResponse,
    DemoDanmakuProvider, FallbackDanmakuProvider, load_local_danmaku_file,
};

/// Errors produced during danmaku matching, fetching, parsing, or regex compilation.
#[derive(Debug, Error)]
pub enum DanmakuError {
    #[error("danmaku network request failed: {0}")]
    Network(String),
    #[error("danmaku service rejected the credentials")]
    Unauthorized,
    #[error("I/O error while hashing video file: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse danmaku payload: {0}")]
    Parse(String),
    #[error("invalid danmaku regex `{pattern}`: {reason}")]
    InvalidRegex { pattern: String, reason: String },
    #[error("no danmaku match found for query")]
    NoMatch,
}

/// Query inputs for locating an episode's danmaku pool.
#[derive(Debug, Clone, PartialEq)]
pub struct DanmakuMatchQuery {
    pub file_name: String,
    pub file_size_bytes: Option<u64>,
    pub head_16mb_md5: Option<String>,
    pub subject_id: Option<u64>,
    pub episode: Option<f32>,
}

/// Pluggable danmaku source contract.
pub trait DanmakuProvider: Send + Sync {
    fn provider_name(&self) -> &'static str;
    fn fetch_comments(
        &self,
        query: &DanmakuMatchQuery,
    ) -> Result<Vec<DanmakuComment>, DanmakuError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use anineko_core::{DanmakuFilterKind, DanmakuFilterRule, DanmakuMode};
    use std::io::Write;
    use std::path::PathBuf;

    fn unique_temp_file(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "anineko-dmk-{name}-{}-{nanos}.bin",
            std::process::id()
        ))
    }

    #[test]
    fn dandanplay_hash_hashes_exact_first_16_mib_of_temp_file() {
        let path_a = unique_temp_file("16mib-a");
        let path_b = unique_temp_file("16mib-b");

        // Build deterministic 16 MiB head block (256 * 64 KiB).
        let chunk = [0x5Au8; 64 * 1024];
        {
            let mut f = std::fs::File::create(&path_a).expect("create file a");
            for _ in 0..256 {
                f.write_all(&chunk).expect("write head chunk");
            }
            // Tail bytes beyond 16 MiB must be ignored by Dandanplay hash.
            f.write_all(b"TAIL_ALPHA_111111").expect("write tail a");
        }
        {
            let mut f = std::fs::File::create(&path_b).expect("create file b");
            for _ in 0..256 {
                f.write_all(&chunk).expect("write head chunk");
            }
            f.write_all(b"TAIL_BETA_999999999999")
                .expect("write tail b");
        }

        let hash_a = compute_dandanplay_hash(&path_a).expect("hash a");
        let hash_b = compute_dandanplay_hash(&path_b).expect("hash b");
        assert_eq!(hash_a.len(), 32);
        assert_eq!(
            hash_a, hash_b,
            "bytes after first 16 MiB must not alter Dandanplay MD5"
        );

        let fp = FileFingerprint::from_path(&path_a).expect("fingerprint a");
        assert_eq!(fp.head_16mb_md5, hash_a);
        assert!(fp.file_size_bytes > DANDANPLAY_HASH_LIMIT_BYTES);

        let _ = std::fs::remove_file(&path_a);
        let _ = std::fs::remove_file(&path_b);
    }

    #[test]
    fn dandanplay_json_and_match_responses_parse_cleanly() {
        let match_json = r#"{
            "isMatched": true,
            "matches": [
                {
                    "episodeId": 182450008,
                    "animeId": 18245,
                    "animeTitle": "葬送的芙莉莲",
                    "episodeTitle": "第 8 话 葬送的芙莉莲",
                    "shift": 1.5
                }
            ]
        }"#;
        let matched = DandanplayClient::parse_match_response(match_json).expect("parse match");
        assert!(matched.is_matched);
        assert_eq!(matched.matches.len(), 1);
        assert_eq!(matched.matches[0].episode_id, 182_450_008);
        assert!((matched.matches[0].shift - 1.5).abs() < 1e-6);

        let comments_json = r#"{
            "count": 4,
            "comments": [
                { "cid": 1002, "p": "45.5,5,9684477,user_top", "m": "顶部高能" },
                { "cid": 1001, "p": "12.25,1,16777215,user_scroll", "m": "前方核能" },
                { "cid": 1003, "p": "60.0,4,16776960,user_bot", "m": "底部字幕君辛苦了" },
                { "cid": 1004, "p": "invalid,1,0,u", "m": "bad timestamp skipped" }
            ]
        }"#;
        let comments = parse_dandanplay_comments_json(comments_json).expect("parse comments");
        assert_eq!(comments.len(), 3);
        // Sorted chronologically by time_secs
        assert_eq!(comments[0].id, "ddp-1001");
        assert_eq!(comments[0].mode, DanmakuMode::Scroll);
        assert_eq!(comments[0].color_rgb, 0xFF_FF_FF);
        assert_eq!(comments[1].mode, DanmakuMode::Top);
        assert_eq!(comments[2].mode, DanmakuMode::Bottom);
        assert_eq!(comments[2].color_rgb, 0xFF_FF_00);

        let client = DandanplayClient::with_default_config();
        assert_eq!(
            client.comment_endpoint_url(182_450_008),
            "https://api.dandanplay.net/api/v2/comment/182450008?withRelated=true"
        );
    }

    #[test]
    fn bilibili_xml_and_json_parsers_decode_entities_and_modes() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <i>
            <d p="15.2,1,25,16777215,1700000000,0,abc123,9001">A &amp; B &lt;3&gt;</d>
            <d p="3.0,5,30,16711680,1700000001,0,def456,9002">顶部红字</d>
            <d p="20.0,4,22,65280,1700000002,0,ghi789,9003">底部绿字</d>
        </i>"#;
        let xml_comments = parse_bilibili_xml(xml).expect("parse xml");
        assert_eq!(xml_comments.len(), 3);
        assert_eq!(xml_comments[0].mode, DanmakuMode::Top);
        assert_eq!(xml_comments[0].font_size, 30);
        assert_eq!(xml_comments[1].text, "A & B <3>");
        assert_eq!(xml_comments[1].id, "bili-9001");
        assert_eq!(xml_comments[2].mode, DanmakuMode::Bottom);

        let json = r#"{
            "data": [
                { "id": 42, "progress": 5500, "mode": 1, "fontsize": 25, "color": 16777215, "content": "JSON 弹幕", "midHash": "m42" }
            ]
        }"#;
        let json_comments = parse_bilibili_json(json).expect("parse bilibili json");
        assert_eq!(json_comments.len(), 1);
        assert!((json_comments[0].time_secs - 5.5).abs() < 1e-6);
        assert_eq!(json_comments[0].sender_hash.as_deref(), Some("m42"));
    }

    #[test]
    fn filter_blocks_keywords_compiled_regexes_senders_and_modes() {
        let comments = vec![
            DanmakuComment {
                id: "1".into(),
                time_secs: 1.0,
                mode: DanmakuMode::Scroll,
                color_rgb: 0xFF_FF_FF,
                font_size: 25,
                text: "剧透警告：最后他赢了".into(),
                sender_hash: Some("u1".into()),
                source: "Test".into(),
            },
            DanmakuComment {
                id: "2".into(),
                time_secs: 2.0,
                mode: DanmakuMode::Scroll,
                color_rgb: 0xFF_FF_FF,
                font_size: 25,
                text: "233333333".into(),
                sender_hash: Some("u2".into()),
                source: "Test".into(),
            },
            DanmakuComment {
                id: "3".into(),
                time_secs: 3.0,
                mode: DanmakuMode::Top,
                color_rgb: 0xFF_FF_FF,
                font_size: 25,
                text: "顶部弹幕".into(),
                sender_hash: Some("u3".into()),
                source: "Test".into(),
            },
            DanmakuComment {
                id: "4".into(),
                time_secs: 4.0,
                mode: DanmakuMode::Bottom,
                color_rgb: 0xFF_FF_FF,
                font_size: 25,
                text: "正常弹幕".into(),
                sender_hash: Some("spammer".into()),
                source: "Test".into(),
            },
            DanmakuComment {
                id: "5".into(),
                time_secs: 5.0,
                mode: DanmakuMode::Scroll,
                color_rgb: 0xFF_FF_FF,
                font_size: 25,
                text: "这一段作画太神了！".into(),
                sender_hash: Some("good_user".into()),
                source: "Test".into(),
            },
        ];

        let rules = vec![
            DanmakuFilterRule {
                id: "r1".into(),
                enabled: true,
                kind: DanmakuFilterKind::Keyword,
                pattern: "剧透".into(),
                case_sensitive: false,
            },
            DanmakuFilterRule {
                id: "r2".into(),
                enabled: true,
                kind: DanmakuFilterKind::Regex,
                pattern: r"^23{4,}$".into(),
                case_sensitive: false,
            },
            DanmakuFilterRule {
                id: "r3".into(),
                enabled: true,
                kind: DanmakuFilterKind::SenderHash,
                pattern: "SPAMMER".into(),
                case_sensitive: false,
            },
            DanmakuFilterRule {
                id: "r4".into(),
                enabled: true,
                kind: DanmakuFilterKind::Mode,
                pattern: "top".into(),
                case_sensitive: false,
            },
        ];

        let filter = DanmakuFilter::from_rules(&rules).expect("valid rules");
        let kept = filter.filter_comments(&comments);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].id, "5");

        // Invalid regex reports structured error
        let mut bad_filter = DanmakuFilter::new();
        assert!(matches!(
            bad_filter.add_regex("[unclosed"),
            Err(DanmakuError::InvalidRegex { .. })
        ));
    }

    #[test]
    fn layout_engine_allocates_collision_free_lanes_across_scroll_top_and_bottom() {
        let mut engine = DanmakuLayoutEngine::new(DanmakuLayoutConfig {
            scroll_duration_secs: 8.0,
            fixed_duration_secs: 4.0,
            opacity: 0.8,
            density: 1.0,
            max_lanes: 8,
            ..DanmakuLayoutConfig::default()
        });

        let mut burst = Vec::new();
        for i in 0..5 {
            burst.push(DanmakuComment {
                id: format!("s{i}"),
                time_secs: 10.0 + (i as f64) * 0.05,
                mode: DanmakuMode::Scroll,
                color_rgb: 0xFF_FF_FF,
                font_size: 25,
                text: format!("并发滚动弹幕测试消息 #{i}"),
                sender_hash: None,
                source: "Test".into(),
            });
        }
        for i in 0..2 {
            burst.push(DanmakuComment {
                id: format!("t{i}"),
                time_secs: 10.0,
                mode: DanmakuMode::Top,
                color_rgb: 0x93_C5_FD,
                font_size: 25,
                text: format!("顶部固定 #{i}"),
                sender_hash: None,
                source: "Test".into(),
            });
            burst.push(DanmakuComment {
                id: format!("b{i}"),
                time_secs: 10.0,
                mode: DanmakuMode::Bottom,
                color_rgb: 0xA7_F3_D0,
                font_size: 25,
                text: format!("底部固定 #{i}"),
                sender_hash: None,
                source: "Test".into(),
            });
        }

        engine.load_comments(burst);
        let positioned = engine.layout_at(11.0);
        assert_eq!(positioned.len(), 9);

        // Verify zero collisions for every pair sharing a mode and lane!
        for i in 0..positioned.len() {
            for j in (i + 1)..positioned.len() {
                let a = &positioned[i];
                let b = &positioned[j];
                if a.mode == b.mode && a.lane == b.lane {
                    let a_right = a.x_norm + a.width_norm;
                    let b_right = b.x_norm + b.width_norm;
                    let overlaps = a.x_norm < b_right && b.x_norm < a_right;
                    assert!(
                        !overlaps,
                        "collision detected on {:?} lane {}: {a:?} vs {b:?}",
                        a.mode, a.lane
                    );
                }
            }
        }

        // All 5 simultaneous scroll comments must occupy distinct lanes 0..5.
        let mut scroll_lanes: Vec<usize> = positioned
            .iter()
            .filter(|p| p.mode == DanmakuMode::Scroll)
            .map(|p| p.lane)
            .collect();
        scroll_lanes.sort_unstable();
        assert_eq!(scroll_lanes, vec![0, 1, 2, 3, 4]);

        // Opacity propagates to color_rgba[3].
        assert_eq!(positioned[0].color_rgba[3], 204);
    }

    #[test]
    fn layout_engine_handles_seek_reset_live_injection_and_density_controls() {
        let mut engine = DanmakuLayoutEngine::default();
        let seeds = DemoDanmakuProvider::seed_comments();
        assert!(seeds.len() >= 10);
        engine.load_comments(seeds);

        // Advance to t=5.0 -> early comments appear.
        let at_5 = engine.layout_at(5.0);
        assert!(!at_5.is_empty());

        // Seek to t=412.0 -> clears pre-412 active comments.
        engine.seek(412.0);
        let at_412 = engine.layout_at(412.0);
        assert!(
            at_412.is_empty(),
            "seek reset must clear stale pre-seek active comments"
        );

        // Inject live user comment at t=412.0 -> immediately visible with is_live = true!
        let live = engine
            .push_live_comment("现场发一条弹幕！", DanmakuMode::Scroll, 0xFF_66_CC, 412.0)
            .expect("live comment injected");
        let after_live = engine.layout_at(412.5);
        let found = after_live
            .iter()
            .find(|p| p.id == live.id)
            .expect("live comment must render immediately");
        assert!(found.is_live);
        assert_eq!(found.color_rgba[0], 0xFF);
        assert_eq!(found.color_rgba[1], 0x66);
        assert_eq!(found.color_rgba[2], 0xCC);
        assert!(found.x_norm < 1.0);

        // Opacity & density runtime updates apply immediately.
        engine.set_opacity(0.5);
        engine.set_density(0.25);
        let updated = engine.layout_at(413.5);
        assert!(!updated.is_empty());
        assert!(updated.iter().all(|p| (p.opacity - 0.5).abs() < 1e-6));
        assert!(
            updated
                .iter()
                .all(|p| p.lane < engine.config().effective_lanes())
        );
    }
}
