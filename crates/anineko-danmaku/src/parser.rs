//! Multi-format danmaku comment parsers:
//! - Dandanplay `/api/v2/comment/{episodeId}` JSON
//! - Bilibili XML (`<d p="...">text</d>`)
//! - Bilibili / community JSON comment arrays

use anineko_core::{DanmakuComment, DanmakuMode};
use serde::Deserialize;

use crate::DanmakuError;

#[derive(Debug, Deserialize)]
struct DandanplayCommentResponse {
    #[serde(default)]
    comments: Vec<DandanplayRawComment>,
}

#[derive(Debug, Deserialize)]
struct DandanplayRawComment {
    #[serde(default)]
    cid: i64,
    #[serde(default)]
    p: String,
    #[serde(default)]
    m: String,
}

/// Parses Dandanplay `/api/v2/comment/{episodeId}` JSON payload into sorted [`DanmakuComment`]s.
///
/// Each item has `"p": "<time_secs>,<mode>,<color_dec>,<sender_id>"` and `"m": "<text>"`.
/// Mode mapping: `1 => Scroll`, `4 => Bottom`, `5 => Top` (unknown modes degrade to `Scroll`).
pub fn parse_dandanplay_comments_json(json: &str) -> Result<Vec<DanmakuComment>, DanmakuError> {
    let parsed: DandanplayCommentResponse =
        serde_json::from_str(json).map_err(|e| DanmakuError::Parse(e.to_string()))?;

    let mut out = Vec::with_capacity(parsed.comments.len());
    for (idx, raw) in parsed.comments.into_iter().enumerate() {
        let text = raw.m.trim();
        if text.is_empty() {
            continue;
        }
        let mut parts = raw.p.split(',');
        let Some(time_secs) = parts
            .next()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|t| t.is_finite() && *t >= 0.0)
        else {
            continue;
        };
        let mode_code = parts
            .next()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(1);
        let color_rgb = parts
            .next()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .map(|c| c & 0x00FF_FFFF)
            .unwrap_or(0x00FF_FFFF);
        let sender_hash = parts
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let id = if raw.cid > 0 {
            format!("ddp-{}", raw.cid)
        } else {
            format!("ddp-idx-{idx}")
        };

        out.push(DanmakuComment {
            id,
            time_secs,
            mode: map_mode_code(mode_code),
            color_rgb,
            font_size: 25,
            text: text.to_string(),
            sender_hash,
            source: "DanDanPlay".to_string(),
        });
    }

    sort_comments_by_time(&mut out);
    Ok(out)
}

/// Parses Bilibili XML danmaku documents (`<i ...><d p="time,mode,size,color,ts,pool,uid,dmid">text</d></i>`).
pub fn parse_bilibili_xml(xml: &str) -> Result<Vec<DanmakuComment>, DanmakuError> {
    let mut out = Vec::new();
    let mut cursor = xml;
    let mut seq = 0usize;

    while let Some(tag_start) = cursor.find("<d ") {
        let after_tag_start = &cursor[tag_start + 3..];
        let Some(tag_end) = after_tag_start.find('>') else {
            break;
        };
        let attrs = &after_tag_start[..tag_end];
        let after_open = &after_tag_start[tag_end + 1..];
        let Some(close_idx) = after_open.find("</d>") else {
            break;
        };
        let raw_text = &after_open[..close_idx];
        cursor = &after_open[close_idx + 4..];

        let Some(p_attr) = extract_xml_attr(attrs, "p") else {
            continue;
        };
        let text = unescape_xml_entities(raw_text).trim().to_string();
        if text.is_empty() {
            continue;
        }

        let fields: Vec<&str> = p_attr.split(',').collect();
        let Some(time_secs) = fields
            .first()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|t| t.is_finite() && *t >= 0.0)
        else {
            continue;
        };
        let mode_code = fields
            .get(1)
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(1);
        let font_size = fields
            .get(2)
            .and_then(|s| s.trim().parse::<u16>().ok())
            .filter(|&s| s > 0)
            .unwrap_or(25);
        let color_rgb = fields
            .get(3)
            .and_then(|s| s.trim().parse::<u32>().ok())
            .map(|c| c & 0x00FF_FFFF)
            .unwrap_or(0x00FF_FFFF);
        let sender_hash = fields
            .get(6)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let id = fields
            .get(7)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|dmid| format!("bili-{dmid}"))
            .unwrap_or_else(|| format!("bili-xml-{seq}"));
        seq += 1;

        out.push(DanmakuComment {
            id,
            time_secs,
            mode: map_mode_code(mode_code),
            color_rgb,
            font_size,
            text,
            sender_hash,
            source: "Bilibili".to_string(),
        });
    }

    sort_comments_by_time(&mut out);
    Ok(out)
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum BilibiliJsonRoot {
    Wrapped { data: Vec<BilibiliJsonItem> },
    Comments { comments: Vec<BilibiliJsonItem> },
    List(Vec<BilibiliJsonItem>),
}

