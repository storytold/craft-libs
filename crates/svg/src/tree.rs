//! The full SVG parser: usvg, behind one bounded entry point.
//!
//! usvg (re-exported as [`usvg`]) turns an SVG into a tree with styles resolved, `use` expanded,
//! text laid out and units converted. It is the parser every Craft app that reads SVG in full
//! shares, at the one version this crate pins; apps take it from here and not as a dependency of
//! their own, so they also share the checks it needs. usvg trusts its input more than a file
//! from anywhere deserves: it unpacks SVGZ with no limit, expands entities with no total limit,
//! and converts the tree by recursion, a few stack frames an element, so a small hostile file
//! can exhaust memory or overflow the stack (an abort, not an error).
//!
//! [`parse`] is the entry point: the bytes of an SVG or SVGZ file and [`Limits`] in, a
//! [`usvg::Tree`] out. It runs, in order: [`crate::svgz::text`] (bounded unpacking, encodings),
//! [`crate::guard::entities_expand_past`], [`crate::guard::prescan`] (nesting in the text),
//! [`crate::guard::too_wide`] (attributes of an element, and attributes and namespaces in all),
//! [`height`] (nesting with references followed, as usvg walks them), then usvg.
//! `image_resolver` (with the `tree` feature) bounds the SVG documents embedded in `<image>` data URLs the same way.
//! [`draw`] bounds what drawing a tree with resvg allocates.
//!
//! Stack: usvg uses about 15 kB of stack for each level of nesting (measured natively by
//! VectorCraft). [`Limits::tree_depth`] levels, times one more than [`Limits::embedded_depth`], must
//! fit the stack of the thread that calls [`parse`]: the default of 256 needs a thread with
//! 16 MB or so, and a 1 MB stack takes a depth of about 34.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Bound;
#[cfg(feature = "tree")]
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
#[cfg(feature = "tree")]
use std::sync::{Arc, Mutex, PoisonError, Weak};

pub use usvg;

use crate::cascade::{Cascade, Slots};
use crate::href::href;
use crate::paths::{MAX_CSS_SELECTOR_CHECKS, is_for_screen, parse_stylesheets};
use crate::preflight::{Allowance, Refusal};
use crate::selector_index::{Key, SelectorIndex};
use crate::{guard, svgz};

pub mod document;
pub mod draw;
#[cfg(feature = "tree-render")]
mod image_href;
mod nesting;
pub mod primitive;
mod sheets;
#[cfg(feature = "tree-render")]
mod validated;
use nesting::{Nesting, References};
use sheets::Sheets;
#[cfg(feature = "tree-render")]
pub use validated::ValidatedImageResolver;

/// What one import may use. The defaults suit a desktop app that parses on a thread with a
/// large stack (see the module text).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Bytes of the document, unpacked if it is SVGZ.
    pub bytes: usize,
    /// How deep the XML elements may nest (the root alone is 1).
    pub depth: usize,
    /// Maximum depth usvg may create after following references such as `<use>`, patterns,
    /// clip paths, masks and markers (the root alone is 1). Choose this for the stack available
    /// to the parsing thread; usvg conversion recurses after this preflight.
    pub tree_depth: usize,
    /// Bytes the document type's entity references may expand to in all. The SVG documents embedded
    /// in `<image>` data URLs may expand to as much again, all of them together. One left out after
    /// its entities were expanded, such as for its [`Limits::tree_depth`], still counts.
    pub entity_bytes: usize,
    /// Refuse a document type that declares an entity holding markup, instead of counting what
    /// it expands to ([`guard::entity_holds_markup`]).
    pub refuse_entity_markup: bool,
    /// Attributes one element may have ([`guard::too_wide`]).
    pub attributes: usize,
    /// The sum over all elements of their attribute count squared and the steps for their
    /// namespaces ([`guard::too_wide`]). The SVG documents embedded in `<image>` data URLs may come to as much again, all of them together.
    pub attribute_work: usize,
    /// Nodes the XML may hold once entities are expanded. The SVG documents embedded in `<image>`
    /// data URLs may hold as many again, all of them together.
    pub xml_nodes: u32,
    /// Accept a document type declaration; `false` refuses any `<!DOCTYPE`.
    pub allow_dtd: bool,
    /// Bytes of all SVG documents embedded in `<image>` data URLs, unpacked, for
    /// `image_resolver`.
    pub embedded_bytes: usize,
    /// SVG documents embedded inside one another, for `image_resolver`.
    pub embedded_depth: usize,
    /// Cumulative raster decode pixels for a drawing. usvg sends each data-URL
    /// resolution separately, so repeated uses normally spend a separate charge.
    /// The legacy resolver can share a charge for the same live input allocation.
    pub embedded_raster_pixels: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            bytes: 64 << 20,
            depth: 256,
            tree_depth: 256,
            entity_bytes: guard::MAX_ENTITY_EXPANSION,
            refuse_entity_markup: false,
            attributes: guard::MAX_ATTRIBUTES,
            attribute_work: guard::MAX_ATTRIBUTE_WORK,
            xml_nodes: 4_000_000,
            allow_dtd: true,
            embedded_bytes: 32 << 20,
            embedded_depth: 4,
            embedded_raster_pixels: 24_000_000,
        }
    }
}

/// Why a file was not parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// Too large, a damaged or nested SVGZ, or text in no encoding SVG files use.
    #[error(transparent)]
    Text(#[from] svgz::Error),
    /// Entity references expand past the limit, or are too many for the entities declared.
    #[error("the SVG's entities expand to too much text or are referred to too often")]
    Entities,
    #[error("the SVG's document type declares an entity holding markup, which isn't supported")]
    EntityMarkup,
    /// Elements nest deeper than this many levels, references followed.
    #[error("the SVG's elements are nested more than {0} levels deep")]
    TooDeep(usize),
    /// An element has more than this many attributes, or all elements together have too many
    /// attributes and namespaces.
    #[error("an element of the SVG has more than {0} attributes, or its elements have too many attributes and namespaces in all")]
    TooWide(usize),
    /// Style sheets with too many selectors to match with this many elements, with more rules and
    /// declarations than usvg's parser keeps, or with too many parts to put in order. Also over all the
    /// SVG documents embedded in one drawing.
    #[error("the SVG's style sheet can't be checked: {0}")]
    Stylesheet(String),
    #[error("invalid SVG: {0}")]
    Xml(String),
    /// usvg's own error.
    #[error("invalid SVG: {0}")]
    Parse(String),
    /// The root viewport is missing or has dimensions this SVG helper cannot preserve.
    #[error("invalid SVG root viewport: {0}")]
    Viewport(String),
    /// The rewritten SVG would exceed the caller's output byte budget.
    #[error("rewritten SVG exceeds {0} bytes")]
    OutputTooLarge(usize),
}

/// The SVG text of the bytes of an SVG or SVGZ file, checked against `limits`: what [`parse`]
/// hands usvg. For a caller that edits the text before it parses ([`parse_text`]).
pub fn text<'a>(bytes: &'a [u8], limits: &Limits) -> Result<Cow<'a, str>, Error> {
    let text = svgz::text(bytes, limits.bytes)?;
    check_text(&text, limits, None)?;
    Ok(text)
}

/// The checks of [`text`] for SVG text the caller already holds and gives to [`usvg`] itself. They hold for this usvg:
/// one older than 0.48 takes `xlink:href` before a plain `href`, so it can nest deeper than `limits` say.
/// The rules of `style_sheet`, the caller's own (`usvg::Options::style_sheet`), count with the drawing's.
/// All of them may have 4,000,000 rules and declarations, also when the options of the caller's usvg set another limit.
pub fn check_text(svg: &str, limits: &Limits, style_sheet: Option<&str>) -> Result<(), Error> {
    let checked = preflight(svg, limits)?;
    check_styles(&checked.xml, style_sheet, Styles::Alone(checked.styles_left(limits.style_parts_limit())))
}

/// The tree of an SVG or SVGZ file, within `limits`. `options` are usvg's: fonts, the default
/// size, and the image resolver (`image_resolver` unless the caller reads linked files).
pub fn parse(bytes: &[u8], limits: &Limits, options: &usvg::Options<'_>) -> Result<usvg::Tree, Error> {
    parse_text(&svgz::text(bytes, limits.bytes)?, limits, options)
}

/// [`parse`] for SVG text the caller already holds.
pub fn parse_text(svg: &str, limits: &Limits, options: &usvg::Options<'_>) -> Result<usvg::Tree, Error> {
    preflight(svg, limits)?.parse(options)
}

