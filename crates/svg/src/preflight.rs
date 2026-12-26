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
    /// Sum of squared attribute counts across the document.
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
    /// Attribute count or total attribute work exceeds the configured limit.
    #[error("an element of the SVG has more than {0} attributes, or its elements have too many in all")]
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
    parse_text_within(svg, limits, &mut EntityAllowance::new(limits.entity_bytes))
}

/// [`parse_text_with_depth`], with the entity references also taken from `entities`, which other
/// documents may share.
pub(crate) fn parse_text_within<'a>(
    svg: &'a str,
    limits: &Limits,
    entities: &mut EntityAllowance,
) -> Result<(roxmltree::Document<'a>, usize, usize), Error> {
    if svg.len() > limits.bytes {
        return Err(Error::Text(crate::svgz::Error::TooLarge(limits.bytes)));
    }
    if limits.refuse_entity_markup && crate::guard::entity_holds_markup(svg) {
        return Err(Error::EntityMarkup);
    }
    let Some(cost) = EntityAllowance::new(limits.entity_bytes).cost(svg) else { return Err(Error::Entities) };
    if crate::guard::too_wide(svg, limits.attributes, limits.attribute_work) {
        return Err(Error::TooWide(limits.attributes));
    }
    let prescan = crate::guard::prescan(svg, limits.depth);
    if prescan.too_deep {
        return Err(Error::TooDeep(limits.depth));
    }
    // Only now: a document refused above has had nothing expanded, nor has one whose document type
    // the reader refuses.
    if limits.allow_dtd && !entities.spend(cost) {
        return Err(Error::Entities);
    }
    let options = roxmltree::ParsingOptions { allow_dtd: limits.allow_dtd, nodes_limit: limits.xml_nodes, ..Default::default() };
    let xml = roxmltree::Document::parse_with_options(svg, options).map_err(|e| Error::Xml(e.to_string()))?;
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
