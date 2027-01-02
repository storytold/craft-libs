//! Byte-preserving typed edits of existing XMP alternatives and structure arrays.

use std::cell::OnceCell;
use std::collections::HashSet;
use std::fmt::Write as _;

use quick_xml::events::Event;

use crate::XmpError;
use crate::xmp::check_scopes;

mod structure_edit;
pub use structure_edit::{XmpArrayKind, XmpFieldData, XmpName, XmpStructEdit, XmpStructField, edit_xmp_struct_array};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS: &str = "http://www.w3.org/2000/xmlns/";
const MAX_PACKET: usize = 8 * 1024 * 1024;
const MAX_TEXT: usize = 1024 * 1024;
const MAX_NODES: usize = 200_000;
const MAX_DEPTH: usize = 64;

/// One step from an RDF description to an existing language-alternative property.
/// Names use namespace URIs, not packet prefixes. Paths have at most 32 steps.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum XmpAltStep<'a> {
    /// A direct property or structure field, including fields in a nested RDF description.
    Field { namespace: &'a str, local: &'a str },
    /// A zero-based item of an RDF Bag or Seq. This never selects an Alt item.
    Item(usize),
}

#[derive(Debug)]
struct Element {
    uri: String,
    local: String,
    raw_name: String,
    start: usize,
    content: usize,
    close: usize,
    end: usize,
    empty: bool,
    language: Option<String>,
    non_text: bool,
    resource: bool,
    mixed_text: bool,
    children: Vec<usize>,
    attributes: Vec<NamedAttribute>,
}

#[derive(Debug)]
struct NamedAttribute {
    uri: String,
    local: String,
    value: String,
    start: usize,
    end: usize,
    whole_start: usize,
    whole_end: usize,
}

impl Element {
    fn is(&self, uri: &str, local: &str) -> bool {
        self.uri == uri && self.local == local
    }

    fn retain_attribute(&mut self, a: NamedAttribute) {
        if a.uri == XML && a.local == "lang" {
            self.language = Some(a.value.clone());
        } else if a.uri == RDF && a.local == "parseType" && a.value == "Resource" {
            self.resource = true;
        } else if a.uri == RDF && (matches!(a.local.as_str(), "resource" | "datatype") || a.local == "parseType") {
            self.non_text = true;
        }
        self.attributes.push(a);
    }
}

fn invalid(message: &str) -> XmpError {
    XmpError::Xml(message.into())
}

fn expanded(name: &str, scopes: &[Vec<(String, String)>], attribute: bool) -> Result<(String, String), XmpError> {
    let (prefix, local) = name.split_once(':').unwrap_or(("", name));
    if attribute && prefix.is_empty() {
        return Ok((String::new(), local.into()));
    }
    let uri = scopes.iter().rev().flat_map(|s| s.iter().rev()).find(|(p, _)| p == prefix).map(|(_, u)| u.as_str());
    match uri {
        Some(uri) => Ok((uri.into(), local.into())),
        None if prefix.is_empty() => Ok((String::new(), local.into())),
        None => Err(invalid("unbound XMP namespace prefix")),
    }
}

fn position(reader: &quick_xml::Reader<&[u8]>) -> Result<usize, XmpError> {
    usize::try_from(reader.buffer_position()).map_err(|_| XmpError::TooComplex)
}

struct Attributes {
    declarations: Vec<(String, String)>,
    values: Vec<(String, String, usize, usize, usize, usize)>,
}

fn binding(prefix: &str, uri: &str) -> Result<(), XmpError> {
    if prefix == "xmlns" || uri == XMLNS || (prefix == "xml") != (uri == XML) || (!prefix.is_empty() && uri.is_empty()) {
        return Err(invalid("invalid reserved XML namespace binding"));
    }
    Ok(())
}

