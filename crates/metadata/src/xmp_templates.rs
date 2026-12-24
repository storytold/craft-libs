//! Bounded parsing and property routing for RDF metadata templates.
//! Extracted from PhotoCraft #24023; field selection and UI policy remain with the caller.
//! This property model is not a lexical round trip for ordinary metadata edits.
use craft_xml::{El, Node};
use std::collections::{BTreeMap, BTreeSet};

/// Maximum input or expanded property budget for one template packet.
pub const MAX_TEMPLATE_BYTES: usize = 4 * 1024 * 1024;
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const MAX_PROPERTIES: usize = 8192;
type Namespaces = BTreeMap<String, String>;
type PropertyKey = (String, String, String);

struct Property {
    key: PropertyKey,
    element: El,
}

/// A packet cannot be represented by the bounded template model.
#[derive(Debug)]
pub struct TemplateError(String);

impl std::fmt::Display for TemplateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TemplateError {}

type Result<T> = std::result::Result<T, TemplateError>;

fn error(message: impl Into<String>) -> TemplateError {
    TemplateError(message.into())
}

fn scope(element: &El, inherited: &Namespaces) -> Namespaces {
    let mut scope = inherited.clone();
    scope.extend(element.ns_decls().map(|(prefix, uri)| (prefix.to_owned(), uri.to_owned())));
    scope
}

fn expanded(name: &str, namespaces: &Namespaces, attribute: bool) -> Result<(String, String)> {
    let (prefix, local) = name.split_once(':').unwrap_or(("", name));
    let uri = if prefix == "xml" {
        craft_xml::XML_NS.to_owned()
    } else if prefix.is_empty() && attribute {
        String::new()
    } else {
        namespaces.get(prefix).cloned().filter(|uri| !uri.is_empty()).ok_or_else(|| error("a property has no namespace"))?
    };
    Ok((uri, local.to_owned()))
}

fn bind_namespaces(element: &mut El, namespaces: &Namespaces) {
    for (prefix, uri) in namespaces {
        let name = if prefix.is_empty() { "xmlns".to_owned() } else { format!("xmlns:{prefix}") };
        if !element.has_attr(&name) {
            element.set_attr(&name, uri);
        }
    }
}

fn properties(
    element: &El,
    inherited: &Namespaces,
    parent_is_rdf: bool,
    output: &mut Vec<Property>,
    bytes: &mut usize,
    depth: usize,
    subjects: &mut BTreeSet<String>,
) -> Result<()> {
    if depth > 64 {
        return Err(error("the packet is nested too deeply"));
    }
    let namespaces = scope(element, inherited);
    let name = expanded(&element.name, &namespaces, false)?;
    if parent_is_rdf && name != (RDF.to_owned(), "Description".to_owned()) {
        return Err(error("this packet uses an unsupported RDF subject"));
    }
    if parent_is_rdf && name == (RDF.to_owned(), "Description".to_owned()) {
        let subject = element
            .attrs
            .iter()
            .find_map(|(name, value)| (expanded(name, &namespaces, true).ok() == Some((RDF.to_owned(), "about".to_owned()))).then(|| value.clone()))
            .unwrap_or_default();
        subjects.insert(subject.clone());
        for (name, value) in &element.attrs {
            if name == "xmlns" || name.starts_with("xmlns:") {
                continue;
            }
            let (uri, local) = expanded(name, &namespaces, true)?;
            if uri == craft_xml::XML_NS {
                return Err(error("this RDF description uses an unsupported XML context"));
            }
            if uri == RDF {
                if local != "about" {
                    return Err(error("this RDF description uses an unsupported subject form"));
                }
                continue;
            }
            let mut property = El::new(name).with_text(value);
            bind_namespaces(&mut property, &namespaces);
            push_property(output, bytes, Property { key: (subject.clone(), uri, local), element: property })?;
        }
        for child in element.elements() {
            let own = scope(child, &namespaces);
            let (uri, local) = expanded(&child.name, &own, false)?;
            let mut property = child.clone();
            bind_namespaces(&mut property, &own);
            push_property(output, bytes, Property { key: (subject.clone(), uri, local), element: property })?;
        }
        if output.len() > MAX_PROPERTIES {
            return Err(error("the packet has too many properties"));
        }
    } else {
        // Rebuilding descriptions drops their ancestors. Do not silently discard inherited
        // language/base/space semantics, which can change relative RDF values.
        if element.attrs.iter().any(|(name, _)| expanded(name, &namespaces, true).is_ok_and(|(uri, _)| uri == craft_xml::XML_NS)) {
            return Err(error("this packet uses an unsupported inherited XML context"));
        }
        let is_rdf = name == (RDF.to_owned(), "RDF".to_owned());
        for child in element.elements() {
            properties(child, &namespaces, is_rdf, output, bytes, depth + 1, subjects)?;
        }
    }
    Ok(())
}

fn push_property(output: &mut Vec<Property>, bytes: &mut usize, property: Property) -> Result<()> {
    let total = charge_property(*bytes, &property.key.0, &property.element)?;
    if output.len() >= MAX_PROPERTIES {
        return Err(error("the packet has too many properties"));
    }
    *bytes = total;
    output.push(property);
    Ok(())
}

fn charge_property(bytes: usize, subject: &str, element: &El) -> Result<usize> {
    // Namespace inheritance can duplicate input strings; charge that expanded representation,
    // not just the original file bytes, before retaining another property.
    let cost = element.to_xml().len().checked_add(subject.len()).and_then(|n| n.checked_add(256)).ok_or_else(|| error("the packet is too large"))?;
    bytes.checked_add(cost).filter(|total| *total <= MAX_TEMPLATE_BYTES).ok_or_else(|| error("the expanded packet exceeds 4 MiB"))
}

/// The subject that holds each editable field, by the field's namespace and local name.
type FieldSubjects = BTreeMap<(String, String), String>;

