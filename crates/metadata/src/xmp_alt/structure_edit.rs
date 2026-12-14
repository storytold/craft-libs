//! Typed, original-index edits of an existing RDF structure array.

use std::collections::HashSet;

use crate::XmpError;

use super::{
    Element, NamedAttribute, Patch, RDF, XML, XMLNS, XmpAltStep, alt_container, append_patch, attribute, children, default_patch, escape_text,
    invalid, node, plain_wrapper, property_attribute, property_node, scan, simple_value, splice, structure, text_patch, unique, validate_text,
};

const MAX_EDITS: usize = 1024;
const MAX_FIELDS: usize = 128;
const MAX_DATA: usize = 4 * 1024 * 1024;

/// A namespace-qualified property name, independent of the packet's prefixes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct XmpName {
    namespace: String,
    local: String,
}

impl XmpName {
    /// Construct a data-property name. XML/RDF control namespaces are not fields.
    pub fn new(namespace: impl Into<String>, local: impl Into<String>) -> Result<Self, XmpError> {
        let name = Self { namespace: namespace.into(), local: local.into() };
        if name.namespace.is_empty()
            || name.namespace.len() > 4096
            || name.namespace.chars().any(char::is_whitespace)
            || matches!(name.namespace.as_str(), RDF | XML | XMLNS)
        {
            return Err(invalid("invalid XMP data namespace"));
        }
        validate_text(&name.namespace)?;
        let mut chars = name.local.bytes();
        if name.local.len() > 256
            || !chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
            || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
        {
            return Err(invalid("invalid XMP field local name"));
        }
        Ok(name)
    }
}

/// The expected RDF array type; an unexpected type is never silently converted.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum XmpArrayKind {
    Bag,
    Seq,
}

impl XmpArrayKind {
    fn local(self) -> &'static str {
        match self {
            Self::Bag => "Bag",
            Self::Seq => "Seq",
        }
    }
}

/// Validated data rather than caller-supplied XML.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum XmpFieldData {
    Text(String),
    TextSequence(Vec<String>),
    /// Edit only x-default, retaining every translation and supported qualifier.
    DefaultText(Option<String>),
    Remove,
}

/// One field update or field of an inserted structure.
#[derive(Clone, Debug)]
pub struct XmpStructField {
    name: XmpName,
    data: XmpFieldData,
}

impl XmpStructField {
    pub fn new(name: XmpName, data: XmpFieldData) -> Self {
        Self { name, data }
    }
}

/// All indices refer to the input packet, never to a partially edited array.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum XmpStructEdit {
    SetField {
        row: usize,
        field: XmpStructField,
    },
    /// Insert before an original row; the original length appends. Order is retained.
    Insert {
        before: usize,
        fields: Vec<XmpStructField>,
    },
    Remove {
        row: usize,
    },
}

fn array(nodes: &[Element], property: usize, kind: XmpArrayKind) -> Result<&Element, XmpError> {
    let parent = node(nodes, property)?;
    plain_wrapper(parent)?;
    if parent.attributes.iter().any(property_attribute) || attribute(parent, RDF, "nodeID").is_some() {
        return Err(invalid("conflicting XMP array property attributes"));
    }
    let id = unique(children(nodes, parent).filter(|(_, n)| n.is(RDF, kind.local())).map(|(id, _)| id))?;
    if parent.children.len() != 1 {
        return Err(invalid("ambiguous XMP structure array"));
    }
    let array = node(nodes, id)?;
    plain_wrapper(array)?;
    if array.attributes.iter().any(property_attribute) || attribute(array, RDF, "nodeID").is_some() {
        return Err(invalid("conflicting XMP array container attributes"));
    }
    if children(nodes, array).any(|(_, n)| !n.is(RDF, "li")) {
        return Err(invalid("invalid XMP structure array item"));
    }
    Ok(array)
}

fn field_xml(packet: &str, field: &XmpStructField) -> Result<String, XmpError> {
    let name = &field.name;
    let content = match &field.data {
        XmpFieldData::Text(value) => escape_text(packet, value)?,
        XmpFieldData::TextSequence(values) => {
            let mut content = String::from("<rdf:Seq>");
            for value in values {
                content.push_str(&format!("<rdf:li>{}</rdf:li>", escape_text(packet, value)?));
            }
            content.push_str("</rdf:Seq>");
            content
        }
        XmpFieldData::DefaultText(Some(value)) => {
            format!("<rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt>", escape_text(packet, value)?)
        }
        XmpFieldData::DefaultText(None) => "<rdf:Alt/>".into(),
        XmpFieldData::Remove => return Err(invalid("removed field cannot be inserted")),
    };
    Ok(format!("<f:{} xmlns:f=\"{}\" xmlns:rdf=\"{RDF}\">{content}</f:{}>", name.local, escape_text(packet, &name.namespace)?, name.local))
}

