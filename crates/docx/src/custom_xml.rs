//! Custom XML data binding evaluation and writeback (`w:dataBinding`, ECMA-376 §17.5.2.6).
//!
//! Word stores custom XML payloads in `customXml/item*.xml` alongside `customXml/itemProps*.xml`
//! (`ds:datastoreItem/@ds:itemID`). Content controls (`w:sdt`) bind to nodes inside those parts via
//! `w:dataBinding` (`w:storeItemID`, `w:xpath`, `w:prefixMappings`).
//!
//! - On [`apply_on_read`], controls whose bound XML node resolves to a different value are synced
//!   from the store so stale cached `w:sdtContent` reflects the XML store.
//! - On [`sync_on_write`], edited bound controls update the corresponding XML node in
//!   [`crate::write::embed::EmbedWriter`] without altering surrounding XML or untouched stores.
//!
//! Scope:
//! - Kinds: plain text, check box, combo box, drop-down list and date. A binding on a rich-text
//!   control (including one with no type element), picture, building block or repeating section
//!   is kept but neither read nor written; so is `w15:dataBinding`.
//! - Stores: only the package's `customXml` items whose properties part gives a
//!   `ds:itemID`. The property stores built into the format (core and extended document
//!   properties, `docProps/*.xml`) are not resolved: such a control keeps its cached content, and
//!   editing it does not change the property.
//! - Controls around whole tables, table rows or cells are not synced.
//! - A control holding tracked changes or any inline object (bookmark and comment markers
//!   included) is not refreshed on open. The first replacement that would pass the insertion cap
//!   ends the refresh: no remaining control is refreshed, check boxes included. A typed date whose
//!   format or language can't be displayed keeps its cached text and `w:fullDate` when that text
//!   is neither empty nor the placeholder; otherwise it gets the ISO date and the stored
//!   `w:fullDate`. A save writes a control left unrefreshed only if its value or binding was
//!   changed after opening.

use std::collections::{BTreeMap, HashMap};

use chrono::Datelike;
use craft_wordmodel::control::{ControlKind, ControlRange, DataBinding};
use craft_wordmodel::para::{InlineObject, OBJ};
use craft_wordmodel::props::CharProps;
use craft_wordmodel::{Document, StoryRef};
use quick_xml::events::Event;
use quick_xml::name::ResolveResult;
use quick_xml::reader::NsReader;

use crate::package::{CUSTOM_XML_ROOTS, EMBEDDED_PARTS, EmbeddedManifest, Fnv, MAX_EMBEDDED_RELS, rel_is, rt};
use crate::write::embed::EmbedWriter;
use crate::xml::{self, El, esc};

const MAX_STORES: usize = 256;
const MAX_PREFIX_MAPPINGS: usize = 256;
const MAX_XPATH_STEPS: usize = 64;
const MAX_STEP_PREDICATES: usize = 16;
const MAX_XML_ELEMENTS: usize = 1_000_000;
const MAX_PACKAGE_WORK: usize = 4_000_000;
const MAX_BINDING_VALUE: usize = 1024 * 1024;
/// Total text a package may have inserted into its controls on open, over every control.
const MAX_INSERTED_TEXT: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum XmlEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Latin1,
}

fn declared_encoding(bytes: &[u8]) -> Option<String> {
    let head = std::str::from_utf8(bytes.get(..bytes.len().min(256))?).ok()?;
    let decl = head.trim_start().strip_prefix("<?xml")?;
    let end = decl.find("?>")?;
    let attrs = &decl[..end];
    let idx = attrs.find("encoding")?;
    let after = attrs[idx + "encoding".len()..].trim_start().strip_prefix('=')?.trim_start();
    let quote = after.as_bytes().first().copied().filter(|q| *q == b'"' || *q == b'\'')?;
    let rest = &after[1..];
    let close = rest.find(quote as char)?;
    Some(rest[..close].trim().to_ascii_lowercase())
}

fn decode_xml(bytes: &[u8]) -> Option<(String, XmlEncoding)> {
    match bytes.get(..2) {
        Some([0xFF, 0xFE]) => xml::utf16_to_utf8(bytes).map(|s| (s, XmlEncoding::Utf16Le)),
        Some([0xFE, 0xFF]) => xml::utf16_to_utf8(bytes).map(|s| (s, XmlEncoding::Utf16Be)),
        _ => {
            if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
                if rest.contains(&0) {
                    return None;
                }
                std::str::from_utf8(rest).ok().map(|s| (s.to_owned(), XmlEncoding::Utf8Bom))
            } else {
                if bytes.contains(&0) {
                    return None;
                }
                if matches!(declared_encoding(bytes).as_deref(), Some("iso-8859-1" | "latin1" | "iso_8859-1")) {
                    let s: String = bytes.iter().map(|&b| b as char).collect();
                    return Some((s, XmlEncoding::Latin1));
                }
                std::str::from_utf8(bytes).ok().map(|s| (s.to_owned(), XmlEncoding::Utf8))
            }
        }
    }
}

fn encode_xml(text: &str, enc: XmlEncoding) -> Vec<u8> {
    match enc {
        XmlEncoding::Utf8 => text.as_bytes().to_vec(),
        XmlEncoding::Utf8Bom => {
            let mut out = Vec::with_capacity(3 + text.len());
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            out.extend_from_slice(text.as_bytes());
            out
        }
        XmlEncoding::Utf16Le => {
            let mut out = Vec::with_capacity(2 + text.len() * 2);
            out.extend_from_slice(&[0xFF, 0xFE]);
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out
        }
        XmlEncoding::Utf16Be => {
            let mut out = Vec::with_capacity(2 + text.len() * 2);
            out.extend_from_slice(&[0xFE, 0xFF]);
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_be_bytes());
            }
            out
        }
        XmlEncoding::Latin1 => {
            let mut out = Vec::with_capacity(text.len());
            for c in text.chars() {
                if let Ok(b) = u8::try_from(c as u32) {
                    out.push(b);
                } else {
                    out.extend_from_slice(format!("&#x{:X};", c as u32).as_bytes());
                }
            }
            out
        }
    }
}

fn normalize_store_id(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

/// Map normalized `storeItemID` -> custom XML item part path (`customXml/item1.xml`).
fn discover_stores(doc: &Document) -> HashMap<String, String> {
    let mut stores = HashMap::new();
    let Some(roots_bytes) = doc.passthrough.get(CUSTOM_XML_ROOTS) else { return stores };
    let Some(manifest_bytes) = doc.passthrough.get(EMBEDDED_PARTS) else { return stores };
    let manifest = EmbeddedManifest::parse(manifest_bytes);

    for line in String::from_utf8_lossy(roots_bytes).lines().take(MAX_EMBEDDED_RELS * 2) {
        if stores.len() >= MAX_STORES {
            break;
        }
        let mut fields = line.split('\t');
        let (Some(_owner), Some(kind), Some(target), None) = (fields.next(), fields.next(), fields.next(), fields.next()) else {
            continue;
        };
        if !rel_is(kind, rt::CUSTOM_XML) {
            continue;
        }
        let Some(info) = manifest.parts.get(target) else { continue };
        for rel in &info.rels {
            if rel.external || !rel_is(&rel.kind, rt::CUSTOM_XML_PROPS) {
                continue;
            }
            let Some(props_bytes) = doc.passthrough.get(&rel.target) else { continue };
            let Ok(root) = xml::parse(props_bytes) else { continue };
            if let Some(id) = datastore_item_id(&root) {
                let key = normalize_store_id(&id);
                if !key.is_empty() {
                    stores.entry(key).or_insert_with(|| target.to_string());
                }
            }
        }
    }
    stores
}

fn datastore_item_id(root: &El) -> Option<String> {
    if root.local() == "datastoreItem" {
        for (k, v) in &root.attrs {
            let local = k.rsplit(':').next().unwrap_or(k);
            if local == "itemID" {
                return Some(v.clone());
            }
        }
    }
    None
}

#[derive(Default)]
struct PrefixMap {
    default_ns: Option<String>,
    prefixes: HashMap<String, String>,
}

fn parse_prefix_mappings(raw: &str) -> Option<PrefixMap> {
    let mut map = PrefixMap::default();
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let Some(rest) = raw.get(i..) else { break };
        if rest.starts_with("xmlns") {
            let mut pos = i + 5;
            let prefix = if raw.as_bytes().get(pos) == Some(&b':') {
                pos += 1;
                let start = pos;
                while pos < bytes.len() && !bytes[pos].is_ascii_whitespace() && bytes[pos] != b'=' {
                    pos += 1;
                }
                Some(raw.get(start..pos).unwrap_or(""))
            } else {
                None
            };
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if bytes.get(pos) == Some(&b'=') {
                pos += 1;
                while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                    pos += 1;
                }
                if let Some(&q @ (b'\'' | b'"')) = bytes.get(pos) {
                    pos += 1;
                    let val_start = pos;
                    while pos < bytes.len() && bytes[pos] != q {
                        pos += 1;
                    }
                    if bytes.get(pos) == Some(&q) {
                        let uri = raw.get(val_start..pos).unwrap_or("").to_string();
                        pos += 1;
                        match prefix {
                            Some(p) if !p.is_empty() => {
                                if !map.prefixes.contains_key(p) && map.prefixes.len() >= MAX_PREFIX_MAPPINGS {
                                    return None;
                                }
                                map.prefixes.insert(p.to_string(), uri);
                            }
                            None => map.default_ns = Some(uri),
                            _ => {}
                        }
                        i = pos;
                        continue;
                    }
                }
            }
        }
        let ch_len = rest.chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }
    Some(map)
}