fn attributes(tag: &quick_xml::events::BytesStart<'_>, packet: &str) -> Result<Attributes, XmpError> {
    let mut out = Attributes { declarations: Vec::new(), values: Vec::new() };
    let mut seen = HashSet::new();
    for attr in tag.attributes().with_checks(false) {
        let attr = attr.map_err(|e| XmpError::Xml(e.to_string()))?;
        let key = std::str::from_utf8(attr.key.as_ref()).map_err(|_| invalid("invalid XMP attribute name"))?.to_owned();
        if !seen.insert(key.clone()) {
            return Err(invalid("repeated XMP attribute"));
        }
        // Slice-reader attributes borrow the original packet. Validate the address-derived
        // span against that packet before retaining it; no pointer is dereferenced here.
        let raw = attr.value.as_ref();
        let start = raw.as_ptr().addr().checked_sub(packet.as_ptr().addr()).ok_or_else(|| invalid("invalid XMP attribute span"))?;
        let end = start.checked_add(raw.len()).ok_or(XmpError::TooComplex)?;
        if packet.as_bytes().get(start..end) != Some(raw) {
            return Err(invalid("unavailable XMP attribute span"));
        }
        let whole_start =
            attr.key.as_ref().as_ptr().addr().checked_sub(packet.as_ptr().addr()).ok_or_else(|| invalid("invalid XMP attribute name span"))?;
        let key_end = whole_start.checked_add(attr.key.as_ref().len()).ok_or(XmpError::TooComplex)?;
        if packet.as_bytes().get(whole_start..key_end) != Some(attr.key.as_ref()) {
            return Err(invalid("unavailable XMP attribute name span"));
        }
        let whole_end = end.checked_add(1).ok_or(XmpError::TooComplex)?;
        let quote = packet.as_bytes().get(start.checked_sub(1).ok_or_else(|| invalid("invalid XMP attribute quote"))?).copied();
        if !matches!(quote, Some(b'\"' | b'\'')) || packet.as_bytes().get(end).copied() != quote || whole_start >= start {
            return Err(invalid("invalid XMP attribute envelope"));
        }
        let value = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0).map_err(|e| XmpError::Xml(e.to_string()))?.into_owned();
        if !value.chars().all(xml_character) {
            return Err(invalid("invalid XML character in XMP attribute"));
        }
        if key == "xmlns" {
            binding("", &value)?;
            out.declarations.push((String::new(), value));
        } else if let Some(prefix) = key.strip_prefix("xmlns:") {
            binding(prefix, &value)?;
            out.declarations.push((prefix.into(), value));
        } else {
            out.values.push((key, value, start, end, whole_start, whole_end));
        }
    }
    Ok(out)
}

struct Scan<'a> {
    packet: &'a str,
    nodes: Vec<Element>,
    stack: Vec<usize>,
    scopes: Vec<Vec<(String, String)>>,
    name_budget: usize,
    root_seen: bool,
}

impl Scan<'_> {
    fn resolve(&mut self, name: &str, attribute: bool) -> Result<(String, String), XmpError> {
        let name = expanded(name, &self.scopes, attribute)?;
        // Namespace expansion must not amplify repeated long URIs without bound.
        self.name_budget = self.name_budget.checked_sub(name.0.len().saturating_add(name.1.len())).ok_or(XmpError::TooComplex)?;
        Ok(name)
    }

    fn open(&mut self, tag: &quick_xml::events::BytesStart<'_>, before: usize, after: usize, empty: bool) -> Result<(), XmpError> {
        if self.nodes.len() >= MAX_NODES || self.stack.len() >= MAX_DEPTH {
            return Err(XmpError::TooComplex);
        }
        if self.stack.is_empty() {
            if self.root_seen {
                return Err(invalid("multiple XMP document elements"));
            }
            self.root_seen = true;
        }
        let attrs = attributes(tag, self.packet)?;
        self.scopes.push(attrs.declarations);
        check_scopes(&self.scopes)?;
        let raw_name = std::str::from_utf8(tag.name().as_ref()).map_err(|_| invalid("invalid XMP element name"))?.to_owned();
        let (uri, local) = self.resolve(&raw_name, false)?;
        let id = self.nodes.len();
        let mut element = Element {
            uri,
            local,
            raw_name,
            start: before,
            content: after,
            close: after,
            end: after,
            empty,
            language: None,
            non_text: false,
            resource: false,
            mixed_text: false,
            children: Vec::new(),
            attributes: Vec::new(),
        };
        let mut seen = HashSet::new();
        for (key, value, start, end, whole_start, whole_end) in attrs.values {
            let name = self.resolve(&key, true)?;
            if !seen.insert(name.clone()) {
                return Err(invalid("repeated namespace-qualified XMP attribute"));
            }
            element.retain_attribute(NamedAttribute { uri: name.0, local: name.1, value, start, end, whole_start, whole_end });
        }
        if let Some(parent) = self.stack.last().and_then(|i| self.nodes.get_mut(*i)) {
            parent.children.push(id);
        }
        self.nodes.push(element);
        if empty {
            self.scopes.pop();
        } else {
            self.stack.push(id);
        }
        Ok(())
    }

    fn close(&mut self, before: usize, after: usize) -> Result<(), XmpError> {
        let node = self.stack.pop().and_then(|id| self.nodes.get_mut(id)).ok_or_else(|| invalid("unbalanced XMP end tag"))?;
        node.close = before;
        node.end = after;
        self.scopes.pop();
        Ok(())
    }
}