/// Read the root SVG's unitless width and height without constructing a rendering tree.
///
/// Lengths with units, percentages, missing dimensions, and non-SVG roots return `Ok(None)`;
/// malformed or over-limit XML returns the same bounded parsing error as [`parse_text`].
pub fn root_unitless_size(svg: &str, limits: &Limits) -> Result<Option<(f64, f64)>, Error> {
    let checked = preflight(svg, limits)?;
    let root = checked.xml.root_element();
    if root.tag_name().name() != "svg" {
        return Ok(None);
    }
    let Some((width, height)) =
        root.attribute("width").and_then(|value| value.parse::<f64>().ok()).zip(root.attribute("height").and_then(|value| value.parse::<f64>().ok()))
    else {
        return Ok(None);
    };
    Ok(Some((width, height)))
}

/// One element child of the root `<svg>`, as [`Preflight::top_level_parts`] reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TopLevelPart<'a> {
    /// The element's `class` attribute.
    pub class: Option<&'a str>,
    /// The element's byte span in the source.
    pub span: std::ops::Range<usize>,
    /// Whether the element is shared by every part (`defs` and `style`).
    pub shared: bool,
    /// Descendant class attributes outside shared definitions and style subtrees.
    pub descendant_classes: Vec<&'a str>,
}

/// SVG text after shared byte, entity, attribute, XML and expansion-depth checks.
/// Keep it opaque so consumers use the same checked tree and don't reparse XML locally.
pub struct Preflight<'s> {
    #[cfg(feature = "tree-render")]
    limits: Limits,
    xml: roxmltree::Document<'s>,
    depth: usize,
    /// [`height`]: the nesting usvg converts, references followed.
    #[cfg_attr(not(feature = "tree"), expect(dead_code, reason = "only the embedded-image resolver reads it"))]
    height: usize,
    /// What measuring the height left, for the selectors of the caller's own style sheet.
    selectors: SelectorWork,
}

impl Preflight<'_> {
    /// What the style sheets of this document on its own, with the caller's, may still cost when usvg keeps `limit`
    /// rules and declarations.
    fn styles_left(&self, limit: usize) -> StyleAllowance {
        StyleAllowance { limit, selectors: self.selectors, ..StyleAllowance::new() }
    }

    /// The checked elements in document order, starting with the root, with their parsed attributes.
    pub fn elements(&self) -> impl Iterator<Item = roxmltree::Node<'_, '_>> {
        self.xml.descendants().filter(roxmltree::Node::is_element)
    }

    /// The root `<svg>`'s element children in document order (text and comments skipped): `class` attribute, byte
    /// span, and `shared` for `defs` and `style`.
    pub fn top_level_parts(&self) -> Vec<TopLevelPart<'_>> {
        self.xml
            .root_element()
            .children()
            .filter(roxmltree::Node::is_element)
            .map(|part| TopLevelPart {
                class: part.attribute("class"),
                span: part.range(),
                shared: matches!(part.tag_name().name(), "defs" | "style"),
                descendant_classes: part
                    .descendants()
                    .filter(|node| *node != part && node.is_element())
                    .filter(|node| !node.ancestors().any(|ancestor| ancestor.is_element() && matches!(ancestor.tag_name().name(), "defs" | "style")))
                    .filter_map(|node| node.attribute("class"))
                    .collect(),
            })
            .collect()
    }

    /// The deepest stack of open source elements, before references are followed; a
    /// self-closing leaf opens no level (`<svg><g><path/></g></svg>` is 2).
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// The SVG elements in the document that the parsed tree leaves out, by name and count,
    /// sorted by name: animation, scripts, embedded HTML and media, and text when this build
    /// converts no text (neither `tree-text` nor `tree-render`). For an import's "not imported" notes.
    pub fn unsupported_elements(&self) -> Vec<(&'static str, usize)> {
        const SVG_NS: &str = "http://www.w3.org/2000/svg";
        let mut counts: std::collections::BTreeMap<&'static str, usize> = std::collections::BTreeMap::new();
        for node in self.xml.descendants().filter(roxmltree::Node::is_element) {
            if !matches!(node.tag_name().namespace(), None | Some(SVG_NS)) {
                continue;
            }
            if let Some(name) = UNSUPPORTED.iter().copied().find(|name| *name == node.tag_name().name()) {
                *counts.entry(name).or_default() += 1;
            }
        }
        counts.into_iter().collect()
    }

    /// Converts this already-checked XML into the configured usvg tree.
    ///
    /// [`Error::Stylesheet`] when its style sheets and the one in `options` hold more rules and declarations than the
    /// parser keeps, instead of a tree with styles missing, or too many parts to put in order, or are too large for
    /// this many elements. The parser keeps 4,000,000, or as many as the `max_style_parts` of `options` says in the
    /// copy of usvg in `vendor/usvg`.
    pub fn parse(self, options: &usvg::Options<'_>) -> Result<usvg::Tree, Error> {
        check_styles(&self.xml, options.style_sheet.as_deref(), Styles::Alone(self.styles_left(options.style_parts_limit())))?;
        self.convert(options)
    }

    /// [`Preflight::parse`] once [`check_styles`] has passed.
    fn convert(self, options: &usvg::Options<'_>) -> Result<usvg::Tree, Error> {
        usvg::Tree::from_xmltree(&self.xml, options).map_err(|e| Error::Parse(e.to_string()))
    }

    /// [`Self::parse`] with each `stroke-width` attribute that is a plain number multiplied by `factor`.
    ///
    /// The style sheets are matched against the widths of the source, so a rule for `[stroke-width='2']` still takes
    /// the elements it took. Widths with a unit, widths that a style sheet or a `style` attribute sets, and attributes
    /// with a namespace prefix are not multiplied, and a width whose product is not a finite number stays as it is. The
    /// limits hold for the source: the scaled drawing is not measured against [`Limits::bytes`] again.
    pub fn parse_with_scaled_strokes(self, options: &usvg::Options<'_>, factor: f32) -> Result<usvg::Tree, Error> {
        check_styles(&self.xml, options.style_sheet.as_deref(), Styles::Alone(self.styles_left(options.style_parts_limit())))?;
        let scaled = self.scaled_strokes(factor);
        // The checked text again with a few attributes more, so with the document type and the nodes it was allowed.
        let reader = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
        let xml = roxmltree::Document::parse_with_options(&scaled, reader).map_err(|e| Error::Xml(e.to_string()))?;
        usvg::Tree::from_xmltree(&xml, options).map_err(|e| Error::Parse(e.to_string()))
    }

    /// The source with the scaled width in each `stroke-width` attribute that is a plain number, and before it the
    /// attribute of the source in a namespace of its own. A selector takes an element's first attribute of a local
    /// name, whatever its namespace, and usvg reads no property from a namespace that is not SVG's.
    fn scaled_strokes(&self, factor: f32) -> String {
        let source = self.xml.input_text();
        // A name that the source has neither as a prefix nor in the namespace of another `stroke-width`, which character
        // references may spell.
        let digits = |rest: &str| rest.split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse::<usize>().ok());
        let mut taken: HashSet<usize> = source.split("source").skip(1).filter_map(digits).collect();
        for attribute in self.xml.descendants().flat_map(|node| node.attributes()).filter(|a| a.name() == "stroke-width") {
            taken.extend(attribute.namespace().and_then(|uri| uri.strip_prefix("urn:craft:source")).and_then(digits));
        }
        let name = format!("source{}", (0..).find(|n| !taken.contains(n)).unwrap_or_default());

        // By place: the elements of an entity referred to twice are written once, and stand before the root.
        let mut edits = BTreeMap::new();
        // One declaration, after the root's tag name. On each element it would have the reader list every inherited
        // namespace again there.
        let root = self.xml.root_element().range().start;
        let tag = source.get(root..).unwrap_or_default();
        let declared = root + tag.find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>')).unwrap_or(tag.len());
        edits.insert(declared, (declared, format!(" xmlns:{name}=\"urn:craft:{name}\"")));
        for node in self.xml.descendants() {
            let Some(attribute) = node.attributes().find(|a| a.name() == "stroke-width" && a.namespace().is_none()) else { continue };
            let Ok(width) = attribute.value().trim().parse::<f32>() else { continue };
            let scaled = width * factor;
            let range = attribute.range();
            let Some(written) = source.get(range.clone()).filter(|_| scaled.is_finite()) else { continue };
            // The attribute's own quote: the element may stand in an entity's value, which is in quotes too.
            let quote = if written.ends_with('\'') { '\'' } else { '"' };
            edits.insert(range.start, (range.end, format!("{name}:{written} stroke-width={quote}{scaled}{quote}")));
        }

        let mut out = String::with_capacity(source.len());
        let mut copied = 0;
        for (start, (end, text)) in edits {
            out.push_str(source.get(copied..start).unwrap_or_default());
            out.push_str(&text);
            copied = end;
        }
        out.push_str(source.get(copied..).unwrap_or_default());
        out
    }
}

/// The most rules and declarations usvg keeps of a drawing's style sheets unless its options say otherwise, each
/// declaration counted once for every selector of its rule.
const MAX_STYLES: usize = 4_000_000;