#[derive(Clone, Debug)]
enum Predicate {
    Index(usize),
    LocalName(String),
    NamespaceUri(String),
}

#[derive(Clone, Debug)]
struct ElementStep {
    prefix: Option<String>,
    local: Option<String>,
    predicates: Vec<Predicate>,
}

#[derive(Clone, Debug)]
enum TargetKind {
    Element,
    Text,
    Attr { prefix: Option<String>, local: String },
}

#[derive(Clone, Debug)]
struct XPath {
    steps: Vec<ElementStep>,
    target: TargetKind,
}

fn split_xpath_segments(path: &str) -> Option<Vec<&str>> {
    if !path.starts_with('/') || path.starts_with("//") {
        return None;
    }
    let mut segs = Vec::new();
    let mut start = 1usize;
    let mut quote: Option<u8> = None;
    let mut bracket_depth = 0usize;
    let bytes = path.as_bytes();
    let mut i = 1usize;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None => match b {
                b'\'' | b'"' => quote = Some(b),
                b'[' => bracket_depth += 1,
                b']' => bracket_depth = bracket_depth.saturating_sub(1),
                b'/' if bracket_depth == 0 => {
                    let seg = path.get(start..i)?;
                    if seg.is_empty() {
                        return None;
                    }
                    segs.push(seg);
                    if segs.len() > MAX_XPATH_STEPS + 1 {
                        return None;
                    }
                    start = i + 1;
                }
                _ => {}
            },
        }
        i += 1;
    }
    if quote.is_some() || bracket_depth != 0 {
        return None;
    }
    let tail = path.get(start..)?;
    if tail.is_empty() {
        return None;
    }
    segs.push(tail);
    if segs.len() > MAX_XPATH_STEPS + 1 {
        return None;
    }
    Some(segs)
}

fn split_qname(qname: &str) -> Option<(Option<String>, String)> {
    let qname = qname.trim();
    if qname.is_empty() || qname.contains(char::is_whitespace) {
        return None;
    }
    if let Some((p, l)) = qname.split_once(':') {
        if p.is_empty() || l.is_empty() || l.contains(':') {
            return None;
        }
        Some((Some(p.to_string()), l.to_string()))
    } else {
        Some((None, qname.to_string()))
    }
}

fn unquote_literal(s: &str) -> Option<&str> {
    let s = s.trim();
    s.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')).or_else(|| s.strip_prefix('"').and_then(|r| r.strip_suffix('"')))
}

fn parse_element_step(seg: &str) -> Option<ElementStep> {
    let seg = seg.trim();
    let (head, rest) = match seg.find('[') {
        Some(idx) => (seg.get(..idx)?.trim(), seg.get(idx..)?),
        None => (seg, ""),
    };
    let (prefix, local) = if head == "*" {
        (None, None)
    } else {
        let (p, l) = split_qname(head)?;
        if l == "*" { (p, None) } else { (p, Some(l)) }
    };
    let mut step = ElementStep { prefix, local, predicates: Vec::new() };
    let mut has_index = false;
    let mut r = rest.trim();
    while !r.is_empty() {
        if step.predicates.len() >= MAX_STEP_PREDICATES {
            return None;
        }
        let inside_start = r.strip_prefix('[')?;
        let mut quote: Option<u8> = None;
        let mut close_at = None;
        for (idx, b) in inside_start.bytes().enumerate() {
            match quote {
                Some(q) if b == q => quote = None,
                Some(_) => {}
                None => match b {
                    b'\'' | b'"' => quote = Some(b),
                    b']' => {
                        close_at = Some(idx);
                        break;
                    }
                    _ => {}
                },
            }
        }
        let close_at = close_at?;
        let pred = inside_start.get(..close_at)?.trim();
        r = inside_start.get(close_at + 1..)?.trim();

        if let Ok(n) = pred.parse::<usize>()
            && (1..=100_000).contains(&n)
        {
            if has_index {
                return None;
            }
            has_index = true;
            step.predicates.push(Predicate::Index(n));
            continue;
        }
        if let Some((lhs, rhs)) = pred.split_once('=') {
            let lhs = lhs.trim();
            let rhs = rhs.trim();
            if lhs == "position()"
                && let Ok(n) = rhs.parse::<usize>()
                && (1..=100_000).contains(&n)
            {
                if has_index {
                    return None;
                }
                has_index = true;
                step.predicates.push(Predicate::Index(n));
                continue;
            }
            if lhs == "local-name()"
                && let Some(val) = unquote_literal(rhs)
                && !val.is_empty()
            {
                step.predicates.push(Predicate::LocalName(val.to_string()));
                continue;
            }
            if lhs == "namespace-uri()"
                && let Some(val) = unquote_literal(rhs)
            {
                step.predicates.push(Predicate::NamespaceUri(val.to_string()));
                continue;
            }
        }
        return None;
    }
    Some(step)
}

fn parse_xpath(raw: &str) -> Option<XPath> {
    let segs = split_xpath_segments(raw.trim())?;
    let (last, init) = segs.split_last()?;
    let last_trimmed = last.trim();
    if let Some(attr) = last_trimmed.strip_prefix('@') {
        if init.is_empty() {
            return None;
        }
        let (prefix, local) = split_qname(attr)?;
        let steps = init.iter().map(|s| parse_element_step(s)).collect::<Option<Vec<_>>>()?;
        return Some(XPath { steps, target: TargetKind::Attr { prefix, local } });
    }
    if last_trimmed == "text()" {
        if init.is_empty() {
            return None;
        }
        let steps = init.iter().map(|s| parse_element_step(s)).collect::<Option<Vec<_>>>()?;
        return Some(XPath { steps, target: TargetKind::Text });
    }
    let steps = segs.iter().map(|s| parse_element_step(s)).collect::<Option<Vec<_>>>()?;
    if steps.is_empty() {
        return None;
    }
    Some(XPath { steps, target: TargetKind::Element })
}

fn elem_matches_head(step: &ElementStep, local: &[u8], actual_ns: Option<&[u8]>, prefixes: &PrefixMap) -> bool {
    if let Some(expected_local) = &step.local
        && local != expected_local.as_bytes()
    {
        return false;
    }
    match &step.prefix {
        Some(p) => prefixes.prefixes.get(p).is_some_and(|uri| actual_ns == Some(uri.as_bytes())),
        None => {
            if step.local.is_none() {
                // `*` without a prefix matches any namespace unless restricted by predicates.
                return true;
            }
            match &prefixes.default_ns {
                Some(uri) => actual_ns == Some(uri.as_bytes()),
                None => actual_ns.is_none(),
            }
        }
    }
}

fn attr_matches(prefix: &Option<String>, local: &str, attr_local: &[u8], actual_ns: Option<&[u8]>, prefixes: &PrefixMap) -> bool {
    if attr_local != local.as_bytes() {
        return false;
    }
    match prefix {
        Some(p) => prefixes.prefixes.get(p).is_some_and(|uri| actual_ns == Some(uri.as_bytes())),
        None => actual_ns.is_none(),
    }
}

enum LocatedNode {
    Element {
        value: String,
        tag_start: usize,
        tag_end: usize,
        content_start: usize,
        content_end: usize,
        is_empty: bool,
        raw_name: String,
        has_child_elements: bool,
        has_non_text_nodes: bool,
        has_unresolved_ref: bool,
        has_overflow: bool,
    },
    Attr {
        value: Option<String>,
        val_span: Option<(usize, usize, u8)>,
    },
}

struct Frame {
    matched_step: Option<usize>,
    next_match_count: usize,
}