#[derive(Default)]
struct ParsedPacket {
    properties: Vec<Property>,
    subject: String,
    fields: FieldSubjects,
    subjects: BTreeSet<String>,
}

fn parse_with_subject(packet: &str, editable: &impl Fn(&str, &str) -> bool) -> Result<ParsedPacket> {
    if packet.trim().is_empty() || packet.len() > MAX_TEMPLATE_BYTES {
        return Err(error("the XMP packet is empty or exceeds 4 MiB"));
    }
    let limits = craft_xml::Limits {
        max_input: MAX_TEMPLATE_BYTES,
        max_depth: 64,
        max_nodes: 32768,
        max_elements: 16384,
        max_attrs: 256,
        max_attrs_total: 32768,
    };
    // Opaque properties are kept from this read, so it keeps what an XML literal can hold.
    let options = craft_xml::Options { doctype: craft_xml::Doctype::Reject, pis: true, comments: true, ..craft_xml::Options::default() }
        .strict()
        .with_limits(limits);
    let raw = options.parse(packet.as_bytes()).map_err(|why| error(why.to_string()))?;
    let (mut uris, mut prefixes) = (BTreeSet::new(), BTreeSet::new());
    for element in std::iter::once(&raw).chain(raw.descendants()) {
        uris.extend(element.ns_decls().filter(|(_, uri)| !uri.is_empty()).map(|(_, uri)| uri.to_owned()));
        prefixes.extend(element.ns_decls().map(|(prefix, _)| prefix));
    }
    // Every element's scope is a copy of the bindings around it, so their number is bounded too.
    if uris.len() > 64
        || prefixes.len() > 128
        || prefixes.iter().map(|prefix| prefix.len()).sum::<usize>() > 8192
        || uris.iter().map(String::len).sum::<usize>() > 8192
    {
        return Err(error("the packet declares too many namespaces"));
    }
    let mut original = Vec::new();
    let mut subjects = BTreeSet::new();
    properties(&raw, &Namespaces::new(), false, &mut original, &mut 0, 0, &mut subjects)?;
    let bindings: Vec<_> = uris
        .into_iter()
        .enumerate()
        .map(|(index, uri)| {
            let prefix = match uri.as_str() {
                RDF => "rdf".to_owned(),
                craft_xml::XML_NS => "xml".to_owned(),
                "adobe:ns:meta/" => "x".to_owned(),
                "http://purl.org/dc/elements/1.1/" => "dc".to_owned(),
                "http://ns.adobe.com/photoshop/1.0/" => "photoshop".to_owned(),
                "http://ns.adobe.com/xap/1.0/rights/" => "xmpRights".to_owned(),
                "http://ns.adobe.com/xap/1.0/" => "xmp".to_owned(),
                _ => format!("templateNs{index}"),
            };
            (prefix, uri)
        })
        .collect();
    let names: Vec<_> = bindings.iter().map(|(prefix, uri)| (prefix.as_str(), uri.as_str())).collect();
    let canonical = craft_xml::Canonical::new(&names);
    let options =
        craft_xml::Options { doctype: craft_xml::Doctype::Reject, ..craft_xml::Options::canonical(&canonical) }.strict().with_limits(limits);
    let mut root = options.parse(packet.as_bytes()).map_err(|why| error(why.to_string()))?;
    for (prefix, uri) in &bindings {
        root.set_attr(&format!("xmlns:{prefix}"), uri);
    }
    // Only an RDF packet is a template; arbitrary well-formed XML must not clear metadata.
    fn has_rdf(node: &El, parent: &Namespaces, depth: usize) -> bool {
        if depth > 64 {
            return false;
        }
        let own = scope(node, parent);
        expanded(&node.name, &own, false).ok() == Some((RDF.to_owned(), "RDF".to_owned()))
            || node.elements().any(|child| has_rdf(child, &own, depth + 1))
    }
    if !has_rdf(&root, &Namespaces::new(), 0) {
        return Err(error("the file is not an XMP RDF packet"));
    }
    let mut result = Vec::new();
    properties(&root, &Namespaces::new(), false, &mut result, &mut 0, 0, &mut BTreeSet::new())?;
    if result.len() != original.len() {
        return Err(error("the packet's property context could not be retained"));
    }
    for (property, original) in result.iter_mut().zip(original) {
        if property.key != original.key {
            return Err(error("the packet's property context could not be retained"));
        }
        if !editable(&property.key.1, &property.key.2) {
            // Extension values can contain QNames whose schemas we do not know. Keep their
            // original El and namespace scope, including nested shadowing, instead of guessing
            // which strings need rewriting when the editable fields use canonical prefixes.
            property.element = original.element;
        }
    }
    // An empty or opaque sibling description must not hide the document's Basic fields.
    // Prefer the default subject when it has Basic properties, then the first one with any.
    let subject = if subjects.len() == 1 {
        subjects.first().cloned().unwrap_or_default()
    } else if result.iter().any(|property| property.key.0.is_empty() && editable(&property.key.1, &property.key.2)) {
        String::new()
    } else {
        result.iter().find(|property| editable(&property.key.1, &property.key.2)).map(|property| property.key.0.clone()).unwrap_or_default()
    };
    // A packet may spread the document's fields over several subjects. Each field is read from the
    // preferred subject, or from the first other one that has it.
    let mut fields = FieldSubjects::new();
    for Property { key: (about, uri, local), .. } in result.iter().filter(|property| property.key.0 == subject).chain(&result) {
        if editable(uri, local) {
            fields.entry((uri.clone(), local.clone())).or_insert_with(|| about.clone());
        }
    }
    Ok(ParsedPacket { properties: result, subject, fields, subjects })
}