// Retain spans rather than reserializing XML: translations, qualifiers, comments and
// unknown namespaces outside the edited text must survive exactly as supplied.
fn scan(packet: &str) -> Result<Vec<Element>, XmpError> {
    if packet.len() > MAX_PACKET {
        return Err(XmpError::TooComplex);
    }
    // quick-xml removes a leading BOM without including it in buffer_position.
    // Element positions need that offset; borrowed attribute spans already point
    // into the original packet.
    let input = packet.strip_prefix('\u{feff}').unwrap_or(packet);
    if input.starts_with('\u{feff}') {
        return Err(invalid("repeated leading XMP byte-order mark"));
    }
    let offset = packet.len() - input.len();
    let mut reader = quick_xml::Reader::from_reader(input.as_bytes());
    reader.config_mut().check_end_names = true;
    reader.config_mut().check_comments = true;
    let mut scan = Scan {
        packet,
        nodes: Vec::new(),
        stack: Vec::new(),
        scopes: vec![vec![("xml".into(), XML.into())]],
        name_budget: MAX_PACKET,
        root_seen: false,
    };
    loop {
        let before = position(&reader)?.checked_add(offset).ok_or(XmpError::TooComplex)?;
        let event = reader.read_event().map_err(|e| XmpError::Xml(e.to_string()))?;
        let after = position(&reader)?.checked_add(offset).ok_or(XmpError::TooComplex)?;
        match event {
            Event::Start(ref tag) | Event::Empty(ref tag) => scan.open(tag, before, after, matches!(event, Event::Empty(_)))?,
            Event::End(_) => scan.close(before, after)?,
            // DTD entities are not part of the supported XMP serialization. Refuse
            // them rather than expand external data or return a lossy default.
            Event::DocType(_) => return Err(invalid("XMP document types are unsupported")),
            Event::Text(ref value) => {
                if value.as_ref().windows(3).any(|bytes| bytes == b"]]>") {
                    return Err(invalid("literal CDATA terminator in ordinary XMP text"));
                }
                let decoded = value.xml10_content().map_err(|e| XmpError::Xml(e.to_string()))?;
                mark_text(&mut scan.nodes, &scan.stack, &decoded)?;
            }
            Event::CData(ref value) => {
                if scan.stack.is_empty() {
                    return Err(invalid("CDATA outside the XMP document element"));
                }
                let decoded = value.xml10_content().map_err(|e| XmpError::Xml(e.to_string()))?;
                mark_text(&mut scan.nodes, &scan.stack, &decoded)?;
            }
            Event::GeneralRef(ref value) => {
                if scan.stack.is_empty() {
                    return Err(invalid("reference outside the XMP document element"));
                }
                mark_text(&mut scan.nodes, &scan.stack, &reference(value)?)?;
            }
            Event::Decl(ref declaration) => {
                if scan.root_seen || before != offset {
                    return Err(invalid("misplaced XMP XML declaration"));
                }
                declaration_fields(declaration)?;
            }
            Event::Comment(ref value) => xml_event_characters(value.as_ref())?,
            Event::PI(ref value) => xml_event_characters(value.as_ref())?,
            Event::Eof => break,
        }
    }
    if !scan.root_seen {
        return Err(invalid("missing XMP document element"));
    }
    if !scan.stack.is_empty() {
        return Err(invalid("unclosed XMP element"));
    }
    Ok(scan.nodes)
}

// XML 1.0 section 2.8 requires version, optional encoding, then optional
// standalone. BytesDecl::version checks only the first pseudo-attribute.
fn declaration_fields(declaration: &quick_xml::events::BytesDecl<'_>) -> Result<(), XmpError> {
    let raw = std::str::from_utf8(declaration).map_err(|_| invalid("invalid XML declaration"))?;
    let tag = quick_xml::events::BytesStart::from_content(raw, 3);
    let mut stage = 0;
    for attribute in tag.attributes() {
        let attribute = attribute.map_err(|e| XmpError::Xml(e.to_string()))?;
        let value = attribute.value.as_ref();
        stage = match (stage, attribute.key.as_ref()) {
            (0, b"version") if value == b"1.0" => 1,
            (1, b"encoding") if encoding_name(value) => 2,
            (1 | 2, b"standalone") if matches!(value, b"yes" | b"no") => 3,
            _ => return Err(invalid("unsupported or malformed XML declaration fields")),
        };
    }
    if stage == 0 {
        return Err(invalid("missing XML version"));
    }
    Ok(())
}

