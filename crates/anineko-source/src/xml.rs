//! Zero-dependency pure-Rust RSS/XML parser and BitTorrent URI metadata extractors.

use crate::SourceError;

/// Lightweight XML element node suitable for RSS 2.0 / Atom feeds (Mikan, DMHY, Nyaa).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlNode {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub text: String,
    pub children: Vec<XmlNode>,
}

impl XmlNode {
    /// Returns the local tag name without any XML namespace prefix (`mikan:torrent` -> `torrent`).
    #[must_use]
    pub fn local_name(&self) -> &str {
        self.name
            .rsplit_once(':')
            .map_or(self.name.as_str(), |(_, local)| local)
    }

    /// Looks up an attribute value by exact or local name (case-insensitive).
    #[must_use]
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| {
                k.eq_ignore_ascii_case(key)
                    || k.rsplit_once(':')
                        .is_some_and(|(_, local)| local.eq_ignore_ascii_case(key))
            })
            .map(|(_, v)| v.as_str())
    }

    /// Returns the first direct child matching `local_name` (case-insensitive).
    #[must_use]
    pub fn child(&self, local_name: &str) -> Option<&XmlNode> {
        self.children
            .iter()
            .find(|c| c.local_name().eq_ignore_ascii_case(local_name))
    }

    /// Iterates over all direct children matching `local_name` (case-insensitive).
    pub fn children_named<'a>(&'a self, local_name: &'a str) -> impl Iterator<Item = &'a XmlNode> {
        self.children
            .iter()
            .filter(move |c| c.local_name().eq_ignore_ascii_case(local_name))
    }

    /// Returns trimmed text content of the first matching direct child, if non-empty.
    #[must_use]
    pub fn child_text(&self, local_name: &str) -> Option<String> {
        let text = self.child(local_name)?.text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// Finds the first descendant (depth-first) matching `local_name` (case-insensitive).
    #[must_use]
    pub fn find_descendant(&self, local_name: &str) -> Option<&XmlNode> {
        if self.local_name().eq_ignore_ascii_case(local_name) {
            return Some(self);
        }
        for child in &self.children {
            if let Some(found) = child.find_descendant(local_name) {
                return Some(found);
            }
        }
        None
    }
}

/// Parses an XML document into top-level [`XmlNode`] elements.
pub fn parse_xml(input: &str) -> Result<Vec<XmlNode>, SourceError> {
    let cleaned = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut parser = XmlParser {
        src: cleaned,
        pos: 0,
    };
    let nodes = parser.parse_nodes(None)?;
    if nodes.is_empty() {
        return Err(SourceError::Parse("empty XML document".into()));
    }
    Ok(nodes)
}

/// Returns all `<item>` elements from a parsed RSS 2.0 XML document.
pub fn extract_rss_items(input: &str) -> Result<Vec<XmlNode>, SourceError> {
    let roots = parse_xml(input)?;
    for root in &roots {
        if let Some(channel) = root.find_descendant("channel") {
            let items: Vec<XmlNode> = channel.children_named("item").cloned().collect();
            return Ok(items);
        }
    }
    Err(SourceError::Parse(
        "RSS feed missing <channel> element".into(),
    ))
}

