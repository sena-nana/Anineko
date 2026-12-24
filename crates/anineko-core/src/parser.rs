//! Anime release title parser supporting Chinese and international fansub conventions
//! (LoliHouse, ANi, VCB-Studio, Nekomoe kissaten, Sakurato, Lilith-Raws, 喵萌奶茶屋, etc.).

use serde::{Deserialize, Serialize};

use crate::episodes::{special_episode_index, special_episode_number};

/// Structured metadata extracted from a torrent or media release filename.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ParsedAnimeTitle {
    pub raw: String,
    pub fansub_group: Option<String>,
    pub title: String,
    pub alt_titles: Vec<String>,
    pub season: Option<u32>,
    pub episode: Option<f32>,
    pub episode_range: Option<(u32, u32)>,
    pub revision: Option<u8>,
    pub resolution: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub bit_depth: Option<u8>,
    pub source: Option<String>,
    pub subtitle_tags: Vec<String>,
    pub container: Option<String>,
}

const KNOWN_VIDEO_EXTENSIONS: &[&str] = &["mkv", "mp4", "ts", "m2ts", "avi", "webm", "mov", "m4v"];

#[derive(Debug, Clone)]
struct Segment {
    text: String,
    bracketed: bool,
}

/// Parses an anime release title or filename into structured metadata.
#[must_use]
pub fn parse_anime_title(input: &str) -> ParsedAnimeTitle {
    let raw = input.trim().to_owned();
    let mut parsed = ParsedAnimeTitle {
        raw: raw.clone(),
        ..ParsedAnimeTitle::default()
    };

    if raw.is_empty() {
        return parsed;
    }

    // Strip known video file extension if present at the end.
    let working = strip_container_extension(&raw, &mut parsed.container);

    // Split into bracketed (`[...]`, `【...】`, `(...)`) and bare text segments.
    let segments = tokenize_segments(working);

    let mut title_candidates: Vec<String> = Vec::new();

    for (idx, seg) in segments.iter().enumerate() {
        let trimmed = seg.text.trim();
        if trimmed.is_empty() {
            continue;
        }

        // First bracketed segment is almost always the fansub group (unless it is a pure
        // technical tag or season announcement like `★07月新番★`).
        if idx == 0 && seg.bracketed && !looks_like_metadata_bundle(trimmed) {
            parsed.fansub_group = Some(clean_group_name(trimmed));
            continue;
        }

        // Skip seasonal banner markers like `★07月新番★` or recruitment notices `招募翻译`.
        if is_noise_segment(trimmed) {
            continue;
        }

        if seg.bracketed {
            // Try parsing as a pure episode / episode-range bracket first (e.g. `[08]`, `[03v3]`, `[01-12]`, `[12.5]`).
            if let Some((ep, rev)) =
                parse_special_token(trimmed).or_else(|| parse_exact_episode_token(trimmed))
            {
                // `[OVA][01]`: the marker comes first and the number after it.
                if parsed.episode == Some(special_episode_number(1.0))
                    && special_episode_index(ep).is_none()
                {
                    parsed.episode = Some(special_episode_number(ep));
                } else if parsed.episode.is_none() {
                    parsed.episode = Some(ep);
                }
                if rev.is_some() {
                    parsed.revision = rev;
                }
                continue;
            }
            if let Some(range) = parse_exact_episode_range(trimmed) {
                if parsed.episode_range.is_none() {
                    parsed.episode_range = Some(range);
                }
                continue;
            }

            // Extract technical metadata (resolution, codec, bit depth, source, subtitles, container).
            let matched_meta = extract_metadata_from_segment(trimmed, &mut parsed);
            if matched_meta {
                continue;
            }

            // If this bracketed segment had no technical tags and isn't a known platform tag
            // (e.g., `[Baha]`, `[B-Global]`), treat it as a title candidate (common in
            // `【喵萌奶茶屋】[番剧名][03][1080p]` or `[BeanSub][Title][12]`).
            if !is_release_platform_tag(trimmed) {
                title_candidates.push(trimmed.to_owned());
            }
        } else {
            // Bare segment outside brackets: typically `Title / AltTitle - 01v2` or `Title S02 - 04`.
            let cleaned = extract_bare_episode_and_season(trimmed, &mut parsed);
            if !cleaned.is_empty() {
                title_candidates.push(cleaned);
            }
        }
    }

    // Consolidate title candidates into primary title + alt titles, extracting any inline season markers.
    let combined_title = title_candidates
        .into_iter()
        .map(|s| normalize_title_fragment(&s))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

    let (primary, alts) = split_multilingual_titles(&combined_title, &mut parsed.season);
    if parsed.season.is_none() {
        parsed.season = crate::episodes::season_from_title(&combined_title);
    }
    parsed.title = primary;
    parsed.alt_titles = alts;

    // Deduplicate subtitle tags while preserving order.
    let mut deduped_subs = Vec::new();
    for tag in parsed.subtitle_tags {
        if !deduped_subs.contains(&tag) {
            deduped_subs.push(tag);
        }
    }
    parsed.subtitle_tags = deduped_subs;

    parsed
}

