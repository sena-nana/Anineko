//! Pure-Rust tolerant HTML DOM parser and CSS selector engine used by
//! `AnimekoWebSelectorProvider` and `KazumiRuleProvider`, plus video stream URL extractors.

use std::collections::HashSet;

use regex::Regex;

use crate::http::resolve_relative_url;
use crate::xml::decode_xml_entities;

/// Single parsed HTML node (Element or Text).
#[derive(Debug, Clone)]
pub struct HtmlDoc {
    nodes: Vec<HtmlNode>,
}

#[derive(Debug, Clone)]
enum HtmlNodeKind {
    Root,
    Element {
        tag: String,
        attrs: Vec<(String, String)>,
    },
    Text(String),
}

#[derive(Debug, Clone)]
struct HtmlNode {
    kind: HtmlNodeKind,
    parent: Option<usize>,
    children: Vec<usize>,
}

/// Lightweight handle to a node inside [`HtmlDoc`].
#[derive(Debug, Clone, Copy)]
pub struct ElementRef<'a> {
    doc: &'a HtmlDoc,
    id: usize,
}

impl<'a> ElementRef<'a> {
    #[must_use]
    pub fn id(self) -> usize {
        self.id
    }

    #[must_use]
    pub fn tag(self) -> &'a str {
        match &self.doc.nodes[self.id].kind {
            HtmlNodeKind::Element { tag, .. } => tag.as_str(),
            _ => "",
        }
    }

    #[must_use]
    pub fn attr(self, key: &str) -> Option<&'a str> {
        match &self.doc.nodes[self.id].kind {
            HtmlNodeKind::Element { attrs, .. } => attrs
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.as_str()),
            _ => None,
        }
    }

    /// Concatenated inner text of all descendant text nodes, trimmed.
    #[must_use]
    pub fn text(self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn collect_text(self, out: &mut String) {
        for &cid in &self.doc.nodes[self.id].children {
            match &self.doc.nodes[cid].kind {
                HtmlNodeKind::Text(t) => {
                    if !out.is_empty() && !t.starts_with(char::is_whitespace) {
                        out.push(' ');
                    }
                    out.push_str(t);
                }
                HtmlNodeKind::Element { tag, .. } if tag != "script" && tag != "style" => {
                    ElementRef {
                        doc: self.doc,
                        id: cid,
                    }
                    .collect_text(out);
                }
                _ => {}
            }
        }
    }

    /// Evaluates a CSS selector scoped to descendants of `self`.
    #[must_use]
    pub fn select(self, selector: &str) -> Vec<ElementRef<'a>> {
        self.doc.select_within(self.id, selector)
    }

    /// Returns the first descendant matching `selector`, or `self` if `selector` is empty.
    #[must_use]
    pub fn select_first_or_self(self, selector: &str) -> Option<ElementRef<'a>> {
        let trimmed = selector.trim();
        if trimmed.is_empty() {
            return Some(self);
        }
        self.select(trimmed).into_iter().next()
    }
}

const VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

