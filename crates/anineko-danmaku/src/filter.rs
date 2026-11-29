//! Danmaku comment filtering: keyword blocklist, compiled regex rules,
//! sender-hash blocking, and scroll/top/bottom mode toggles.

use std::collections::HashSet;

use anineko_core::{DanmakuComment, DanmakuFilterKind, DanmakuFilterRule, DanmakuMode};
use regex::{Regex, RegexBuilder};

use crate::DanmakuError;

#[derive(Debug, Clone)]
struct KeywordEntry {
    pattern: String,
    case_sensitive: bool,
}

/// Runtime danmaku filter supporting keywords, compiled regular expressions,
/// blocked sender hashes, and per-mode visibility toggles.
#[derive(Debug, Clone)]
pub struct DanmakuFilter {
    keywords: Vec<KeywordEntry>,
    regexes: Vec<Regex>,
    blocked_senders: HashSet<String>,
    allow_scroll: bool,
    allow_top: bool,
    allow_bottom: bool,
}

impl Default for DanmakuFilter {
    fn default() -> Self {
        Self {
            keywords: Vec::new(),
            regexes: Vec::new(),
            blocked_senders: HashSet::new(),
            allow_scroll: true,
            allow_top: true,
            allow_bottom: true,
        }
    }
}

impl DanmakuFilter {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Compiles a slice of [`DanmakuFilterRule`]s, returning an error if any enabled regex is invalid.
    pub fn from_rules(rules: &[DanmakuFilterRule]) -> Result<Self, DanmakuError> {
        let mut filter = Self::new();
        for rule in rules {
            filter.apply_rule(rule)?;
        }
        Ok(filter)
    }

    /// Compiles a slice of [`DanmakuFilterRule`]s, silently ignoring malformed regex rules.
    #[must_use]
    pub fn from_rules_lossy(rules: &[DanmakuFilterRule]) -> Self {
        let mut filter = Self::new();
        for rule in rules {
            let _ = filter.apply_rule(rule);
        }
        filter
    }

    /// Adds a single [`DanmakuFilterRule`] if enabled.
    pub fn apply_rule(&mut self, rule: &DanmakuFilterRule) -> Result<(), DanmakuError> {
        if !rule.enabled {
            return Ok(());
        }
        let pattern = rule.pattern.trim();
        if pattern.is_empty() {
            return Ok(());
        }
        match rule.kind {
            DanmakuFilterKind::Keyword => {
                self.add_keyword_with_case(pattern, rule.case_sensitive);
            }
            DanmakuFilterKind::Regex => {
                self.add_regex_with_case(pattern, rule.case_sensitive)?;
            }
            DanmakuFilterKind::SenderHash => {
                self.block_sender(pattern);
            }
            DanmakuFilterKind::Mode => match pattern.to_ascii_lowercase().as_str() {
                "scroll" | "roll" => self.set_mode_enabled(DanmakuMode::Scroll, false),
                "top" => self.set_mode_enabled(DanmakuMode::Top, false),
                "bottom" => self.set_mode_enabled(DanmakuMode::Bottom, false),
                _ => {}
            },
        }
        Ok(())
    }

    /// Adds a case-insensitive keyword to the blocklist.
    pub fn add_keyword(&mut self, keyword: impl Into<String>) {
        self.add_keyword_with_case(keyword, false);
    }

    /// Adds a keyword with explicit case-sensitivity to the blocklist.
    pub fn add_keyword_with_case(&mut self, keyword: impl Into<String>, case_sensitive: bool) {
        let kw = keyword.into();
        let trimmed = kw.trim();
        if trimmed.is_empty() {
            return;
        }
        let stored = if case_sensitive {
            trimmed.to_string()
        } else {
            trimmed.to_lowercase()
        };
        self.keywords.push(KeywordEntry {
            pattern: stored,
            case_sensitive,
        });
    }

    /// Compiles and adds a case-insensitive regex rule.
    pub fn add_regex(&mut self, pattern: &str) -> Result<(), DanmakuError> {
        self.add_regex_with_case(pattern, false)
    }

    /// Compiles and adds a regex rule with explicit case sensitivity.
    pub fn add_regex_with_case(
        &mut self,
        pattern: &str,
        case_sensitive: bool,
    ) -> Result<(), DanmakuError> {
        let trimmed = pattern.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let compiled = RegexBuilder::new(trimmed)
            .case_insensitive(!case_sensitive)
            .size_limit(1 << 20)
            .build()
            .map_err(|e| DanmakuError::InvalidRegex {
                pattern: trimmed.to_string(),
                reason: e.to_string(),
            })?;
        self.regexes.push(compiled);
        Ok(())
    }

    /// Blocks all comments from a specific sender hash.
    pub fn block_sender(&mut self, sender_hash: impl Into<String>) {
        let hash = sender_hash.into();
        let trimmed = hash.trim();
        if !trimmed.is_empty() {
            self.blocked_senders.insert(trimmed.to_ascii_lowercase());
        }
    }

    /// Removes a sender hash from the blocklist.
    pub fn unblock_sender(&mut self, sender_hash: &str) {
        self.blocked_senders
            .remove(&sender_hash.trim().to_ascii_lowercase());
    }

    /// Enables or disables rendering of a given [`DanmakuMode`] (`Scroll`, `Top`, `Bottom`).
    pub fn set_mode_enabled(&mut self, mode: DanmakuMode, enabled: bool) {
        match mode {
            DanmakuMode::Scroll => self.allow_scroll = enabled,
            DanmakuMode::Top => self.allow_top = enabled,
            DanmakuMode::Bottom => self.allow_bottom = enabled,
        }
    }

    #[must_use]
    pub const fn is_mode_enabled(&self, mode: DanmakuMode) -> bool {
        match mode {
            DanmakuMode::Scroll => self.allow_scroll,
            DanmakuMode::Top => self.allow_top,
            DanmakuMode::Bottom => self.allow_bottom,
        }
    }

    /// Returns `true` if `comment` is blocked by any active rule or mode toggle.
    #[must_use]
    pub fn is_blocked(&self, comment: &DanmakuComment) -> bool {
        if !self.is_mode_enabled(comment.mode) {
            return true;
        }
        if let Some(sender) = comment.sender_hash.as_deref()
            && self
                .blocked_senders
                .contains(&sender.trim().to_ascii_lowercase())
        {
            return true;
        }
        if !self.keywords.is_empty() {
            let mut lower_cache: Option<String> = None;
            for entry in &self.keywords {
                if entry.case_sensitive {
                    if comment.text.contains(&entry.pattern) {
                        return true;
                    }
                } else {
                    let lower = lower_cache.get_or_insert_with(|| comment.text.to_lowercase());
                    if lower.contains(&entry.pattern) {
                        return true;
                    }
                }
            }
        }
        if self.regexes.iter().any(|re| re.is_match(&comment.text)) {
            return true;
        }
        false
    }

    /// Filters a slice of comments, returning only those that pass all active rules.
    #[must_use]
    pub fn filter_comments(&self, comments: &[DanmakuComment]) -> Vec<DanmakuComment> {
        comments
            .iter()
            .filter(|c| !self.is_blocked(c))
            .cloned()
            .collect()
    }
}

/// Convenience helper preserving the M0 contract while supporting all [`DanmakuFilterKind`]s.
#[must_use]
pub fn filter_comments(
    comments: &[DanmakuComment],
    rules: &[DanmakuFilterRule],
) -> Vec<DanmakuComment> {
    let filter = DanmakuFilter::from_rules_lossy(rules);
    filter.filter_comments(comments)
}
