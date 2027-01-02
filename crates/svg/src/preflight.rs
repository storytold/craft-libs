//! Decode and validate SVG/SVGZ text before a caller hands it to a renderer.
//!
//! This boundary has no dependency on an SVG renderer. It decodes the file's text encoding and
//! bounded gzip container, then checks entity expansion, attribute work, XML structure, node
//! count and nesting depth.

use std::borrow::Cow;

use crate::guard::EntityAllowance;

/// Limits for decoding and validating one SVG document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Bytes of source text, also the largest unpacked SVGZ.
    pub bytes: usize,
    /// Deepest XML element nesting (the root alone is 1).
    pub depth: usize,
    /// Total bytes entities may expand to.
    pub entity_bytes: usize,
    /// Refuse a doctype entity containing markup.
    pub refuse_entity_markup: bool,
    /// Attributes on one element.
    pub attributes: usize,
    /// Sum of squared attribute counts across the document, and the steps for its namespaces
    /// ([`crate::guard::too_wide`]).
    pub attribute_work: usize,
    /// Maximum XML nodes after entity expansion.
    pub xml_nodes: u32,
    /// Accept a document type declaration; `false` refuses any `<!DOCTYPE`.
    pub allow_dtd: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            bytes: 64 << 20,
            depth: 256,
            entity_bytes: crate::guard::MAX_ENTITY_EXPANSION,
            refuse_entity_markup: false,
            attributes: crate::guard::MAX_ATTRIBUTES,
            attribute_work: crate::guard::MAX_ATTRIBUTE_WORK,
            xml_nodes: 4_000_000,
            allow_dtd: true,
        }
    }
}

/// Why an SVG's text or XML could not be read within `Limits`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The bytes are too large, corrupt SVGZ, nested SVGZ, or invalid text encoding.
    #[error(transparent)]
    Text(#[from] crate::svgz::Error),
    /// Entity references expand past the configured limit, or are too many for the entities declared.
    #[error("the SVG's entities expand to too much text or are referred to too often")]
    Entities,
    /// A doctype entity contains markup and is refused by the caller's policy.
    #[error("the SVG's document type declares an entity holding markup, which isn't supported")]
    EntityMarkup,
    /// XML element nesting exceeds the configured limit.
    #[error("the SVG's elements are nested more than {0} levels deep")]
    TooDeep(usize),
    /// Attribute count, or the total work of attributes and namespaces, exceeds the configured limit.
    #[error("an element of the SVG has more than {0} attributes, or its elements have too many attributes and namespaces in all")]
    TooWide(usize),
    /// The XML is malformed or exceeds the node limit.
    #[error("invalid SVG XML: {0}")]
    Xml(String),
}

/// Decodes SVG or SVGZ text and checks the XML against `limits`.
pub fn text<'a>(bytes: &'a [u8], limits: &Limits) -> Result<Cow<'a, str>, Error> {
    let text = crate::svgz::text(bytes, limits.bytes)?;
    parse_text(&text, limits)?;
    Ok(text)
}

/// Parses already-decoded SVG text and checks it against `limits`.
pub fn parse_text<'a>(svg: &'a str, limits: &Limits) -> Result<roxmltree::Document<'a>, Error> {
    parse_text_with_depth(svg, limits).map(|(xml, _, _)| xml)
}

/// [`parse_text`], with the source nesting: the deepest element nesting (markup entities count
/// ten times) and the deepest stack of open elements (a self-closing leaf opens none).
pub fn parse_text_with_depth<'a>(svg: &'a str, limits: &Limits) -> Result<(roxmltree::Document<'a>, usize, usize), Error> {
    parse_text_within(svg, limits, &mut Allowance::new(limits)).map_err(|refusal| match refusal {
        Refusal::Own(error) | Refusal::Shared(error) => error,
    })
}

/// What reading one or more documents may still cost. The SVG documents embedded in a drawing
/// share one, so that many small ones can't do together what one file may not.
#[derive(Debug)]
pub(crate) struct Allowance {
    entities: EntityAllowance,
    attribute_work: usize,
    xml_nodes: u32,
    #[cfg(feature = "tree-core")]
    pub(crate) styles: crate::tree::StyleAllowance,
}

impl Allowance {
    /// As much as one document may cost under `limits`.
    pub(crate) fn new(limits: &Limits) -> Self {
        Allowance {
            entities: EntityAllowance::new(limits.entity_bytes),
            attribute_work: limits.attribute_work,
            xml_nodes: limits.xml_nodes,
            #[cfg(feature = "tree-core")]
            styles: crate::tree::StyleAllowance::new(),
        }
    }
}

/// Why [`parse_text_within`] did not read a document.
#[derive(Debug)]
pub(crate) enum Refusal<E> {
    /// It is over a limit on its own, or malformed.
    Own(E),
    /// The documents before it left too little of the allowance. On its own it is within the limits
    /// checked so far, except perhaps those on nodes and on selector tests: reading stops at what is
    /// left of them.
    Shared(E),
}

