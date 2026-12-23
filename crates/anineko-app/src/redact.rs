//! Removes tokens that people embed in addresses, request headers, request bodies and JSON
//! arguments, for data that leaves this machine.

use serde_json::Value;

/// Replaces a removed token, so it is visible where one has to be entered again.
pub(crate) const REMOVED: &str = "***";

/// Files whose name is often a public content hash, never a personal token.
const PUBLIC_FILE_TYPES: [&str; 9] = [
    "jpg", "jpeg", "png", "webp", "gif", "avif", "torrent", "mkv", "mp4",
];

const PLAIN_HEADERS: [&str; 7] = [
    "accept",
    "acceptencoding",
    "acceptlanguage",
    "contenttype",
    "origin",
    "referer",
    "useragent",
];

/// Replaces every token found in `value`.
pub(crate) fn redact(value: &mut Value) {
    match value {
        Value::String(text) => *text = redact_text(text),
        Value::Array(items) => items.iter_mut().for_each(redact),
        Value::Object(fields) => {
            for (name, field) in fields.iter_mut() {
                if normalized(name).ends_with("headers") {
                    redact_headers(field);
                } else if is_secret_name(name) {
                    redact_secret(field);
                } else {
                    redact(field);
                }
            }
        }
        _ => {}
    }
}

/// Puts back what [`redact`] removed wherever `value` still equals the redacted `current`.
/// List entries with an `id` are matched by it, all others by position.
pub(crate) fn restore(value: &mut Value, current: &Value) {
    let mut redacted = current.clone();
    redact(&mut redacted);
    restore_from(value, &redacted, current);
}

fn restore_from(value: &mut Value, redacted: &Value, current: &Value) {
    match (value, redacted, current) {
        (Value::String(text), Value::String(redacted), Value::String(current)) => {
            if text == redacted {
                text.clone_from(current);
            }
        }
        (Value::Array(items), Value::Array(redacted), Value::Array(current)) => {
            for (index, item) in items.iter_mut().enumerate() {
                let index = match item.get("id") {
                    Some(id) => redacted
                        .iter()
                        .position(|known| known.get("id") == Some(id)),
                    None => Some(index),
                };
                if let Some(index) = index
                    && let (Some(redacted), Some(current)) =
                        (redacted.get(index), current.get(index))
                {
                    restore_from(item, redacted, current);
                }
            }
        }
        (Value::Object(fields), Value::Object(redacted), Value::Object(current)) => {
            for (name, field) in fields.iter_mut() {
                if let (Some(redacted), Some(current)) = (redacted.get(name), current.get(name)) {
                    restore_from(field, redacted, current);
                }
            }
        }
        _ => {}
    }
}

/// Number of texts in `value` that still miss a removed token.
pub(crate) fn count_removed(value: &Value) -> usize {
    match value {
        Value::String(text) => usize::from(text.contains(REMOVED)),
        Value::Array(items) => items.iter().map(count_removed).sum(),
        Value::Object(fields) => fields.values().map(count_removed).sum(),
        _ => 0,
    }
}

fn redact_secret(value: &mut Value) {
    match value {
        Value::String(text) => *text = redact_value(text),
        Value::Number(_) => *value = REMOVED.into(),
        other => redact(other),
    }
}

/// Headers are an object, a list of pairs, or `Name: value` lines.
fn redact_headers(value: &mut Value) {
    let is_plain = |name: &str| PLAIN_HEADERS.contains(&normalized(name).as_str());
    match value {
        Value::Object(fields) => {
            for (name, field) in fields.iter_mut() {
                if is_plain(name) {
                    redact(field);
                } else {
                    redact_secret(field);
                }
            }
        }
        Value::Array(pairs) => {
            for pair in pairs {
                match pair.as_array_mut().map(Vec::as_mut_slice) {
                    Some([Value::String(name), field]) if !is_plain(name) => redact_secret(field),
                    _ => redact(pair),
                }
            }
        }
        Value::String(text) => {
            let lines = text.lines().map(|line| match line.split_once(':') {
                Some((name, value)) if !is_plain(name) => {
                    format!("{name}: {}", redact_value(value.trim()))
                }
                _ => redact_text(line),
            });
            *text = lines.collect::<Vec<_>>().join("\n");
        }
        _ => {}
    }
}

/// A secret's own value. Empty values, `{placeholders}` and `$.json.paths` reveal nothing.
fn redact_value(value: &str) -> String {
    let is_placeholder = value.starts_with('{') && value.ends_with('}') && !value.contains('"');
    if value.is_empty() || is_placeholder || value.starts_with("$.") {
        value.to_owned()
    } else {
        REMOVED.to_owned()
    }
}

fn redact_text(text: &str) -> String {
    let text = redact_json_members(text);
    text.split_inclusive(char::is_whitespace)
        .map(|part| {
            let word = part.trim_end();
            redact_word(word) + &part[word.len()..]
        })
        .collect()
}