struct XmlParser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> XmlParser<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn starts_with(&self, pat: &str) -> bool {
        self.rest().starts_with(pat)
    }

    fn advance(&mut self, n: usize) {
        self.pos = (self.pos + n).min(self.src.len());
    }

    fn skip_whitespace(&mut self) {
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn parse_nodes(&mut self, closing_tag: Option<&str>) -> Result<Vec<XmlNode>, SourceError> {
        let mut nodes = Vec::new();
        while !self.is_eof() {
            if let Some(tag) = closing_tag
                && self.starts_with("</")
            {
                let saved = self.pos;
                self.advance(2);
                let name = self.read_name();
                self.skip_until_char('>');
                if name.eq_ignore_ascii_case(tag) {
                    return Ok(nodes);
                }
                // Mismatched closing tag: rewind and let parent handle or recover gracefully.
                self.pos = saved;
                return Ok(nodes);
            }

            if self.starts_with("<!--") {
                self.skip_past("-->");
                continue;
            }
            if self.starts_with("<?") {
                self.skip_past("?>");
                continue;
            }
            if self.starts_with("<!DOCTYPE") || self.starts_with("<!doctype") {
                self.skip_doctype();
                continue;
            }
            if self.starts_with("<![CDATA[") {
                self.advance(9);
                let _ = self.read_until("]]>");
                continue;
            }
            if self.starts_with("</") {
                // Stray closing tag at top level.
                self.skip_until_char('>');
                continue;
            }
            if self.starts_with("<") {
                if let Some(node) = self.parse_element()? {
                    nodes.push(node);
                }
            } else {
                // Skip text outside of an element when collecting sibling nodes.
                let _ = self.read_text_until_lt();
            }
        }
        Ok(nodes)
    }

    fn parse_element(&mut self) -> Result<Option<XmlNode>, SourceError> {
        if !self.starts_with("<") {
            return Ok(None);
        }
        self.advance(1);
        let name = self.read_name();
        if name.is_empty() {
            self.skip_until_char('>');
            return Ok(None);
        }

        let attrs = self.parse_attributes();
        self.skip_whitespace();

        if self.starts_with("/>") {
            self.advance(2);
            return Ok(Some(XmlNode {
                name,
                attrs,
                text: String::new(),
                children: Vec::new(),
            }));
        }

        if self.starts_with(">") {
            self.advance(1);
        } else {
            return Err(SourceError::Parse(format!(
                "unterminated opening tag <{name}>"
            )));
        }

        let mut text = String::new();
        let mut children = Vec::new();

        while !self.is_eof() {
            if self.starts_with("</") {
                let saved = self.pos;
                self.advance(2);
                let close_name = self.read_name();
                self.skip_until_char('>');
                if close_name.eq_ignore_ascii_case(&name) {
                    break;
                }
                self.pos = saved;
                break;
            }
            if self.starts_with("<!--") {
                self.skip_past("-->");
                continue;
            }
            if self.starts_with("<![CDATA[") {
                self.advance(9);
                let cdata = self.read_until("]]>");
                text.push_str(cdata);
                continue;
            }
            if self.starts_with("<?") {
                self.skip_past("?>");
                continue;
            }
            if self.starts_with("<") {
                if let Some(child) = self.parse_element()? {
                    children.push(child);
                }
            } else {
                let raw_text = self.read_text_until_lt();
                text.push_str(&decode_xml_entities(raw_text));
            }
        }

        Ok(Some(XmlNode {
            name,
            attrs,
            text,
            children,
        }))
    }

    fn parse_attributes(&mut self) -> Vec<(String, String)> {
        let mut attrs = Vec::new();
        loop {
            self.skip_whitespace();
            if self.is_eof() || self.starts_with(">") || self.starts_with("/>") {
                break;
            }
            let key = self.read_name();
            if key.is_empty() {
                // Skip unexpected char to prevent infinite loop.
                if let Some(ch) = self.rest().chars().next() {
                    self.pos += ch.len_utf8();
                } else {
                    break;
                }
                continue;
            }
            self.skip_whitespace();
            if !self.starts_with("=") {
                attrs.push((key, String::new()));
                continue;
            }
            self.advance(1);
            self.skip_whitespace();
            let val = if let Some(quote) = self.rest().chars().next()
                && (quote == '"' || quote == '\'')
            {
                self.advance(1);
                let start = self.pos;
                while let Some(ch) = self.rest().chars().next() {
                    if ch == quote {
                        break;
                    }
                    self.pos += ch.len_utf8();
                }
                let raw = &self.src[start..self.pos];
                if self.rest().starts_with(quote) {
                    self.advance(1);
                }
                decode_xml_entities(raw)
            } else {
                let start = self.pos;
                while let Some(ch) = self.rest().chars().next() {
                    if ch.is_whitespace() || ch == '>' || ch == '/' {
                        break;
                    }
                    self.pos += ch.len_utf8();
                }
                decode_xml_entities(&self.src[start..self.pos])
            };
            attrs.push((key, val));
        }
        attrs
    }

    fn read_name(&mut self) -> String {
        let start = self.pos;
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | ':' | '.') {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        self.src[start..self.pos].to_owned()
    }

    fn read_text_until_lt(&mut self) -> &'a str {
        let start = self.pos;
        if let Some(rel) = self.rest().find('<') {
            self.pos += rel;
        } else {
            self.pos = self.src.len();
        }
        &self.src[start..self.pos]
    }

    fn read_until(&mut self, needle: &str) -> &'a str {
        let start = self.pos;
        if let Some(rel) = self.rest().find(needle) {
            let content = &self.src[start..start + rel];
            self.pos = start + rel + needle.len();
            content
        } else {
            self.pos = self.src.len();
            &self.src[start..]
        }
    }

    fn skip_past(&mut self, needle: &str) {
        if let Some(rel) = self.rest().find(needle) {
            self.pos += rel + needle.len();
        } else {
            self.pos = self.src.len();
        }
    }

    fn skip_until_char(&mut self, target: char) {
        if let Some(rel) = self.rest().find(target) {
            self.pos += rel + target.len_utf8();
        } else {
            self.pos = self.src.len();
        }
    }

    fn skip_doctype(&mut self) {
        let mut depth = 0usize;
        while let Some(ch) = self.rest().chars().next() {
            self.pos += ch.len_utf8();
            match ch {
                '<' => depth += 1,
                '>' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
    }
}

/// Decodes standard XML named and numeric character entities.
#[must_use]
pub fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }

    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after_amp = &rest[amp_idx + 1..];
        if let Some(semi_idx) = after_amp.find(';') {
            let entity = &after_amp[..semi_idx];
            if let Some(decoded) = decode_single_entity(entity) {
                out.push_str(&decoded);
                rest = &after_amp[semi_idx + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

fn decode_single_entity(entity: &str) -> Option<String> {
    match entity {
        "amp" => Some("&".to_owned()),
        "lt" => Some("<".to_owned()),
        "gt" => Some(">".to_owned()),
        "quot" => Some("\"".to_owned()),
        "apos" => Some("'".to_owned()),
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            let code = u32::from_str_radix(&entity[2..], 16).ok()?;
            char::from_u32(code).map(|c| c.to_string())
        }
        _ if entity.starts_with('#') => {
            let code = entity[1..].parse::<u32>().ok()?;
            char::from_u32(code).map(|c| c.to_string())
        }
        _ => None,
    }
}

/// Extracts a normalized lowercase 40-char hex BitTorrent info hash from a magnet URI.
///
/// Supports both 40-character hexadecimal (`xt=urn:btih:<hex40>`) and 32-character RFC 4648
/// base32 (`xt=urn:btih:<base32>`, commonly emitted by DMHY) info hashes.
#[must_use]
pub fn extract_info_hash_from_magnet(uri: &str) -> Option<String> {
    let lower = uri.to_ascii_lowercase();
    let idx = lower.find("urn:btih:")?;
    let after = &uri[idx + "urn:btih:".len()..];
    let token: String = after
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect();

    if token.len() == 40 && token.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(token.to_ascii_lowercase());
    }
    if token.len() == 32 {
        return decode_base32_to_hex(&token);
    }
    None
}

/// Extracts a 40-character hex info hash from a `.torrent` URL or guid (e.g. Mikan URLs).
#[must_use]
pub fn extract_info_hash_from_url(url: &str) -> Option<String> {
    if let Some(hash) = extract_info_hash_from_magnet(url) {
        return Some(hash);
    }
    let path_part = url.split('?').next().unwrap_or(url);
    let last_seg = path_part.rsplit('/').next()?;
    let stem = last_seg
        .strip_suffix(".torrent")
        .or_else(|| last_seg.strip_suffix(".TORRENT"))
        .or_else(|| last_seg.strip_suffix(".html"))
        .or_else(|| last_seg.strip_suffix(".HTML"))
        .or_else(|| last_seg.strip_suffix(".htm"))
        .unwrap_or(last_seg);
    let candidate = stem
        .strip_prefix("show-")
        .or_else(|| stem.strip_prefix("SHOW-"))
        .unwrap_or(stem);
    if candidate.len() == 40 && candidate.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(candidate.to_ascii_lowercase());
    }
    None
}