impl HtmlDoc {
    /// Parses arbitrary real-world HTML5/HTML4 into an [`HtmlDoc`], tolerating unclosed tags,
    /// raw `<script>`/`<style>` blocks, comments, and void elements.
    #[must_use]
    pub fn parse(input: &str) -> Self {
        let mut nodes = vec![HtmlNode {
            kind: HtmlNodeKind::Root,
            parent: None,
            children: Vec::new(),
        }];
        let mut stack: Vec<usize> = vec![0];
        let mut pos = 0usize;
        let bytes = input.as_bytes();

        while pos < input.len() {
            let rest = &input[pos..];
            if rest.starts_with("<!--") {
                if let Some(end) = rest.find("-->") {
                    pos += end + 3;
                } else {
                    break;
                }
                continue;
            }
            if rest.starts_with("<!") || rest.starts_with("<?") {
                if let Some(end) = rest.find('>') {
                    pos += end + 1;
                } else {
                    break;
                }
                continue;
            }
            if let Some(after) = rest.strip_prefix("</") {
                let name_end = after
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_' && c != ':')
                    .unwrap_or(after.len());
                let close_tag = after[..name_end].to_ascii_lowercase();
                if let Some(gt) = rest.find('>') {
                    pos += gt + 1;
                } else {
                    pos = input.len();
                }
                if !close_tag.is_empty()
                    && let Some(match_pos) = stack.iter().rposition(|&nid| {
                        matches!(&nodes[nid].kind, HtmlNodeKind::Element { tag, .. } if *tag == close_tag)
                    })
                    && match_pos > 0
                {
                    stack.truncate(match_pos);
                }
                continue;
            }
            if bytes[pos] == b'<' {
                let after_lt = &rest[1..];
                let tag_len = after_lt
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_' && c != ':')
                    .unwrap_or(0);
                if tag_len == 0 {
                    // Stray `<`
                    push_text_node(&mut nodes, *stack.last().unwrap_or(&0), "<");
                    pos += 1;
                    continue;
                }
                let tag = after_lt[..tag_len].to_ascii_lowercase();
                let mut cursor = 1 + tag_len;
                let (attrs, self_closing, tag_end_rel) = parse_html_attrs(&rest[cursor..]);
                cursor += tag_end_rel;
                pos += cursor;

                let parent_id = *stack.last().unwrap_or(&0);
                let new_id = nodes.len();
                nodes.push(HtmlNode {
                    kind: HtmlNodeKind::Element {
                        tag: tag.clone(),
                        attrs,
                    },
                    parent: Some(parent_id),
                    children: Vec::new(),
                });
                nodes[parent_id].children.push(new_id);

                let is_void = self_closing || VOID_TAGS.contains(&tag.as_str());
                if !is_void {
                    if tag == "script" || tag == "style" {
                        // Consume raw text until matching closing tag.
                        let close_pat = format!("</{tag}");
                        let lower_rest = input[pos..].to_ascii_lowercase();
                        if let Some(end_rel) = lower_rest.find(&close_pat) {
                            let raw_inner = &input[pos..pos + end_rel];
                            if !raw_inner.is_empty() {
                                push_text_node(&mut nodes, new_id, raw_inner);
                            }
                            let after_close = &input[pos + end_rel..];
                            if let Some(gt) = after_close.find('>') {
                                pos += end_rel + gt + 1;
                            } else {
                                pos = input.len();
                            }
                        } else {
                            let raw_inner = &input[pos..];
                            if !raw_inner.is_empty() {
                                push_text_node(&mut nodes, new_id, raw_inner);
                            }
                            pos = input.len();
                        }
                    } else {
                        stack.push(new_id);
                    }
                }
                continue;
            }

            // Text content until next `<`
            let next_lt = rest.find('<').unwrap_or(rest.len());
            let text_raw = &rest[..next_lt];
            pos += next_lt;
            if !text_raw.trim().is_empty() {
                let decoded = decode_xml_entities(text_raw);
                push_text_node(&mut nodes, *stack.last().unwrap_or(&0), &decoded);
            }
        }

        Self { nodes }
    }