fn redact_word(word: &str) -> String {
    let (address, fragment) = match word.split_once('#') {
        Some((address, fragment)) => (address, Some(fragment)),
        None => (word, None),
    };
    let (path, query) = match address.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        // A form body such as `token=abc&page=1`.
        None if !address.contains("://") && address.contains('=') => ("", Some(address)),
        None => (address, None),
    };
    let mut out = match path.split_once("://") {
        Some((scheme, rest)) => format!("{scheme}://{}", redact_host_and_path(rest)),
        None => path.to_owned(),
    };
    if let Some(query) = query {
        if address.contains('?') {
            out.push('?');
        }
        out.push_str(&redact_query(query));
    }
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(&redact_query(fragment));
    }
    out
}

fn redact_host_and_path(rest: &str) -> String {
    let mut segments = rest.split('/');
    let host = segments.next().unwrap_or_default();
    let mut out = match host.rsplit_once('@') {
        Some((_, host)) => format!("{REMOVED}@{host}"),
        None => host.to_owned(),
    };
    for segment in segments {
        out.push('/');
        match segment.rsplit_once('.') {
            Some((_, kind)) if PUBLIC_FILE_TYPES.contains(&kind.to_ascii_lowercase().as_str()) => {
                out.push_str(segment);
            }
            Some((stem, kind)) if looks_random(stem) => {
                out.push_str(REMOVED);
                out.push('.');
                out.push_str(kind);
            }
            None if looks_random(segment) => out.push_str(REMOVED),
            _ => out.push_str(segment),
        }
    }
    out
}

fn redact_query(query: &str) -> String {
    let params = query.split('&').map(|param| match param.split_once('=') {
        Some((name, value)) if is_secret_name(name) => format!("{name}={}", redact_value(value)),
        Some((name, value)) => {
            // Another address, as in `tr=https%3A%2F%2Ftracker%2Fannounce%3Fpasskey%3D…`.
            let decoded = percent_decoded(value);
            if decoded == value {
                format!("{name}={}", redact_word(value))
            } else if redact_text(&decoded) == decoded {
                param.to_owned()
            } else {
                format!("{name}={REMOVED}")
            }
        }
        None => param.to_owned(),
    });
    params.collect::<Vec<_>>().join("&")
}

/// Redacts `"token": "…"` inside a text. Request body templates are rarely valid JSON, so this
/// scans instead of parsing.
fn redact_json_members(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('"') {
        let Some(name_len) = closing_quote(&rest[start + 1..]) else {
            break;
        };
        let after_name = start + name_len + 2;
        let name = &rest[start + 1..after_name - 1];
        let tail = &rest[after_name..];
        let value = tail.trim_start().strip_prefix(':').map(str::trim_start);
        out.push_str(&rest[..after_name]);
        rest = tail;
        if let Some(value) = value
            && is_secret_name(name)
        {
            let (inner, quote) = match value.strip_prefix('"') {
                Some(inner) => (inner, "\""),
                None => (value, ""),
            };
            let value_len = if quote.is_empty() {
                inner.find([',', '}', ']']).unwrap_or(inner.len())
            } else {
                closing_quote(inner).unwrap_or(inner.len())
            };
            // Objects and lists are scanned member by member.
            if !inner.starts_with(['{', '[']) || !quote.is_empty() {
                out.push_str(&tail[..tail.len() - inner.len()]);
                out.push_str(&redact_value(&inner[..value_len]));
                let end = &inner[value_len..];
                rest = end.strip_prefix(quote).unwrap_or(end);
                if rest.len() < end.len() {
                    out.push_str(quote);
                }
            }
        }
    }
    out.push_str(rest);
    out
}

fn closing_quote(text: &str) -> Option<usize> {
    let mut escaped = false;
    text.char_indices().find_map(|(index, c)| {
        let is_end = c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
        is_end.then_some(index)
    })
}

fn normalized(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn is_secret_name(name: &str) -> bool {
    let name = normalized(name);
    let is_exact = matches!(
        name.as_str(),
        "key" | "auth" | "pass" | "pwd" | "sid" | "sig" | "sign" | "jwt" | "session" | "sessionid"
    );
    is_exact
        || [
            "token",
            "apikey",
            "appkey",
            "accesskey",
            "authkey",
            "passkey",
            "privatekey",
            "rsskey",
            "secretkey",
            "secret",
            "password",
            "passwd",
            "torrentpass",
            "authorization",
            "cookie",
            "signature",
            "credential",
            "credentials",
        ]
        .iter()
        .any(|ending| name.ends_with(ending))
}

/// A long mix of letters and digits, or a UUID: private feeds put the token in the path.
fn looks_random(segment: &str) -> bool {
    let mixes = |text: &str| {
        text.contains(|c: char| c.is_ascii_digit())
            && text.contains(|c: char| c.is_ascii_alphabetic())
    };
    let is_uuid = segment.len() == 36
        && segment.split('-').count() == 5
        && segment.chars().all(|c| c == '-' || c.is_ascii_hexdigit());
    is_uuid
        || segment
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|run| run.len() >= 16 && mixes(run))
}