fn strip_container_extension<'a>(input: &'a str, container: &mut Option<String>) -> &'a str {
    if let Some((stem, ext)) = input.rsplit_once('.') {
        let lower = ext.to_ascii_lowercase();
        if KNOWN_VIDEO_EXTENSIONS.contains(&lower.as_str()) {
            *container = Some(lower);
            return stem;
        }
    }
    input
}

fn tokenize_segments(input: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut buf = String::new();
    let mut closing: Option<char> = None;

    for ch in input.chars() {
        if let Some(close) = closing {
            if ch == close {
                segments.push(Segment {
                    text: std::mem::take(&mut buf),
                    bracketed: true,
                });
                closing = None;
            } else {
                buf.push(ch);
            }
        } else {
            let next_close = match ch {
                '[' => Some(']'),
                '【' => Some('】'),
                '(' => Some(')'),
                '（' => Some('）'),
                _ => None,
            };
            if let Some(close) = next_close {
                if !buf.trim().is_empty() {
                    segments.push(Segment {
                        text: std::mem::take(&mut buf),
                        bracketed: false,
                    });
                } else {
                    buf.clear();
                }
                closing = Some(close);
            } else {
                buf.push(ch);
            }
        }
    }

    if !buf.trim().is_empty() {
        segments.push(Segment {
            text: buf,
            bracketed: closing.is_some(),
        });
    }

    segments
}

fn clean_group_name(text: &str) -> String {
    text.trim()
        .trim_matches(|c: char| matches!(c, '★' | '☆' | ' '))
        .to_owned()
}

fn is_noise_segment(text: &str) -> bool {
    let t = text.trim();
    if t.contains("月新番") || t.contains("招募") || t.contains("新番") && t.contains('★')
    {
        return true;
    }
    matches!(
        t.to_ascii_lowercase().as_str(),
        "fin" | "end" | "batch" | "complete"
    )
}

fn is_release_platform_tag(text: &str) -> bool {
    matches!(
        text.trim().to_ascii_lowercase().as_str(),
        "baha"
            | "bahamut"
            | "b-global"
            | "bilibili"
            | "cr"
            | "crunchyroll"
            | "amzn"
            | "nf"
            | "netflix"
            | "hidive"
            | "abema"
            | "at-x"
            | "sentai"
            | "vrv"
    )
}

fn looks_like_metadata_bundle(text: &str) -> bool {
    let mut probe = ParsedAnimeTitle::default();
    extract_metadata_from_segment(text, &mut probe)
}