    #[must_use]
    pub fn root(&self) -> ElementRef<'_> {
        ElementRef { doc: self, id: 0 }
    }

    /// Selects elements matching `selector` across the entire document.
    #[must_use]
    pub fn select(&self, selector: &str) -> Vec<ElementRef<'_>> {
        self.select_within(0, selector)
    }

    /// Collects all raw `<script>` body texts.
    #[must_use]
    pub fn script_texts(&self) -> Vec<&str> {
        let mut out = Vec::new();
        for node in &self.nodes {
            if let HtmlNodeKind::Element { tag, .. } = &node.kind
                && tag == "script"
            {
                for &cid in &node.children {
                    if let HtmlNodeKind::Text(t) = &self.nodes[cid].kind {
                        out.push(t.as_str());
                    }
                }
            }
        }
        out
    }

    fn select_within(&self, scope_id: usize, selector_list: &str) -> Vec<ElementRef<'_>> {
        let mut results = Vec::new();
        let mut seen = HashSet::new();

        for raw_branch in split_selector_branches(selector_list) {
            let branch = raw_branch.trim();
            if branch.is_empty() {
                continue;
            }
            let Some(chain) = parse_selector_chain(branch) else {
                continue;
            };
            let mut descendants = Vec::new();
            self.collect_descendants(scope_id, &mut descendants);
            for nid in descendants {
                if self.matches_chain(nid, scope_id, &chain) && seen.insert(nid) {
                    results.push(ElementRef { doc: self, id: nid });
                }
            }
        }

        results
    }

    fn collect_descendants(&self, root: usize, out: &mut Vec<usize>) {
        for &cid in &self.nodes[root].children {
            if matches!(self.nodes[cid].kind, HtmlNodeKind::Element { .. }) {
                out.push(cid);
                self.collect_descendants(cid, out);
            }
        }
    }

    fn matches_chain(
        &self,
        node_id: usize,
        scope_id: usize,
        chain: &[(Combinator, CompoundSel)],
    ) -> bool {
        let Some((_, last_sel)) = chain.last() else {
            return false;
        };
        if !self.matches_compound(node_id, last_sel) {
            return false;
        }
        if chain.len() == 1 {
            return true;
        }
        self.matches_chain_prefix(
            node_id,
            scope_id,
            &chain[..chain.len() - 1],
            chain[chain.len() - 1].0,
        )
    }

    fn matches_chain_prefix(
        &self,
        current_id: usize,
        scope_id: usize,
        prefix: &[(Combinator, CompoundSel)],
        combinator_to_current: Combinator,
    ) -> bool {
        let Some((_, target_sel)) = prefix.last() else {
            return true;
        };
        let rest_prefix = &prefix[..prefix.len() - 1];
        match combinator_to_current {
            Combinator::Child => {
                let Some(pid) = self.nodes[current_id].parent else {
                    return false;
                };
                if pid == 0 || (pid == scope_id && scope_id != 0) {
                    return false;
                }
                if !self.matches_compound(pid, target_sel) {
                    return false;
                }
                if rest_prefix.is_empty() {
                    true
                } else {
                    self.matches_chain_prefix(
                        pid,
                        scope_id,
                        rest_prefix,
                        prefix[prefix.len() - 1].0,
                    )
                }
            }
            Combinator::Descendant => {
                let mut cursor = self.nodes[current_id].parent;
                while let Some(pid) = cursor {
                    if pid == 0 || (pid == scope_id && scope_id != 0) {
                        break;
                    }
                    if self.matches_compound(pid, target_sel)
                        && (rest_prefix.is_empty()
                            || self.matches_chain_prefix(
                                pid,
                                scope_id,
                                rest_prefix,
                                prefix[prefix.len() - 1].0,
                            ))
                    {
                        return true;
                    }
                    cursor = self.nodes[pid].parent;
                }
                false
            }
        }
    }

    fn matches_compound(&self, node_id: usize, sel: &CompoundSel) -> bool {
        let HtmlNodeKind::Element { tag, attrs } = &self.nodes[node_id].kind else {
            return false;
        };
        if let Some(req_tag) = &sel.tag
            && req_tag != "*"
            && !tag.eq_ignore_ascii_case(req_tag)
        {
            return false;
        }
        if let Some(req_id) = &sel.id {
            let has_id = attrs
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("id") && v == req_id);
            if !has_id {
                return false;
            }
        }
        if !sel.classes.is_empty() {
            let class_attr = attrs
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("class"))
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            let classes: Vec<&str> = class_attr.split_whitespace().collect();
            for req_cls in &sel.classes {
                if !classes.iter().any(|c| c == req_cls) {
                    return false;
                }
            }
        }
        for attr_sel in &sel.attrs {
            let found = attrs
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&attr_sel.name))
                .map(|(_, v)| v.as_str());
            match (&attr_sel.op, found) {
                (_, None) => return false,
                (AttrOp::Exists, Some(_)) => {}
                (AttrOp::Equals(val), Some(actual)) => {
                    if actual != val {
                        return false;
                    }
                }
                (AttrOp::Contains(val), Some(actual)) => {
                    if !actual.contains(val.as_str()) {
                        return false;
                    }
                }
                (AttrOp::StartsWith(val), Some(actual)) => {
                    if !actual.starts_with(val.as_str()) {
                        return false;
                    }
                }
                (AttrOp::EndsWith(val), Some(actual)) => {
                    if !actual.ends_with(val.as_str()) {
                        return false;
                    }
                }
            }
        }
        if let Some(nth) = sel.nth_child {
            let Some(pid) = self.nodes[node_id].parent else {
                return false;
            };
            let pos_1based = self.nodes[pid]
                .children
                .iter()
                .copied()
                .filter(|&cid| matches!(self.nodes[cid].kind, HtmlNodeKind::Element { .. }))
                .position(|cid| cid == node_id)
                .map(|idx| idx + 1);
            if pos_1based != Some(nth) {
                return false;
            }
        }
        true
    }
}

fn push_text_node(nodes: &mut Vec<HtmlNode>, parent: usize, text: &str) {
    let nid = nodes.len();
    nodes.push(HtmlNode {
        kind: HtmlNodeKind::Text(text.to_owned()),
        parent: Some(parent),
        children: Vec::new(),
    });
    nodes[parent].children.push(nid);
}