fn encoding_name(value: &[u8]) -> bool {
    value.first().is_some_and(u8::is_ascii_alphabetic)
        && value.iter().skip(1).all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn xml_event_characters(bytes: &[u8]) -> Result<(), XmpError> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid("invalid UTF-8 in XMP comment or instruction"))?;
    if !text.chars().all(xml_character) {
        return Err(invalid("invalid XML character in XMP comment or instruction"));
    }
    Ok(())
}

fn xml_character(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= '\u{20}' && !matches!(c, '\u{fffe}' | '\u{ffff}'))
}

fn mark_text(nodes: &mut [Element], stack: &[usize], value: &str) -> Result<(), XmpError> {
    if !value.chars().all(xml_character) {
        return Err(invalid("invalid XML character in XMP text"));
    }
    let whitespace = value.bytes().all(|c| matches!(c, b' ' | b'\t' | b'\r' | b'\n'));
    if let Some(parent) = stack.last().and_then(|id| nodes.get_mut(*id)) {
        parent.mixed_text |= !whitespace;
    } else if !whitespace {
        return Err(invalid("text outside the XMP document element"));
    }
    Ok(())
}

fn reference(value: &quick_xml::events::BytesRef<'_>) -> Result<String, XmpError> {
    let name = value.decode().map_err(|e| XmpError::Xml(e.to_string()))?;
    quick_xml::escape::unescape(&format!("&{name};")).map(|s| s.into_owned()).map_err(|e| XmpError::Xml(e.to_string()))
}

fn unique(mut matches: impl Iterator<Item = usize>) -> Result<usize, XmpError> {
    let first = matches.next().ok_or_else(|| invalid("XMP alternative path does not exist"))?;
    if matches.next().is_some() {
        return Err(invalid("ambiguous XMP alternative path"));
    }
    Ok(first)
}

fn node(nodes: &[Element], id: usize) -> Result<&Element, XmpError> {
    nodes.get(id).ok_or_else(|| invalid("invalid XMP alternative path"))
}

fn children<'a>(nodes: &'a [Element], parent: &'a Element) -> impl Iterator<Item = (usize, &'a Element)> {
    parent.children.iter().filter_map(|&id| nodes.get(id).map(|n| (id, n)))
}

fn structure(nodes: &[Element], parent: usize) -> Result<&Element, XmpError> {
    let parent = node(nodes, parent)?;
    if parent.mixed_text || parent.non_text || (parent.resource && attribute(parent, RDF, "nodeID").is_some()) {
        return Err(invalid("XMP field parent is not an unambiguous inline structure"));
    }
    // An RDF structure may spell its fields directly (parseType=Resource) or
    // inside one rdf:Description. Never search arbitrary descendants.
    let inner = children(nodes, parent).filter(|(_, n)| n.is(RDF, "Description")).map(|(id, _)| id).collect::<Vec<_>>();
    let parent = match inner.as_slice() {
        [] if parent.resource || parent.is(RDF, "Description") => parent,
        [id] if parent.children.len() == 1 && !parent.resource => {
            // A property containing a node cannot also carry property attributes
            // that compete with that node's fields or value.
            if parent.attributes.iter().any(property_attribute) || attribute(parent, RDF, "nodeID").is_some() {
                return Err(invalid("conflicting outer XMP structure attributes"));
            }
            node(nodes, *id)?
        }
        _ => return Err(invalid("ambiguous XMP structure")),
    };
    if parent.non_text || parent.mixed_text || (parent.is(RDF, "Description") && parent.resource) {
        return Err(invalid("invalid XMP structure description"));
    }
    Ok(parent)
}

fn attribute<'a>(element: &'a Element, namespace: &str, local: &str) -> Option<&'a NamedAttribute> {
    element.attributes.iter().find(|a| a.uri == namespace && a.local == local)
}

fn no_attribute_field(element: &Element, namespace: &str, local: &str) -> Result<(), XmpError> {
    if attribute(element, namespace, local).is_some() {
        return Err(invalid("attribute-form XMP field cannot select a language-alternative element"));
    }
    Ok(())
}

fn field(nodes: &[Element], parent: usize, namespace: &str, local: &str) -> Result<usize, XmpError> {
    no_attribute_field(node(nodes, parent)?, namespace, local)?;
    let parent = structure(nodes, parent)?;
    no_attribute_field(parent, namespace, local)?;
    unique(children(nodes, parent).filter(|(_, n)| n.is(namespace, local)).map(|(id, _)| id))
}

