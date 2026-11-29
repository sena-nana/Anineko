//! Multi-source danmaku matching (DanDanPlay 16 MiB MD5 fingerprinting + community sources),
//! user filter rules, and non-overlapping lane layout.

use anineko_core::{DanmakuComment, DanmakuFilterRule};
use md5::{Digest, Md5};
use thiserror::Error;

/// Errors produced during danmaku matching or fetching.
#[derive(Debug, Error)]
pub enum DanmakuError {
    #[error("danmaku network request failed: {0}")]
    Network(String),
    #[error("I/O error while hashing video file: {0}")]
    Io(#[from] std::io::Error),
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

/// Computes lowercase hexadecimal MD5 digest over the provided byte slice (up to 16 MiB for DanDanPlay).
#[must_use]
pub fn compute_md5_hex(bytes: &[u8]) -> String {
    let digest = Md5::digest(bytes);
    let mut out = String::with_capacity(32);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Filters comments against enabled keyword/sender rules (baseline stub extended in M3).
#[must_use]
pub fn filter_comments(
    comments: &[DanmakuComment],
    rules: &[DanmakuFilterRule],
) -> Vec<DanmakuComment> {
    comments
        .iter()
        .filter(|comment| {
            !rules.iter().filter(|r| r.enabled).any(|rule| {
                if rule.case_sensitive {
                    comment.text.contains(&rule.pattern)
                } else {
                    comment
                        .text
                        .to_lowercase()
                        .contains(&rule.pattern.to_lowercase())
                }
            })
        })
        .cloned()
        .collect()
}