fn parse_html_attrs(src: &str) -> (Vec<(String, String)>, bool, usize) {
    let mut attrs = Vec::new();
    let mut i = 0usize;
    let bytes = src.as_bytes();
    let mut self_closing = false;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'>' {
            i += 1;
            break;
        }
        if src[i..].starts_with("/>") {
            self_closing = true;
            i += 2;
            break;
        }
        let key_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'=' | b'>' | b'/')
        {
            i += 1;
        }
        let key = src[key_start..i].trim();
        if key.is_empty() {
            i += 1;
            continue;
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let vstart = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                let raw = &src[vstart..i];
                if i < bytes.len() && bytes[i] == quote {
                    i += 1;
                }
                decode_xml_entities(raw)
            } else {
                let vstart = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                decode_xml_entities(&src[vstart..i])
            }
        } else {
            String::new()
        };
        attrs.push((key.to_owned(), val));
    }

    (attrs, self_closing, i)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
}

#[derive(Debug, Clone)]
enum AttrOp {
    Exists,
    Equals(String),
    Contains(String),
    StartsWith(String),
    EndsWith(String),
}

#[derive(Debug, Clone)]
struct AttrSel {
    name: String,
    op: AttrOp,
}

#[derive(Debug, Clone, Default)]
struct CompoundSel {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attrs: Vec<AttrSel>,
    nth_child: Option<usize>,
}

fn split_selector_branches(input: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut bracket = 0usize;
    let mut quote: Option<u8> = None;
    let bytes = input.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'[' | b'(' => bracket += 1,
            b']' | b')' => bracket = bracket.saturating_sub(1),
            b',' if bracket == 0 => {
                out.push(&input[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    out.push(&input[start..]);
    out
}

fn parse_selector_chain(input: &str) -> Option<Vec<(Combinator, CompoundSel)>> {
    let mut tokens = Vec::new();
    let mut next_comb = Combinator::Descendant;
    let mut i = 0usize;
    let bytes = input.as_bytes();

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'>' {
            next_comb = Combinator::Child;
            i += 1;
            continue;
        }
        // Read one compound selector up to whitespace or `>` outside brackets/quotes.
        let start = i;
        let mut bracket = 0usize;
        let mut quote: Option<u8> = None;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'[' | b'(' => bracket += 1,
                b']' | b')' => bracket = bracket.saturating_sub(1),
                b'>' if bracket == 0 => break,
                _ if b.is_ascii_whitespace() && bracket == 0 => break,
                _ => {}
            }
            i += 1;
        }
        let chunk = &input[start..i];
        let compound = parse_compound_selector(chunk)?;
        tokens.push((next_comb, compound));
        next_comb = Combinator::Descendant;
    }

    (!tokens.is_empty()).then_some(tokens)
}

fn parse_compound_selector(chunk: &str) -> Option<CompoundSel> {
    let mut sel = CompoundSel::default();
    let mut i = 0usize;
    let bytes = chunk.as_bytes();

    // Optional leading tag name or `*`
    let tag_start = i;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric()
            || bytes[i] == b'-'
            || bytes[i] == b'_'
            || bytes[i] == b'*')
    {
        i += 1;
    }
    if i > tag_start {
        sel.tag = Some(chunk[tag_start..i].to_owned());
    }

    while i < bytes.len() {
        match bytes[i] {
            b'#' => {
                i += 1;
                let s = i;
                while i < bytes.len() && !matches!(bytes[i], b'.' | b'#' | b'[' | b':') {
                    i += 1;
                }
                if i > s {
                    sel.id = Some(chunk[s..i].to_owned());
                }
            }
            b'.' => {
                i += 1;
                let s = i;
                while i < bytes.len() && !matches!(bytes[i], b'.' | b'#' | b'[' | b':') {
                    i += 1;
                }
                if i > s {
                    sel.classes.push(chunk[s..i].to_owned());
                }
            }
            b'[' => {
                i += 1;
                let s = i;
                while i < bytes.len() && bytes[i] != b']' {
                    i += 1;
                }
                let inner = chunk[s..i].trim();
                if i < bytes.len() && bytes[i] == b']' {
                    i += 1;
                }
                if let Some(attr) = parse_attr_selector(inner) {
                    sel.attrs.push(attr);
                }
            }
            b':' => {
                i += 1;
                if i < bytes.len() && bytes[i] == b':' {
                    i += 1;
                }
                let s = i;
                while i < bytes.len() && !matches!(bytes[i], b'.' | b'#' | b'[' | b':') {
                    if bytes[i] == b'(' {
                        while i < bytes.len() && bytes[i] != b')' {
                            i += 1;
                        }
                        if i < bytes.len() {
                            i += 1;
                        }
                        break;
                    }
                    i += 1;
                }
                let pseudo = chunk[s..i].trim();
                if let Some(arg) = pseudo
                    .strip_prefix("nth-child(")
                    .and_then(|rest| rest.strip_suffix(')'))
                    && let Ok(n) = arg.trim().parse::<usize>()
                {
                    sel.nth_child = Some(n);
                } else if let Some(arg) = pseudo
                    .strip_prefix("nth-of-type(")
                    .and_then(|rest| rest.strip_suffix(')'))
                    && let Ok(n) = arg.trim().parse::<usize>()
                {
                    sel.nth_child = Some(n);
                }
            }
            _ => {
                i += 1;
            }
        }
    }

    Some(sel)
}