/// Validate a complete packet before it can replace document metadata.
pub fn validate_template(packet: &str, editable: impl Fn(&str, &str) -> bool) -> Result<()> {
    parse_with_subject(packet, &editable).map(|_| ())
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ListKind {
    Sequence,
    Bag,
}

fn list_kind(property: &El) -> Option<(usize, ListKind, Namespaces)> {
    let namespaces = scope(property, &Namespaces::new());
    property.children.iter().enumerate().find_map(|(index, node)| {
        let Node::El(element) = node else { return None };
        let own = scope(element, &namespaces);
        let (uri, local) = expanded(&element.name, &own, false).ok()?;
        let kind = match (uri.as_str(), local.as_str()) {
            (RDF, "Seq") => ListKind::Sequence,
            (RDF, "Bag") => ListKind::Bag,
            _ => return None,
        };
        Some((index, kind, own))
    })
}

fn list_context<'a>(property: &'a El, list: &'a El) -> [Option<&'a str>; 3] {
    ["xml:lang", "xml:space", "xml:base"].map(|key| list.attr(key).or_else(|| property.attr(key)))
}

/// `bytes` counts the items copied by the whole merge, so repeated namespace bindings cannot outgrow the packet limit.
fn append_list(existing: &mut El, incoming: &El, bytes: &mut usize) -> Result<bool> {
    let Some((old_index, old_kind, old_bindings)) = list_kind(existing) else { return Ok(false) };
    let Some((new_index, new_kind, bindings)) = list_kind(incoming) else { return Ok(false) };
    if old_kind != new_kind {
        return Err(error("cannot append an RDF sequence and bag to each other"));
    }
    let Some(Node::El(new_list)) = incoming.children.get(new_index) else { return Ok(false) };
    let Some(Node::El(old_list)) = existing.children.get(old_index) else { return Ok(false) };
    // Moving a list item must not change the context it inherits. For base, compare
    // the two layers too: a relative list base is interpreted against its property.
    if list_context(existing, old_list) != list_context(incoming, new_list) || existing.attr("xml:base") != incoming.attr("xml:base") {
        return Err(error("cannot append lists with different inherited XML context"));
    }
    // The destination already declares the rest.
    let missing: Namespaces =
        bindings.iter().filter(|(prefix, uri)| old_bindings.get(*prefix) != Some(*uri)).map(|(prefix, uri)| (prefix.clone(), uri.clone())).collect();
    let Some(Node::El(old_list)) = existing.children.get_mut(old_index) else { return Ok(false) };
    for child in &new_list.children {
        let mut child = child.clone();
        if let Node::El(element) = &mut child {
            bind_namespaces(element, &missing);
            // An absent default binding is not in the map. Moving the item under a
            // destination default namespace would change its unprefixed XML values.
            if !bindings.contains_key("") && old_bindings.get("").is_some_and(|uri| !uri.is_empty()) && !element.has_attr("xmlns") {
                element.set_attr("xmlns", "");
            }
            *bytes = charge_property(*bytes, "", element)?;
        }
        old_list.children.push(child);
    }
    Ok(true)
}

/// Routing for a complete template applied to an existing packet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum TemplateMode {
    /// Ignore the base packet.
    ReplaceAll,
    /// Replace only matching properties.
    ReplaceMatching,
    /// Append RDF Seq and Bag entries; replace other matching properties.
    Append,
}

/// Apply a template using the caller's editable expanded-name predicate.
/// The base is not read in Replace All mode. Other modes require a valid RDF packet.
/// For a document without metadata, pass an empty RDF packet (with its RDF namespace
/// declared); the app adapter creates such a packet before merging.
pub fn merge_template(base: &str, template: &str, mode: TemplateMode, editable: impl Fn(&str, &str) -> bool) -> Result<String> {
    let ParsedPacket { properties: incoming, subjects, .. } = parse_with_subject(template, &editable)?;
    let ParsedPacket { properties: mut merged, subject, fields, subjects: mut output_subjects } =
        if mode == TemplateMode::ReplaceAll { Default::default() } else { parse_with_subject(base, &editable)? };
    // A single-subject template describes the receiving document. Preserve explicit
    // relationships in multi-subject templates and keep Replace All independent of the base.
    let retarget = mode != TemplateMode::ReplaceAll && subjects.len() == 1;
    let mut expanded = 0usize;
    if !retarget {
        output_subjects.extend(subjects);
    }
    let mut copied = 0usize;
    let mut seen = BTreeSet::new();
    let mut list_destinations = BTreeSet::new();
    for mut property in incoming {
        if retarget {
            retarget_field(&mut property, &fields, &subject, &mut expanded)?;
        }
        // Replace the base at most once. The first eligible list stays the destination
        // for later compatible lists, but later scalar and opaque statements remain distinct.
        let first = seen.insert(property.key.clone());
        if mode == TemplateMode::Append
            && (first || list_destinations.contains(&property.key))
            && let Some(existing) = merged.iter_mut().find(|old| old.key == property.key && list_kind(&old.element).is_some())
            && append_list(&mut existing.element, &property.element, &mut copied)?
        {
            list_destinations.insert(property.key);
            continue;
        }
        if first {
            merged.retain(|old| old.key != property.key);
        }
        if mode == TemplateMode::Append && list_kind(&property.element).is_some() {
            list_destinations.insert(property.key.clone());
        }
        merged.push(property);
    }
    if mode != TemplateMode::ReplaceAll && !subject.is_empty() {
        // Replacing a property must not promote a later sibling to the document subject.
        merged.sort_by_key(|property| property.key.0 != subject);
    }
    let packet = packet(merged, output_subjects)?;
    validate_template(&packet, editable)?;
    Ok(packet)
}

fn push_description(output: &mut String, description: &El, closing: &str) -> Result<()> {
    let xml = description.to_xml();
    if output.len().checked_add(xml.len()).and_then(|len| len.checked_add(closing.len())).is_none_or(|len| len > MAX_TEMPLATE_BYTES) {
        return Err(error("the resulting XMP packet exceeds 4 MiB"));
    }
    output.push_str(&xml);
    Ok(())
}