fn parse_exact_episode_token(text: &str) -> Option<(f32, Option<u8>)> {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    let stripped = lower
        .strip_prefix("ep.")
        .or_else(|| lower.strip_prefix("ep"))
        .or_else(|| lower.strip_prefix("e"))
        .or_else(|| lower.strip_prefix('#'))
        .unwrap_or(&lower)
        .trim();

    // Strip optional Chinese `第...话/集` wrapper.
    let stripped = stripped
        .strip_prefix('第')
        .unwrap_or(stripped)
        .trim_end_matches(['话', '話', '集'])
        .trim();

    // Strip optional trailing `end` / `fin` marker attached to episode like `12END`.
    let stripped = stripped
        .strip_suffix("end")
        .or_else(|| stripped.strip_suffix("fin"))
        .unwrap_or(stripped)
        .trim();

    // Split optional `v2`/`v3` revision suffix.
    let (num_part, rev) = split_revision(stripped);

    if num_part.is_empty() || num_part.len() > 6 {
        return None;
    }
    if !num_part.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    // Reject years like 2024 or resolutions like 1080/720.
    let value: f32 = num_part.parse().ok()?;
    if !(0.0..=999.5).contains(&value) {
        return None;
    }
    // Avoid mistaking `720` or `480` bare numbers for episode numbers unless prefixed.
    if (value == 480.0 || value == 720.0) && trimmed.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((value, rev))
}

/// Parses `SP`, `SP01`, `OVA 2`, `OAD` or `特别篇` into a special's stored number.
fn parse_special_token(text: &str) -> Option<(f32, Option<u8>)> {
    let lower = text.trim().to_ascii_lowercase();
    let rest = [
        "special",
        "sp",
        "ova",
        "oad",
        "特别篇",
        "特別篇",
        "番外篇",
        "番外",
    ]
    .iter()
    .find_map(|mark| lower.strip_prefix(mark))?;
    let (number, rev) = split_revision(rest.trim_start_matches([' ', '-', '.', '_', '#']));
    if number.is_empty() {
        return Some((special_episode_number(1.0), rev));
    }
    if number.len() > 4 || !number.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    Some((special_episode_number(number.parse().ok()?), rev))
}

fn split_revision(token: &str) -> (&str, Option<u8>) {
    if let Some(pos) = token.rfind('v') {
        let (left, right) = token.split_at(pos);
        let rev_digits = &right[1..];
        if !left.is_empty()
            && !rev_digits.is_empty()
            && rev_digits.chars().all(|c| c.is_ascii_digit())
            && let Ok(rev) = rev_digits.parse::<u8>()
            && (1..=9).contains(&rev)
        {
            return (left, Some(rev));
        }
    }
    (token, None)
}

fn parse_exact_episode_range(text: &str) -> Option<(u32, u32)> {
    let trimmed = text.trim();
    let (left, right) = trimmed
        .split_once('-')
        .or_else(|| trimmed.split_once('~'))?;
    let l = left.trim().trim_start_matches(['E', 'e', 'P', 'p']);
    let r = right.trim().trim_start_matches(['E', 'e', 'P', 'p']);
    if l.is_empty()
        || r.is_empty()
        || !l.chars().all(|c| c.is_ascii_digit())
        || !r.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let start: u32 = l.parse().ok()?;
    let end: u32 = r.parse().ok()?;
    if start <= end && end <= 500 && start < 1900 {
        Some((start, end))
    } else {
        None
    }
}