fn parse_attr_selector(inner: &str) -> Option<AttrSel> {
    if inner.is_empty() {
        return None;
    }
    let ops = [
        ("*=", "contains"),
        ("^=", "starts"),
        ("$=", "ends"),
        ("=", "eq"),
    ];
    for (sym, kind) in ops {
        if let Some((name, raw_val)) = inner.split_once(sym) {
            let val = raw_val
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .to_owned();
            let op = match kind {
                "contains" => AttrOp::Contains(val),
                "starts" => AttrOp::StartsWith(val),
                "ends" => AttrOp::EndsWith(val),
                _ => AttrOp::Equals(val),
            };
            return Some(AttrSel {
                name: name.trim().to_owned(),
                op,
            });
        }
    }
    Some(AttrSel {
        name: inner.trim().to_owned(),
        op: AttrOp::Exists,
    })
}

/// Extracts playable HLS `.m3u8` / `.mp4` / `.flv` / `.mkv` URLs from a webpage HTML
/// (checking `<video>`/`<source>` tags, `player_aaaa` JSON blobs, and inline script URLs).
#[must_use]
pub fn extract_playable_urls_from_html(html: &str, page_url: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();

    let mut push_candidate = |raw: &str| {
        let unescaped = unescape_js_url(raw);
        if let Some(resolved) = resolve_relative_url(page_url, &unescaped)
            && is_likely_direct_stream_url(&resolved)
            && seen.insert(resolved.clone())
        {
            found.push(resolved);
        }
    };

    let doc = HtmlDoc::parse(html);
    for el in doc.select("video, video source, source") {
        if let Some(src) = el.attr("src").or_else(|| el.attr("data-src")) {
            push_candidate(src);
        }
    }

    // Common MacCMS / player_aaaa / DPlayer / Artplayer embedded JSON stream patterns.
    if let Ok(re_json_url) = Regex::new(
        r#"(?i)["'](?:url|play_url|video_url|stream_url|src)["']\s*:\s*["'](https?:\\?/\\?/[^"'\s]+|[^"'\s]+\.(?:m3u8|mp4|flv|mkv)[^"'\s]*)["']"#,
    ) {
        for cap in re_json_url.captures_iter(html) {
            if let Some(m) = cap.get(1) {
                push_candidate(m.as_str());
            }
        }
    }

    if let Ok(re_media) =
        Regex::new(r#"(?i)https?:\\?/\\?/[^\s"'<>\\]+?\.(?:m3u8|mp4|flv|mkv)(?:\?[^\s"'<>\\]*)?"#)
    {
        for m in re_media.find_iter(html) {
            push_candidate(m.as_str());
        }
    }

    found
}

fn unescape_js_url(raw: &str) -> String {
    let mut out = raw
        .trim()
        .replace("\\/", "/")
        .replace("\\u002F", "/")
        .replace("\\u002f", "/")
        .replace("\\u0026", "&")
        .replace("\\u003D", "=")
        .replace("\\u003d", "=")
        .replace("\\u003F", "?")
        .replace("\\u003f", "?");
    if out.contains("&amp;") {
        out = out.replace("&amp;", "&");
    }
    out
}

/// Returns `true` if `url` looks like a direct playable video/HLS URL rather than an HTML page.
#[must_use]
pub fn is_likely_direct_stream_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let path_only = lower.split('?').next().unwrap_or(&lower);
    path_only.ends_with(".m3u8")
        || path_only.ends_with(".mp4")
        || path_only.ends_with(".mkv")
        || path_only.ends_with(".flv")
        || path_only.ends_with(".webm")
        || lower.contains(".m3u8?")
        || lower.contains(".mp4?")
        || lower.contains("/stream?")
}