fn packet(properties: impl IntoIterator<Item = Property>, mut empty_subjects: BTreeSet<String>) -> Result<String> {
    // Match the XML writer's envelope while bounding the accumulated output before
    // the next property is appended. Only one description is serialized at a time.
    const OPEN: &str = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">";
    const CLOSE: &str = "</rdf:RDF></x:xmpmeta>";
    let mut properties = properties.into_iter().peekable();
    if properties.peek().is_none() && empty_subjects.is_empty() {
        let rdf = El::new("rdf:RDF").with_attr("xmlns:rdf", RDF);
        return Ok(El::new("x:xmpmeta").with_attr("xmlns:x", "adobe:ns:meta/").with_child(rdf).to_xml());
    }
    let mut output = OPEN.to_owned();
    let mut expanded = 0usize;
    for (index, Property { key: (subject, _, _), element }) in properties.enumerate() {
        if index >= MAX_PROPERTIES {
            return Err(error("the packet has too many properties"));
        }
        expanded = charge_property(expanded, &subject, &element)?;
        // Separate descriptions keep each property's inherited namespace bindings independent.
        empty_subjects.remove(&subject);
        let description = El::new("rdf:Description").with_attr("rdf:about", subject).with_child(element);
        push_description(&mut output, &description, CLOSE)?;
    }
    for subject in empty_subjects {
        push_description(&mut output, &El::new("rdf:Description").with_attr("rdf:about", subject), CLOSE)?;
    }
    output.push_str(CLOSE);
    Ok(output)
}

/// Moves a property to the subject that holds its field, or to the preferred one when none does.
fn retarget_field(property: &mut Property, fields: &FieldSubjects, preferred: &str, bytes: &mut usize) -> Result<()> {
    let (_, uri, local) = &property.key;
    let subject = fields.get(&(uri.clone(), local.clone())).map_or(preferred, String::as_str).to_owned();
    *bytes = bytes.checked_add(subject.len()).filter(|size| *size <= MAX_TEMPLATE_BYTES).ok_or_else(|| error("the expanded packet exceeds 4 MiB"))?;
    property.key.0 = subject;
    Ok(())
}

/// Whether the property is the one its field is read from.
fn holds_field(property: &Property, fields: &FieldSubjects) -> bool {
    let (about, uri, local) = &property.key;
    fields.get(&(uri.clone(), local.clone())) == Some(about)
}

/// A parsed template packet and its selected document subject.
pub struct TemplatePacket {
    properties: Vec<Property>,
    subject: String,
    fields: FieldSubjects,
    subjects: BTreeSet<String>,
}

impl TemplatePacket {
    /// Parse a packet, preferring subjects with fields selected by the expanded-name predicate.
    /// Selected fields are rewritten with canonical prefixes, so select only plain text fields:
    /// a value that is itself a qualified name would lose the binding of its prefix.
    pub fn parse(source: &str, editable: impl Fn(&str, &str) -> bool) -> Result<Self> {
        let ParsedPacket { properties, subject, fields, subjects } = parse_with_subject(source, &editable)?;
        Ok(Self { properties, subject, fields, subjects })
    }

    /// Subject selected by parsing, as an RDF about value.
    pub fn subject(&self) -> &str {
        &self.subject
    }

    /// Serialize only the selected fields for the app's metadata writer, each from the preferred
    /// subject or, when that has none, from the first other subject that does.
    /// If requested, use the default RDF subject for that isolated packet. The result must also pass the template reader.
    pub fn selected_xml(&self, use_default_subject: bool, editable: impl Fn(&str, &str) -> bool) -> Result<String> {
        let selected = packet(
            self.properties.iter().filter(|property| holds_field(property, &self.fields)).map(|property| {
                let mut key = property.key.clone();
                if use_default_subject {
                    key.0.clear();
                }
                Property { key, element: property.element.clone() }
            }),
            BTreeSet::new(),
        )?;
        validate_template(&selected, editable)?;
        Ok(selected)
    }

    /// Replace the selected fields, preserving opaque properties and other subjects' values.
    /// A field the replacement leaves out is removed from every subject, so no other value takes its place.
    /// The replacement must be a complete packet with at most one subject and only selected fields.
    pub fn replace_selected(self, replacement: &str, editable: impl Fn(&str, &str) -> bool) -> Result<String> {
        let Self { mut properties, subject, fields, subjects: base_subjects } = self;
        let ParsedPacket { properties: replacements, fields: replaced, subjects, .. } = parse_with_subject(replacement, &editable)?;
        if subjects.len() > 1 {
            return Err(error("replacement describes more than one RDF subject"));
        }
        if replacements.iter().any(|p| !editable(&p.key.1, &p.key.2)) {
            return Err(error("replacement contains a property outside the selected fields"));
        }
        properties.retain(|property| {
            let (_, uri, local) = &property.key;
            !editable(uri, local) || (replaced.contains_key(&(uri.clone(), local.clone())) && !holds_field(property, &fields))
        });
        let mut expanded = 0usize;
        for mut property in replacements {
            retarget_field(&mut property, &fields, &subject, &mut expanded)?;
            properties.push(property);
        }
        if !subject.is_empty() {
            properties.sort_by_key(|property| property.key.0 != subject);
        }
        let output = packet(properties, base_subjects)?;
        validate_template(&output, editable)?;
        Ok(output)
    }
}

enum Level {
    Outside,
    Rdf,
    Description(String),
    Property,
}

struct Open {
    namespaces: Namespaces,
    level: Level,
    /// Where the element starts when it is cut out.
    cut: Option<usize>,
}