fn resolve_general_ref(g: &quick_xml::events::BytesRef<'_>) -> Option<String> {
    if let Ok(Some(ch)) = g.resolve_char_ref() {
        return Some(ch.to_string());
    }
    let s = match &**g {
        b"lt" => "<",
        b"gt" => ">",
        b"amp" => "&",
        b"quot" => "\"",
        b"apos" => "'",
        _ => return None,
    };
    Some(s.to_string())
}

/// Find the exact byte range of `target_key`'s value (inside its quotes) within `tag_src`, plus its quote byte.
fn find_attr_value_span(tag_src: &str, target_key: &str) -> Option<(usize, usize, u8)> {
    let bytes = tag_src.as_bytes();
    let mut i = 1usize; // skip '<'
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/' {
        i += 1;
    }
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'>' || bytes[i] == b'/' {
            break;
        }
        let key_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'>' {
            i += 1;
        }
        let key = tag_src.get(key_start..i)?;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let Some(&q @ (b'"' | b'\'')) = bytes.get(i) else { break };
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != q {
            i += 1;
        }
        if bytes.get(i) != Some(&q) {
            break;
        }
        let val_end = i;
        i += 1;
        if key == target_key {
            return Some((val_start, val_end, q));
        }
    }
    None
}

fn xml_char_ok(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

fn escape_attr_for_quote(s: &str, quote: u8) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if quote == b'"' => out.push_str("&quot;"),
            '\'' if quote == b'\'' => out.push_str("&apos;"),
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            c if xml_char_ok(c) => out.push(c),
            _ => {}
        }
    }
    out
}

