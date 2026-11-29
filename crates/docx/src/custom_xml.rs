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

use std::collections::{BTreeMap, HashMap};

use craft_wordmodel::control::{ControlKind, ControlRange, DataBinding};
use craft_wordmodel::para::OBJ;
use craft_wordmodel::props::CharProps;
use craft_wordmodel::{Document, StoryRef};
use quick_xml::events::Event;
use quick_xml::name::ResolveResult;
use quick_xml::reader::NsReader;

use crate::package::{CUSTOM_XML_ROOTS, EMBEDDED_PARTS, EmbeddedManifest, MAX_EMBEDDED_RELS, rel_is, rt};
use crate::write::embed::EmbedWriter;
use crate::xml::{self, El, esc};

const MAX_STORES: usize = 256;
const MAX_PREFIX_MAPPINGS: usize = 256;
const MAX_XPATH_STEPS: usize = 64;
const MAX_XML_ELEMENTS: usize = 1_000_000;
const MAX_BINDING_VALUE: usize = 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum XmlEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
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

fn parse_prefix_mappings(raw: &str) -> PrefixMap {
    let mut map = PrefixMap::default();
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && map.prefixes.len() < MAX_PREFIX_MAPPINGS {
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
        // Advance past unrecognized token safely at a char boundary.
        let ch_len = rest.chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }
    map
}