/// Enters an element: its namespace scope, expanded name (not looked up inside a property, which is opaque) and level.
fn enter(element: &El, parent: Option<&Open>) -> Result<(Namespaces, (String, String), Level)> {
    if let Some(Open { level: Level::Property, .. }) = parent {
        return Ok((Namespaces::new(), Default::default(), Level::Property));
    }
    let empty = Namespaces::new();
    let namespaces = scope(element, parent.map_or(&empty, |open| &open.namespaces));
    let name = expanded(&element.name, &namespaces, false)?;
    let level = match parent.map(|open| &open.level) {
        Some(Level::Rdf) => {
            let about =
                element.attrs.iter().find(|(name, _)| expanded(name, &namespaces, true).is_ok_and(|(uri, local)| uri == RDF && local == "about"));
            Level::Description(about.map(|(_, about)| about.clone()).unwrap_or_default())
        }
        Some(Level::Description(_)) => Level::Property,
        _ if name.0 == RDF && name.1 == "RDF" => Level::Rdf,
        _ => Level::Outside,
    };
    Ok((namespaces, name, level))
}

/// The byte range of an attribute in a well-formed start tag, with the white space before it.
fn attr_span(tag: &str, wanted: &str) -> Option<std::ops::Range<usize>> {
    let bytes = tag.as_bytes();
    let space = |at: &mut usize| {
        while bytes.get(*at).is_some_and(u8::is_ascii_whitespace) {
            *at += 1;
        }
    };
    let mut at = tag.find(|c: char| c.is_ascii_whitespace())?;
    loop {
        let from = at;
        space(&mut at);
        let start = at;
        at += tag.get(at..)?.find(|c: char| c == '=' || c.is_ascii_whitespace())?;
        let name = tag.get(start..at)?;
        space(&mut at);
        at += 1; // the equals sign
        space(&mut at);
        let quote = char::from(*bytes.get(at)?);
        at += 1;
        at += tag.get(at..)?.find(quote)? + 1;
        if name == wanted {
            return Some(from..at);
        }
    }
}

/// The replacement's descriptions, moved to `subject` with their contents as written.
fn descriptions_as_written(replacement: &str, subject: &str) -> Result<String> {
    let mut output = String::new();
    let mut stack: Vec<Open> = Vec::new();
    let mut open = None;
    let mut events = craft_xml::Options::default().strict().events(replacement.as_bytes());
    while let Some(event) = events.next().map_err(|why| error(why.to_string()))? {
        let span = events.span();
        match event {
            craft_xml::Event::Start { name, attrs } => {
                let element = El { name, attrs, children: Vec::new() };
                let (namespaces, _, level) = enter(&element, stack.last())?;
                if matches!(level, Level::Description(_)) {
                    let mut description = El::new(&element.name).with_attr("xmlns:rdf", RDF).with_attr("rdf:about", subject);
                    for (name, value) in &element.attrs {
                        if name != "xmlns:rdf" && !expanded(name, &namespaces, true).is_ok_and(|(uri, _)| uri == RDF) {
                            description.set_attr(name, value);
                        }
                    }
                    let tag = description.to_xml();
                    output.push_str(tag.strip_suffix("/>").ok_or_else(|| error("invalid replacement description"))?.trim_end());
                    output.push('>');
                    open = Some((span.end, element.name));
                }
                stack.push(Open { namespaces, level, cut: None });
            }
            craft_xml::Event::End { .. } => {
                if let Some(Open { level: Level::Description(_), .. }) = stack.pop()
                    && let Some((start, name)) = open.take()
                {
                    // An empty element ends where it starts.
                    output.push_str(replacement.get(start..span.start).unwrap_or_default());
                    output.push_str(&format!("</{name}>"));
                }
            }
            _ => {}
        }
    }
    Ok(output)
}