fn extract_metadata_from_segment(segment: &str, parsed: &mut ParsedAnimeTitle) -> bool {
    let mut matched_any = false;
    let lower_full = segment.to_ascii_lowercase();

    // Check Chinese / multi-word subtitle phrases first.
    if segment.contains("简繁日") || segment.contains("簡繁日") {
        push_sub(parsed, "CHS");
        push_sub(parsed, "CHT");
        push_sub(parsed, "JP");
        matched_any = true;
    } else {
        if segment.contains("简日") || segment.contains("簡日") {
            push_sub(parsed, "CHS");
            push_sub(parsed, "JP");
            matched_any = true;
        }
        if segment.contains("繁日") {
            push_sub(parsed, "CHT");
            push_sub(parsed, "JP");
            matched_any = true;
        }
        if segment.contains("简繁") || segment.contains("簡繁") {
            push_sub(parsed, "CHS");
            push_sub(parsed, "CHT");
            matched_any = true;
        }
        if segment.contains("简体") || segment.contains("簡體") || segment.contains("简中") {
            push_sub(parsed, "CHS");
            matched_any = true;
        }
        if segment.contains("繁体") || segment.contains("繁體") || segment.contains("繁中") {
            push_sub(parsed, "CHT");
            matched_any = true;
        }
        if segment.contains("日语") || segment.contains("日文") {
            push_sub(parsed, "JP");
            matched_any = true;
        }
    }
    if segment.contains("内封") || segment.contains("內封") || lower_full.contains("softsub") {
        push_sub(parsed, "SOFT");
        matched_any = true;
    }
    if segment.contains("内嵌") || segment.contains("內嵌") || lower_full.contains("hardsub") {
        push_sub(parsed, "HARD");
        matched_any = true;
    }
    if segment.contains("字幕") || segment.contains("双语") || segment.contains("雙語") {
        matched_any = true;
    }

    // Split on spaces, underscores, slashes, `&`, `+`, `,`.
    for raw_tok in
        segment.split(|c: char| c.is_whitespace() || matches!(c, '_' | '/' | '&' | '+' | ',' | '|'))
    {
        let tok = raw_tok.trim();
        if tok.is_empty() {
            continue;
        }
        let lower = tok.to_ascii_lowercase();

        // Compound tokens like `Ma10p_1080p` (already split on `_`), `HEVC-10bit`, `x265-10bit`.
        if lower.contains("10bit")
            || lower.contains("10-bit")
            || lower == "ma10p"
            || lower == "hi10p"
        {
            parsed.bit_depth = Some(10);
            matched_any = true;
        } else if lower.contains("8bit") || lower.contains("8-bit") {
            parsed.bit_depth = Some(8);
            matched_any = true;
        }

        // Resolution
        if matches!(lower.as_str(), "2160p" | "4k" | "3840x2160" | "uhd") {
            parsed.resolution = Some("2160p".into());
            matched_any = true;
            continue;
        }
        if matches!(lower.as_str(), "1080p" | "1920x1080" | "fhd") {
            parsed.resolution = Some("1080p".into());
            matched_any = true;
            continue;
        }
        if matches!(lower.as_str(), "720p" | "1280x720" | "hd") {
            parsed.resolution = Some("720p".into());
            matched_any = true;
            continue;
        }
        if matches!(lower.as_str(), "480p" | "576p") {
            parsed.resolution = Some(lower);
            matched_any = true;
            continue;
        }

        // Video codecs
        if lower.starts_with("hevc")
            || lower.starts_with("x265")
            || lower.starts_with("h265")
            || lower.starts_with("h.265")
        {
            parsed.video_codec = Some("HEVC".into());
            matched_any = true;
            continue;
        }
        if lower.starts_with("avc")
            || lower.starts_with("x264")
            || lower.starts_with("h264")
            || lower.starts_with("h.264")
        {
            parsed.video_codec = Some("AVC".into());
            matched_any = true;
            continue;
        }
        if lower == "av1" {
            parsed.video_codec = Some("AV1".into());
            matched_any = true;
            continue;
        }

        // Audio codecs
        if lower == "aac" || lower.starts_with("aacx") {
            parsed.audio_codec = Some("AAC".into());
            matched_any = true;
            continue;
        }
        if lower == "flac" || lower.starts_with("flacx") {
            parsed.audio_codec = Some("FLAC".into());
            matched_any = true;
            continue;
        }
        if lower == "opus" {
            parsed.audio_codec = Some("OPUS".into());
            matched_any = true;
            continue;
        }
        if lower == "eac3" || lower == "ddp" || lower == "ac3" {
            parsed.audio_codec = Some(lower.to_ascii_uppercase());
            matched_any = true;
            continue;
        }

        // Source types
        if lower == "bdrip" || lower == "bluray" || lower == "blu-ray" || lower == "bdremux" {
            parsed.source = Some("BDRip".into());
            matched_any = true;
            continue;
        }
        if lower == "webrip" {
            parsed.source = Some("WebRip".into());
            matched_any = true;
            continue;
        }
        if lower == "web-dl" || lower == "webdl" {
            parsed.source = Some("WEB-DL".into());
            matched_any = true;
            continue;
        }
        if lower == "tvrip" || lower == "at-x" {
            parsed.source = Some("TVRip".into());
            matched_any = true;
            continue;
        }
        if lower == "dvdrip" {
            parsed.source = Some("DVDRip".into());
            matched_any = true;
            continue;
        }

        // Language / subtitle tags
        match lower.as_str() {
            "chs" | "gb" | "sc" | "zh-hans" | "zh-cn" => {
                push_sub(parsed, "CHS");
                matched_any = true;
                continue;
            }
            "cht" | "big5" | "tc" | "zh-hant" | "zh-tw" => {
                push_sub(parsed, "CHT");
                matched_any = true;
                continue;
            }
            "jp" | "jpn" | "jap" => {
                push_sub(parsed, "JP");
                matched_any = true;
                continue;
            }
            "eng" | "en" => {
                push_sub(parsed, "EN");
                matched_any = true;
                continue;
            }
            "ass" | "srt" | "pgs" | "sub" | "subs" => {
                push_sub(parsed, "SOFT");
                matched_any = true;
                continue;
            }
            "mkv" | "mp4" => {
                if parsed.container.is_none() {
                    parsed.container = Some(lower);
                }
                matched_any = true;
                continue;
            }
            _ => {}
        }

        // Season marker inside bracket like `[S02]` or `[Season 2]`
        if let Some(season) = parse_season_token(&lower) {
            parsed.season = Some(season);
            matched_any = true;
        }
    }

    matched_any
}