fn match_element_step(step: &ElementStep, local: &[u8], actual_ns: Option<&[u8]>, prefixes: &PrefixMap, next_count: &mut usize) -> bool {
    if !elem_matches_head(step, local, actual_ns, prefixes) {
        return false;
    }
    for pred in &step.predicates {
        match pred {
            Predicate::LocalName(expected) if local != expected.as_bytes() => return false,
            Predicate::NamespaceUri(expected) if actual_ns.unwrap_or(&[]) != expected.as_bytes() => return false,
            Predicate::Index(want) => {
                *next_count += 1;
                if *next_count != *want {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

struct AttrQuery<'a> {
    xml: &'a str,
    resolver: &'a quick_xml::name::NamespaceResolver,
    prefixes: &'a PrefixMap,
}

fn extract_attr_node(
    q: &AttrQuery<'_>,
    e: &quick_xml::events::BytesStart<'_>,
    prefix: &Option<String>,
    local: &str,
    span: (usize, usize),
) -> Option<LocatedNode> {
    let (before, after) = span;
    let mut matched = false;
    let mut found_val: Option<String> = None;
    let mut found_key: Option<String> = None;
    for a in e.attributes().with_checks(false) {
        let a = a.ok()?;
        let (ares, alocal) = q.resolver.resolve_attribute(a.key);
        let attr_ns = match &ares {
            ResolveResult::Bound(ns) => Some(ns.as_ref()),
            ResolveResult::Unbound => None,
            ResolveResult::Unknown(_) => continue,
        };
        if attr_matches(prefix, local, alocal.as_ref(), attr_ns, q.prefixes) {
            matched = true;
            found_val = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|v| v.into_owned());
            found_key = std::str::from_utf8(a.key.as_ref()).ok().map(str::to_string);
            break;
        }
    }
    if !matched {
        return None;
    }
    let val_span = if let Some(k) = found_key.as_deref()
        && let Some(tag_src) = q.xml.get(before..after)
        && let Some((vs, ve, quote)) = find_attr_value_span(tag_src, k)
    {
        Some((before + vs, before + ve, quote))
    } else {
        None
    };
    Some(LocatedNode::Attr { value: found_val, val_span })
}

struct ActiveElem {
    depth: usize,
    tag_start: usize,
    tag_end: usize,
    content_start: usize,
    raw_name: String,
    text: String,
    has_text_node: bool,
    has_child_elements: bool,
    has_non_text_nodes: bool,
    has_unresolved_ref: bool,
    has_overflow: bool,
}

impl ActiveElem {
    fn push_text(&mut self, s: &str) {
        if self.has_overflow {
            return;
        }
        if self.text.len().saturating_add(s.len()) > MAX_BINDING_VALUE {
            self.has_overflow = true;
            return;
        }
        self.text.push_str(s);
    }
}

struct QueryState<'a> {
    xpath: &'a XPath,
    prefixes: &'a PrefixMap,
    stack: Vec<Frame>,
    root_match_count: usize,
    active: Option<ActiveElem>,
    result: Option<LocatedNode>,
    done: bool,
}

impl<'a> QueryState<'a> {
    fn new(xpath: &'a XPath, prefixes: &'a PrefixMap) -> Self {
        Self { xpath, prefixes, stack: Vec::new(), root_match_count: 0, active: None, result: None, done: false }
    }

    fn on_start(
        &mut self,
        xml: &str,
        resolver: &quick_xml::name::NamespaceResolver,
        e: &quick_xml::events::BytesStart<'_>,
        actual_ns: Option<&[u8]>,
        (before, after): (usize, usize),
        is_empty: bool,
    ) {
        if self.done {
            return;
        }
        if let Some(act) = self.active.as_mut() {
            act.has_child_elements = true;
            act.has_non_text_nodes = true;
            if !is_empty {
                self.stack.push(Frame { matched_step: None, next_match_count: 0 });
            }
            return;
        }
        let step_to_check = if self.stack.is_empty() { Some(0) } else { self.stack.last().and_then(|f| f.matched_step).map(|s| s + 1) };
        let mut matched_step = None;
        if let Some(s_idx) = step_to_check
            && let Some(step) = self.xpath.steps.get(s_idx)
        {
            let count = self.stack.last_mut().map_or(&mut self.root_match_count, |p| &mut p.next_match_count);
            if match_element_step(step, e.local_name().as_ref(), actual_ns, self.prefixes, count) {
                matched_step = Some(s_idx);
            }
        }
        if matched_step == Some(self.xpath.steps.len() - 1) {
            match &self.xpath.target {
                TargetKind::Attr { prefix, local } => {
                    let q = AttrQuery { xml, resolver, prefixes: self.prefixes };
                    if let Some(attr_node) = extract_attr_node(&q, e, prefix, local, (before, after)) {
                        self.result = Some(attr_node);
                        self.done = true;
                        return;
                    }
                }
                TargetKind::Element | TargetKind::Text => {
                    let Ok(raw_name) = std::str::from_utf8(e.name().as_ref()).map(str::to_string) else {
                        self.done = true;
                        return;
                    };
                    if is_empty {
                        if matches!(self.xpath.target, TargetKind::Element) {
                            self.result = Some(LocatedNode::Element {
                                value: String::new(),
                                tag_start: before,
                                tag_end: after,
                                content_start: after,
                                content_end: after,
                                is_empty: true,
                                raw_name,
                                has_child_elements: false,
                                has_non_text_nodes: false,
                                has_unresolved_ref: false,
                                has_overflow: false,
                            });
                            self.done = true;
                            return;
                        }
                    } else {
                        self.stack.push(Frame { matched_step, next_match_count: 0 });
                        self.active = Some(ActiveElem {
                            depth: self.stack.len(),
                            tag_start: before,
                            tag_end: after,
                            content_start: after,
                            raw_name,
                            text: String::new(),
                            has_text_node: false,
                            has_child_elements: false,
                            has_non_text_nodes: false,
                            has_unresolved_ref: false,
                            has_overflow: false,
                        });
                        return;
                    }
                }
            }
        }
        if !is_empty {
            self.stack.push(Frame { matched_step, next_match_count: 0 });
        }
    }

    fn on_end(&mut self, before: usize) {
        if self.done {
            return;
        }
        if let Some(act) = self.active.take() {
            if self.stack.len() == act.depth {
                if !matches!(self.xpath.target, TargetKind::Text) || act.has_text_node {
                    self.result = Some(LocatedNode::Element {
                        value: act.text,
                        tag_start: act.tag_start,
                        tag_end: act.tag_end,
                        content_start: act.content_start,
                        content_end: before,
                        is_empty: false,
                        raw_name: act.raw_name,
                        has_child_elements: act.has_child_elements,
                        has_non_text_nodes: act.has_non_text_nodes,
                        has_unresolved_ref: act.has_unresolved_ref,
                        has_overflow: act.has_overflow,
                    });
                    self.done = true;
                    return;
                }
            } else {
                self.active = Some(act);
            }
        }
        self.stack.pop();
    }
}

fn locate_nodes(xml: &str, queries: &[(&XPath, &PrefixMap)], budget: &mut usize) -> Vec<Option<LocatedNode>> {
    if queries.is_empty() || *budget == 0 {
        return (0..queries.len()).map(|_| None).collect();
    }
    let mut r = NsReader::from_str(xml);
    r.config_mut().check_end_names = true;
    let mut states: Vec<QueryState<'_>> = queries.iter().map(|&(xp, pm)| QueryState::new(xp, pm)).collect();
    let mut elements = 0usize;
    // Queries still looking for their node: finished ones leave the per-event loops.
    let mut live: Vec<usize> = (0..states.len()).collect();

    loop {
        if live.is_empty() {
            break;
        }
        let before = usize::try_from(r.buffer_position()).unwrap_or(usize::MAX);
        let Ok((res, ev)) = r.read_resolved_event() else {
            return (0..queries.len()).map(|_| None).collect();
        };
        let actual_ns: Option<Vec<u8>> = match res {
            ResolveResult::Bound(ns) => Some(ns.as_ref().to_vec()),
            ResolveResult::Unbound => None,
            ResolveResult::Unknown(_) => Some(Vec::new()),
        };
        let owned_ev = ev.into_owned();
        let after = usize::try_from(r.buffer_position()).unwrap_or(usize::MAX);
        if matches!(owned_ev, Event::Eof) {
            break;
        }
        // Every event kind (text, comment, end, ...) costs one unit plus one per live query.
        let cost = 1 + live.len();
        if *budget < cost {
            *budget = 0;
            break;
        }
        *budget -= cost;
        match owned_ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                elements += 1;
                if elements > MAX_XML_ELEMENTS {
                    *budget = 0;
                    break;
                }
                let is_empty = matches!(owned_ev, Event::Empty(_));
                let resolver = r.resolver();
                for &i in &live {
                    states[i].on_start(xml, resolver, e, actual_ns.as_deref(), (before, after), is_empty);
                }
            }
            Event::End(_) => {
                for &i in &live {
                    states[i].on_end(before);
                }
            }
            Event::Comment(_) | Event::PI(_) => {
                for &i in &live {
                    let s = &mut states[i];
                    if let Some(act) = s.active.as_mut()
                        && s.stack.len() == act.depth
                    {
                        act.has_non_text_nodes = true;
                    }
                }
            }
            Event::Text(ref t) => {
                let decoded = t.decode();
                for &i in &live {
                    let s = &mut states[i];
                    if let Some(act) = s.active.as_mut()
                        && s.stack.len() == act.depth
                    {
                        match &decoded {
                            Ok(txt) => {
                                if !txt.is_empty() {
                                    act.has_text_node = true;
                                }
                                act.push_text(txt);
                            }
                            Err(_) => act.has_unresolved_ref = true,
                        }
                    }
                }
            }
            Event::CData(ref t) => {
                let decoded = std::str::from_utf8(t.as_ref());
                for &i in &live {
                    let s = &mut states[i];
                    if let Some(act) = s.active.as_mut()
                        && s.stack.len() == act.depth
                    {
                        match decoded {
                            Ok(txt) => {
                                if !txt.is_empty() {
                                    act.has_text_node = true;
                                }
                                act.push_text(txt);
                            }
                            Err(_) => act.has_unresolved_ref = true,
                        }
                    }
                }
            }
            Event::GeneralRef(ref g) => {
                let resolved = resolve_general_ref(g);
                for &i in &live {
                    let s = &mut states[i];
                    if let Some(act) = s.active.as_mut()
                        && s.stack.len() == act.depth
                    {
                        act.has_text_node = true;
                        match &resolved {
                            Some(txt) => act.push_text(txt),
                            None => act.has_unresolved_ref = true,
                        }
                    }
                }
            }
            _ => {}
        }
        live.retain(|&i| !states[i].done);
    }
    states.into_iter().map(|s| s.result).collect()
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum TargetKey {
    Element { tag_start: usize },
    Attr { start: usize, end: usize },
}

struct XmlSplice {
    target: TargetKey,
    start: usize,
    end: usize,
    replacement: String,
    reject_empty_text: bool,
}

fn node_value(node: Option<LocatedNode>, target: &TargetKind) -> Option<String> {
    match node? {
        LocatedNode::Element { value, has_child_elements: false, has_non_text_nodes, has_unresolved_ref: false, has_overflow: false, .. } => {
            if matches!(target, TargetKind::Text) && has_non_text_nodes {
                return None;
            }
            Some(value)
        }
        LocatedNode::Attr { value: Some(v), .. } => Some(v),
        _ => None,
    }
}

fn eval_bindings_for_store(bytes: &[u8], bindings: &[&DataBinding], budget: &mut usize) -> Vec<Option<String>> {
    let mut out = vec![None; bindings.len()];
    let Some((xml, _)) = decode_xml(bytes) else {
        return out;
    };
    let mut parsed: Vec<(usize, XPath, PrefixMap)> = Vec::with_capacity(bindings.len());
    for (idx, db) in bindings.iter().enumerate() {
        if let (Some(xp), Some(pm)) = (parse_xpath(&db.xpath), parse_prefix_mappings(&db.prefix_mappings)) {
            parsed.push((idx, xp, pm));
        }
    }
    let query_refs: Vec<(&XPath, &PrefixMap)> = parsed.iter().map(|(_, xp, pm)| (xp, pm)).collect();
    let nodes = locate_nodes(&xml, &query_refs, budget);
    for ((idx, xp, _), node) in parsed.into_iter().zip(nodes) {
        out[idx] = node_value(node, &xp.target);
    }
    out
}

fn prepare_patch_from_node(xml: &str, node: LocatedNode, xpath: &XPath, new_val: &str) -> Option<XmlSplice> {
    match node {
        LocatedNode::Element {
            value,
            tag_start,
            tag_end,
            content_start,
            content_end,
            is_empty,
            raw_name,
            has_child_elements,
            has_non_text_nodes,
            has_unresolved_ref,
            has_overflow,
        } => {
            if has_child_elements || has_non_text_nodes || has_unresolved_ref || has_overflow || value == new_val {
                return None;
            }
            let (start, end, replacement) = if is_empty {
                if new_val.is_empty() {
                    return None;
                }
                let tag = xml.get(tag_start..tag_end)?;
                let open_prefix = tag.strip_suffix("/>")?.trim_end();
                (tag_start + open_prefix.len(), tag_end, format!(">{}</{raw_name}>", esc(new_val)))
            } else {
                (content_start, content_end, esc(new_val))
            };
            Some(XmlSplice {
                target: TargetKey::Element { tag_start },
                start,
                end,
                replacement,
                reject_empty_text: matches!(xpath.target, TargetKind::Text) && new_val.is_empty(),
            })
        }
        LocatedNode::Attr { value, val_span } => {
            let orig = value?;
            if orig == new_val {
                return None;
            }
            let (start, end, quote) = val_span?;
            let replacement = escape_attr_for_quote(new_val, quote);
            Some(XmlSplice { target: TargetKey::Attr { start, end }, start, end, replacement, reject_empty_text: false })
        }
    }
}

fn apply_splices(xml: &str, mut splices: Vec<&XmlSplice>) -> Option<String> {
    if splices.is_empty() {
        return None;
    }
    splices.sort_by_key(|s| (s.start, s.end));
    if splices.windows(2).any(|pair| pair[0].end > pair[1].start) {
        return None;
    }
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0usize;
    for s in splices {
        out.push_str(xml.get(cursor..s.start)?);
        out.push_str(&s.replacement);
        cursor = s.end;
    }
    out.push_str(xml.get(cursor..)?);
    Some(out)
}

fn patch_part_bytes(bytes: &[u8], updates: &[(DataBinding, String)], budget: &mut usize) -> Option<Vec<u8>> {
    enum TargetPatch<'a> {
        Single(XmlSplice, Vec<(&'a DataBinding, &'a str, XPath, PrefixMap)>),
        Conflict,
    }
    let (xml, enc) = decode_xml(bytes)?;
    let mut parsed: Vec<(usize, XPath, PrefixMap)> = Vec::with_capacity(updates.len());
    for (idx, (db, _)) in updates.iter().enumerate() {
        if let (Some(xp), Some(pm)) = (parse_xpath(&db.xpath), parse_prefix_mappings(&db.prefix_mappings)) {
            parsed.push((idx, xp, pm));
        }
    }
    let query_refs: Vec<(&XPath, &PrefixMap)> = parsed.iter().map(|(_, xp, pm)| (xp, pm)).collect();
    let nodes = locate_nodes(&xml, &query_refs, budget);

    let mut by_target: BTreeMap<TargetKey, TargetPatch<'_>> = BTreeMap::new();
    for ((idx, xpath, prefixes), node) in parsed.into_iter().zip(nodes) {
        let Some(node) = node else { continue };
        let (db, new_val) = &updates[idx];
        let Some(splice) = prepare_patch_from_node(&xml, node, &xpath, new_val) else { continue };
        match by_target.entry(splice.target.clone()) {
            std::collections::btree_map::Entry::Vacant(v) => {
                v.insert(TargetPatch::Single(splice, vec![(db, new_val.as_str(), xpath, prefixes)]));
            }
            std::collections::btree_map::Entry::Occupied(mut o) => match o.get_mut() {
                TargetPatch::Single(existing, bindings) if existing.replacement == splice.replacement => {
                    bindings.push((db, new_val.as_str(), xpath, prefixes));
                }
                _ => {
                    log::warn!("customXml: conflicting edits to bound node {:?}; skipping writeback", db.xpath);
                    o.insert(TargetPatch::Conflict);
                }
            },
        }
    }
    let mut active: Vec<(XmlSplice, Vec<(&DataBinding, &str, XPath, PrefixMap)>)> = by_target
        .into_values()
        .filter_map(|p| match p {
            TargetPatch::Single(s, bindings) if !s.reject_empty_text => Some((s, bindings)),
            TargetPatch::Single(_, bindings) => {
                if let Some((db, ..)) = bindings.first() {
                    log::warn!("customXml: refusing to clear text()-bound node {:?} to empty string", db.xpath);
                }
                None
            }
            TargetPatch::Conflict => None,
        })
        .collect();
    // Re-check node selection against the combined output in one parse per pass so multiple splices
    // cannot redirect another binding (e.g., an empty sibling gaining a text node).
    loop {
        if *budget == 0 {
            return None;
        }
        let splices: Vec<&XmlSplice> = active.iter().map(|(s, _)| s).collect();
        let updated = apply_splices(&xml, splices)?;
        let check_refs: Vec<(&XPath, &PrefixMap)> = active.iter().flat_map(|(_, bindings)| bindings.iter().map(|(_, _, xp, pm)| (xp, pm))).collect();
        let checked = locate_nodes(&updated, &check_refs, budget);
        let mut checked_iter = checked.into_iter();
        let mut keep = Vec::with_capacity(active.len());
        let mut dropped = false;
        for (_, bindings) in &active {
            let mut all_ok = true;
            for (_, want, xp, _) in bindings {
                let got = node_value(checked_iter.next().flatten(), &xp.target);
                if got.as_deref() != Some(*want) {
                    all_ok = false;
                }
            }
            if !all_ok {
                dropped = true;
            }
            keep.push(all_ok);
        }
        if !dropped {
            return Some(encode_xml(&updated, enc));
        }
        let mut idx = 0usize;
        active.retain(|_| {
            let ok = keep[idx];
            idx += 1;
            ok
        });
    }
}