fn top_property(nodes: &[Element], namespace: &str, local: &str) -> Result<usize, XmpError> {
    let mut found = None;
    for rdf in nodes.iter().filter(|n| n.is(RDF, "RDF")) {
        for (_, description) in children(nodes, rdf).filter(|(_, n)| n.is(RDF, "Description")) {
            no_attribute_field(description, namespace, local)?;
            for (id, _) in children(nodes, description).filter(|(_, n)| n.is(namespace, local)) {
                if found.is_some() {
                    return Err(invalid("ambiguous XMP alternative path"));
                }
                plain_wrapper(rdf)?;
                plain_wrapper(description)?;
                found = Some(id);
            }
        }
    }
    found.ok_or_else(|| invalid("XMP alternative path does not exist"))
}

fn property_node(nodes: &[Element], path: &[XmpAltStep<'_>]) -> Result<usize, XmpError> {
    if path.is_empty() || path.len() > 32 {
        return Err(invalid("XMP alternative path must have 1 to 32 steps"));
    }
    let Some(XmpAltStep::Field { namespace, local }) = path.first() else {
        return Err(invalid("XMP alternative path must begin with a property"));
    };
    let mut current = top_property(nodes, namespace, local)?;
    for step in path.iter().skip(1) {
        current = match step {
            XmpAltStep::Field { namespace, local } => field(nodes, current, namespace, local)?,
            XmpAltStep::Item(index) => {
                let parent = node(nodes, current)?;
                array_wrapper(parent)?;
                let array = unique(children(nodes, parent).filter(|(_, n)| n.is(RDF, "Bag") || n.is(RDF, "Seq")).map(|(id, _)| id))?;
                if parent.children.len() != 1 || parent.mixed_text {
                    return Err(invalid("ambiguous XMP array"));
                }
                let array = node(nodes, array)?;
                array_wrapper(array)?;
                if array.mixed_text || children(nodes, array).any(|(_, n)| !n.is(RDF, "li")) {
                    return Err(invalid("invalid XMP array item"));
                }
                *array.children.get(*index).ok_or_else(|| invalid("XMP array index out of range"))?
            }
        };
    }
    Ok(current)
}

fn container(nodes: &[Element], path: &[XmpAltStep<'_>]) -> Result<usize, XmpError> {
    alt_container(nodes, property_node(nodes, path)?)
}

fn alt_container(nodes: &[Element], current: usize) -> Result<usize, XmpError> {
    let property = node(nodes, current)?;
    array_wrapper(property)?;
    if property.children.len() != 1 || property.mixed_text {
        return Err(invalid("XMP property is not one language alternative"));
    }
    unique(children(nodes, property).filter(|(_, n)| n.is(RDF, "Alt")).map(|(id, _)| id))
}

fn plain_wrapper(element: &Element) -> Result<(), XmpError> {
    if element.non_text || element.resource || element.mixed_text {
        return Err(invalid("conflicting XMP container shape"));
    }
    Ok(())
}

// This span editor does not resolve RDF graph identities or container properties.
// Apply this only to selected/traversed XMP arrays, not ordinary descriptions.
fn array_wrapper(element: &Element) -> Result<(), XmpError> {
    plain_wrapper(element)?;
    if element.attributes.iter().any(property_attribute) || attribute(element, RDF, "nodeID").is_some() {
        return Err(invalid("unsupported identity or property attributes on an XMP array"));
    }
    Ok(())
}

fn default_item(nodes: &[Element], alt: usize) -> Result<Option<usize>, XmpError> {
    array_wrapper(node(nodes, alt)?)?;
    let mut languages = HashSet::new();
    let mut default = None;
    for (id, item) in children(nodes, node(nodes, alt)?) {
        if !item.is(RDF, "li") {
            return Err(invalid("invalid XMP language alternative item"));
        }
        let wrapped = item.children.first().and_then(|id| nodes.get(*id)).filter(|n| item.children.len() == 1 && n.is(RDF, "Description"));
        let parent = wrapped.unwrap_or(item);
        let item_languages: Vec<_> = item
            .language
            .as_deref()
            .into_iter()
            .chain(wrapped.and_then(|n| n.language.as_deref()))
            .chain(children(nodes, parent).filter(|(_, n)| n.is(RDF, "value")).filter_map(|(_, n)| n.language.as_deref()))
            .collect();
        let [language] = item_languages.as_slice() else {
            return Err(invalid("missing or ambiguous XMP alternative language"));
        };
        if language.is_empty() {
            return Err(invalid("missing XMP alternative language"));
        }
        if !languages.insert(language.to_ascii_lowercase()) {
            return Err(invalid("ambiguous XMP alternative language"));
        }
        if language.eq_ignore_ascii_case("x-default") {
            default = Some(id);
        }
    }
    Ok(default)
}

#[derive(Clone, Copy)]
struct TextValue<'a> {
    element: &'a Element,
    attribute: Option<&'a NamedAttribute>,
}

fn property_attribute(a: &NamedAttribute) -> bool {
    a.uri != XML && !(a.uri == RDF && matches!(a.local.as_str(), "about" | "ID" | "nodeID" | "resource" | "datatype" | "parseType"))
}

fn leaf_value(element: &Element) -> Result<TextValue<'_>, XmpError> {
    if !element.children.is_empty()
        || element.non_text
        || element.resource
        || (!element.is(RDF, "Description") && attribute(element, RDF, "nodeID").is_some())
    {
        return Err(invalid("XMP alternative default is not simple text"));
    }
    if attribute(element, RDF, "value").is_some() {
        return attribute_value(element);
    }
    // An empty property carrying other property attributes denotes an RDF
    // structure, not empty text. Such attributes are not literal qualifiers.
    if element.attributes.iter().any(property_attribute) {
        return Err(invalid("attribute-form XMP structure is not simple text"));
    }
    Ok(TextValue { element, attribute: None })
}