/// How many rules and declarations the style sheets of a drawing may have.
///
/// `usvg::Options` in `vendor/usvg` has a method of this name, which goes before the one here. The crates.io package,
/// which an app without the `[patch.crates-io]` entry builds with, has neither the method nor the option.
trait StyleParts {
    fn style_parts_limit(&self) -> usize {
        MAX_STYLES
    }
}

impl StyleParts for usvg::Options<'_> {}

/// For a caller whose usvg is not the one here.
impl StyleParts for Limits {}

/// A style sheet with the limit that its version of simplecss sets, if any. `simplecss::StyleSheet` in
/// `vendor/simplecss` has a function of this name that keeps `limit`, and it goes before the one here, as for
/// [`StyleParts`].
trait LimitedSheet {
    fn with_limit(limit: usize) -> Self;
}

impl LimitedSheet for simplecss::StyleSheet<'_> {
    fn with_limit(_: usize) -> Self {
        Self::new()
    }
}

/// The style sheet `text`, read as far as usvg reads it with a limit of `limit`. It keeps two parts at least, so that
/// emptied it takes a rule again unless it was cut.
fn parse_sheet(text: &str, limit: usize) -> simplecss::StyleSheet<'_> {
    let mut sheet = if limit == MAX_STYLES {
        // Every version of simplecss keeps this many.
        <simplecss::StyleSheet as LimitedSheet>::with_limit(limit)
    } else {
        simplecss::StyleSheet::with_limit(limit.max(2))
    };
    sheet.parse_more(text);
    sheet
}

/// Whether `sheet` of [`parse_sheet`], emptied since, left out a rule of its text: then it reads nothing more, also when
/// it is empty. `StyleSheet::truncated` would tell too, but the crates.io package lacks it.
fn left_a_rule_out(sheet: &mut simplecss::StyleSheet<'_>) -> bool {
    sheet.parse_more("a { b: c }");
    sheet.rules.is_empty()
}

/// The most rules, over all the style sheets of a drawing, that may be put in order again for a sheet with a rule
/// that goes before some of them.
const MAX_RULE_SORTS: usize = 100_000_000;

/// What the style sheets of one or more documents may still cost, for `preflight::Allowance`.
#[derive(Debug)]
pub(crate) struct StyleAllowance {
    /// The rules and declarations usvg keeps: [`MAX_STYLES`], or what the options of the conversion say.
    limit: usize,
    /// Rules and declarations read so far, of `limit`.
    kept: usize,
    /// Rules put in order again, of [`MAX_RULE_SORTS`].
    sorts: usize,
    selectors: SelectorWork,
}

impl StyleAllowance {
    /// As much as one document may cost.
    pub(crate) fn new() -> Self {
        StyleAllowance {
            limit: MAX_STYLES,
            kept: 0,
            sorts: MAX_RULE_SORTS,
            selectors: SelectorWork { steps: MAX_CSS_SELECTOR_CHECKS, tries: MAX_TRIES },
        }
    }

    /// Whether documents have been read that leave no rule or declaration for another.
    fn is_used_up(&self) -> bool {
        self.kept > 0 && self.kept >= self.limit
    }
}

/// The most selectors that [`height`] tries on elements, and steps back it makes for them to try a farther ancestor.
/// Past these it matches no more rules, and what any of them names counts at every element.
const MAX_TRIES: usize = 100_000_000;

/// What matching the selectors of style sheets may still cost.
#[derive(Clone, Copy, Debug)]
struct SelectorWork {
    /// Parents and siblings that combinators walk to, of [`MAX_CSS_SELECTOR_CHECKS`].
    steps: usize,
    /// Of [`MAX_TRIES`].
    tries: usize,
}

impl SelectorWork {
    /// Runs `walk` with the count of the steps made so far, which it adds its own to and stops past
    /// [`MAX_CSS_SELECTOR_CHECKS`], and takes those from `steps`. An error of a walk that would have stayed within
    /// the limit on its own is a shared one.
    fn take_steps<T>(&mut self, walk: impl FnOnce(&mut usize) -> Result<T, Refusal<Error>>) -> Result<T, Refusal<Error>> {
        // The steps of the documents before this one count as made: the walk stops at the limit itself.
        let before = MAX_CSS_SELECTOR_CHECKS.saturating_sub(self.steps);
        let mut checks = before;
        let result = walk(&mut checks);
        self.steps = MAX_CSS_SELECTOR_CHECKS.saturating_sub(checks);
        if result.is_err() && checks > MAX_CSS_SELECTOR_CHECKS && checks.saturating_sub(before) <= MAX_CSS_SELECTOR_CHECKS {
            return Err(Refusal::Shared(too_large_together()));
        }
        result
    }
}

fn too_large_for_elements() -> Error {
    Error::Stylesheet("the style sheet is too large for this many elements".into())
}

fn too_large_together() -> Error {
    Error::Stylesheet("the style sheets of the embedded SVGs are too large for this many elements".into())
}

/// Whose allowance the style sheets of a document are taken from.
enum Styles<'a> {
    /// That of a document on its own.
    Alone(StyleAllowance),
    /// What the documents embedded in one drawing may still cost, for one of them.
    Shared(&'a mut StyleAllowance),
}

/// The `<style>` elements in `xml` that usvg reads, in its order.
fn style_elements<'a, 'i>(xml: &'a roxmltree::Document<'i>) -> impl Iterator<Item = XNode<'a, 'i>> {
    xml.descendants().filter(|n| n.has_tag_name("style") && matches!(n.attribute("type"), None | Some("text/css")))
}

/// The texts of the style sheets in `xml` that usvg reads, in its order.
fn style_texts<'a>(xml: &'a roxmltree::Document<'_>) -> impl Iterator<Item = &'a str> {
    style_elements(xml).filter_map(|n| n.text())
}

/// Whether the text of a style sheet can hold a declaration. Without a `{` or a `:` it has none, so no rule of it is kept.
fn may_declare(text: &str) -> bool {
    text.contains('{') && text.contains(':')
}

/// An error when usvg would leave out a rule of the style sheets of `xml` and of the caller's own, `injected`, or
/// when putting their rules in order takes more than [`MAX_RULE_SORTS`], or matching the selectors of `injected` more
/// than is left. Those of the document's own sheets are counted with its [`height`].
///
/// An embedded document that needs more rules and declarations than are left uses up the rest, as they have been read.
fn check_styles(xml: &roxmltree::Document<'_>, injected: Option<&str>, mut styles: Styles<'_>) -> Result<(), Error> {
    let (left, shared) = match &mut styles {
        Styles::Alone(left) => (left, false),
        Styles::Shared(left) => (&mut **left, true),
    };
    check_style_parts(xml, injected, left, shared)?;
    let Some(sheet) = injected.filter(|text| may_declare(text)) else { return Ok(()) };
    let taken = take_selectors(xml, &parse_sheet(sheet, left.limit), &mut left.selectors);
    // Of a document on its own, `left` is what its own sheets left.
    taken.map_err(|error| if shared { error } else { too_large_for_elements() })
}

/// Takes from `left` the steps usvg makes to match the selectors of `sheet`, the caller's own, with every element of
/// `xml`.
fn take_selectors(xml: &roxmltree::Document<'_>, sheet: &simplecss::StyleSheet<'_>, left: &mut SelectorWork) -> Result<(), Error> {
    let walking: Vec<_> = sheet.rules.iter().map(|rule| &rule.selector).filter(|selector| takes_steps(selector)).collect();
    if walking.is_empty() {
        return Ok(());
    }
    // A selector that asks for something an element lacks takes no steps from it.
    let mut index = SelectorIndex::default();
    for (number, selector) in walking.iter().enumerate() {
        index.add(selector_keys(selector), number);
    }
    left.take_steps(|checks| {
        let walk = Walk { steps: Cell::new(*checks), first: None };
        for element in xml.descendants().filter(|n| n.is_element()) {
            for selector in index.candidates(element).into_iter().filter_map(|number| walking.get(number)) {
                selector.matches(&walk.start(element, true));
            }
            if walk.check().is_err() {
                break;
            }
        }
        *checks = walk.steps.get();
        if *checks > MAX_CSS_SELECTOR_CHECKS { Err(Refusal::Own(too_large_for_elements())) } else { Ok(()) }
    })?;
    Ok(())
}

/// Whether `selector` has a combinator, so that matching it can walk to a parent or sibling.
fn takes_steps(selector: &simplecss::Selector<'_>) -> bool {
    let asked = Anything::default();
    selector.matches(&asked);
    asked.walked.get()
}