/// Converts a 32-character RFC 4648 base32 string (160 bits) into a lowercase 40-char hex string.
fn decode_base32_to_hex(input: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(20);
    let mut buffer: u32 = 0;
    let mut bits_left: u8 = 0;

    for ch in input.bytes() {
        let val = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a',
            b'2'..=b'7' => ch - b'2' + 26,
            _ => return None,
        };
        buffer = (buffer << 5) | u32::from(val);
        bits_left += 5;
        if bits_left >= 8 {
            bits_left -= 8;
            bytes.push(((buffer >> bits_left) & 0xff) as u8);
        }
    }

    if bytes.len() != 20 {
        return None;
    }

    let mut hex = String::with_capacity(40);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Some(hex)
}

/// Parses human-readable byte sizes such as `"450.2 MB"` or `"1.4 GiB"` from RSS descriptions.
#[must_use]
pub fn parse_human_size_bytes(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            let mut seen_dot = false;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || (!seen_dot && bytes[i] == b'.'))
            {
                if bytes[i] == b'.' {
                    seen_dot = true;
                }
                i += 1;
            }
            let num_str = &text[start..i];
            let rest = text[i..].trim_start();
            let unit: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect();
            let multiplier: Option<f64> = match unit.to_ascii_lowercase().as_str() {
                "gb" | "gib" => Some(1024.0 * 1024.0 * 1024.0),
                "mb" | "mib" => Some(1024.0 * 1024.0),
                "kb" | "kib" => Some(1024.0),
                _ => None,
            };
            if let (Ok(num), Some(mult)) = (num_str.parse::<f64>(), multiplier)
                && num > 0.0
            {
                return Some((num * mult).round() as u64);
            }
        } else {
            i += 1;
        }
    }
    None
}