fn push_sub(parsed: &mut ParsedAnimeTitle, tag: &str) {
    parsed.subtitle_tags.push(tag.to_owned());
}

fn parse_season_token(lower: &str) -> Option<u32> {
    if let Some(rest) = lower.strip_prefix('s')
        && !rest.is_empty()
        && rest.len() <= 2
        && rest.chars().all(|c| c.is_ascii_digit())
    {
        return rest.parse::<u32>().ok().filter(|&n| (1..=20).contains(&n));
    }
    None
}

/// Extracts trailing `- 01v2` / `- 01-12` / `S02E04` / `S02` from a bare title segment.
fn extract_bare_episode_and_season(segment: &str, parsed: &mut ParsedAnimeTitle) -> String {
    let mut text = segment.trim().to_owned();

    // Check `S02E04` / `S2E12v2` pattern at the end of bare text.
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if let Some(&last) = tokens.last()
        && let Some((season, ep, rev)) = parse_sxe_token(last)
    {
        parsed.season = season;
        parsed.episode = Some(ep);
        if rev.is_some() {
            parsed.revision = rev;
        }
        text = tokens[..tokens.len() - 1].join(" ");
    }

    // Check trailing ` - <episode>` or ` - <start>-<end>` separator.
    if let Some((left, right)) = text.rsplit_once(" - ") {
        let right_trimmed = right.trim();
        if let Some((ep, rev)) =
            parse_special_token(right_trimmed).or_else(|| parse_exact_episode_token(right_trimmed))
        {
            if parsed.episode.is_none() {
                parsed.episode = Some(ep);
            }
            if rev.is_some() {
                parsed.revision = rev;
            }
            text = left.trim().to_owned();
        } else if let Some(range) = parse_exact_episode_range(right_trimmed) {
            if parsed.episode_range.is_none() {
                parsed.episode_range = Some(range);
            }
            text = left.trim().to_owned();
        } else if let Some((season, ep, rev)) = parse_sxe_token(right_trimmed) {
            parsed.season = season;
            parsed.episode = Some(ep);
            if rev.is_some() {
                parsed.revision = rev;
            }
            text = left.trim().to_owned();
        }
    }

    // Check a trailing `SP1`, `SP 01` or `OVA`, or the marker left in front of a number: `OVA - 02`.
    let words: Vec<&str> = text.split_whitespace().collect();
    for take in [2, 1] {
        let Some(split) = words.len().checked_sub(take).filter(|&n| n > 0) else {
            continue;
        };
        let Some((special, rev)) = parse_special_token(&words[split..].join(" ")) else {
            continue;
        };
        parsed.episode = Some(match parsed.episode {
            Some(ep) if special_episode_index(ep).is_none() => special_episode_number(ep),
            Some(ep) => ep,
            None => special,
        });
        parsed.revision = parsed.revision.or(rev);
        text = words[..split].join(" ");
        break;
    }

    // Check trailing `S02` or `Season 2` on the remaining bare title.
    strip_trailing_season(&text, &mut parsed.season)
}