fn attribute_value(element: &Element) -> Result<TextValue<'_>, XmpError> {
    if element.mixed_text || element.non_text || element.resource {
        return Err(invalid("conflicting XMP attribute value shape"));
    }
    let value = attribute(element, RDF, "value").ok_or_else(|| invalid("missing XMP attribute value"))?;
    Ok(TextValue { element, attribute: Some(value) })
}

fn simple_value(nodes: &[Element], item: usize) -> Result<TextValue<'_>, XmpError> {
    let item_node = node(nodes, item)?;
    if !item_node.is(RDF, "Description") && attribute(item_node, RDF, "nodeID").is_some() {
        return Err(invalid("XMP blank-node reference is not default text"));
    }
    if item_node.children.is_empty() {
        return leaf_value(item_node);
    }
    let parent = structure(nodes, item)?;
    if attribute(parent, RDF, "value").is_some() {
        if children(nodes, parent).any(|(_, child)| child.is(RDF, "value")) {
            return Err(invalid("XMP value attribute conflicts with a value element"));
        }
        return attribute_value(parent);
    }
    // Both parseType=Resource and one nested rdf:Description spell a qualified
    // value. Keep its wrapper and all qualifier siblings byte-for-byte.
    let value = unique(children(nodes, parent).filter(|(_, n)| n.is(RDF, "value")).map(|(id, _)| id))?;
    leaf_value(node(nodes, value)?)
}

fn text(packet: &str, target: TextValue<'_>) -> Result<String, XmpError> {
    if let Some(attribute) = target.attribute {
        return Ok(attribute.value.clone());
    }
    let value = target.element;
    if value.empty {
        return Ok(String::new());
    }
    let content = packet.get(value.content..value.close).ok_or_else(|| invalid("invalid XMP text span"))?;
    // Do not use the flattened property reader: it deliberately trims text, while
    // a language-alternative edit must retain leading/trailing spaces and newlines.
    // This is element content, not a complete document: leading U+FEFF is text.
    // Consume that literal prefix ourselves so quick-xml cannot strip it as a BOM.
    let remaining = content.trim_start_matches('\u{feff}');
    let prefix = content.get(..content.len() - remaining.len()).ok_or_else(|| invalid("invalid XMP fragment prefix"))?;
    let mut reader = quick_xml::Reader::from_reader(remaining.as_bytes());
    let mut decoded = prefix.to_owned();
    loop {
        match reader.read_event().map_err(|e| XmpError::Xml(e.to_string()))? {
            Event::Text(value) => decoded.push_str(&value.xml10_content().map_err(|e| XmpError::Xml(e.to_string()))?),
            Event::CData(value) => decoded.push_str(&value.xml10_content().map_err(|e| XmpError::Xml(e.to_string()))?),
            Event::GeneralRef(value) => decoded.push_str(&reference(&value)?),
            Event::Comment(_) | Event::PI(_) => {}
            Event::Eof => break,
            _ => return Err(invalid("XMP alternative default is not simple text")),
        }
    }
    Ok(decoded)
}

enum EditEncoding {
    Utf8,
    AsciiCompatible,
}