/// What `selector` asks of the element it styles, as far as [`SelectorIndex`] looks it up.
fn selector_keys(selector: &simplecss::Selector<'_>) -> Vec<Key> {
    let key = |part| match part {
        Part::Name(name) => Some(Key::Name(name)),
        Part::Attribute(name, '=', value) => Some(Key::Attribute(name, value)),
        // A word between spaces is one between white space too, unless it holds some or is empty.
        Part::Attribute(name, '~', word) if name == "class" && word.split_ascii_whitespace().eq([word.as_str()]) => Some(Key::Class(word)),
        Part::Attribute(..) | Part::FirstChild | Part::Never => None,
    };
    selector_parts(selector).into_iter().filter_map(key).collect()
}

/// All that `selector` asks of the element it styles. Two selectors without a combinator that ask the same match the same
/// elements. (`simplecss::Selector` can be compared in `vendor/simplecss`, and not in the crates.io package.)
fn selector_parts(selector: &simplecss::Selector<'_>) -> Vec<Part> {
    let asked = Anything::default();
    selector.matches(&asked);
    asked.parts.into_inner()
}

/// One thing that a selector asks of an element.
#[derive(Debug, PartialEq, Eq, Hash)]
enum Part {
    /// Its local name.
    Name(String),
    /// An attribute: its local name, then how it compares (`=`, `~`, `|`, or a space for any value) and with what.
    Attribute(String, char, String),
    FirstChild,
    /// A state that no element of a drawing has, such as `:hover`.
    Never,
}

/// An element that every selector without a combinator matches. It has no parent or sibling, and notes when it is
/// asked for one, and what else it is asked for.
#[derive(Default)]
struct Anything {
    walked: Cell<bool>,
    parts: RefCell<Vec<Part>>,
}

impl simplecss::Element for Anything {
    fn parent_element(&self) -> Option<Self> {
        self.walked.set(true);
        None
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.walked.set(true);
        None
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.parts.borrow_mut().push(Part::Name(name.into()));
        true
    }

    fn attribute_matches(&self, local_name: &str, operator: simplecss::AttributeOperator<'_>) -> bool {
        let (compares, value) = match operator {
            simplecss::AttributeOperator::Exists => (' ', ""),
            simplecss::AttributeOperator::Matches(value) => ('=', value),
            simplecss::AttributeOperator::Contains(word) => ('~', word),
            simplecss::AttributeOperator::StartsWith(start) => ('|', start),
        };
        self.parts.borrow_mut().push(Part::Attribute(local_name.into(), compares, value.into()));
        true
    }

    fn pseudo_class_matches(&self, class: simplecss::PseudoClass<'_>) -> bool {
        let is_first = matches!(class, simplecss::PseudoClass::FirstChild);
        self.parts.borrow_mut().push(if is_first { Part::FirstChild } else { Part::Never });
        true
    }
}

/// Why a walk ended before every selector was matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    /// It took more than [`MAX_CSS_SELECTOR_CHECKS`] steps.
    Steps,
    /// It used up its [`MAX_TRIES`].
    Tries,
}

/// The work of matching selectors with the elements of a document.
struct Walk {
    /// Parents and siblings that combinators walked to.
    steps: Cell<usize>,
    /// Counts in `steps` only the way through the nearest elements that fit, and the others as tries. Else all are steps.
    first: Option<FirstWay>,
}

struct FirstWay {
    /// The tries left, of [`MAX_TRIES`].
    tries: Cell<usize>,
    /// The last element on the way from the one a selector is tried on. None once it goes back to try a farther one.
    last: Cell<Option<roxmltree::NodeId>>,
}

impl FirstWay {
    fn take_try(&self) {
        self.tries.set(self.tries.get().saturating_sub(1));
    }
}

impl Walk {
    /// `node`, to try a selector on. Unless it `takes_steps`, those of [`Walk::first`] are tries too.
    fn start<'a, 'i>(&'a self, node: XNode<'a, 'i>, takes_steps: bool) -> Walked<'a, 'i> {
        if let Some(first) = &self.first {
            first.take_try();
            first.last.set(takes_steps.then_some(node.id()));
        }
        Walked { node, walk: self }
    }

    /// An error once there are no more parents and siblings to walk to, so that a selector can match less than it should.
    fn check(&self) -> Result<(), Stop> {
        if self.steps.get() > MAX_CSS_SELECTOR_CHECKS {
            return Err(Stop::Steps);
        }
        if self.first.as_ref().is_some_and(|first| first.tries.get() == 0) {
            return Err(Stop::Tries);
        }
        Ok(())
    }

    /// Counts the step from an element to `to`.
    fn count(&self, from: roxmltree::NodeId, to: Option<roxmltree::NodeId>) {
        if let Some(first) = &self.first {
            if first.last.get() != Some(from) {
                first.last.set(None);
                first.take_try();
                return;
            }
            first.last.set(to);
        }
        if to.is_some() {
            self.steps.set(self.steps.get().saturating_add(1));
        }
    }
}

/// An element as usvg matches selectors with it. Each parent and sibling that a combinator walks to counts in `walk`,
/// and past its limits there are none to walk to.
struct Walked<'a, 'i> {
    node: XNode<'a, 'i>,
    walk: &'a Walk,
}

impl<'a, 'i> Walked<'a, 'i> {
    fn step(&self, to: Option<XNode<'a, 'i>>) -> Option<Self> {
        self.walk.check().ok()?;
        self.walk.count(self.node.id(), to.map(|node| node.id()));
        to.map(|node| Walked { node, walk: self.walk })
    }
}

impl simplecss::Element for Walked<'_, '_> {
    fn parent_element(&self) -> Option<Self> {
        self.step(self.node.parent_element())
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.step(self.node.prev_sibling_element())
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.node.tag_name().name() == name
    }

    fn attribute_matches(&self, local_name: &str, operator: simplecss::AttributeOperator<'_>) -> bool {
        self.node.attribute(local_name).is_some_and(|value| operator.matches(value))
    }

    fn pseudo_class_matches(&self, class: simplecss::PseudoClass<'_>) -> bool {
        matches!(class, simplecss::PseudoClass::FirstChild) && self.node.prev_sibling_element().is_none()
    }
}

/// The part of [`check_styles`] about how many rules and declarations there are, and their order.
fn check_style_parts(xml: &roxmltree::Document<'_>, injected: Option<&str>, left: &mut StyleAllowance, shared: bool) -> Result<(), Error> {
    let limit = left.limit;
    let texts = || injected.into_iter().chain(style_texts(xml)).filter(|text| may_declare(text));
    // A rule set ends at a `}` or at the end of its text and has one selector more than it has `,`, and a declaration
    // has a `:`. With every declaration under every selector most sheets are still far below the limit, and need no
    // parsing here.
    let (mut selectors, mut declarations) = (0usize, 0usize);
    for text in texts() {
        selectors = selectors.saturating_add(1);
        for byte in text.bytes() {
            match byte {
                b'}' | b',' => selectors = selectors.saturating_add(1),
                b':' => declarations = declarations.saturating_add(1),
                _ => {}
            }
        }
    }
    // That is too rough to take from an allowance that other documents share.
    let most = selectors.saturating_mul(declarations.saturating_add(1));
    // No more rules can move either: each of at most `selectors` rules, once for each sheet with a declaration.
    if most == 0 || (!shared && most <= limit.min(MAX_RULE_SORTS)) {
        return Ok(());
    }
    let too_many = || Err(Error::Stylesheet(format!("it holds more than {limit} rules and declarations")));
    let too_many_shared = || Err(Error::Stylesheet(format!("the embedded SVGs hold more than {limit} rules and declarations in all")));
    // Refused unread, also when the parser would keep no rule of it: reading is what the limit bounds.
    if left.is_used_up() {
        return too_many_shared();
    }
    let (mut styles, mut sorts) = (0usize, 0usize);
    // How many rules there are of each specificity.
    let mut rules = BTreeMap::<[u8; 3], usize>::new();
    for text in texts() {
        // Each text on its own, so that nothing is put in order again here.
        let mut sheet = parse_sheet(text, limit);
        let added = sheet.rules.iter().fold(0usize, |sum, rule| sum.saturating_add(rule.declarations.len()).saturating_add(1));
        styles = styles.saturating_add(added);
        left.kept = left.kept.saturating_add(added);
        if left.kept > limit {
            left.kept = usize::MAX;
            return if styles > limit { too_many() } else { too_many_shared() };
        }
        // Before the order is looked at: a refusal for that takes no more styles than were counted, and this one takes
        // all.
        let read = std::mem::take(&mut sheet.rules);
        if left_a_rule_out(&mut sheet) {
            left.kept = usize::MAX;
            return too_many();
        }
        if let Some(first) = read.first() {
            // The rules so far that its first rule goes before.
            for moved in rules.range((Bound::Excluded(first.selector.specificity()), Bound::Unbounded)).map(|(_, count)| count) {
                sorts = sorts.saturating_add(*moved);
            }
        }
        if sorts > MAX_RULE_SORTS {
            return Err(Error::Stylesheet("it has too many parts to put in order".into()));
        }
        if sorts > left.sorts {
            return Err(Error::Stylesheet("the embedded SVGs have too many parts to put in order in all".into()));
        }
        for rule in &read {
            *rules.entry(rule.selector.specificity()).or_default() += 1;
        }
    }
    left.sorts = left.sorts.saturating_sub(sorts);
    Ok(())
}