/// Parses `S02E04v2`. Season 0 holds specials, so `S00E01` is a special without a season.
fn parse_sxe_token(token: &str) -> Option<(Option<u32>, f32, Option<u8>)> {
    let lower = token.trim().to_ascii_lowercase();
    let rest = lower.strip_prefix('s')?;
    let e_pos = rest.find('e')?;
    let season_str = &rest[..e_pos];
    let ep_part = &rest[e_pos + 1..];
    if season_str.is_empty() || !season_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let season: u32 = season_str.parse().ok()?;
    let (ep_num_str, rev) = split_revision(ep_part);
    if ep_num_str.is_empty() || !ep_num_str.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let ep: f32 = ep_num_str.parse().ok()?;
    Some(match season {
        0 => (None, special_episode_number(ep), rev),
        _ => (Some(season), ep, rev),
    })
}

fn strip_trailing_season(text: &str, season_out: &mut Option<u32>) -> String {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.len() >= 2 {
        let last_lower = tokens[tokens.len() - 1].to_ascii_lowercase();
        if let Some(s) = parse_season_token(&last_lower) {
            *season_out = Some(s);
            return tokens[..tokens.len() - 1].join(" ");
        }
        if tokens.len() >= 3
            && tokens[tokens.len() - 2].eq_ignore_ascii_case("season")
            && let Ok(s) = last_lower.parse::<u32>()
            && (1..=20).contains(&s)
        {
            *season_out = Some(s);
            return tokens[..tokens.len() - 2].join(" ");
        }
    }
    text.trim().to_owned()
}