// A &str is already decoded Unicode, not arbitrary source file bytes. The known
// ASCII-compatible declarations below are safe to retain only for ASCII source
// packets. Do not assume that every syntactically valid EncName is compatible.
fn edit_encoding(packet: &str) -> Result<EditEncoding, XmpError> {
    let mut reader = quick_xml::Reader::from_reader(packet.strip_prefix('\u{feff}').unwrap_or(packet).as_bytes());
    let declaration = match reader.read_event().map_err(|error| XmpError::Xml(error.to_string()))? {
        Event::Decl(declaration) => declaration,
        _ => return Ok(EditEncoding::Utf8),
    };
    let encoding = declaration.encoding().transpose().map_err(|error| XmpError::Xml(error.to_string()))?;
    let Some(encoding) = encoding else { return Ok(EditEncoding::Utf8) };
    if encoding.eq_ignore_ascii_case(b"UTF-8") {
        return Ok(EditEncoding::Utf8);
    }
    if encoding.eq_ignore_ascii_case(b"US-ASCII") || encoding.eq_ignore_ascii_case(b"ISO-8859-1") {
        if !packet.is_ascii() {
            return Err(invalid("non-UTF-8 XMP edits require an ASCII-only serialized packet"));
        }
        return Ok(EditEncoding::AsciiCompatible);
    }
    Err(invalid("editing XMP with this declared encoding is unsupported; normalize the packet to UTF-8 first"))
}

// One lazy classification per editor invocation. The initializer is private,
// synchronous and never calls back into this context or caller code.
struct EditContext<'a> {
    packet: &'a str,
    encoding: OnceCell<Result<EditEncoding, XmpError>>,
}

impl<'a> EditContext<'a> {
    fn new(packet: &'a str) -> Self {
        Self { packet, encoding: OnceCell::new() }
    }

    fn encoding(&self) -> Result<&EditEncoding, XmpError> {
        self.encoding.get_or_init(|| edit_encoding(self.packet)).as_ref().map_err(Clone::clone)
    }
}

fn escape_text(context: &EditContext<'_>, value: &str) -> Result<String, XmpError> {
    let encoding = context.encoding()?;
    let escaped = quick_xml::escape::escape(value).replace('\r', "&#13;");
    if matches!(encoding, EditEncoding::Utf8) {
        return Ok(escaped);
    }
    let mut output = String::new();
    for character in escaped.chars() {
        if character.is_ascii() {
            output.push(character);
        } else {
            write!(output, "&#{};", u32::from(character)).map_err(|_| invalid("cannot encode an XMP character reference"))?;
        }
    }
    Ok(output)
}

/// Read the explicit `x-default` text of an existing language-alternative property.
/// A missing default returns `None`; another language is never substituted. Missing
/// paths, duplicate properties/languages and unsupported compound defaults are errors.
pub fn xmp_default_text(packet: &str, path: &[XmpAltStep<'_>]) -> Result<Option<String>, XmpError> {
    XmpRead::new(packet)?.default_text(path)
}

/// An immutable, validated packet view for reading several language defaults.
/// Construction performs the bounded XML scan once; subsequent reads resolve
/// paths against the retained spans. No XML or caller-owned data is mutated.
#[derive(Debug)]
pub struct XmpRead<'a> {
    packet: &'a str,
    nodes: Vec<Element>,
}

impl<'a> XmpRead<'a> {
    /// Validate at most 8 MiB, 200,000 elements and 64 levels using the same
    /// parser and namespace/shape guards as [`xmp_default_text`].
    pub fn new(packet: &'a str) -> Result<Self, XmpError> {
        Ok(Self { packet, nodes: scan(packet)? })
    }