fn data_size(field: &XmpStructField) -> Result<usize, XmpError> {
    // Charge structural/item overhead too: a million empty strings must not be free.
    let mut size = field.name.namespace.len().saturating_add(field.name.local.len()).saturating_add(256);
    let values: &[String] = match &field.data {
        XmpFieldData::Text(value) => std::slice::from_ref(value),
        XmpFieldData::TextSequence(values) if values.len() <= MAX_EDITS => values,
        XmpFieldData::TextSequence(_) => return Err(XmpError::TooComplex),
        XmpFieldData::DefaultText(Some(value)) => std::slice::from_ref(value),
        _ => &[],
    };
    for value in values {
        validate_text(value)?;
        size = size.checked_add(value.len()).and_then(|n| n.checked_add(128)).filter(|n| *n <= MAX_DATA).ok_or(XmpError::TooComplex)?;
    }
    Ok(size)
}

fn field_target<'a>(nodes: &'a [Element], row: usize, name: &XmpName) -> Result<(Option<usize>, Option<&'a NamedAttribute>), XmpError> {
    let outer = node(nodes, row)?;
    let parent = structure(nodes, row)?;
    if outer.start != parent.start && attribute(outer, &name.namespace, &name.local).is_some() {
        return Err(invalid("field on outer XMP structure wrapper"));
    }
    let attr = attribute(parent, &name.namespace, &name.local);
    let mut matches = children(nodes, parent).filter(|(_, n)| n.is(&name.namespace, &name.local));
    let found = matches.next().map(|(id, _)| id);
    if matches.next().is_some() || (found.is_some() && attr.is_some()) {
        return Err(invalid("ambiguous XMP structure field"));
    }
    Ok((found, attr))
}

fn sequence_patches(packet: &str, nodes: &[Element], property: usize, values: &[String], patches: &mut Vec<Patch>) -> Result<(), XmpError> {
    let seq = array(nodes, property, XmpArrayKind::Seq)?;
    // Validate all old members before any splice, including members removed below.
    for &id in &seq.children {
        simple_value(nodes, id)?;
    }
    for (index, &id) in seq.children.iter().enumerate() {
        let item = node(nodes, id)?;
        if let Some(value) = values.get(index) {
            if let Some(patch) = text_patch(packet, simple_value(nodes, id)?, value)? {
                patches.push(patch);
            }
        } else {
            patches.push(Patch { start: item.start, end: item.end, value: String::new() });
        }
    }
    let mut added = String::new();
    for value in values.iter().skip(seq.children.len()) {
        added.push_str(&format!("<rdf:li xmlns:rdf=\"{RDF}\">{}</rdf:li>", escape_text(packet, value)?));
    }
    if !added.is_empty() {
        patches.push(append_patch(packet, seq, seq.close, added)?);
    }
    Ok(())
}

fn set_field(
    packet: &str,
    nodes: &[Element],
    row: usize,
    field: &XmpStructField,
    patches: &mut Vec<Patch>,
    added: &mut String,
) -> Result<(), XmpError> {
    let (found, attr) = field_target(nodes, row, &field.name)?;
    if let Some(attr) = attr {
        let patch = match &field.data {
            XmpFieldData::Remove => Some(Patch { start: attr.whole_start, end: attr.whole_end, value: String::new() }),
            XmpFieldData::Text(value) if value == &attr.value => None,
            XmpFieldData::Text(value) => {
                Some(Patch { start: attr.start, end: attr.end, value: escape_text(packet, value)?.replace('\n', "&#10;").replace('\t', "&#9;") })
            }
            _ => return Err(invalid("attribute field is not the requested XMP type")),
        };
        if let Some(patch) = patch {
            patches.push(patch);
        }
    } else if let Some(id) = found {
        match &field.data {
            XmpFieldData::Remove => {
                let target = node(nodes, id)?;
                patches.push(Patch { start: target.start, end: target.end, value: String::new() });
            }
            XmpFieldData::Text(value) => {
                if let Some(patch) = text_patch(packet, simple_value(nodes, id)?, value)? {
                    patches.push(patch);
                }
            }
            XmpFieldData::DefaultText(value) => {
                if let Some(patch) = default_patch(packet, nodes, alt_container(nodes, id)?, value.as_deref())? {
                    patches.push(patch);
                }
            }
            XmpFieldData::TextSequence(values) => sequence_patches(packet, nodes, id, values, patches)?,
        }
    } else if !matches!(&field.data, XmpFieldData::Remove | XmpFieldData::DefaultText(None)) {
        added.push_str(&field_xml(packet, field)?);
    }
    Ok(())
}