fn normalize_title_fragment(raw: &str) -> String {
    let replaced = if !raw.contains(' ') && raw.contains('_') {
        raw.replace('_', " ")
    } else {
        raw.to_owned()
    };
    replaced
        .trim()
        .trim_matches(|c: char| matches!(c, '-' | '—' | '–' | '★' | ' '))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn split_multilingual_titles(combined: &str, season: &mut Option<u32>) -> (String, Vec<String>) {
    let parts: Vec<String> = combined
        .split(" / ")
        .map(|part| strip_trailing_season(part.trim(), season))
        .filter(|part| !part.is_empty())
        .collect();

    if parts.is_empty() {
        return (String::new(), Vec::new());
    }
    let primary = parts[0].clone();
    let alts = parts[1..].to_vec();
    (primary, alts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_specials_apart_from_regular_episodes() {
        for (title, special) in [
            ("[VCB-Studio] Show [SP01][Ma10p_1080p]", 1.0),
            ("[Group] Show [OVA][02][1080p]", 2.0),
            ("[Group] Show - SP2v2 [1080p]", 2.0),
            ("[Group] Show OVA - 02 [1080p]", 2.0),
            ("[Group] Show SP [1080p]", 1.0),
            ("[Group] Show 特别篇 [1080p]", 1.0),
            ("Show - S00E03.mkv", 3.0),
        ] {
            let parsed = parse_anime_title(title);
            assert_eq!(
                parsed.episode,
                Some(special_episode_number(special)),
                "{title}"
            );
            assert_eq!(parsed.title, "Show", "{title}");
        }
        assert_eq!(
            parse_anime_title("[Group] SPY×FAMILY - 03 [1080p]").episode,
            Some(3.0)
        );
        assert_eq!(parse_anime_title("[Group] Sparrow [1080p]").episode, None);
    }

    #[test]
    fn parses_lolihouse_release() {
        let parsed = parse_anime_title(
            "[LoliHouse] 葬送的芙莉莲 / Sousou no Frieren - 01 [WebRip 1080p HEVC-10bit AAC][简繁内封字幕]",
        );
        assert_eq!(parsed.fansub_group.as_deref(), Some("LoliHouse"));
        assert_eq!(parsed.title, "葬送的芙莉莲");
        assert_eq!(parsed.alt_titles, vec!["Sousou no Frieren"]);
        assert_eq!(parsed.episode, Some(1.0));
        assert_eq!(parsed.resolution.as_deref(), Some("1080p"));
        assert_eq!(parsed.video_codec.as_deref(), Some("HEVC"));
        assert_eq!(parsed.audio_codec.as_deref(), Some("AAC"));
        assert_eq!(parsed.bit_depth, Some(10));
        assert_eq!(parsed.source.as_deref(), Some("WebRip"));
        assert_eq!(parsed.subtitle_tags, vec!["CHS", "CHT", "SOFT"]);
    }

    #[test]
    fn parses_ani_webdl_mp4() {
        let parsed = parse_anime_title(
            "[ANi] 胆大党 / DAN DA DAN - 05 [1080P][Baha][WEB-DL][AAC AVC][CHT].mp4",
        );
        assert_eq!(parsed.fansub_group.as_deref(), Some("ANi"));
        assert_eq!(parsed.title, "胆大党");
        assert_eq!(parsed.alt_titles, vec!["DAN DA DAN"]);
        assert_eq!(parsed.episode, Some(5.0));
        assert_eq!(parsed.resolution.as_deref(), Some("1080p"));
        assert_eq!(parsed.source.as_deref(), Some("WEB-DL"));
        assert_eq!(parsed.video_codec.as_deref(), Some("AVC"));
        assert_eq!(parsed.audio_codec.as_deref(), Some("AAC"));
        assert_eq!(parsed.subtitle_tags, vec!["CHT"]);
        assert_eq!(parsed.container.as_deref(), Some("mp4"));
    }

    #[test]
    fn parses_vcb_studio_batch_range() {
        let parsed =
            parse_anime_title("[VCB-Studio] Bocchi the Rock! [01-12][Ma10p_1080p][x265_flac].mkv");
        assert_eq!(parsed.fansub_group.as_deref(), Some("VCB-Studio"));
        assert_eq!(parsed.title, "Bocchi the Rock!");
        assert_eq!(parsed.episode, None);
        assert_eq!(parsed.episode_range, Some((1, 12)));
        assert_eq!(parsed.bit_depth, Some(10));
        assert_eq!(parsed.resolution.as_deref(), Some("1080p"));
        assert_eq!(parsed.video_codec.as_deref(), Some("HEVC"));
        assert_eq!(parsed.audio_codec.as_deref(), Some("FLAC"));
        assert_eq!(parsed.container.as_deref(), Some("mkv"));
    }

    #[test]
    fn parses_nekomoe_joint_with_revision() {
        let parsed = parse_anime_title(
            "[Nekomoe kissaten&LoliHouse] Dungeon Meshi - 14v2 [WebRip 1080p HEVC-10bit AAC][简繁日内封字幕]",
        );
        assert_eq!(
            parsed.fansub_group.as_deref(),
            Some("Nekomoe kissaten&LoliHouse")
        );
        assert_eq!(parsed.title, "Dungeon Meshi");
        assert_eq!(parsed.episode, Some(14.0));
        assert_eq!(parsed.revision, Some(2));
        assert_eq!(parsed.subtitle_tags, vec!["CHS", "CHT", "JP", "SOFT"]);
    }

    #[test]
    fn parses_sakurato_bracketed_episode() {
        let parsed = parse_anime_title(
            "[Sakurato] Make Heroine ga Oosugiru! [08][HEVC-10bit 1080p AAC][CHS&CHT].mkv",
        );
        assert_eq!(parsed.fansub_group.as_deref(), Some("Sakurato"));
        assert_eq!(parsed.title, "Make Heroine ga Oosugiru!");
        assert_eq!(parsed.episode, Some(8.0));
        assert_eq!(parsed.resolution.as_deref(), Some("1080p"));
        assert_eq!(parsed.video_codec.as_deref(), Some("HEVC"));
        assert_eq!(parsed.bit_depth, Some(10));
        assert_eq!(parsed.subtitle_tags, vec!["CHS", "CHT"]);
    }

    #[test]
    fn parses_chinese_brackets_and_season_noise() {
        let parsed = parse_anime_title(
            "【喵萌奶茶屋】★07月新番★[败犬女主太多了！ / Make Heroine ga Oosugiru!][03v3][1080p][繁日双语][招募翻译]",
        );
        assert_eq!(parsed.fansub_group.as_deref(), Some("喵萌奶茶屋"));
        assert_eq!(parsed.title, "败犬女主太多了！");
        assert_eq!(parsed.alt_titles, vec!["Make Heroine ga Oosugiru!"]);
        assert_eq!(parsed.episode, Some(3.0));
        assert_eq!(parsed.revision, Some(3));
        assert_eq!(parsed.resolution.as_deref(), Some("1080p"));
        assert_eq!(parsed.subtitle_tags, vec!["CHT", "JP"]);
    }

    #[test]
    fn parses_season_and_half_episode() {
        let s2 = parse_anime_title(
            "[Lilith-Raws] Sousou no Frieren S02 - 04 [Baha][WEB-DL][1080p][AVC AAC][CHT][MKV]",
        );
        assert_eq!(s2.season, Some(2));
        assert_eq!(s2.episode, Some(4.0));
        assert_eq!(s2.title, "Sousou no Frieren");
        assert_eq!(s2.container.as_deref(), Some("mkv"));

        let recap = parse_anime_title(
            "[BeanSub&FZSD][Kusuriya_no_Hitorigoto][12.5][GB][1080P][x264_AAC].mp4",
        );
        assert_eq!(recap.fansub_group.as_deref(), Some("BeanSub&FZSD"));
        assert_eq!(recap.title, "Kusuriya no Hitorigoto");
        assert_eq!(recap.episode, Some(12.5));
        assert_eq!(recap.subtitle_tags, vec!["CHS"]);
    }

    #[test]
    fn parses_bdrip_4k_flac() {
        let parsed = parse_anime_title(
            "[SweetSub&LoliHouse] Kusuriya no Hitorigoto / 药屋少女的呢喃 - 24 [BDRip 2160p HEVC-10bit FLAC][简繁内封]",
        );
        assert_eq!(parsed.resolution.as_deref(), Some("2160p"));
        assert_eq!(parsed.source.as_deref(), Some("BDRip"));
        assert_eq!(parsed.audio_codec.as_deref(), Some("FLAC"));
        assert_eq!(parsed.episode, Some(24.0));
    }
}