/// The comments and processing instructions before the document type of `svg`, its XML declaration
/// among them. Every `<` in it when something else comes first, such as an XML declaration with a
/// `?>` in a quoted value.
fn prolog_items(svg: &str) -> usize {
    let mut rest = svg.trim_start_matches('\u{feff}').trim_start();
    let mut items = 0;
    loop {
        let after = if let Some(comment) = rest.strip_prefix("<!--") {
            comment.split_once("-->")
        } else {
            rest.strip_prefix("<?").and_then(|instruction| instruction.split_once("?>"))
        };
        let Some((_, after)) = after else {
            return if rest.starts_with("<!DOCTYPE") { items } else { svg.matches('<').count() };
        };
        rest = after.trim_start();
        items += 1;
    }
}

/// [`parse_text_with_depth`], with what the reader does also taken from `left`, which other
/// documents may share.
pub(crate) fn parse_text_within<'a>(
    svg: &'a str,
    limits: &Limits,
    left: &mut Allowance,
) -> Result<(roxmltree::Document<'a>, usize, usize), Refusal<Error>> {
    if svg.len() > limits.bytes {
        return Err(Refusal::Own(Error::Text(crate::svgz::Error::TooLarge(limits.bytes))));
    }
    if limits.refuse_entity_markup && crate::guard::entity_holds_markup(svg) {
        return Err(Refusal::Own(Error::EntityMarkup));
    }
    let Some(cost) = EntityAllowance::new(limits.entity_bytes).cost(svg) else { return Err(Refusal::Own(Error::Entities)) };
    // The depth first: the attribute work keeps the namespaces of every element it is in.
    let prescan = crate::guard::prescan(svg, limits.depth);
    if prescan.too_deep {
        return Err(Refusal::Own(Error::TooDeep(limits.depth)));
    }
    let Some(attribute_work) = crate::guard::document_attribute_work(svg, limits.attributes, limits.attribute_work) else {
        return Err(Refusal::Own(Error::TooWide(limits.attributes)));
    };
    // Only now: a document refused above has had nothing expanded, nor has one whose document type
    // the reader refuses.
    let Some(attribute_work_left) = left.attribute_work.checked_sub(attribute_work) else {
        return Err(Refusal::Shared(Error::TooWide(limits.attributes)));
    };
    if limits.allow_dtd && !left.entities.spend(cost) {
        return Err(Refusal::Shared(Error::Entities));
    }
    let nodes_limit = limits.xml_nodes.min(left.xml_nodes);
    let options = roxmltree::ParsingOptions { allow_dtd: limits.allow_dtd, nodes_limit, ..Default::default() };
    let xml = roxmltree::Document::parse_with_options(svg, options);
    // A reader that refuses the document type has read no element.
    if !matches!(xml, Err(roxmltree::Error::DtdDetected)) {
        left.attribute_work = attribute_work_left;
    }
    let nodes = match &xml {
        Ok(xml) => xml.descendants().count(),
        Err(roxmltree::Error::NodesLimitReached) => usize::MAX,
        // The reader doesn't say how many it built before any other error, so they count at most.
        // Up to the document type: the document itself, and the comments and instructions.
        Err(roxmltree::Error::DtdDetected) => prolog_items(svg).saturating_add(1),
        // The document itself, and an element or the like and the text after it for each `<`. A
        // reference to markup adds more: less than a node for each byte it expands to.
        Err(_) => {
            let expanded = if crate::guard::entity_holds_markup(svg) { cost.bytes() } else { 0 };
            svg.matches('<').count().saturating_mul(2).saturating_add(1).saturating_add(expanded)
        }
    };
    left.xml_nodes -= u32::try_from(nodes).unwrap_or(u32::MAX).min(nodes_limit);
    let xml = xml.map_err(|error| {
        let refused = Error::Xml(error.to_string());
        if matches!(error, roxmltree::Error::NodesLimitReached) && nodes_limit < limits.xml_nodes {
            Refusal::Shared(refused)
        } else {
            Refusal::Own(refused)
        }
    })?;
    Ok((xml, prescan.depth, prescan.open_depth))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsed_tree_reports_source_nesting_depth() -> Result<(), Error> {
        let limits = Limits { depth: 4, ..Default::default() };
        let (document, depth, open_depth) = parse_text_with_depth("<svg><g><path/></g></svg>", &limits)?;
        assert!(document.root_element().has_tag_name("svg"));
        // Every element is a level (svg, g, path); a self-closing leaf opens none (svg, g).
        assert_eq!(depth, 3);
        assert_eq!(open_depth, 2);
        let simple = parse_text("<svg/>", &limits)?;
        assert!(simple.root_element().has_tag_name("svg"));
        Ok(())
    }

    #[test]
    fn source_depth_and_xml_errors_keep_their_specific_kind() {
        let shallow = Limits { depth: 1, ..Default::default() };
        assert!(matches!(parse_text_with_depth("<svg><g></g></svg>", &shallow), Err(Error::TooDeep(1))));

        let normal = Limits::default();
        assert!(matches!(parse_text_with_depth("<svg><g></svg>", &normal), Err(Error::Xml(_))));
    }

    #[test]
    fn a_document_type_is_refused_only_when_the_limits_say_so() {
        let svg = r#"<!DOCTYPE svg [<!ENTITY a "x">]><svg>&a;</svg>"#;
        assert!(parse_text(svg, &Limits::default()).is_ok());
        assert!(matches!(parse_text(svg, &Limits { allow_dtd: false, ..Default::default() }), Err(Error::Xml(_))));
    }
}