#[derive(Debug, Deserialize)]
struct BilibiliJsonItem {
    #[serde(default)]
    id: Option<serde_json::Value>,
    /// Playback offset in milliseconds (`progress`) or seconds (`time` / `time_secs`).
    #[serde(default)]
    progress: Option<f64>,
    #[serde(default)]
    time: Option<f64>,
    #[serde(default)]
    time_secs: Option<f64>,
    #[serde(default)]
    mode: Option<u8>,
    #[serde(default)]
    fontsize: Option<u16>,
    #[serde(default)]
    color: Option<u32>,
    #[serde(default, alias = "text", alias = "m")]
    content: String,
    #[serde(default, alias = "midHash", alias = "sender_hash")]
    mid_hash: Option<String>,
}

/// Parses Bilibili / community JSON danmaku lists (supporting `progress` in ms or `time` in secs).
pub fn parse_bilibili_json(json: &str) -> Result<Vec<DanmakuComment>, DanmakuError> {
    let root: BilibiliJsonRoot =
        serde_json::from_str(json).map_err(|e| DanmakuError::Parse(e.to_string()))?;
    let items = match root {
        BilibiliJsonRoot::Wrapped { data } => data,
        BilibiliJsonRoot::Comments { comments } => comments,
        BilibiliJsonRoot::List(list) => list,
    };

    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.into_iter().enumerate() {
        let text = item.content.trim();
        if text.is_empty() {
            continue;
        }
        let time_secs = item
            .time_secs
            .or(item.time)
            .or_else(|| item.progress.map(|ms| ms / 1000.0))
            .filter(|t| t.is_finite() && *t >= 0.0);
        let Some(time_secs) = time_secs else {
            continue;
        };
        let id = match item.id {
            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => format!("bili-{s}"),
            Some(serde_json::Value::Number(n)) => format!("bili-{n}"),
            _ => format!("bili-json-{idx}"),
        };
        out.push(DanmakuComment {
            id,
            time_secs,
            mode: map_mode_code(item.mode.unwrap_or(1)),
            color_rgb: item.color.unwrap_or(0x00FF_FFFF) & 0x00FF_FFFF,
            font_size: item.fontsize.filter(|&s| s > 0).unwrap_or(25),
            text: text.to_string(),
            sender_hash: item.mid_hash.filter(|s| !s.trim().is_empty()),
            source: "Bilibili".to_string(),
        });
    }

    sort_comments_by_time(&mut out);
    Ok(out)
}

fn map_mode_code(code: u8) -> DanmakuMode {
    match code {
        4 => DanmakuMode::Bottom,
        5 => DanmakuMode::Top,
        _ => DanmakuMode::Scroll,
    }
}

fn extract_xml_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let double_key = format!("{name}=\"");
    if let Some(pos) = attrs.find(&double_key) {
        let rest = &attrs[pos + double_key.len()..];
        let end = rest.find('"')?;
        return Some(&rest[..end]);
    }
    let single_key = format!("{name}='");
    if let Some(pos) = attrs.find(&single_key) {
        let rest = &attrs[pos + single_key.len()..];
        let end = rest.find('\'')?;
        return Some(&rest[..end]);
    }
    None
}

fn unescape_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut chars = input.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '&'
            && let Some(semi_rel) = input[idx..].find(';')
        {
            let entity = &input[idx + 1..idx + semi_rel];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(decoded_char) = decoded {
                out.push(decoded_char);
                let target = idx + semi_rel;
                while let Some(&(next_i, _)) = chars.peek() {
                    chars.next();
                    if next_i == target {
                        break;
                    }
                }
                continue;
            }
        }
        out.push(ch);
    }
    out
}

pub(crate) fn sort_comments_by_time(comments: &mut [DanmakuComment]) {
    comments.sort_by(|a, b| {
        a.time_secs
            .total_cmp(&b.time_secs)
            .then_with(|| a.id.cmp(&b.id))
    });
}