/// Elements the parsed tree never holds: usvg reads static content only, and text needs fonts.
const UNSUPPORTED: &[&str] = &[
    "animate",
    "animateColor",
    "animateMotion",
    "animateTransform",
    "audio",
    "canvas",
    "discard",
    "foreignObject",
    "iframe",
    "script",
    "set",
    // usvg converts text when built with its `text` feature: `tree-text`, or `tree-render`
    // through resvg.
    #[cfg(not(any(feature = "tree-text", feature = "tree-render")))]
    "text",
    "video",
];

/// Checks already-decoded SVG text once, retaining the parsed XML for both depth policy and tree conversion.
pub fn preflight<'s>(svg: &'s str, limits: &Limits) -> Result<Preflight<'s>, Error> {
    preflight_within(svg, limits, &mut Allowance::new(&text_limits(limits))).map_err(Error::from)
}

/// The limits on the text and the XML of a document.
fn text_limits(limits: &Limits) -> crate::preflight::Limits {
    crate::preflight::Limits {
        bytes: limits.bytes,
        depth: limits.depth,
        entity_bytes: limits.entity_bytes,
        refuse_entity_markup: limits.refuse_entity_markup,
        attributes: limits.attributes,
        attribute_work: limits.attribute_work,
        xml_nodes: limits.xml_nodes,
        allow_dtd: limits.allow_dtd,
    }
}

/// The error of the checks on the text and the XML, as an error of this module.
fn text_error(error: crate::preflight::Error) -> Error {
    match error {
        crate::preflight::Error::Text(e) => Error::Text(e),
        crate::preflight::Error::Entities => Error::Entities,
        crate::preflight::Error::EntityMarkup => Error::EntityMarkup,
        crate::preflight::Error::TooDeep(depth) => Error::TooDeep(depth),
        crate::preflight::Error::TooWide(attributes) => Error::TooWide(attributes),
        crate::preflight::Error::Xml(msg) => Error::Xml(msg),
    }
}

impl From<Refusal<Error>> for Error {
    fn from(refusal: Refusal<Error>) -> Self {
        match refusal {
            Refusal::Own(error) | Refusal::Shared(error) => error,
        }
    }
}

impl From<Error> for Refusal<Error> {
    fn from(error: Error) -> Self {
        Refusal::Own(error)
    }
}

/// What the SVG documents embedded in one drawing may still cost, all of them together, for a
/// caller that resolves `<image>` data URLs itself, such as one with limits of its own. The
/// resolvers of this module keep one of their own.
#[derive(Debug)]
pub struct EmbeddedAllowance {
    limits: Limits,
    left: Allowance,
}

impl EmbeddedAllowance {
    /// The allowance for the documents in one drawing: together they may come to
    /// [`Limits::entity_bytes`], [`Limits::attribute_work`] and [`Limits::xml_nodes`], and their
    /// style sheets to the rules and declarations, the sorting and the selector tests of one
    /// document: as much as the drawing itself.
    pub fn new(limits: Limits) -> Self {
        EmbeddedAllowance { limits, left: Allowance::new(&text_limits(&limits)) }
    }

    /// [`check_text`] for the next embedded document, `svg`. It is also refused when it needs more
    /// than the ones before it left. The rules and the selector tests of `style_sheet` count for each document.
    /// [`Limits::embedded_bytes`] and [`Limits::embedded_depth`] are left to the caller.
    /// The documents may have 4,000,000 rules and declarations together, also when the options of the
    /// caller's usvg set another limit.
    pub fn check_text(&mut self, svg: &str, style_sheet: Option<&str>) -> Result<(), Error> {
        self.check_within(svg, style_sheet, MAX_STYLES)
    }

    /// [`Self::check_text`] for a caller that converts `svg` with the usvg of this crate and `options`: their
    /// style sheet counts, and the documents may have as many rules and declarations together as one drawing
    /// converted with `options`.
    pub fn check_text_for(&mut self, svg: &str, options: &usvg::Options<'_>) -> Result<(), Error> {
        self.check_within(svg, options.style_sheet.as_deref(), options.style_parts_limit())
    }

    fn check_within(&mut self, svg: &str, style_sheet: Option<&str>, style_parts: usize) -> Result<(), Error> {
        self.left.styles.limit = style_parts;
        let checked = preflight_within(svg, &self.limits, &mut self.left)?;
        check_styles(&checked.xml, style_sheet, Styles::Shared(&mut self.left.styles))
    }
}

/// [`preflight`], with what the reader does taken from `left`, which the embedded documents of one
/// import share.
fn preflight_within<'s>(svg: &'s str, limits: &Limits, left: &mut Allowance) -> Result<Preflight<'s>, Refusal<Error>> {
    #[cfg(test)]
    PREFLIGHT_PASSES.with(|count| count.set(count.get().saturating_add(1)));
    let (xml, _, depth) = crate::preflight::parse_text_within(svg, &text_limits(limits), left).map_err(|refusal| match refusal {
        Refusal::Own(error) => Refusal::Own(text_error(error)),
        Refusal::Shared(error) => Refusal::Shared(text_error(error)),
    })?;
    // With no rules and declarations left, `check_styles` refuses a document whose style sheets may declare
    // something. They are not read for its height either: its elements nest this deep whatever they say.
    // References are not followed, `href` included: which of them close a loop, and so how deep the others
    // go, can depend on those the style sheets add or take away.
    let height = if left.styles.is_used_up() && style_texts(&xml).any(may_declare) {
        Some(element_depth(&xml)).filter(|depth| *depth <= limits.tree_depth)
    } else {
        height_within(&xml, limits.tree_depth, &mut left.styles)?
    };
    let Some(height) = height else {
        return Err(Refusal::Own(Error::TooDeep(limits.tree_depth)));
    };
    Ok(Preflight {
        #[cfg(feature = "tree-render")]
        limits: *limits,
        xml,
        depth,
        height,
        selectors: left.styles.selectors,
    })
}

/// How deep the elements of `xml` nest (the root alone is 1), one that holds nothing included and no
/// reference followed. Without recursion.
fn element_depth(xml: &roxmltree::Document<'_>) -> usize {
    // The children still to visit of each element the walk is inside of.
    let mut open = vec![xml.root_element().children()];
    let mut deepest = open.len();
    while let Some(children) = open.last_mut() {
        if let Some(child) = children.find(|child| child.is_element()) {
            open.push(child.children());
            deepest = deepest.max(open.len());
        } else {
            open.pop();
        }
    }
    deepest
}

/// Dimensions of an SVG viewport in SVG user units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: f64,
    pub height: f64,
}

/// Wraps a validated SVG root in a new viewport while preserving the original root as content.
/// The original root must have finite, positive pixel or point dimensions, and the wrapped
/// output must still pass [`preflight`] under `limits`.
pub fn rewrite_root_viewport(svg: &str, target: Viewport, limits: &Limits, output_limit: usize) -> Result<String, Error> {
    if !target.width.is_finite() || !target.height.is_finite() || target.width <= 0.0 || target.height <= 0.0 {
        return Err(Error::Viewport("target dimensions must be finite and positive".into()));
    }
    let checked = preflight(svg, limits)?;
    let root = checked.xml.root_element();
    if root.tag_name().name() != "svg" {
        return Err(Error::Viewport("root element is not svg".into()));
    }
    let root_dimension = |key: &str| {
        let value = root.attribute(key)?;
        let value = value.trim();
        let (number, scale) = match value.strip_suffix("pt") {
            Some(points) => (points, 4.0 / 3.0),
            None => (value.strip_suffix("px").unwrap_or(value), 1.0),
        };
        number.parse::<f64>().ok().map(|n| n * scale).filter(|n| n.is_finite() && *n > 0.0)
    };
    let (width, height) = root_dimension("width")
        .zip(root_dimension("height"))
        .ok_or_else(|| Error::Viewport("source has no finite pixel or point dimensions".into()))?;
    let range = root.range();
    let preamble = svg.get(..range.start).ok_or_else(|| Error::Viewport("invalid XML preamble range".into()))?;
    let inner = svg.get(range).ok_or_else(|| Error::Viewport("invalid root element range".into()))?;
    let prefix = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="0 0 {} {}" preserveAspectRatio="none">"#,
        target.width, target.height, width, height
    );
    let len = preamble
        .len()
        .checked_add(prefix.len())
        .and_then(|n| n.checked_add(inner.len()))
        .and_then(|n| n.checked_add(6))
        .ok_or(Error::OutputTooLarge(output_limit))?;
    if len > output_limit {
        return Err(Error::OutputTooLarge(output_limit));
    }
    let mut output = String::new();
    output.try_reserve_exact(len).map_err(|_| Error::OutputTooLarge(output_limit))?;
    output.push_str(preamble);
    output.push_str(&prefix);
    output.push_str(inner);
    output.push_str("</svg>");
    // The wrapper adds a level, so a source at the depth limit can come out over it: check the
    // output under the limits `parse_text` applies rather than return text it would refuse.
    preflight(&output, limits)?;
    Ok(output)
}