fn normalize_bound_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else if c != OBJ && (!c.is_control() || c == '\n' || c == '\t') {
            out.push(c);
        }
        if out.len() >= MAX_BINDING_VALUE {
            break;
        }
    }
    out
}

fn split_tz_suffix(s: &str) -> Option<(&str, Option<&str>)> {
    if let Some(stem) = s.strip_suffix('Z') {
        return Some((stem, Some("Z")));
    }
    let bytes = s.as_bytes();
    if bytes.len() >= 6 && matches!(bytes[bytes.len() - 6], b'+' | b'-') && bytes[bytes.len() - 3] == b':' {
        let ob = &bytes[bytes.len() - 5..];
        if !ob[0].is_ascii_digit() || !ob[1].is_ascii_digit() || !ob[3].is_ascii_digit() || !ob[4].is_ascii_digit() {
            return None;
        }
        let off = &s[bytes.len() - 5..];
        let hh = off[..2].parse::<u8>().ok()?;
        let mm = off[3..].parse::<u8>().ok()?;
        if hh <= 14 && mm <= 59 && (hh < 14 || mm == 0) {
            return Some((&s[..bytes.len() - 6], Some(&s[bytes.len() - 6..])));
        }
        return None;
    }
    Some((s, None))
}

fn parse_ymd_strict(s: &str) -> Option<chrono::NaiveDate> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    if !b[..4].iter().chain(&b[5..7]).chain(&b[8..]).all(u8::is_ascii_digit) {
        return None;
    }
    let y = s[..4].parse::<i32>().ok()?;
    let m = s[5..7].parse::<u32>().ok()?;
    let d = s[8..].parse::<u32>().ok()?;
    chrono::NaiveDate::from_ymd_opt(y, m, d)
}

fn parse_xsd_date_val(raw: &str) -> Option<(String, chrono::NaiveDate)> {
    let trimmed = raw.trim();
    let (date_str, tz) = split_tz_suffix(trimmed)?;
    let d = parse_ymd_strict(date_str)?;
    let full = format!("{:04}-{:02}-{:02}T00:00:00{}", d.year(), d.month(), d.day(), tz.unwrap_or("Z"));
    Some((full, d))
}

fn parse_xsd_datetime_val(raw: &str) -> Option<(String, chrono::NaiveDate)> {
    let trimmed = raw.trim();
    let (date_str, time_rest) = trimmed.split_once('T')?;
    let d = parse_ymd_strict(date_str)?;
    let (time_core, _) = split_tz_suffix(time_rest)?;
    let hms = match time_core.split_once('.') {
        Some((main, frac)) if !frac.is_empty() && frac.bytes().all(|c| c.is_ascii_digit()) => main,
        Some(_) => return None,
        None => time_core,
    };
    let b = hms.as_bytes();
    if b.len() != 8 || b[2] != b':' || b[5] != b':' || !b[..2].iter().chain(&b[3..5]).chain(&b[6..]).all(u8::is_ascii_digit) {
        return None;
    }
    let hh = hms[..2].parse::<u32>().ok()?;
    let mm = hms[3..5].parse::<u32>().ok()?;
    let ss = hms[6..8].parse::<u32>().ok()?;
    chrono::NaiveTime::from_hms_opt(hh, mm, ss)?;
    Some((trimmed.to_string(), d))
}

fn parse_stored_date(store_as: &str, raw: &str) -> Option<(String, chrono::NaiveDate)> {
    match store_as {
        "date" => parse_xsd_date_val(raw),
        "dateTime" => parse_xsd_datetime_val(raw),
        _ => None,
    }
}