fn percent_decoded(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = |digit: &u8| char::from(*digit).to_digit(16);
        if *first == b'%'
            && let [high, low, after @ ..] = tail
            && let (Some(high), Some(low)) = (hex(high), hex(low))
        {
            bytes.push((high * 16 + low) as u8);
            rest = after;
        } else {
            bytes.push(*first);
            rest = tail;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn tokens_leave_addresses_and_everything_else_stays() {
        for (text, expected) in [
            (
                "https://mikanani.me/RSS/MyBangumi?token=abc%2b1%3d&page=2",
                "https://mikanani.me/RSS/MyBangumi?token=***&page=2",
            ),
            ("https://me:pw@dav.example/a", "https://***@dav.example/a"),
            (
                "https://t.example/rss/0123456789abcdef0123/feed",
                "https://t.example/rss/***/feed",
            ),
            (
                "https://t.example/feed/9f8e7d6c5b4a39281706.xml",
                "https://t.example/feed/***.xml",
            ),
            (
                "https://t.example/u/123e4567-e89b-12d3-a456-426614174000",
                "https://t.example/u/***",
            ),
            (
                "https://p.example/?url=https://x.example/?api_key=abc",
                "https://p.example/?url=https://x.example/?api_key=***",
            ),
            (
                "magnet:?xt=urn:btih:abc&tr=http%3A%2F%2Ft%2Fannounce%3Fpasskey%3D1&dn=a",
                "magnet:?xt=urn:btih:abc&tr=***&dn=a",
            ),
            (
                "加载 https://x.example/?token=abc 失败",
                "加载 https://x.example/?token=*** 失败",
            ),
            (
                "https://x.example/#access_token=a",
                "https://x.example/#access_token=***",
            ),
            ("token=abc&page={page}", "token=***&page={page}"),
            (
                r#"{"kw": "{keyword}", "token": "a\"b", "page": {page}, "key": 12}"#,
                r#"{"kw": "{keyword}", "token": "***", "page": {page}, "key": ***}"#,
            ),
        ] {
            assert_eq!(redact_text(text), expected);
        }
        for text in [
            "https://mikanani.me/RSS/Bangumi?bangumiId=3141&subgroupid=370",
            "https://api.example/search?kw={keyword}&key={apiKey}",
            "https://lain.bgm.tv/pic/cover/l/a1/b2/400602_ZI8Y9.jpg",
            "https://mikanani.me/Download/20240101/0123456789abcdef0123456789abcdef01234567.torrent",
            "https://x.example/anime/attack-on-titan-season-3-part-2",
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=%E8%91%AC%E9%80%81",
            r"(?i)LoliHouse.*1080p",
            r"D:\Anime\Season 2026",
            "[LoliHouse] 葬送的芙莉莲 - 01 [1080p]\n第二行",
        ] {
            assert_eq!(redact_text(text), text);
        }
    }

    #[test]
    fn json_arguments_lose_headers_and_keys_and_get_them_back() {
        let current = json!({"sources": [
            {"id": "other", "url": "https://other.example/?token=other"},
            {"id": "a", "arguments": {
                "headers": {"X-Site": "private", "User-Agent": "UA"},
                "videoHeaders": "Cookie: sid=1\nReferer: https://x.example/",
                "apiHeaders": [["X-Any", "private"], ["Accept", "*/*"]],
                "accessToken": "private",
                "selectToken": "$.data.token",
            }},
        ]});
        let mut copy = current.clone();
        redact(&mut copy);
        let arguments = &copy["sources"][1]["arguments"];
        assert_eq!(
            *arguments,
            json!({
                "headers": {"X-Site": "***", "User-Agent": "UA"},
                "videoHeaders": "Cookie: ***\nReferer: https://x.example/",
                "apiHeaders": [["X-Any", "***"], ["Accept", "*/*"]],
                "accessToken": "***",
                "selectToken": "$.data.token",
            })
        );
        assert_eq!(count_removed(&copy), 5);

        // Order does not matter, and an address changed elsewhere is taken as it is.
        let sources = copy["sources"].as_array_mut().unwrap();
        sources.reverse();
        sources[1]["url"] = "https://moved.example/?token=***".into();
        restore(&mut copy, &current);
        assert_eq!(copy["sources"][0], current["sources"][1]);
        assert_eq!(
            copy["sources"][1]["url"],
            "https://moved.example/?token=***"
        );
    }
}