/// The ids of the `url(#id)` references in a property value, as usvg reads them: one in quotes ends at the same quote and
/// may have spaces around it, any other one ends at a space or a `)`. No part of the value is read twice.
fn urls(value: &str) -> impl Iterator<Item = &str> {
    let mut rest = value;
    std::iter::from_fn(move || {
        loop {
            rest = rest.split_once("url(")?.1.trim_start();
            let quote = rest.chars().next().filter(|ch| matches!(ch, '"' | '\''));
            if let Some(quote) = quote {
                rest = rest.strip_prefix(quote)?.trim_start();
            }
            let Some(link) = rest.strip_prefix('#') else { continue };
            let ends = |ch: char| quote.map_or(matches!(ch, ' ' | ')'), |quote| ch == quote);
            let (id, after) = link.split_at(link.find(ends).unwrap_or(link.len()));
            rest = after;
            let id = if quote.is_some() { id.trim_end() } else { id };
            if !id.is_empty() {
                return Some(id);
            }
        }
    })
}

/// The id that an `href` names, as usvg reads it: up to a space, with nothing after that.
fn linked_id(href: &str) -> Option<&str> {
    let link = href.trim_start().strip_prefix('#')?;
    let (id, rest) = link.split_once(' ').unwrap_or((link, ""));
    rest.trim_start().is_empty().then_some(id)
}

/// Whether usvg reads the attribute `a` of an element by its local name.
fn is_read(a: &roxmltree::Attribute<'_, '_>) -> bool {
    matches!(a.namespace(), None | Some("http://www.w3.org/2000/svg" | "http://www.w3.org/1999/xlink" | "http://www.w3.org/XML/1998/namespace"))
}

type XNode<'a, 'i> = roxmltree::Node<'a, 'i>;

/// How deep the elements of `xml` nest as usvg walks them (the root alone is 1); `None` past
/// `most`. Without recursion.
///
/// What counts is the tree usvg converts, not the XML alone: a `<use>` holds a copy of what it
/// refers to, and a clip path, mask, pattern, marker or filter is converted where it is used
/// (`clip-path: url(#a)` on an element of a clip path makes a chain as deep as there are clip
/// paths). So each element's depth is the deepest of what it holds and what it refers to, by
/// attribute, `style` and style sheet. An `xlink:href` beside a plain `href` refers to nothing, as in
/// usvg. The paint and the markers that a shape, a text or a `<use>`
/// inherits count at that element, even when the element that names them is outside the pattern,
/// marker or mask being converted. Inherited paint and markers also count inside a clip path.
/// This can make the measured depth larger than what usvg converts, since it paints clip path
/// shapes black and leaves out their markers. Context paint counts through all references below
/// a marker or a copy, and in the mask and the filters of a `<use>`, but not in a clip path.
///
/// usvg cuts reference loops. Each loop gets one limit that includes its longest exit. A drawing
/// with a long loop can be refused even when usvg would cut it short.
///
/// The style sheets are read and matched by simplecss, as in usvg. Where they hold more than
/// usvg keeps, or their selectors take too many tries to match, the rules are not matched, and what
/// they name counts at every element.
///
/// An error when the selectors walk to too many parents and siblings.
pub fn height(xml: &roxmltree::Document<'_>, most: usize) -> Result<Option<usize>, Error> {
    height_within(xml, most, &mut StyleAllowance::new()).map_err(Error::from)
}

/// [`height`], with the selector tests also taken from `left`, which other documents may share.
fn height_within(xml: &roxmltree::Document<'_>, most: usize, left: &mut StyleAllowance) -> Result<Option<usize>, Refusal<Error>> {
    let mut sheets = Sheets::read(xml);
    sheets.drop_idle(xml);
    let mut tries = left.selectors.tries;
    let depth = left.selectors.take_steps(|checks| {
        let first = FirstWay { tries: Cell::new(tries), last: Cell::default() };
        let walk = Walk { steps: Cell::new(*checks), first: Some(first) };
        let matched = if sheets.is_cut { Err(Stop::Tries) } else { measure_height(xml, &sheets, Some(&walk)) };
        tries = walk.first.map_or(0, |first| first.tries.get());
        let steps = walk.steps.get();
        if steps > *checks && takes_from_budget(xml) {
            *checks = steps;
            if matched == Err(Stop::Steps) {
                return Err(Refusal::Own(too_large_for_elements()));
            }
        }
        matched.or_else(|_| measure_height(xml, &sheets, None)).map_err(|_| Refusal::Own(too_large_for_elements()))
    });
    left.selectors.tries = tries;
    Ok(Some(depth?).filter(|depth| *depth <= most))
}

/// Whether the steps to match the style sheets of `xml` for a screen count against [`MAX_CSS_SELECTOR_CHECKS`]. Those of
/// sheets that [`crate::paths::import`] does not read, too large or broken, do not: a drawing with them is refused for its
/// depth alone.
fn takes_from_budget(xml: &roxmltree::Document<'_>) -> bool {
    let sheets = style_elements(xml).filter(is_for_screen).filter_map(|n| n.text());
    parse_stylesheets(sheets, &[], "", &mut Vec::new()).is_ok()
}

/// How deep `xml` nests with the rules of `sheets`, matched with its elements as far as `walk` lets them be. Without a
/// `walk` none is matched, and every element can have what any of them gives, so the depth is an upper limit and no
/// error.
fn measure_height(xml: &roxmltree::Document<'_>, sheets: &Sheets<'_>, walk: Option<&Walk>) -> Result<usize, Stop> {
    let elements = || xml.descendants().filter(|n| n.is_element());
    let last = elements().next_back().unwrap_or_else(|| xml.root_element()).id();
    let mut nesting = Nesting::new(last);
    // The first element of an id, which usvg copies for a `<use>`.
    let mut first: HashMap<&str, u32> = HashMap::new();
    // All elements of an id. Every other reference follows the last one that usvg reads.
    let mut ids: HashMap<&str, u32> = HashMap::new();
    for n in elements() {
        if let Some(id) = n.attribute("id") {
            first.entry(id).or_insert(nesting::index(n.id()));
        }
        for a in n.attributes().filter(|a| a.name() == "id") {
            match ids.entry(a.value()) {
                Entry::Occupied(mut held) => *held.get_mut() = nesting.gather(*held.get(), n.id()),
                Entry::Vacant(held) => _ = held.insert(nesting::index(n.id())),
            }
        }
    }
    let matched = walk.map(|walk| (sheets.index(), walk));
    let given = if matched.is_some() { Vec::new() } else { sheets.for_any_element(xml, &ids, &mut nesting) };
    let mut references = References::default();
    // The properties of each element whose value can be important, which an `inherit` takes with the value.
    let mut important: Vec<Slots> = vec![0; last.get_usize().saturating_add(1)];
    for n in elements() {
        references.clear();
        let targets = if n.tag_name().name() == "use" { &first } else { &ids };
        if let Some(target) = href(n).and_then(linked_id).and_then(|id| targets.get(id)) {
            references.link(*target);
        }
        let mut style = Cascade::default();
        for a in n.attributes().filter(is_read) {
            style.attribute(a.name(), a.value());
        }
        if let Some((index, walk)) = &matched {
            for rule in index.matching(n, walk)? {
                style.apply(rule);
            }
        }
        if let Some(inline) = n.attribute("style") {
            style.read(inline);
        }
        let outer = match n.parent_element() {
            // A rule that is not matched can make any value important.
            _ if matched.is_none() => Slots::MAX,
            Some(parent) => important.get(parent.id().get_usize()).copied().unwrap_or(0),
            None => 0,
        };
        if let Some(own) = important.get_mut(n.id().get_usize()) {
            *own = style.important(outer);
        }
        for (name, value, inherits) in style.values(outer) {
            references.property(name, value, urls(value).filter_map(|id| ids.get(id)).copied(), inherits, true);
        }
        // What the rules can give counts beside the values of the element.
        for given in &given {
            references.property(given.name, given.value, given.target.into_iter(), given.inherits, false);
        }
        nesting.add(n, &references);
    }
    Ok(if nesting.has_references() { nesting.depth(xml.root_element().id()) } else { element_depth(xml) })
}