struct DateNames {
    months: [&'static str; 12],
    months_short: [&'static str; 12],
    days: [&'static str; 7],
    days_short: [&'static str; 7],
}

fn date_names_for_lang(lang: &str) -> Option<&'static DateNames> {
    static EN: DateNames = DateNames {
        months: ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"],
        months_short: ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
        days: ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"],
        days_short: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
    };
    static FR: DateNames = DateNames {
        months: ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"],
        months_short: ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."],
        days: ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"],
        days_short: ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."],
    };
    static DE: DateNames = DateNames {
        months: ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"],
        months_short: ["Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sep.", "Okt.", "Nov.", "Dez."],
        days: ["Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag", "Sonntag"],
        days_short: ["Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa.", "So."],
    };
    static ES: DateNames = DateNames {
        months: ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"],
        months_short: ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic"],
        days: ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"],
        days_short: ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"],
    };
    static PT: DateNames = DateNames {
        months: ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"],
        months_short: ["jan.", "fev.", "mar.", "abr.", "mai.", "jun.", "jul.", "ago.", "set.", "out.", "nov.", "dez."],
        days: ["segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado", "domingo"],
        days_short: ["seg.", "ter.", "qua.", "qui.", "sex.", "sáb.", "dom."],
    };
    static IT: DateNames = DateNames {
        months: ["gennaio", "febbraio", "marzo", "aprile", "maggio", "giugno", "luglio", "agosto", "settembre", "ottobre", "novembre", "dicembre"],
        months_short: ["gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic"],
        days: ["lunedì", "martedì", "mercoledì", "giovedì", "venerdì", "sabato", "domenica"],
        days_short: ["lun", "mar", "mer", "gio", "ven", "sab", "dom"],
    };
    match lang.to_ascii_lowercase().as_str() {
        "" | "en" => Some(&EN),
        "fr" => Some(&FR),
        "de" => Some(&DE),
        "es" => Some(&ES),
        "pt" => Some(&PT),
        "it" => Some(&IT),
        _ => None,
    }
}

fn format_date_display(fmt: &str, lid: &str, calendar: &str, d: chrono::NaiveDate) -> Option<String> {
    if !calendar.is_empty() && !calendar.eq_ignore_ascii_case("gregorian") && !calendar.eq_ignore_ascii_case("gregorianUs") {
        return None;
    }
    if fmt.is_empty() {
        return (lid.is_empty() || lid.eq_ignore_ascii_case("en-US")).then(|| format!("{}/{}/{}", d.month(), d.day(), d.year()));
    }
    let lang = if lid.is_empty() { "en" } else { lid.split(['-', '_']).next().unwrap_or("") };

    let mut out = String::new();
    let bytes = fmt.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' || b == b'"' {
            let q = b;
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != q {
                i += 1;
            }
            if i >= bytes.len() {
                return None;
            }
            out.push_str(fmt.get(start..i)?);
            i += 1;
            continue;
        }
        if matches!(b, b'y' | b'M' | b'd') {
            let start = i;
            while i < bytes.len() && bytes[i] == b {
                i += 1;
            }
            let len = i - start;
            match b {
                b'y' => {
                    if len <= 2 {
                        out.push_str(&format!("{:02}", d.year().rem_euclid(100)));
                    } else {
                        out.push_str(&format!("{:04}", d.year()));
                    }
                }
                b'M' => match len {
                    1 => out.push_str(&d.month().to_string()),
                    2 => out.push_str(&format!("{:02}", d.month())),
                    3 => out.push_str(date_names_for_lang(lang)?.months_short.get(d.month0() as usize).copied()?),
                    _ => out.push_str(date_names_for_lang(lang)?.months.get(d.month0() as usize).copied()?),
                },
                b'd' => match len {
                    1 => out.push_str(&d.day().to_string()),
                    2 => out.push_str(&format!("{:02}", d.day())),
                    3 => out.push_str(date_names_for_lang(lang)?.days_short.get(d.weekday().num_days_from_monday() as usize).copied()?),
                    _ => out.push_str(date_names_for_lang(lang)?.days.get(d.weekday().num_days_from_monday() as usize).copied()?),
                },
                _ => {}
            }
        } else {
            let ch = fmt.get(i..)?.chars().next()?;
            if ch.is_ascii_alphabetic() {
                return None;
            }
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    Some(out)
}

fn range_has_non_text_objects(doc: &Document, r: &ControlRange) -> bool {
    let a = r.content_start();
    for path in doc.paths_between(&a, &r.end) {
        let Some(p) = doc.para(a.story, &path) else { return true };
        let from = if path == a.path { a.off } else { 0 };
        let to = if path == r.end.path { r.end.off } else { p.len() };
        if p.text.get(from..to.max(from)).unwrap_or("").contains(OBJ) {
            return true;
        }
    }
    false
}

fn range_has_revisions(doc: &Document, r: &ControlRange) -> bool {
    let a = r.content_start();
    for path in doc.paths_between(&a, &r.end) {
        let Some(p) = doc.para(a.story, &path) else { continue };
        let from = if path == a.path { a.off } else { 0 };
        let to = if path == r.end.path { r.end.off } else { p.len() }.max(from);
        for (span, props) in p.run_ranges() {
            if span.end > from && span.start < to && (props.ins.is_some() || props.del.is_some()) {
                return true;
            }
        }
    }
    false
}

/// Plain text of `r` skipping deleted runs (`CharProps::del`), preserving pending insertions.
fn visible_control_text(doc: &Document, r: &ControlRange) -> String {
    let a = r.content_start();
    let mut out = String::new();
    for path in doc.paths_between(&a, &r.end) {
        let Some(p) = doc.para(a.story, &path) else { continue };
        let from = if path == a.path { a.off } else { 0 };
        let to = if path == r.end.path { r.end.off } else { p.len() }.max(from);
        if !out.is_empty() {
            out.push('\n');
        }
        let mut obj_idx = p.text.get(..from).map(|t| t.chars().filter(|c| *c == OBJ).count()).unwrap_or(0);
        for (span, props) in p.run_ranges() {
            if span.end <= from || span.start >= to {
                continue;
            }
            let s = span.start.max(from);
            let e = span.end.min(to);
            let slice = p.text.get(s..e).unwrap_or("");
            if props.del.is_some() {
                obj_idx += slice.chars().filter(|c| *c == OBJ).count();
                continue;
            }
            for c in slice.chars() {
                if c == OBJ {
                    if let Some(o) = p.objects.get(obj_idx) {
                        out.push_str(o.plain_text());
                    }
                    obj_idx += 1;
                } else {
                    out.push(c);
                }
            }
        }
    }
    out
}

/// Delete the content of a control. Content inside one paragraph and free of objects (so free of
/// control markers) is deleted in place; `Document::delete_range` rescans every control of the
/// story to find the markers to keep, which makes refreshing a large form quadratic.
fn delete_control_content(doc: &mut Document, start: &craft_wordmodel::Pos, end: &craft_wordmodel::Pos) -> bool {
    if start.story == end.story && start.path == end.path && end.off >= start.off {
        let plain = doc.para(start.story, &start.path).is_some_and(|p| p.text.get(start.off..end.off).is_some_and(|t| !t.contains(OBJ)));
        if plain {
            return doc.para_mut(start.story, &start.path).is_ok_and(|p| p.delete(start.off, end.off).is_ok());
        }
    }
    doc.delete_range(start, end).is_ok()
}

fn replace_range_text(doc: &mut Document, r: &ControlRange, text: &str, props: &CharProps) -> bool {
    let start = r.content_start();
    let end = r.end.clone();
    if !delete_control_content(doc, &start, &end) {
        return false;
    }
    if text.is_empty() {
        return true;
    }
    if r.control.block && text.contains('\n') {
        let mut cur = start;
        for (idx, line) in text.split('\n').enumerate() {
            if idx > 0 {
                let Ok(next) = doc.split_paragraph(&cur) else { return false };
                cur = next;
            }
            if !line.is_empty() {
                let Ok(after) = doc.insert_text(&cur, line, props) else { return false };
                cur = after;
            }
        }
        true
    } else {
        doc.insert_text(&start, text, props).is_ok()
    }
}

fn content_props_for_replace(doc: &Document, r: &ControlRange) -> CharProps {
    if let Some(rp) = &r.control.run_props {
        return rp.clone();
    }
    let a = r.content_start();
    if !r.control.showing_placeholder
        && let Some(p) = doc.para(a.story, &a.path)
        && a.off < p.len()
    {
        return p.props_of_char(a.off).clone();
    }
    CharProps::default()
}

fn parse_checkbox_bool(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// Charge `len` inserted bytes to the package-wide budget. When they don't fit, the budget is
/// emptied (the caller stops refreshing) and `false` is returned.
fn charge_inserted(budget: &mut usize, len: usize) -> bool {
    if len > *budget {
        *budget = 0;
        return false;
    }
    *budget -= len;
    true
}

fn apply_date_on_read(doc: &mut Document, r: &ControlRange, raw_val: &str, text_budget: &mut usize) {
    let ControlKind::Date { full_date, format, lid, calendar, store_as } = &r.control.kind else { return };
    let val = normalize_bound_text(raw_val);
    if store_as.is_empty() || store_as == "text" {
        if raw_val.is_empty() && r.control.showing_placeholder {
            return;
        }
        if !r.control.showing_placeholder && doc.control_text(r) == val {
            return;
        }
        if !range_has_non_text_objects(doc, r) && charge_inserted(text_budget, val.len()) {
            let props = content_props_for_replace(doc, r);
            if replace_range_text(doc, r, &val, &props)
                && let Some(ctl) = doc.control_mut(&r.start)
            {
                ctl.showing_placeholder = val.is_empty();
            }
        }
        return;
    }
    if !matches!(store_as.as_str(), "date" | "dateTime") {
        return;
    }
    if val.is_empty() {
        if !r.control.showing_placeholder && !range_has_non_text_objects(doc, r) {
            let props = content_props_for_replace(doc, r);
            if replace_range_text(doc, r, "", &props)
                && let Some(ctl) = doc.control_mut(&r.start)
            {
                if let ControlKind::Date { full_date, .. } = &mut ctl.kind {
                    full_date.clear();
                }
                ctl.showing_placeholder = true;
            }
        } else if r.control.showing_placeholder
            && !full_date.is_empty()
            && let Some(ctl) = doc.control_mut(&r.start)
            && let ControlKind::Date { full_date, .. } = &mut ctl.kind
        {
            full_date.clear();
        }
        return;
    }
    let Some((normalized_full, d)) = parse_stored_date(store_as, &val) else { return };
    let resolved_display = format_date_display(format, lid, calendar, d);
    let cached_text = doc.control_text(r);
    let need_text = match &resolved_display {
        Some(exp) => r.control.showing_placeholder || cached_text != *exp,
        None => r.control.showing_placeholder || cached_text.is_empty(),
    };
    // `w:fullDate` follows the text: neither changes if the text can't be replaced, including
    // when the stored date can't be displayed and the cached text would be left behind.
    if resolved_display.is_none() && !need_text && normalized_full != *full_date {
        return;
    }
    if need_text {
        if range_has_non_text_objects(doc, r) {
            return;
        }
        let fallback_iso;
        let next_text = match resolved_display.as_deref() {
            Some(exp) => exp,
            None => {
                fallback_iso = format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day());
                &fallback_iso
            }
        };
        if !charge_inserted(text_budget, next_text.len()) {
            return;
        }
        let props = content_props_for_replace(doc, r);
        if !replace_range_text(doc, r, next_text, &props) {
            return;
        }
    }
    if (normalized_full != *full_date || r.control.showing_placeholder)
        && let Some(ctl) = doc.control_mut(&r.start)
    {
        if let ControlKind::Date { full_date, .. } = &mut ctl.kind {
            *full_date = normalized_full;
        }
        ctl.showing_placeholder = false;
    }
}

/// Sync content controls that carry `w:dataBinding` from the document's kept `customXml` stores
/// after reading a DOCX or Flat OPC file.
pub(crate) fn apply_on_read(doc: &mut Document) {
    let stores = discover_stores(doc);
    if stores.is_empty() {
        return;
    }
    let all_stories: Vec<StoryRef> = std::iter::once(StoryRef::Body).chain(doc.parts.keys().map(|id| StoryRef::Part(*id))).collect();
    let mut story_ranges: Vec<Vec<ControlRange>> = Vec::with_capacity(all_stories.len());
    let mut by_part: BTreeMap<String, Vec<DataBinding>> = BTreeMap::new();
    let mut seen: HashMap<(String, String, String), ()> = HashMap::new();

    for &story in &all_stories {
        let ranges = doc.control_ranges(story);
        for r in &ranges {
            let Some(db) = r.control.data_binding.as_ref() else { continue };
            let Some(part) = stores.get(&normalize_store_id(&db.store_item_id)) else { continue };
            let key = (part.clone(), db.xpath.clone(), db.prefix_mappings.clone());
            if seen.insert(key, ()).is_none() {
                by_part.entry(part.clone()).or_default().push(db.clone());
            }
        }
        story_ranges.push(ranges);
    }

    let mut budget = MAX_PACKAGE_WORK;
    let mut cache: HashMap<(String, String, String), Option<String>> = HashMap::new();
    for (part, list) in by_part {
        if budget == 0 {
            break;
        }
        let Some(bytes) = doc.passthrough.get(&part) else { continue };
        let refs: Vec<&DataBinding> = list.iter().collect();
        let vals = eval_bindings_for_store(bytes, &refs, &mut budget);
        for (db, val) in list.into_iter().zip(vals) {
            cache.insert((part.clone(), db.xpath, db.prefix_mappings), val);
        }
    }

    let mut text_budget = MAX_INSERTED_TEXT;
    'refresh: for ranges in story_ranges {
        for r in ranges.into_iter().rev() {
            // Out of budget: the remaining controls keep their cached content.
            if text_budget == 0 {
                break 'refresh;
            }
            let Some(db) = r.control.data_binding.clone() else { continue };
            let Some(part) = stores.get(&normalize_store_id(&db.store_item_id)) else { continue };
            let key = (part.clone(), db.xpath.clone(), db.prefix_mappings.clone());
            let Some(Some(raw_val)) = cache.get(&key).cloned() else { continue };
            if range_has_revisions(doc, &r) {
                continue;
            }

            match &r.control.kind {
                ControlKind::Text { .. } => {
                    if range_has_non_text_objects(doc, &r) {
                        continue;
                    }
                    let val = normalize_bound_text(&raw_val);
                    if val.is_empty() && r.control.showing_placeholder {
                        continue;
                    }
                    if !r.control.showing_placeholder && doc.control_text(&r) == val {
                        continue;
                    }
                    if !charge_inserted(&mut text_budget, val.len()) {
                        continue;
                    }
                    let props = content_props_for_replace(doc, &r);
                    if replace_range_text(doc, &r, &val, &props)
                        && let Some(ctl) = doc.control_mut(&r.start)
                    {
                        ctl.showing_placeholder = val.is_empty();
                    }
                }
                ControlKind::CheckBox { checked, checked_char, checked_font, unchecked_char, unchecked_font } => {
                    let Some(now) = parse_checkbox_bool(&raw_val) else { continue };
                    let (ch, font) = if now { (*checked_char, checked_font) } else { (*unchecked_char, unchecked_font) };
                    let s = ch.to_string();
                    if now == *checked && !r.control.showing_placeholder && doc.control_text(&r) == s {
                        continue;
                    }
                    let mut props = content_props_for_replace(doc, &r);
                    if !font.is_empty() {
                        props.font = Some(font.clone());
                    }
                    if !range_has_non_text_objects(doc, &r)
                        && replace_range_text(doc, &r, &s, &props)
                        && let Some(ctl) = doc.control_mut(&r.start)
                    {
                        if let ControlKind::CheckBox { checked, .. } = &mut ctl.kind {
                            *checked = now;
                        }
                        ctl.showing_placeholder = false;
                    }
                }
                ControlKind::ComboBox { items, last_value } | ControlKind::DropDown { items, last_value } => {
                    if raw_val.is_empty() && r.control.showing_placeholder {
                        continue;
                    }
                    let val = normalize_bound_text(&raw_val);
                    let matched = items.iter().find(|i| i.value() == val).or_else(|| items.iter().find(|i| i.display == val));
                    let shown = matched.map(|i| i.display.clone()).unwrap_or_else(|| val.clone());
                    let text_differs = r.control.showing_placeholder || doc.control_text(&r) != shown;
                    // The stored value follows the text: neither changes if the text can't be replaced.
                    if text_differs {
                        if range_has_non_text_objects(doc, &r) || !charge_inserted(&mut text_budget, shown.len()) {
                            continue;
                        }
                        let props = content_props_for_replace(doc, &r);
                        if !replace_range_text(doc, &r, &shown, &props) {
                            continue;
                        }
                    }
                    if (text_differs || last_value != &val)
                        && let Some(ctl) = doc.control_mut(&r.start)
                    {
                        if let ControlKind::ComboBox { last_value, .. } | ControlKind::DropDown { last_value, .. } = &mut ctl.kind {
                            *last_value = val.clone();
                        }
                        ctl.showing_placeholder = val.is_empty();
                    }
                }
                ControlKind::Date { .. } => apply_date_on_read(doc, &r, &raw_val, &mut text_budget),
                ControlKind::RichText
                | ControlKind::Picture
                | ControlKind::Gallery { .. }
                | ControlKind::RepeatingSection { .. }
                | ControlKind::RepeatingSectionItem => {}
            }
        }
    }

    record_opened_values(doc, &all_stories, &stores);
}

/// Remember the value and binding each bound control has now (after the refresh), so a save writes
/// back only controls whose value or binding changed since open and never overwrites a newer store
/// value with a stale cached one.
fn record_opened_values(doc: &mut Document, all_stories: &[StoryRef], stores: &HashMap<String, String>) {
    for &story in all_stories {
        for r in doc.control_ranges(story) {
            let Some(db) = r.control.data_binding.as_ref() else { continue };
            if !stores.contains_key(&normalize_store_id(&db.store_item_id)) {
                continue;
            }
            let digest = control_digest(doc, &r);
            if let Some(ctl) = doc.control_mut(&r.start) {
                ctl.opened.0 = Some(digest);
            }
        }
    }
}

/// A digest of the control's binding and of what [`control_bound_value`] would write there for
/// this kind of control. It is saved with the model, so it must stay the same across builds.
fn control_digest(doc: &Document, r: &ControlRange) -> u64 {
    let placeholder: &[u8] = &[u8::from(r.control.showing_placeholder)];
    let text;
    let value: [&[u8]; 4] = match &r.control.kind {
        ControlKind::CheckBox { checked, .. } => [b"check", if *checked { b"1" } else { b"0" }, b"", b""],
        // Entries may share a label, so the text alone doesn't say which one is chosen.
        ControlKind::ComboBox { last_value, .. } | ControlKind::DropDown { last_value, .. } => {
            text = visible_control_text(doc, r);
            [b"list", placeholder, last_value.as_bytes(), text.as_bytes()]
        }
        ControlKind::Date { full_date, store_as, .. } if matches!(store_as.as_str(), "date" | "dateTime") && !full_date.is_empty() => {
            [b"date", placeholder, full_date.as_bytes(), b""]
        }
        _ => {
            text = visible_control_text(doc, r);
            [b"text", placeholder, text.as_bytes(), b""]
        }
    };
    // A rebound control must be written to its new node even though its value is the same.
    let binding = r.control.data_binding.as_ref();
    let binding = binding.map_or([""; 3], |db| [&db.store_item_id, &db.xpath, &db.prefix_mappings]).map(str::as_bytes);
    let mut h = Fnv::new();
    for field in binding.into_iter().chain(value) {
        // The length keeps neighbouring fields apart.
        h.update(&(field.len() as u64).to_le_bytes());
        h.update(field);
    }
    // 53 bits: tools that read JSON numbers as f64 would round anything larger.
    h.0 & ((1 << 53) - 1)
}

/// Whether the control's value and binding have not changed since the file was opened.
fn unchanged_since_open(doc: &Document, r: &ControlRange) -> bool {
    r.control.opened.0 == Some(control_digest(doc, r))
}

/// Whether the content holds an object that is not text and is not a zero-text range marker
/// (comment, bookmark). Markers add no text, so an edit around them can still be written back.
fn range_has_content_objects(doc: &Document, r: &ControlRange) -> bool {
    let a = r.content_start();
    for path in doc.paths_between(&a, &r.end) {
        let Some(p) = doc.para(a.story, &path) else { return true };
        let from = if path == a.path { a.off } else { 0 };
        let to = if path == r.end.path { r.end.off } else { p.len() };
        let mut idx = p.text.get(..from).map_or(0, |t| t.chars().filter(|c| *c == OBJ).count());
        for c in p.text.get(from..to.max(from)).unwrap_or("").chars() {
            if c != OBJ {
                continue;
            }
            let marker = matches!(
                p.objects.get(idx),
                Some(
                    InlineObject::BookmarkStart { .. }
                        | InlineObject::BookmarkEnd { .. }
                        | InlineObject::CommentStart { .. }
                        | InlineObject::CommentEnd { .. }
                )
            );
            if !marker {
                return true;
            }
            idx += 1;
        }
    }
    false
}

/// [`range_has_content_objects`], logging when it stops an edit from being written to the store.
fn blocks_writeback(doc: &Document, r: &ControlRange) -> bool {
    let blocked = range_has_content_objects(doc, r);
    if blocked && let Some(db) = r.control.data_binding.as_ref() {
        log::warn!("customXml: control bound to {:?} holds non-text objects; its edit is not written to the store", db.xpath);
    }
    blocked
}

fn control_bound_value(doc: &Document, r: &ControlRange, current_xml: &str) -> Option<String> {
    let projected = normalize_bound_text(current_xml);
    match &r.control.kind {
        ControlKind::Text { .. } => {
            if blocks_writeback(doc, r) {
                return None;
            }
            let desired = if r.control.showing_placeholder { String::new() } else { visible_control_text(doc, r) };
            (desired != projected).then_some(desired)
        }
        ControlKind::CheckBox { checked, .. } => {
            let orig_checked = parse_checkbox_bool(current_xml)?;
            if orig_checked == *checked {
                return None;
            }
            let trimmed = current_xml.trim();
            if trimmed == "0" || trimmed == "1" {
                Some(if *checked { "1" } else { "0" }.to_string())
            } else {
                Some(if *checked { "true" } else { "false" }.to_string())
            }
        }
        ControlKind::ComboBox { items, last_value } | ControlKind::DropDown { items, last_value } => {
            if blocks_writeback(doc, r) {
                return None;
            }
            if r.control.showing_placeholder {
                return (!projected.is_empty()).then(String::new);
            }
            let shown = visible_control_text(doc, r);
            let orig_matched = if projected.is_empty() {
                None
            } else {
                items.iter().find(|i| i.value() == projected).or_else(|| items.iter().find(|i| i.display == projected))
            };
            let orig_shown = orig_matched.map_or(projected.as_str(), |i| i.display.as_str());
            if shown == orig_shown {
                if !last_value.is_empty() && *last_value != projected && items.iter().any(|i| i.value() == *last_value && i.display == shown) {
                    return Some(last_value.clone());
                }
                return None;
            }
            let desired = if !last_value.is_empty() && items.iter().any(|i| i.value() == *last_value && i.display == shown) {
                last_value.clone()
            } else {
                items.iter().find(|i| i.display == shown).map(|i| i.value().to_string()).unwrap_or(shown)
            };
            (desired != projected).then_some(desired)
        }
        ControlKind::Date { full_date, store_as, .. } => {
            if store_as.is_empty() || store_as == "text" {
                if blocks_writeback(doc, r) {
                    return None;
                }
                let desired = if r.control.showing_placeholder { String::new() } else { visible_control_text(doc, r) };
                (desired != projected).then_some(desired)
            } else if matches!(store_as.as_str(), "date" | "dateTime") {
                let format_full = |fd: &str| if store_as == "date" { fd.split('T').next().unwrap_or(fd).to_string() } else { fd.to_string() };
                if !projected.is_empty() {
                    let (orig_full, _) = parse_stored_date(store_as, &projected)?;
                    if r.control.showing_placeholder {
                        return Some(String::new());
                    }
                    if !full_date.is_empty() {
                        (*full_date != orig_full).then(|| format_full(full_date))
                    } else if !blocks_writeback(doc, r) {
                        let desired = visible_control_text(doc, r);
                        let _ = parse_stored_date(store_as, &desired)?;
                        let lexical = desired.trim().to_string();
                        (lexical != projected.trim()).then_some(lexical)
                    } else {
                        None
                    }
                } else if r.control.showing_placeholder {
                    None
                } else if !full_date.is_empty() {
                    Some(format_full(full_date))
                } else if !blocks_writeback(doc, r) {
                    let desired = visible_control_text(doc, r);
                    parse_stored_date(store_as, &desired).map(|_| desired.trim().to_string())
                } else {
                    None
                }
            } else {
                None
            }
        }
        ControlKind::RichText
        | ControlKind::Picture
        | ControlKind::Gallery { .. }
        | ControlKind::RepeatingSection { .. }
        | ControlKind::RepeatingSectionItem => None,
    }
}

/// Write back any edited `w:dataBinding` controls into the document's kept `customXml` parts
/// before [`EmbedWriter`] emits them. Untouched stores stay byte-for-byte unchanged.
pub(crate) fn sync_on_write(doc: &Document, stories: &[StoryRef], embeds: &mut EmbedWriter<'_>) {
    let stores = discover_stores(doc);
    if stores.is_empty() {
        return;
    }
    let mut all_controls: Vec<ControlRange> = Vec::new();
    let mut by_part: BTreeMap<String, Vec<DataBinding>> = BTreeMap::new();
    let mut seen: HashMap<(String, String, String), ()> = HashMap::new();

    for &story in stories {
        for r in doc.control_ranges(story) {
            if let Some(db) = r.control.data_binding.as_ref()
                && let Some(part) = stores.get(&normalize_store_id(&db.store_item_id))
            {
                let key = (part.clone(), db.xpath.clone(), db.prefix_mappings.clone());
                if seen.insert(key, ()).is_none() {
                    by_part.entry(part.clone()).or_default().push(db.clone());
                }
                all_controls.push(r);
            }
        }
    }

    let mut budget = MAX_PACKAGE_WORK;
    let mut originals: HashMap<(String, String, String), String> = HashMap::new();
    for (part, list) in by_part {
        if budget == 0 {
            break;
        }
        let Some(bytes) = embeds.kept_bytes(&part) else { continue };
        let refs: Vec<&DataBinding> = list.iter().collect();
        let vals = eval_bindings_for_store(bytes, &refs, &mut budget);
        for (db, val) in list.into_iter().zip(vals) {
            if let Some(v) = val {
                originals.insert((part.clone(), db.xpath, db.prefix_mappings), v);
            }
        }
    }

    // Snapshot original XML values per part before patching so that an unedited control sharing
    // the same node does not overwrite a sibling control's edit.
    let mut updates: BTreeMap<String, Vec<(DataBinding, String)>> = BTreeMap::new();
    for r in &all_controls {
        let Some(db) = r.control.data_binding.as_ref() else { continue };
        let Some(part) = stores.get(&normalize_store_id(&db.store_item_id)) else { continue };
        let key = (part.clone(), db.xpath.clone(), db.prefix_mappings.clone());
        let Some(orig) = originals.get(&key) else { continue };
        if unchanged_since_open(doc, r) {
            continue;
        }
        if let Some(desired) = control_bound_value(doc, r, orig) {
            updates.entry(part.clone()).or_default().push((db.clone(), desired));
        }
    }

    for (part, list) in updates {
        if budget == 0 {
            break;
        }
        let Some(orig_bytes) = embeds.kept_bytes(&part) else { continue };
        if let Some(next) = patch_part_bytes(orig_bytes, &list, &mut budget)
            && next != orig_bytes
        {
            embeds.override_part(part, next);
        }
    }
}