/// Atomically edit one existing Bag/Seq of RDF structures using original row indices.
///
/// Untargeted rows, languages, qualifiers and unknown fields retain their bytes. New
/// fields/rows are typed data with local namespace bindings. A missing array belongs
/// to the existing typed writer, not this API. Malformed, ambiguous or unsupported
/// targeted RDF shapes fail before returning any changed packet. A field cannot be
/// changed twice, nor changed in a removed row. Inserts at one position retain order.
/// Limits: 1,024 operations, 128 fields per inserted row, 4 MiB aggregate field data plus charged structural overhead,
/// and the existing 8 MiB packet/64-level/200,000-element scanner limits.
pub fn edit_xmp_struct_array(packet: &str, path: &[XmpAltStep<'_>], kind: XmpArrayKind, edits: &[XmpStructEdit]) -> Result<String, XmpError> {
    if edits.len() > MAX_EDITS {
        return Err(XmpError::TooComplex);
    }
    let nodes = scan(packet)?;
    let array = array(&nodes, property_node(&nodes, path)?, kind)?;
    validate_edits(array.children.len(), edits)?;
    let mut patches = Vec::new();
    // Group added fields so even a self-closing structure expands only once.
    let mut additions = std::collections::BTreeMap::<usize, String>::new();
    let mut inserts = std::collections::BTreeMap::<usize, String>::new();
    for edit in edits {
        match edit {
            XmpStructEdit::Remove { row } => {
                let id = *array.children.get(*row).ok_or_else(|| invalid("invalid original XMP row"))?;
                structure(&nodes, id)?;
                let target = node(&nodes, id)?;
                patches.push(Patch { start: target.start, end: target.end, value: String::new() });
            }
            XmpStructEdit::SetField { row, field } => {
                let id = *array.children.get(*row).ok_or_else(|| invalid("invalid original XMP row"))?;
                set_field(packet, &nodes, id, field, &mut patches, additions.entry(id).or_default())?;
            }
            XmpStructEdit::Insert { before, fields } => {
                let content = inserts.entry(*before).or_default();
                content.push_str(&format!("<rdf:li xmlns:rdf=\"{RDF}\" rdf:parseType=\"Resource\">"));
                for field in fields {
                    content.push_str(&field_xml(packet, field)?);
                }
                content.push_str("</rdf:li>");
            }
        }
    }
    for (id, content) in additions {
        if !content.is_empty() {
            let target = structure(&nodes, id)?;
            patches.push(append_patch(packet, target, target.close, content)?);
        }
    }
    for (before, content) in inserts {
        let at = match array.children.get(before) {
            Some(&id) => node(&nodes, id)?.start,
            None => array.close,
        };
        patches.push(append_patch(packet, array, at, content)?);
    }
    let output = splice(packet, patches)?;
    let checked = scan(&output)?;
    array_check(&checked, path, kind)?;
    Ok(output)
}

fn validate_edits(length: usize, edits: &[XmpStructEdit]) -> Result<(), XmpError> {
    let mut removed = HashSet::new();
    let mut changed = HashSet::new();
    let mut data = 0usize;
    for edit in edits {
        match edit {
            XmpStructEdit::Remove { row } => {
                if *row >= length || !removed.insert(*row) {
                    return Err(invalid("invalid or repeated original XMP row removal"));
                }
            }
            XmpStructEdit::SetField { row, field } => {
                if *row >= length || !changed.insert((*row, field.name.clone())) {
                    return Err(invalid("invalid or repeated original XMP field edit"));
                }
                data = data.checked_add(data_size(field)?).filter(|n| *n <= MAX_DATA).ok_or(XmpError::TooComplex)?;
            }
            XmpStructEdit::Insert { before, fields } => {
                if *before > length || fields.len() > MAX_FIELDS {
                    return Err(invalid("invalid XMP row insertion"));
                }
                let mut names = HashSet::new();
                for field in fields {
                    if !names.insert(&field.name) || matches!(&field.data, XmpFieldData::Remove) {
                        return Err(invalid("ambiguous inserted XMP fields"));
                    }
                    data = data.checked_add(data_size(field)?).filter(|n| *n <= MAX_DATA).ok_or(XmpError::TooComplex)?;
                }
            }
        }
        if data > MAX_DATA {
            return Err(XmpError::TooComplex);
        }
    }
    if changed.iter().any(|(row, _)| removed.contains(row)) {
        return Err(invalid("cannot edit a removed XMP row"));
    }
    Ok(())
}

fn array_check(nodes: &[Element], path: &[XmpAltStep<'_>], kind: XmpArrayKind) -> Result<(), XmpError> {
    array(nodes, property_node(nodes, path)?, kind)?;
    Ok(())
}