#[cfg(feature = "tree")]
/// What the embedded SVGs of one import have used so far.
struct Used {
    bytes: AtomicUsize,
    /// What reading them may still cost.
    allowance: Mutex<Allowance>,
    depth: AtomicUsize,
    xml_depth: AtomicUsize,
    svg_count: AtomicUsize,
    svg_depth: AtomicUsize,
    raster_pixels: AtomicU64,
    raster_data: Mutex<HashMap<usize, Weak<Vec<u8>>>>,
    invalid_raster: AtomicUsize,
    raster_limit: AtomicUsize,
    invalid_svg: AtomicUsize,
    svg_limit: AtomicUsize,
    svg_resource_limit: AtomicUsize,
}

#[cfg(feature = "tree")]
/// What resolving one drawing's embedded images used or refused.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageUsage {
    /// Decoded raster pixel work reserved before decode. The legacy resolver
    /// shares a charge across repeated data; the validated context charges each
    /// attempted decode, including failures.
    pub raster_pixels: u64,
    /// Decoded SVG text work charged to embedded data URLs, including the
    /// remaining allowance consumed by a failed inflation attempt.
    pub embedded_svg_bytes: usize,
    /// Embedded SVG images parsed, including nested images.
    pub embedded_svg_count: usize,
    /// Deepest embedded SVG chain.
    pub embedded_svg_depth: usize,
    /// Raster image data that could not be probed or decoded by the usvg resolver.
    pub invalid_raster_images: usize,
    /// Raster images refused by their per-image or aggregate pixel limit.
    pub raster_limit_images: usize,
    /// Embedded SVG data that was invalid.
    pub invalid_svg_images: usize,
    /// Embedded SVG data refused by byte, nesting or style limits, or by what the embedded documents
    /// before it left of the entity, attribute, node and style limits.
    pub svg_limit_images: usize,
    /// Subset of `svg_limit_images` refused by unpacked byte or embedded-document-chain limits, for
    /// entity references, attribute work or XML nodes that come to more than the embedded documents
    /// before it left (counted at each read: the validated context reads a document again when it
    /// repairs an image URL in it), or for more styles than the parser keeps, over all the embedded
    /// documents, or more sorting or selector tests than those before it left. Reading stops at the
    /// nodes and the selector tests that are left, so a document with more counts here also when it is
    /// over [`Limits::xml_nodes`], or takes too many selector tests, on its own.
    /// XML/tree-depth omissions and invalid or corrupt data do not set this counter. Consumers
    /// can reject resource overruns while still allowing an optional, over-deep child to be omitted.
    /// Once no styles are left, the style sheets of a document are not read, and it is an over-deep
    /// one only when its elements alone nest too deep: one whose references make it too deep counts
    /// here.
    pub svg_resource_limit_images: usize,
}

#[cfg(feature = "tree")]
/// A data-URL resolver and the accounting for the one drawing it serves.
///
/// Keep this value while parsing, then read [`usage`](Self::usage). Linked files are never read.
pub struct ImageResolver {
    limits: Limits,
    used: Arc<Used>,
}

#[cfg(feature = "tree")]
impl ImageResolver {
    /// Create one resolver budget for one drawing import.
    pub fn new(limits: Limits) -> Self {
        ImageResolver {
            limits,
            used: Arc::new(Used {
                bytes: AtomicUsize::new(0),
                allowance: Mutex::new(Allowance::new(&text_limits(&limits))),
                depth: AtomicUsize::new(0),
                xml_depth: AtomicUsize::new(0),
                svg_count: AtomicUsize::new(0),
                svg_depth: AtomicUsize::new(0),
                raster_pixels: AtomicU64::new(0),
                raster_data: Mutex::new(HashMap::new()),
                invalid_raster: AtomicUsize::new(0),
                raster_limit: AtomicUsize::new(0),
                invalid_svg: AtomicUsize::new(0),
                svg_limit: AtomicUsize::new(0),
                svg_resource_limit: AtomicUsize::new(0),
            }),
        }
    }

    /// Resolver to put in `usvg::Options::image_href_resolver`.
    pub fn resolver(&self) -> usvg::ImageHrefResolver<'static> {
        image_resolver_for(self.limits, Arc::clone(&self.used))
    }

    /// Record the already-checked depth of the outer SVG before parsing it. Embedded SVGs then
    /// share the same total XML recursion budget instead of each receiving a fresh allowance.
    pub fn set_document_depth(&self, depth: usize) {
        self.used.xml_depth.store(depth, Ordering::Relaxed);
    }

    /// Account for malformed image data URLs before usvg discards them without calling
    /// its image resolver. Call once for the outer document, before `parse_text`.
    /// Nested SVGs are checked automatically. The scan shares the normal XML limits and
    /// streaming-validates URL encoding without allocating another decoded image buffer.
    pub fn check_document(&self, svg: &str) -> Result<(), Error> {
        let checked = preflight(svg, &self.limits)?;
        account_invalid_data_urls(&checked.xml, &self.used);
        Ok(())
    }

    /// Snapshot accounting after parsing has finished.
    pub fn usage(&self) -> ImageUsage {
        ImageUsage {
            raster_pixels: self.used.raster_pixels.load(Ordering::Relaxed),
            embedded_svg_bytes: self.used.bytes.load(Ordering::Relaxed),
            embedded_svg_count: self.used.svg_count.load(Ordering::Relaxed),
            embedded_svg_depth: self.used.svg_depth.load(Ordering::Relaxed),
            invalid_raster_images: self.used.invalid_raster.load(Ordering::Relaxed),
            raster_limit_images: self.used.raster_limit.load(Ordering::Relaxed),
            invalid_svg_images: self.used.invalid_svg.load(Ordering::Relaxed),
            svg_limit_images: self.used.svg_limit.load(Ordering::Relaxed),
            svg_resource_limit_images: self.used.svg_resource_limit.load(Ordering::Relaxed),
        }
    }
}