#[derive(Clone, Debug)]
struct ElementStep {
    prefix: Option<String>,
    local: Option<String>,
    exact_ns: Option<String>,
    index: Option<usize>,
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
    let mut step = ElementStep { prefix, local, exact_ns: None, index: None };
    let mut r = rest.trim();
    while !r.is_empty() {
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
            if step.index.is_some() {
                return None;
            }
            step.index = Some(n);
            continue;
        }
        if let Some((lhs, rhs)) = pred.split_once('=') {
            let lhs = lhs.trim();
            let rhs = rhs.trim();
            if lhs == "position()"
                && let Ok(n) = rhs.parse::<usize>()
                && (1..=100_000).contains(&n)
            {
                if step.index.is_some() {
                    return None;
                }
                step.index = Some(n);
                continue;
            }
            if lhs == "local-name()"
                && let Some(val) = unquote_literal(rhs)
                && !val.is_empty()
            {
                step.local = Some(val.to_string());
                continue;
            }
            if lhs == "namespace-uri()"
                && let Some(val) = unquote_literal(rhs)
            {
                step.exact_ns = Some(val.to_string());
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

fn elem_matches(step: &ElementStep, local: &[u8], actual_ns: Option<&[u8]>, prefixes: &PrefixMap, doc_ns: &[Vec<(String, String)>]) -> bool {
    if let Some(expected_local) = &step.local
        && local != expected_local.as_bytes()
    {
        return false;
    }
    if let Some(exact) = &step.exact_ns {
        return actual_ns.unwrap_or(&[]) == exact.as_bytes();
    }
    match &step.prefix {
        Some(p) => {
            if let Some(uri) = prefixes.prefixes.get(p) {
                return actual_ns == Some(uri.as_bytes());
            }
            if let Some(uri) = doc_ns.iter().rev().flat_map(|s| s.iter()).find(|(k, _)| k == p).map(|(_, v)| v.as_bytes()) {
                return actual_ns == Some(uri);
            }
            false
        }
        None => {
            if step.local.is_none() {
                // `*` without prefix or namespace-uri() matches any namespace.
                return true;
            }
            match &prefixes.default_ns {
                Some(uri) => actual_ns == Some(uri.as_bytes()),
                None => actual_ns.is_none(),
            }
        }
    }
}

fn attr_matches(
    prefix: &Option<String>,
    local: &str,
    attr_local: &[u8],
    actual_ns: Option<&[u8]>,
    prefixes: &PrefixMap,
    doc_ns: &[Vec<(String, String)>],
) -> bool {
    if attr_local != local.as_bytes() {
        return false;
    }
    match prefix {
        Some(p) => {
            if let Some(uri) = prefixes.prefixes.get(p) {
                return actual_ns == Some(uri.as_bytes());
            }
            if let Some(uri) = doc_ns.iter().rev().flat_map(|s| s.iter()).find(|(k, _)| k == p).map(|(_, v)| v.as_bytes()) {
                return actual_ns == Some(uri);
            }
            false
        }
        None => actual_ns.is_none(),
    }
}

fn ns_decls(e: &quick_xml::events::BytesStart<'_>) -> Vec<(String, String)> {
    let mut decls = Vec::new();
    for a in e.attributes().with_checks(false).flatten() {
        let key = a.key.as_ref();
        if let Some(rest) = key.strip_prefix(b"xmlns:")
            && let (Ok(p), Ok(u)) = (std::str::from_utf8(rest), a.normalized_value(quick_xml::XmlVersion::Implicit1_0))
        {
            decls.push((p.to_string(), u.into_owned()));
        }
    }
    decls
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
    },
    Attr {
        value: Option<String>,
        tag_start: usize,
        tag_end: usize,
        is_empty: bool,
        attr_key: String,
    },
}

struct Frame {
    matched_step: Option<usize>,
    next_match_count: usize,
}

fn append_general_ref(out: &mut String, g: &quick_xml::events::BytesRef<'_>) -> bool {
    if let Ok(Some(ch)) = g.resolve_char_ref() {
        out.push(ch);
        return true;
    }
    match &**g {
        b"lt" => out.push('<'),
        b"gt" => out.push('>'),
        b"amp" => out.push('&'),
        b"quot" => out.push('"'),
        b"apos" => out.push('\''),
        _ => return false,
    }
    true
}

fn locate_node(xml: &str, xpath: &XPath, prefixes: &PrefixMap) -> Option<LocatedNode> {
    let mut r = NsReader::from_str(xml);
    r.config_mut().check_end_names = true;
    let mut stack: Vec<Frame> = Vec::new();
    let mut doc_ns: Vec<Vec<(String, String)>> = Vec::new();
    let mut root_match_count = 0usize;
    let mut elements = 0usize;

    struct ActiveElem {
        depth: usize,
        tag_start: usize,
        tag_end: usize,
        content_start: usize,
        raw_name: String,
        text: String,
        has_child_elements: bool,
    }
    let mut active: Option<ActiveElem> = None;

    loop {
        let before = usize::try_from(r.buffer_position()).unwrap_or(usize::MAX);
        let (res, ev) = r.read_resolved_event().ok()?;
        let actual_ns: Option<Vec<u8>> = match res {
            ResolveResult::Bound(ns) => Some(ns.as_ref().to_vec()),
            ResolveResult::Unbound => None,
            ResolveResult::Unknown(_) => Some(Vec::new()),
        };
        let owned_ev = ev.into_owned();
        let after = usize::try_from(r.buffer_position()).unwrap_or(usize::MAX);
        match owned_ev {
            Event::Eof => return None,
            Event::Start(ref e) | Event::Empty(ref e) => {
                elements += 1;
                if elements > MAX_XML_ELEMENTS {
                    return None;
                }
                let is_empty = matches!(owned_ev, Event::Empty(_));
                let decls = ns_decls(e);
                if let Some(act) = active.as_mut() {
                    act.has_child_elements = true;
                    if !is_empty {
                        stack.push(Frame { matched_step: None, next_match_count: 0 });
                        doc_ns.push(decls);
                    }
                    continue;
                }
                doc_ns.push(decls);
                let step_to_check = if stack.is_empty() { Some(0) } else { stack.last().and_then(|f| f.matched_step).map(|s| s + 1) };
                let mut matched_step = None;
                if let Some(s_idx) = step_to_check
                    && let Some(step) = xpath.steps.get(s_idx)
                    && elem_matches(step, e.local_name().as_ref(), actual_ns.as_deref(), prefixes, &doc_ns)
                {
                    let count = if let Some(parent) = stack.last_mut() {
                        parent.next_match_count += 1;
                        parent.next_match_count
                    } else {
                        root_match_count += 1;
                        root_match_count
                    };
                    if step.index.is_none_or(|want| want == count) {
                        matched_step = Some(s_idx);
                    }
                }

                if matched_step == Some(xpath.steps.len() - 1) {
                    match &xpath.target {
                        TargetKind::Attr { prefix, local } => {
                            let mut found_val: Option<String> = None;
                            let mut found_key: Option<String> = None;
                            for a in e.attributes().with_checks(false) {
                                let a = a.ok()?;
                                let (ares, alocal) = r.resolver().resolve_attribute(a.key);
                                let attr_ns = match &ares {
                                    ResolveResult::Bound(ns) => Some(ns.as_ref()),
                                    ResolveResult::Unbound => None,
                                    ResolveResult::Unknown(_) => continue,
                                };
                                if attr_matches(prefix, local, alocal.as_ref(), attr_ns, prefixes, &doc_ns) {
                                    found_val = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|v| v.into_owned());
                                    found_key = std::str::from_utf8(a.key.as_ref()).ok().map(str::to_string);
                                    break;
                                }
                            }
                            let attr_key = match found_key {
                                Some(k) => k,
                                None => match prefix {
                                    Some(p) => format!("{p}:{local}"),
                                    None => local.clone(),
                                },
                            };
                            return Some(LocatedNode::Attr { value: found_val, tag_start: before, tag_end: after, is_empty, attr_key });
                        }
                        TargetKind::Element | TargetKind::Text => {
                            let raw_name = std::str::from_utf8(e.name().as_ref()).ok()?.to_string();
                            if is_empty {
                                return Some(LocatedNode::Element {
                                    value: String::new(),
                                    tag_start: before,
                                    tag_end: after,
                                    content_start: after,
                                    content_end: after,
                                    is_empty: true,
                                    raw_name,
                                    has_child_elements: false,
                                });
                            }
                            stack.push(Frame { matched_step, next_match_count: 0 });
                            active = Some(ActiveElem {
                                depth: stack.len(),
                                tag_start: before,
                                tag_end: after,
                                content_start: after,
                                raw_name,
                                text: String::new(),
                                has_child_elements: false,
                            });
                            continue;
                        }
                    }
                }
                if is_empty {
                    doc_ns.pop();
                } else {
                    stack.push(Frame { matched_step, next_match_count: 0 });
                }
            }
            Event::End(_) => {
                if let Some(act) = active.take() {
                    if stack.len() == act.depth {
                        return Some(LocatedNode::Element {
                            value: act.text,
                            tag_start: act.tag_start,
                            tag_end: act.tag_end,
                            content_start: act.content_start,
                            content_end: before,
                            is_empty: false,
                            raw_name: act.raw_name,
                            has_child_elements: act.has_child_elements,
                        });
                    }
                    active = Some(act);
                }
                stack.pop();
                doc_ns.pop();
            }
            Event::Text(ref t) => {
                if let Some(act) = active.as_mut()
                    && stack.len() == act.depth
                    && act.text.len() < MAX_BINDING_VALUE
                    && let Ok(s) = t.decode()
                {
                    act.text.push_str(&s);
                }
            }
            Event::CData(ref t) => {
                if let Some(act) = active.as_mut()
                    && stack.len() == act.depth
                    && act.text.len() < MAX_BINDING_VALUE
                    && let Ok(s) = std::str::from_utf8(t.as_ref())
                {
                    act.text.push_str(s);
                }
            }
            Event::GeneralRef(ref g) => {
                if let Some(act) = active.as_mut()
                    && stack.len() == act.depth
                    && act.text.len() < MAX_BINDING_VALUE
                {
                    let _ = append_general_ref(&mut act.text, g);
                }
            }
            _ => {}
        }
    }
}

fn patch_attr_tag(tag_src: &str, attr_key: &str, new_val: &str, is_empty: bool) -> Option<String> {
    let mut r = NsReader::from_str(tag_src);
    let (_, ev) = r.read_resolved_event().ok()?;
    let (Event::Start(e) | Event::Empty(e)) = ev else { return None };
    let mut out = String::with_capacity(tag_src.len() + new_val.len() + 16);
    out.push('<');
    out.push_str(std::str::from_utf8(e.name().as_ref()).ok()?);
    let mut replaced = false;
    for a in e.attributes().with_checks(false) {
        let a = a.ok()?;
        let key = std::str::from_utf8(a.key.as_ref()).ok()?;
        out.push(' ');
        out.push_str(key);
        out.push_str("=\"");
        if key == attr_key {
            out.push_str(&esc(new_val));
            replaced = true;
        } else {
            let unescaped = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok()?;
            out.push_str(&esc(&unescaped));
        }
        out.push('"');
    }
    if !replaced {
        out.push(' ');
        out.push_str(attr_key);
        out.push_str("=\"");
        out.push_str(&esc(new_val));
        out.push('"');
    }
    if is_empty {
        out.push_str("/>");
    } else {
        out.push('>');
    }
    Some(out)
}

fn patch_node(xml: &str, node: LocatedNode, new_val: &str) -> Option<String> {
    match node {
        LocatedNode::Element { value, tag_start, tag_end, content_start, content_end, is_empty, raw_name, has_child_elements } => {
            if has_child_elements || value == new_val {
                return None;
            }
            if is_empty {
                if new_val.is_empty() {
                    return None;
                }
                let tag = xml.get(tag_start..tag_end)?;
                let open_prefix = tag.strip_suffix("/>")?.trim_end();
                let mut out = String::with_capacity(xml.len() + new_val.len() + raw_name.len() + 4);
                out.push_str(xml.get(..tag_start)?);
                out.push_str(open_prefix);
                out.push('>');
                out.push_str(&esc(new_val));
                out.push_str("</");
                out.push_str(&raw_name);
                out.push('>');
                out.push_str(xml.get(tag_end..)?);
                Some(out)
            } else {
                let mut out = String::with_capacity(xml.len() + new_val.len());
                out.push_str(xml.get(..content_start)?);
                out.push_str(&esc(new_val));
                out.push_str(xml.get(content_end..)?);
                Some(out)
            }
        }
        LocatedNode::Attr { value, tag_start, tag_end, is_empty, attr_key } => {
            if value.as_deref() == Some(new_val) {
                return None;
            }
            let tag_src = xml.get(tag_start..tag_end)?;
            let patched = patch_attr_tag(tag_src, &attr_key, new_val, is_empty)?;
            let mut out = String::with_capacity(xml.len() + patched.len());
            out.push_str(xml.get(..tag_start)?);
            out.push_str(&patched);
            out.push_str(xml.get(tag_end..)?);
            Some(out)
        }
    }
}

fn eval_binding(bytes: &[u8], db: &DataBinding) -> Option<(String, bool)> {
    let (xml, _) = decode_xml(bytes)?;
    let xpath = parse_xpath(&db.xpath)?;
    let prefixes = parse_prefix_mappings(&db.prefix_mappings);
    match locate_node(&xml, &xpath, &prefixes)? {
        LocatedNode::Element { value, has_child_elements: false, .. } => Some((value, true)),
        LocatedNode::Attr { value: Some(v), .. } => Some((v, true)),
        _ => None,
    }
}

fn update_binding_bytes(bytes: &[u8], db: &DataBinding, new_val: &str) -> Option<Vec<u8>> {
    let (xml, enc) = decode_xml(bytes)?;
    let xpath = parse_xpath(&db.xpath)?;
    let prefixes = parse_prefix_mappings(&db.prefix_mappings);
    let node = locate_node(&xml, &xpath, &prefixes)?;
    let updated = patch_node(&xml, node, new_val)?;
    Some(encode_xml(&updated, enc))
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

fn replace_range_text(doc: &mut Document, r: &ControlRange, text: &str, props: &CharProps) -> bool {
    let start = r.content_start();
    let end = r.end.clone();
    if doc.delete_range(&start, &end).is_err() {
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

fn stories(doc: &Document) -> Vec<StoryRef> {
    std::iter::once(StoryRef::Body).chain(doc.parts.keys().map(|id| StoryRef::Part(*id))).collect()
}

/// Sync content controls that carry `w:dataBinding` from the document's kept `customXml` stores
/// after reading a DOCX or Flat OPC file.
pub(crate) fn apply_on_read(doc: &mut Document) {
    let stores = discover_stores(doc);
    if stores.is_empty() {
        return;
    }
    for story in stories(doc) {
        let ranges = doc.control_ranges(story);
        for r in ranges.into_iter().rev() {
            let Some(db) = r.control.data_binding.clone() else { continue };
            let Some(part) = stores.get(&normalize_store_id(&db.store_item_id)) else { continue };
            let Some(bytes) = doc.passthrough.get(part).cloned() else { continue };
            let Some((raw_val, _)) = eval_binding(&bytes, &db) else { continue };

            match &r.control.kind {
                ControlKind::Text { .. } | ControlKind::RichText => {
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
                    let props = content_props_for_replace(doc, &r);
                    if replace_range_text(doc, &r, &val, &props)
                        && let Some(ctl) = doc.control_mut(&r.start)
                    {
                        ctl.showing_placeholder = val.is_empty();
                    }
                }
                ControlKind::CheckBox { checked, checked_char, checked_font, unchecked_char, unchecked_font } => {
                    let parsed = match raw_val.trim().to_ascii_lowercase().as_str() {
                        "true" | "1" => Some(true),
                        "false" | "0" => Some(false),
                        _ => None,
                    };
                    let Some(now) = parsed else { continue };
                    if now == *checked && !r.control.showing_placeholder {
                        continue;
                    }
                    let (ch, font) = if now { (*checked_char, checked_font) } else { (*unchecked_char, unchecked_font) };
                    let mut props = content_props_for_replace(doc, &r);
                    if !font.is_empty() {
                        props.font = Some(font.clone());
                    }
                    let s = ch.to_string();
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
                    let matched = items.iter().find(|i| i.value() == val || i.display == val);
                    let shown = matched.map(|i| i.display.clone()).unwrap_or_else(|| val.clone());
                    let text_differs = r.control.showing_placeholder || doc.control_text(&r) != shown;
                    if text_differs && !range_has_non_text_objects(doc, &r) {
                        let props = content_props_for_replace(doc, &r);
                        let _ = replace_range_text(doc, &r, &shown, &props);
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
                ControlKind::Date { full_date, store_as, .. } => {
                    if raw_val.is_empty() && r.control.showing_placeholder {
                        continue;
                    }
                    let val = normalize_bound_text(&raw_val);
                    if store_as == "text" {
                        if !r.control.showing_placeholder && doc.control_text(&r) == val {
                            continue;
                        }
                        if !range_has_non_text_objects(doc, &r) {
                            let props = content_props_for_replace(doc, &r);
                            if replace_range_text(doc, &r, &val, &props)
                                && let Some(ctl) = doc.control_mut(&r.start)
                            {
                                ctl.showing_placeholder = val.is_empty();
                            }
                        }
                    } else if val != *full_date {
                        let date_part = val.split('T').next().unwrap_or(&val);
                        if (r.control.showing_placeholder || doc.control_text(&r).is_empty()) && !range_has_non_text_objects(doc, &r) {
                            let props = content_props_for_replace(doc, &r);
                            let _ = replace_range_text(doc, &r, date_part, &props);
                        }
                        if let Some(ctl) = doc.control_mut(&r.start) {
                            if let ControlKind::Date { full_date, .. } = &mut ctl.kind {
                                *full_date = val;
                            }
                            ctl.showing_placeholder = false;
                        }
                    }
                }
                ControlKind::Picture | ControlKind::Gallery { .. } | ControlKind::RepeatingSection { .. } | ControlKind::RepeatingSectionItem => {}
            }
        }
    }
}

fn control_bound_value(doc: &Document, r: &ControlRange, current_xml: &str) -> Option<String> {
    match &r.control.kind {
        ControlKind::Text { .. } => {
            if range_has_non_text_objects(doc, r) {
                return None;
            }
            if r.control.showing_placeholder { Some(String::new()) } else { Some(doc.control_text(r)) }
        }
        ControlKind::RichText => {
            if range_has_non_text_objects(doc, r) {
                return None;
            }
            if r.control.showing_placeholder { Some(String::new()) } else { Some(doc.control_text(r)) }
        }
        ControlKind::CheckBox { checked, .. } => {
            let trimmed = current_xml.trim();
            if trimmed == "0" || trimmed == "1" {
                Some(if *checked { "1" } else { "0" }.to_string())
            } else {
                Some(if *checked { "true" } else { "false" }.to_string())
            }
        }
        ControlKind::ComboBox { items, .. } | ControlKind::DropDown { items, .. } => {
            if range_has_non_text_objects(doc, r) {
                return None;
            }
            if r.control.showing_placeholder {
                return Some(String::new());
            }
            let shown = doc.control_text(r);
            let stored = items.iter().find(|i| i.display == shown).map(|i| i.value().to_string()).unwrap_or(shown);
            Some(stored)
        }
        ControlKind::Date { full_date, store_as, .. } => {
            if r.control.showing_placeholder {
                return Some(String::new());
            }
            if store_as == "text" {
                if range_has_non_text_objects(doc, r) {
                    return None;
                }
                Some(doc.control_text(r))
            } else if !full_date.is_empty() {
                if store_as == "date" { Some(full_date.split('T').next().unwrap_or(full_date).to_string()) } else { Some(full_date.clone()) }
            } else if !range_has_non_text_objects(doc, r) {
                Some(doc.control_text(r))
            } else {
                None
            }
        }
        ControlKind::Picture | ControlKind::Gallery { .. } | ControlKind::RepeatingSection { .. } | ControlKind::RepeatingSectionItem => None,
    }
}

/// Write back any edited `w:dataBinding` controls into the document's kept `customXml` parts
/// before [`EmbedWriter`] emits them. Untouched stores stay byte-for-byte unchanged.
pub(crate) fn sync_on_write(doc: &Document, embeds: &mut EmbedWriter<'_>) {
    let stores = discover_stores(doc);
    if stores.is_empty() {
        return;
    }
    // Snapshot original XML values per part before patching so that an unedited control sharing
    // the same node does not overwrite a sibling control's edit.
    let mut updates: BTreeMap<String, Vec<(DataBinding, String)>> = BTreeMap::new();
    let mut originals: HashMap<(String, String, String, String), String> = HashMap::new();

    for story in stories(doc) {
        for r in doc.control_ranges(story) {
            let Some(db) = r.control.data_binding.as_ref() else { continue };
            let Some(part) = stores.get(&normalize_store_id(&db.store_item_id)) else { continue };
            let cache_key = (part.clone(), db.store_item_id.clone(), db.xpath.clone(), db.prefix_mappings.clone());
            let orig = if let Some(v) = originals.get(&cache_key) {
                v.clone()
            } else {
                let Some(bytes) = embeds.kept_bytes(part) else { continue };
                let Some((v, _)) = eval_binding(bytes, db) else { continue };
                originals.insert(cache_key, v.clone());
                v
            };
            let Some(desired) = control_bound_value(doc, &r, &orig) else { continue };
            if desired != orig {
                updates.entry(part.clone()).or_default().push((db.clone(), desired));
            }
        }
    }

    for (part, list) in updates {
        let Some(mut bytes) = embeds.kept_bytes(&part).map(|b| b.to_vec()) else { continue };
        let mut changed = false;
        for (db, new_val) in list {
            if let Some(next) = update_binding_bytes(&bytes, &db, &new_val) {
                bytes = next;
                changed = true;
            }
        }
        if changed {
            embeds.override_part(part, bytes);
        }
    }
}