/// Replace `changed` fields (namespace and local name) in the packet's own text, keeping every other byte.
/// The new values come from `replacement`, a complete packet whose descriptions declare the namespaces they use, with
/// `rdf` as the RDF prefix. A changed field it leaves out is removed from every subject. New values go to the preferred
/// subject. The packet's `rdf:RDF` element must have an end tag.
pub fn edit_in_place(source: &str, changed: &[(&str, &str)], replacement: &str, editable: impl Fn(&str, &str) -> bool) -> Result<String> {
    let ParsedPacket { subject, fields, .. } = parse_with_subject(source, &editable)?;
    let ParsedPacket { fields: replaced, .. } = parse_with_subject(replacement, &editable)?;
    let cuts = |(uri, local): &(String, String), about: &str| {
        let key = (uri.clone(), local.clone());
        changed.contains(&(uri.as_str(), local.as_str())) && (!replaced.contains_key(&key) || fields.get(&key).is_some_and(|holder| holder == about))
    };
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    let (mut before_named, mut rdf_end) = (None, None);
    // Event spans start after a UTF-8 byte-order mark; the edits are in the stored text.
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    let offset = source.len() - text.len();
    let mut events = craft_xml::Options::default().strict().events(text.as_bytes());
    while let Some(event) = events.next().map_err(|why| error(why.to_string()))? {
        let span = events.span();
        let span = span.start + offset..span.end + offset;
        match event {
            craft_xml::Event::Start { name, attrs } => {
                let element = El { name, attrs, children: Vec::new() };
                let (namespaces, name, level) = enter(&element, stack.last())?;
                let mut cut = None;
                if let Level::Description(about) = &level {
                    if !subject.is_empty() && *about == subject {
                        // Ahead of its siblings, so the packet keeps its preferred subject.
                        before_named.get_or_insert(span.start);
                    }
                    let tag = source.get(span.clone()).ok_or_else(|| error("invalid XML span"))?;
                    for (name, _) in &element.attrs {
                        if expanded(name, &namespaces, true).is_ok_and(|key| cuts(&key, about))
                            && let Some(found) = attr_span(tag, name)
                        {
                            edits.push((span.start + found.start..span.start + found.end, String::new()));
                        }
                    }
                } else if let Some(Open { level: Level::Description(about), .. }) = stack.last()
                    && cuts(&name, about)
                {
                    cut = Some(span.start);
                }
                stack.push(Open { namespaces, level, cut });
            }
            craft_xml::Event::End { .. } => {
                let open = stack.pop().ok_or_else(|| error("invalid XML nesting"))?;
                if let Some(start) = open.cut {
                    edits.push((start..span.end, String::new()));
                }
                if matches!(open.level, Level::Rdf) && source.get(span.clone()).is_some_and(|tag| tag.starts_with("</")) {
                    rdf_end = Some(span.start);
                }
            }
            _ => {}
        }
    }
    let at = before_named.or(rdf_end).ok_or_else(|| error("the packet has no place for new properties"))?;
    edits.push((at..at, descriptions_as_written(replacement, &subject)?));
    edits.sort_by_key(|(span, _)| (span.start, span.end));
    let mut output = String::with_capacity(source.len());
    let mut end = 0;
    for (span, new) in &edits {
        output.push_str(source.get(end..span.start).ok_or_else(|| error("invalid or overlapping XML spans"))?);
        output.push_str(new);
        end = span.end;
    }
    output.push_str(source.get(end..).ok_or_else(|| error("invalid XML span"))?);
    validate_template(&output, editable)?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Original synthetic packets; URNs and labels are invented for these tests.
    fn editable(uri: &str, local: &str) -> bool {
        uri == "urn:example:basic" && local == "title"
    }

    fn rdf(body: &str) -> String {
        format!(r#"<rdf:RDF xmlns:rdf="{RDF}" xmlns:b="urn:example:basic">{body}</rdf:RDF>"#)
    }

    #[test]
    fn edit_leaves_opaque_prefixes_and_other_subjects_intact() -> Result<()> {
        let before = rdf(
            r#"<rdf:Description rdf:about="side" xmlns:tag="urn:example:other"><tag:title>tag:name</tag:title></rdf:Description><rdf:Description rdf:about="document"><b:title>Old title</b:title></rdf:Description>"#,
        );
        let parsed = TemplatePacket::parse(&before, editable)?;
        assert_eq!(parsed.subject(), "document");
        let selected = parsed.selected_xml(true, editable)?;
        assert!(selected.contains("Old title") && !selected.contains("tag:name"));
        let replacement = rdf(r#"<rdf:Description><b:title>New title</b:title></rdf:Description>"#);
        let output = parsed.replace_selected(&replacement, editable)?;
        assert!(output.contains("rdf:about=\"side\"") && output.contains("xmlns:tag=\"urn:example:other\"") && output.contains("tag:name"));
        let parsed = TemplatePacket::parse(&output, editable)?;
        assert_eq!(parsed.subject(), "document");
        let selected = parsed.selected_xml(false, editable)?;
        assert!(selected.contains("New title") && !selected.contains("Old title"));
        Ok(())
    }

    #[test]
    fn append_keeps_list_order_and_maps_single_subject_to_base() -> Result<()> {
        for list in ["Seq", "Bag"] {
            let base = rdf(&format!(
                r#"<rdf:Description rdf:about="document"><b:title>Title</b:title><b:list><rdf:{list}><rdf:li>First</rdf:li></rdf:{list}></b:list></rdf:Description>"#
            ));
            let incoming = rdf(&format!(
                r#"<rdf:Description rdf:about="template"><b:list><rdf:{list}><rdf:li>Second</rdf:li></rdf:{list}></b:list></rdf:Description>"#
            ));
            let appended = merge_template(&base, &incoming, TemplateMode::Append, editable)?;
            assert!(matches!((appended.find("First"), appended.find("Second")), (Some(a), Some(b)) if a < b));
            assert!(!appended.contains("rdf:about=\"template\""));
            let matching = merge_template(&base, &incoming, TemplateMode::ReplaceMatching, editable)?;
            assert!(!matching.contains("First") && matching.contains("Second") && matching.contains("Title"));
            let all = merge_template("not RDF", &incoming, TemplateMode::ReplaceAll, editable)?;
            assert!(all.contains("rdf:about=\"template\"") && !all.contains("Title"));
        }
        Ok(())
    }

    #[test]
    fn individually_valid_packets_can_exceed_the_combined_budget() {
        let payload = "x".repeat(MAX_TEMPLATE_BYTES / 2);
        let base = rdf(&format!("<rdf:Description><b:old>{payload}</b:old></rdf:Description>"));
        let incoming = rdf(&format!("<rdf:Description><b:title>{payload}</b:title></rdf:Description>"));
        assert!(validate_template(&base, editable).is_ok());
        assert!(validate_template(&incoming, editable).is_ok());
        assert!(merge_template(&base, &incoming, TemplateMode::ReplaceMatching, editable).is_err());
        let parsed = TemplatePacket::parse(&base, editable).expect("valid base");
        assert!(parsed.replace_selected(&incoming, editable).is_err());
    }

    #[test]
    fn an_empty_rdf_packet_can_receive_a_template() -> Result<()> {
        let empty = rdf("");
        let template = rdf("<rdf:Description><b:title>New title</b:title></rdf:Description>");
        let output = merge_template(&empty, &template, TemplateMode::Append, editable)?;
        assert!(output.contains("New title"));
        Ok(())
    }

    #[test]
    fn append_preserves_the_default_namespace_of_xml_list_values() -> Result<()> {
        let base = rdf(
            r#"<rdf:Description><b:list xmlns="urn:example:default"><rdf:Seq><rdf:li rdf:parseType="Literal"><value>First</value></rdf:li></rdf:Seq></b:list></rdf:Description>"#,
        );
        let template = rdf(
            r#"<rdf:Description><b:list><rdf:Seq><rdf:li rdf:parseType="Literal"><value>Second</value></rdf:li></rdf:Seq></b:list></rdf:Description>"#,
        );
        let output = merge_template(&base, &template, TemplateMode::Append, editable)?;
        let parsed = TemplatePacket::parse(&output, editable)?;
        let property = &parsed.properties[0].element;
        let (index, _, bindings) = list_kind(property).expect("merged list");
        let Node::El(list) = &property.children[index] else { panic!("expected a list") };
        let mut values = Vec::new();
        for item in list.elements() {
            let item_scope = scope(item, &bindings);
            let value = item.elements().next().expect("literal value");
            let value_scope = scope(value, &item_scope);
            values.push((value.text().into_owned(), value_scope.get("").cloned().unwrap_or_default()));
        }
        assert_eq!(values, [("First".to_owned(), "urn:example:default".to_owned()), ("Second".to_owned(), String::new())]);
        Ok(())
    }

    #[test]
    fn appended_items_declare_only_the_namespaces_their_new_list_lacks() -> Result<()> {
        let base = rdf(r#"<rdf:Description><b:list><rdf:Bag><rdf:li>First</rdf:li></rdf:Bag></b:list></rdf:Description>"#);
        let same = rdf(r#"<rdf:Description><b:list><rdf:Bag><rdf:li>Second</rdf:li></rdf:Bag></b:list></rdf:Description>"#);
        let other = same.replace("<b:list>", "<b:list xmlns:extra=\"urn:example:extra\">");
        assert!(!merge_template(&base, &same, TemplateMode::Append, |_, _| false)?.contains("<rdf:li xmlns"));
        assert!(merge_template(&base, &other, TemplateMode::Append, |_, _| false)?.contains("<rdf:li xmlns:extra=\"urn:example:extra\">Second"));
        Ok(())
    }

    #[test]
    fn append_refuses_different_inherited_language() {
        let base = rdf(r#"<rdf:Description><b:list xml:lang="en"><rdf:Bag><rdf:li>Hello</rdf:li></rdf:Bag></b:list></rdf:Description>"#);
        let template = rdf(r#"<rdf:Description><b:list><rdf:Bag xml:lang="fr"><rdf:li>Bonjour</rdf:li></rdf:Bag></b:list></rdf:Description>"#);
        assert!(merge_template(&base, &template, TemplateMode::Append, editable).is_err());
    }

    #[test]
    fn merge_keeps_repeated_values_in_original_order() -> Result<()> {
        let base = rdf("<rdf:Description><b:item>Old</b:item></rdf:Description>");
        let template = rdf("<rdf:Description><b:item>First</b:item><b:item>Second</b:item></rdf:Description>");
        for mode in [TemplateMode::ReplaceAll, TemplateMode::ReplaceMatching, TemplateMode::Append] {
            let result = merge_template(&base, &template, mode, editable)?;
            assert!(matches!((result.find("First"), result.find("Second")), (Some(a), Some(b)) if a < b));
            assert!(!result.contains("Old"));
        }
        Ok(())
    }

    #[test]
    fn replace_selected_refuses_separate_subjects() -> Result<()> {
        let base = rdf("<rdf:Description><b:title>Old</b:title></rdf:Description>");
        let template = rdf(
            r#"<rdf:Description rdf:about="one"><b:title>First</b:title></rdf:Description><rdf:Description rdf:about="two"><b:title>Second</b:title></rdf:Description>"#,
        );
        assert!(TemplatePacket::parse(&base, editable)?.replace_selected(&template, editable).is_err());
        Ok(())
    }

    #[test]
    fn an_empty_sibling_still_makes_a_template_multi_subject() -> Result<()> {
        let base = rdf(r#"<rdf:Description rdf:about="base"><b:title>Old</b:title></rdf:Description>"#);
        let template = rdf(r#"<rdf:Description rdf:about="template"><b:title>New</b:title></rdf:Description><rdf:Description rdf:about="empty"/>"#);
        let result = merge_template(&base, &template, TemplateMode::ReplaceMatching, editable)?;
        assert!(result.contains("rdf:about=\"base\"") && result.contains("rdf:about=\"template\""));
        Ok(())
    }

    #[test]
    fn mixed_list_kinds_are_not_appended() {
        for (old, new) in [("Seq", "Bag"), ("Bag", "Seq")] {
            let base = rdf(&format!("<rdf:Description><b:list><rdf:{old}><rdf:li>First</rdf:li></rdf:{old}></b:list></rdf:Description>"));
            let template = rdf(&format!("<rdf:Description><b:list><rdf:{new}><rdf:li>Second</rdf:li></rdf:{new}></b:list></rdf:Description>"));
            assert!(merge_template(&base, &template, TemplateMode::Append, editable).is_err());
        }
    }

    #[test]
    fn empty_subjects_survive_merge_and_selected_replacement() -> Result<()> {
        let base = rdf(r#"<rdf:Description rdf:about="document"><b:title>Old</b:title></rdf:Description><rdf:Description rdf:about="empty-base"/>"#);
        let template =
            rdf(r#"<rdf:Description rdf:about="document"><b:title>New</b:title></rdf:Description><rdf:Description rdf:about="empty-template"/>"#);
        assert!(merge_template(&base, &template, TemplateMode::ReplaceMatching, editable)?.contains("rdf:about=\"empty-template\""));
        assert!(merge_template(&base, &template, TemplateMode::ReplaceMatching, editable)?.contains("rdf:about=\"empty-base\""));
        assert!(merge_template(&base, &template, TemplateMode::ReplaceAll, editable)?.contains("rdf:about=\"empty-template\""));
        let replacement = rdf("<rdf:Description><b:title>Replacement</b:title></rdf:Description>");
        assert!(TemplatePacket::parse(&base, editable)?.replace_selected(&replacement, editable)?.contains("rdf:about=\"empty-base\""));
        Ok(())
    }

    #[test]
    fn later_compatible_lists_extend_the_same_destination_without_dropping_scalars() -> Result<()> {
        let base = rdf("<rdf:Description><b:list><rdf:Seq><rdf:li>First</rdf:li></rdf:Seq></b:list><b:other>Untouched</b:other></rdf:Description>");
        let template = rdf(
            "<rdf:Description><b:list><rdf:Seq><rdf:li>Second</rdf:li></rdf:Seq></b:list><b:list>Literal</b:list><b:list><rdf:Seq><rdf:li>Third</rdf:li></rdf:Seq></b:list></rdf:Description>",
        );
        let output = merge_template(&base, &template, TemplateMode::Append, editable)?;
        assert_eq!(output.matches("<rdf:Seq").count(), 1);
        assert!(matches!((output.find("First"), output.find("Second"), output.find("Third")), (Some(a), Some(b), Some(c)) if a < b && b < c));
        assert!(output.contains("Literal") && output.contains("Untouched"));
        Ok(())
    }

    #[test]
    fn first_incoming_list_becomes_the_append_destination_without_a_base_list() -> Result<()> {
        let mut list_counts = Vec::new();
        for (base_body, scalar) in [("", ""), ("<rdf:Description><b:unrelated>Keep</b:unrelated></rdf:Description>", "<b:list>Literal</b:list>")] {
            let base = rdf(base_body);
            let template = rdf(&format!(
                "<rdf:Description>{scalar}<b:list><rdf:Seq><rdf:li>First</rdf:li></rdf:Seq></b:list><b:list><rdf:Seq><rdf:li>Second</rdf:li></rdf:Seq></b:list></rdf:Description>"
            ));
            let output = merge_template(&base, &template, TemplateMode::Append, editable)?;
            list_counts.push(output.matches("<rdf:Seq").count());
            assert!(matches!((output.find("First"), output.find("Second")), (Some(a), Some(b)) if a < b));
            if !scalar.is_empty() {
                assert!(output.contains("Literal") && output.contains("Keep"));
            }
            let replaced = merge_template(&base, &template, TemplateMode::ReplaceMatching, editable)?;
            assert_eq!(replaced.matches("<rdf:Seq").count(), 2);
        }
        assert_eq!(list_counts, [1, 1], "both empty and scalar-first templates have one destination");
        Ok(())
    }

    #[test]
    fn append_finds_the_base_list_behind_a_scalar_of_the_same_name() -> Result<()> {
        let base = rdf("<rdf:Description><b:list>Literal</b:list><b:list><rdf:Seq><rdf:li>First</rdf:li></rdf:Seq></b:list></rdf:Description>");
        let template = rdf("<rdf:Description><b:list><rdf:Seq><rdf:li>Second</rdf:li></rdf:Seq></b:list></rdf:Description>");
        let output = merge_template(&base, &template, TemplateMode::Append, editable)?;
        assert!(matches!((output.find("First"), output.find("Second")), (Some(a), Some(b)) if a < b));
        Ok(())
    }

    #[test]
    fn an_edit_keeps_comments_and_instructions_of_opaque_literals() -> Result<()> {
        let literal = "<?p keep?><!-- keep -->text";
        let base = rdf(&format!(r#"<rdf:Description><b:title>Old</b:title><b:raw rdf:parseType="Literal">{literal}</b:raw></rdf:Description>"#));
        let replacement = rdf("<rdf:Description><b:title>New</b:title></rdf:Description>");
        assert!(TemplatePacket::parse(&base, editable)?.replace_selected(&replacement, editable)?.contains(literal));
        Ok(())
    }

    fn two_fields(uri: &str, local: &str) -> bool {
        uri == "urn:example:basic" && matches!(local, "title" | "author")
    }

    #[test]
    fn fields_spread_over_subjects_read_edit_and_clear_as_one_document() -> Result<()> {
        let base = rdf(
            r#"<rdf:Description rdf:about="old" b:author="Author"><b:title>Hidden</b:title><b:raw>Keep</b:raw></rdf:Description><rdf:Description rdf:about=""><b:title>Title</b:title></rdf:Description>"#,
        );
        let shown = |packet: &str| TemplatePacket::parse(packet, two_fields)?.selected_xml(true, two_fields);
        assert!(shown(&base)?.contains("Author") && shown(&base)?.contains("Title") && !shown(&base)?.contains("Hidden"));
        let author = rdf("<rdf:Description><b:author>Author</b:author></rdf:Description>");
        let edited = rdf("<rdf:Description><b:title>New</b:title><b:author>Author</b:author></rdf:Description>");
        let uri = "urn:example:basic";
        for output in [
            TemplatePacket::parse(&base, two_fields)?.replace_selected(&author, two_fields)?,
            edit_in_place(&base, &[(uri, "title")], &rdf(""), two_fields)?,
        ] {
            assert!(!output.contains("Hidden") && !output.contains("Title"), "a cleared field shows no other subject's value");
            assert!(output.contains("Author") && output.contains("Keep"));
        }
        for output in [
            TemplatePacket::parse(&base, two_fields)?.replace_selected(&edited, two_fields)?,
            edit_in_place(&base, &[(uri, "title")], &edited, two_fields)?,
        ] {
            let shown = shown(&output)?;
            assert!(shown.contains("New") && shown.contains("Author") && !shown.contains("Title"));
            assert!(output.contains("Hidden") && output.contains("Keep"));
        }
        Ok(())
    }

    #[test]
    fn an_edit_in_place_changes_only_the_named_fields_text() -> Result<()> {
        let kept = "<!-- note --><b:raw a='1' >  x </b:raw>";
        let base =
            format!("\u{feff}{}", rdf(&format!(r#"<rdf:Description rdf:about = "doc"  b:title = 'Old' b:other="é">{kept}</rdf:Description>"#)));
        let new = rdf("<rdf:Description xmlns:b=\"urn:example:basic\"><b:title>New</b:title></rdf:Description>");
        let output = edit_in_place(&base, &[("urn:example:basic", "title")], &new, editable)?;
        assert!(output.contains(&format!(r#"<rdf:Description rdf:about = "doc" b:other="é">{kept}</rdf:Description>"#)));
        assert_eq!(output.replace(r#"<rdf:Description xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" rdf:about="doc" xmlns:b="urn:example:basic"><b:title>New</b:title></rdf:Description>"#, "").len() + "  b:title = 'Old'".len(), base.len());
        assert!(edit_in_place(&output, &[("urn:example:basic", "title")], &rdf(""), editable).is_ok_and(|cleared| !cleared.contains("New")));
        Ok(())
    }
}