    /// Read an explicit x-default without reparsing the packet. A failed path
    /// does not prevent independent reads of other valid paths in this view.
    pub fn default_text(&self, path: &[XmpAltStep<'_>]) -> Result<Option<String>, XmpError> {
        let alt = container(&self.nodes, path)?;
        default_item(&self.nodes, alt)?.map(|item| text(self.packet, simple_value(&self.nodes, item)?)).transpose()
    }
}

/// Update only the explicit `x-default` of an existing language-alternative property.
///
/// `Some(text)` updates that entry or inserts it first when absent; `None` removes
/// only that entry. An empty string is a present, empty default. Other languages are
/// never synchronized or removed. Existing default ordering is retained. Qualifiers,
/// translations and all bytes outside the changed text/item are preserved. A qualified
/// default with one simple `rdf:value` (element or attribute, including a nested
/// `rdf:Description`) is supported; other compound defaults are errors.
///
/// The packet is limited to 8 MiB, replacement text to 1 MiB, nesting to 64 and elements
/// to 200,000. Invalid XML characters are errors, not silently discarded. No input is
/// mutated on failure. Creating missing properties/containers belongs to the typed
/// writer and [`crate::merge_xmp`], not this primitive.
/// Changed packets support absent/UTF-8 declarations, or ASCII-only source packets
/// declaring US-ASCII/ISO-8859-1, whose new non-ASCII characters use references.
/// Other declared encodings require normalization by the caller before editing.
pub fn edit_xmp_default_text(packet: &str, path: &[XmpAltStep<'_>], replacement: Option<&str>) -> Result<String, XmpError> {
    if let Some(value) = replacement {
        validate_text(value)?;
    }
    let nodes = scan(packet)?;
    let alt = container(&nodes, path)?;
    let context = EditContext::new(packet);
    let Some(patch) = default_patch(&context, &nodes, alt, replacement)? else { return Ok(packet.into()) };
    let output = splice(&context, vec![patch])?;
    if xmp_default_text(&output, path)?.as_deref() != replacement {
        return Err(invalid("XMP default edit did not read back"));
    }
    Ok(output)
}

fn validate_text(value: &str) -> Result<(), XmpError> {
    if value.len() > MAX_TEXT {
        return Err(XmpError::TooComplex);
    }
    if !value.chars().all(xml_character) {
        return Err(invalid("invalid XML character in XMP text"));
    }
    Ok(())
}

struct Patch {
    start: usize,
    end: usize,
    value: String,
}

fn text_patch(context: &EditContext<'_>, target: TextValue<'_>, value: &str) -> Result<Option<Patch>, XmpError> {
    let packet = context.packet;
    validate_text(value)?;
    if text(packet, target)? == value {
        return Ok(None);
    }
    let escaped = escape_text(context, value)?;
    let (start, end, value) = if let Some(attribute) = target.attribute {
        (attribute.start, attribute.end, escaped.replace('\n', "&#10;").replace('\t', "&#9;"))
    } else if target.element.empty {
        return append_patch(packet, target.element, target.element.content, escaped).map(Some);
    } else {
        (target.element.content, target.element.close, escaped)
    };
    Ok(Some(Patch { start, end, value }))
}

fn append_patch(packet: &str, parent: &Element, at: usize, value: String) -> Result<Patch, XmpError> {
    if !(parent.content..=parent.close).contains(&at) {
        return Err(invalid("invalid XMP insertion position"));
    }
    if !parent.empty {
        return Ok(Patch { start: at, end: at, value });
    }
    let start = parent.end.checked_sub(2).ok_or_else(|| invalid("invalid empty XMP span"))?;
    if packet.get(start..parent.end) != Some("/>") {
        return Err(invalid("invalid empty XMP element"));
    }
    Ok(Patch { start, end: parent.end, value: format!(">{value}</{}>", parent.raw_name) })
}

fn default_patch(context: &EditContext<'_>, nodes: &[Element], alt: usize, replacement: Option<&str>) -> Result<Option<Patch>, XmpError> {
    let packet = context.packet;
    let item = default_item(nodes, alt)?;
    if let Some(item) = item {
        simple_value(nodes, item)?;
    }
    match (item, replacement) {
        (None, None) => Ok(None),
        (Some(item), None) => {
            let item = node(nodes, item)?;
            Ok(Some(Patch { start: item.start, end: item.end, value: String::new() }))
        }
        (Some(item), Some(value)) => text_patch(context, simple_value(nodes, item)?, value),
        (None, Some(value)) => {
            validate_text(value)?;
            let alt = node(nodes, alt)?;
            let escaped = escape_text(context, value)?;
            let fresh = format!("<rdf:li xmlns:rdf=\"{RDF}\" xml:lang=\"x-default\">{escaped}</rdf:li>");
            append_patch(packet, alt, alt.content, fresh).map(Some)
        }
    }
}

fn splice(context: &EditContext<'_>, mut patches: Vec<Patch>) -> Result<String, XmpError> {
    let packet = context.packet;
    if !patches.is_empty() {
        context.encoding()?;
    }
    patches.sort_by_key(|patch| (patch.start, patch.end));
    let mut removed = 0usize;
    let mut added = 0usize;
    let mut cursor = 0;
    for patch in &patches {
        if patch.start < cursor || packet.get(patch.start..patch.end).is_none() {
            return Err(invalid("overlapping or invalid XMP edits"));
        }
        cursor = patch.end;
        removed = removed.checked_add(patch.end - patch.start).ok_or(XmpError::TooComplex)?;
        added = added.checked_add(patch.value.len()).ok_or(XmpError::TooComplex)?;
    }
    // No intermediate packet is materialized; only the complete plan must fit.
    let length = packet.len().checked_sub(removed).and_then(|n| n.checked_add(added)).filter(|n| *n <= MAX_PACKET).ok_or(XmpError::TooComplex)?;
    let mut output = String::with_capacity(length);
    cursor = 0;
    for patch in patches {
        output.push_str(packet.get(cursor..patch.start).ok_or_else(|| invalid("invalid XMP edit span"))?);
        output.push_str(&patch.value);
        cursor = patch.end;
    }
    output.push_str(packet.get(cursor..).ok_or_else(|| invalid("invalid XMP edit suffix"))?);
    Ok(output)
}