#[cfg(feature = "tree")]
// usvg's data-URL decoder returns before resolve_data for invalid base64. Count
// these omissions separately, including feImage, without reading linked resources.
fn account_invalid_data_urls(xml: &roxmltree::Document<'_>, used: &Used) {
    for node in xml.descendants().filter(|n| n.is_element() && matches!(n.tag_name().name(), "image" | "feImage")) {
        let Some(href) = href(node) else { continue };
        let url = match data_url::DataUrl::process(href) {
            Ok(url) => url,
            // Use the parser's normalized scheme recognition, including whitespace.
            Err(data_url::DataUrlError::NoComma) => {
                used.invalid_raster.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            Err(data_url::DataUrlError::NotADataUrl) => continue,
        };
        if url.decode(|_| Ok::<(), std::convert::Infallible>(())).is_err() {
            used.invalid_raster.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(feature = "tree")]
#[derive(Clone, Copy)]
enum SvgRaster {
    Png,
    Jpeg,
    Gif,
    WebP,
}

#[cfg(feature = "tree")]
impl SvgRaster {
    fn codec(self) -> craft_image_codecs::Format {
        match self {
            Self::Png => craft_image_codecs::Format::Png,
            Self::Jpeg => craft_image_codecs::Format::Jpeg,
            Self::Gif => craft_image_codecs::Format::Gif,
            Self::WebP => craft_image_codecs::Format::WebP,
        }
    }

    fn image_kind(self, data: Arc<Vec<u8>>) -> usvg::ImageKind {
        match self {
            Self::Png => usvg::ImageKind::PNG(data),
            Self::Jpeg => usvg::ImageKind::JPEG(data),
            Self::Gif => usvg::ImageKind::GIF(data),
            Self::WebP => usvg::ImageKind::WEBP(data),
        }
    }
}

/// Match supported raster signatures to the MIME types both image resolvers accept.
#[cfg(feature = "tree")]
fn declared_raster(mime: &str, data: &[u8]) -> Option<SvgRaster> {
    use craft_image_codecs::Format;
    match (mime, craft_image_codecs::detect(data)?) {
        ("image/png" | "text/plain", Format::Png) => Some(SvgRaster::Png),
        ("image/jpg" | "image/jpeg" | "text/plain", Format::Jpeg) => Some(SvgRaster::Jpeg),
        ("image/gif" | "text/plain", Format::Gif) => Some(SvgRaster::Gif),
        ("image/webp" | "text/plain", Format::WebP) => Some(SvgRaster::WebP),
        _ => None,
    }
}

#[cfg(feature = "tree")]
fn raster_image(used: &Used, limits: &Limits, data: Arc<Vec<u8>>, format: SvgRaster) -> Option<usvg::ImageKind> {
    let Ok((width, height)) = craft_image_codecs::probe_allocation_size(&data) else {
        used.invalid_raster.fetch_add(1, Ordering::Relaxed);
        return None;
    };
    let pixels = u64::from(width).checked_mul(u64::from(height))?;
    if pixels == 0 || pixels > limits.embedded_raster_pixels {
        used.raster_limit.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let pointer = Arc::as_ptr(&data) as usize;
    let mut seen = used.raster_data.lock().unwrap_or_else(PoisonError::into_inner);
    if let Entry::Vacant(entry) = seen.entry(pointer) {
        let mut current = used.raster_pixels.load(Ordering::Relaxed);
        loop {
            let next = current.checked_add(pixels)?;
            if next > limits.embedded_raster_pixels {
                used.raster_limit.fetch_add(1, Ordering::Relaxed);
                return None;
            }
            match used.raster_pixels.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => break,
                Err(actual) => current = actual,
            }
        }
        // The weak reference pins the allocation identity, not its encoded bytes.
        // At most one entry is added for each nonrefundable pixel charge.
        entry.insert(Arc::downgrade(&data));
    }
    drop(seen);
    // A valid header is not proof of valid pixels. resvg can silently omit a damaged
    // image later; decode now under explicit limits so omission accounting is honest.
    let decode_limits = craft_image_codecs::Limits::new(width, height, pixels, limits.embedded_raster_pixels.saturating_mul(8));
    let options = craft_image_codecs::DecodeOptions { limits: decode_limits, keep_orientation: true };
    if let Err(error) = craft_image_codecs::decode_as_with(format.codec(), &data, &options) {
        // No tree retains this allocation on failure. Forget its address before it
        // can be reused, but keep the pixel charge for the decode work already spent.
        used.raster_data.lock().unwrap_or_else(PoisonError::into_inner).remove(&pointer);
        match error {
            craft_image_codecs::CodecError::LimitExceeded(_) => {
                used.raster_limit.fetch_add(1, Ordering::Relaxed);
            }
            _ => {
                used.invalid_raster.fetch_add(1, Ordering::Relaxed);
            }
        }
        return None;
    }
    Some(format.image_kind(data))
}

/// Decode one child within the original byte allowance, including encoding expansion.
#[cfg(feature = "tree")]
fn embedded_text<'a>(data: &'a [u8], room: usize, limits: &Limits) -> Result<Cow<'a, str>, svgz::Error> {
    let text = svgz::text(data, room.min(limits.bytes))?;
    if text.len() > room {
        return Err(svgz::Error::TooLarge(room));
    }
    Ok(text)
}

#[cfg(feature = "tree")]
enum ChildRefusal {
    Depth,
    /// More text than the limit, or more of the shared allowance than the documents before this one
    /// left.
    Resource,
    Invalid,
}

#[cfg(feature = "tree")]
/// The document `text`, checked with what is left for those embedded in one drawing. `options` are those of its
/// conversion: how many styles the documents may have in all comes from there.
fn preflight_child<'a>(text: &'a str, limits: &Limits, options: &usvg::Options<'_>, left: &mut Allowance) -> Result<Preflight<'a>, ChildRefusal> {
    left.styles.limit = options.style_parts_limit();
    preflight_within(text, limits, left).map_err(|refusal| match refusal {
        Refusal::Own(Error::TooDeep(_)) => ChildRefusal::Depth,
        Refusal::Own(Error::Text(svgz::Error::TooLarge(_))) | Refusal::Shared(_) => ChildRefusal::Resource,
        Refusal::Own(_) => ChildRefusal::Invalid,
    })
}

/// Reserve the complete checked height within the parent's remaining XML room.
#[cfg(feature = "tree")]
fn child_total_depth(parent: usize, checked: &Preflight<'_>, limits: &Limits) -> Option<usize> {
    parent.checked_add(checked.height).filter(|depth| *depth <= limits.tree_depth)
}

#[cfg(feature = "tree")]
/// An embedded SVG document, if the budgets allow it.
fn embedded(used: &Used, limits: &Limits, data: &[u8], options: &usvg::Options<'_>) -> Option<usvg::ImageKind> {
    if used.depth.load(Ordering::Relaxed) >= limits.embedded_depth {
        used.svg_limit.fetch_add(1, Ordering::Relaxed);
        used.svg_resource_limit.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let left = limits.embedded_bytes.saturating_sub(used.bytes.load(Ordering::Relaxed));
    let text = match embedded_text(data, left, limits) {
        Ok(text) => text,
        // What a refused document unpacked before it was refused was work too: it uses up what
        // is left, so the next image can't repeat it.
        Err(error) => {
            used.bytes.fetch_add(left, Ordering::Relaxed);
            used.svg_limit.fetch_add(1, Ordering::Relaxed);
            if matches!(error, svgz::Error::TooLarge(_)) {
                used.svg_resource_limit.fetch_add(1, Ordering::Relaxed);
            }
            return None;
        }
    };
    used.bytes.fetch_add(text.len(), Ordering::Relaxed);
    // The lock is held for this check alone: an image inside this document takes from the same allowance.
    let checked = preflight_child(&text, limits, options, &mut used.allowance.lock().unwrap_or_else(PoisonError::into_inner));
    let checked = match checked {
        Ok(checked) => checked,
        // Decoding UTF-16 or Latin-1 can exceed the text cap after the
        // raw/inflated bytes fitted, and other documents can have used up the
        // shared allowance. This is a resource refusal, not invalid XML.
        Err(ChildRefusal::Resource) => {
            used.svg_limit.fetch_add(1, Ordering::Relaxed);
            used.svg_resource_limit.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        Err(ChildRefusal::Depth) => {
            used.svg_limit.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        Err(_) => {
            used.invalid_svg.fetch_add(1, Ordering::Relaxed);
            return None;
        }
    };
    // The nesting usvg converts, references followed, not the source depth alone.
    let Some(total_depth) = child_total_depth(used.xml_depth.load(Ordering::Relaxed), &checked, limits) else {
        used.svg_limit.fetch_add(1, Ordering::Relaxed);
        return None;
    };
    let previous_depth = used.xml_depth.swap(total_depth, Ordering::Relaxed);
    let depth = used.depth.fetch_add(1, Ordering::Relaxed).saturating_add(1);
    used.svg_depth.fetch_max(depth, Ordering::Relaxed);
    account_invalid_data_urls(&checked.xml, used);
    // Unlocked again before the conversion, which can resolve images inside this document.
    let styles = check_styles(
        &checked.xml,
        options.style_sheet.as_deref(),
        Styles::Shared(&mut used.allowance.lock().unwrap_or_else(PoisonError::into_inner).styles),
    );
    let tree = styles.and_then(|()| checked.convert(options));
    used.xml_depth.store(previous_depth, Ordering::Relaxed);
    used.depth.fetch_sub(1, Ordering::Relaxed);
    match tree {
        Ok(tree) => {
            used.svg_count.fetch_add(1, Ordering::Relaxed);
            Some(usvg::ImageKind::SVG(tree))
        }
        Err(Error::Stylesheet(_)) => {
            used.svg_limit.fetch_add(1, Ordering::Relaxed);
            used.svg_resource_limit.fetch_add(1, Ordering::Relaxed);
            None
        }
        Err(_) => {
            used.invalid_svg.fetch_add(1, Ordering::Relaxed);
            None
        }
    }
}

#[cfg(feature = "tree")]
/// An image resolver for `usvg::Options::image_href_resolver` that reads `<image>` data URLs
/// only: raster images as they are (PNG, JPEG, GIF, WebP), SVG documents (SVGZ too) through the
/// same checks as [`parse`] and within [`Limits::embedded_bytes`] in all and
/// [`Limits::embedded_depth`] inside one another. An image past a limit is left out. Linked
/// files are never read. One resolver is one import's budget: make a new one for each [`parse`].
pub fn image_resolver(limits: Limits) -> usvg::ImageHrefResolver<'static> {
    ImageResolver::new(limits).resolver()
}

#[cfg(feature = "tree")]
fn image_resolver_for(limits: Limits, used: Arc<Used>) -> usvg::ImageHrefResolver<'static> {
    usvg::ImageHrefResolver {
        resolve_data: Box::new(move |mime, data, options| {
            if let Some(format) = declared_raster(mime, &data) {
                return raster_image(&used, &limits, data, format);
            }
            // usvg can decode only the raster variants above. Count every other declared
            // image as an invalid raster so strict consumers can reject it instead of
            // silently accepting a document after the image was omitted (for example BMP).
            if mime.starts_with("image/") && mime != "image/svg+xml" {
                used.invalid_raster.fetch_add(1, Ordering::Relaxed);
            }
            match mime {
                "image/svg+xml" => embedded(&used, &limits, &data, options),
                "text/plain" => embedded(&used, &limits, &data, options),
                _ => None,
            }
        }),
        resolve_string: Box::new(|_, _| None),
    }
}

#[cfg(all(test, feature = "tree"))]
mod tests;

#[cfg(all(test, feature = "tree-text"))]
mod font_tests;

#[cfg(test)]
thread_local! {
    static PREFLIGHT_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
