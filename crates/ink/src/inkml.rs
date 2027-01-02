//! A bounded reader and writer for the Office InkML part behind a drawing's `xdr:contentPart`.
//!
//! The markup is the subset Office writes, with the W3C InkML trace encoding ([W3C InkML 1.0],
//! <https://www.w3.org/TR/InkML/>): a `<inkml:ink>` holding `<inkml:definitions>` (a `context`
//! with an `inkSource`/`traceFormat`/`channelProperties`, and a `brush` with `brushProperty`
//! elements) and one `<inkml:trace>` per stroke. Values are integers in 1/1000 cm; a trace's
//! points use the difference-order grammar `!` (explicit), `'` (first difference), `"` (second
//! difference) and the wildcard `*` (the value stays when the channel is explicit, otherwise the
//! channel continues its last velocity or acceleration), with an unprefixed value inheriting its
//! channel's previous prefix.
//!
//! The container is the application's: the `mc:AlternateContent` choice, the `xdr:contentPart`,
//! its `customXml` relationship, the `[Content_Types].xml` `application/inkml+xml` declaration,
//! the `a16:creationId` extension and the mandatory PNG fallback picture. See *[MS-ODRAWXML]:
//! Office Drawing Extensions to Office Open XML Structure*,
//! <https://learn.microsoft.com/openspecs/office_standards/ms-odrawxml/>. This module reads and
//! writes the part itself and nothing around it.
//!
//! # What survives a round trip
//!
//! Every field the crate models: the trace's points (at 1/1000 cm), pressure with its declared
//! device range, the brush's kind, width and height, colour, texture, texture phase and scale,
//! and the draw order. Two private
//! brush properties carry what Office cannot express: `craftTool` (the pen kinds Office does not
//! distinguish) and `craftOrder` (draw order, for replay). Files GridCraft wrote call these
//! `gridcraftTool` and `gridcraftOrder`; both spellings are read, only the neutral one is written,
//! and Office drops unknown brush properties without refusing the part.
//!
//! `inkml:annotation` and `inkml:annotationXML` are ignored (they carry recognition metadata,
//! not ink), as Office writes them beside a trace or in its group. An unknown brush property is
//! kept in [`crate::stroke::Brush::extra`] and written back, so
//! another producer's data is not silently dropped. Unknown *elements* are refused
//! ([`Error::Unsupported`]): the alternative is to guess their meaning or lose them, and the spec
//! lets a reader reject markup it does not process. Unknown attributes are ignored.
//!
//! # Bounds
//!
//! [`read`] refuses more than [`Limits::max_bytes`] of input, more than [`Limits::max_strokes`]
//! traces, more than [`Limits::max_points`] points in the part or [`MAX_POINTS`] in one stroke,
//! and trace groups nested deeper than [`Limits::max_depth`]. [`write()`] applies the same byte,
//! stroke and point limits to its output, so a part it saves is one it reads back. The XML reader
//! ([`craft_xml`]) additionally bounds nesting, node and attribute counts to budgets derived from
//! [`Limits::max_bytes`], so raising the byte limit raises the tree budget with it. Coordinates, brush
//! dimensions, texture phase, timestamps and pressure are range-checked, arithmetic is checked or
//! saturating, and nothing here panics on hostile input.

use std::collections::{HashMap, HashSet};

use craft_xml::{Canonical, Doctype, El, Options, is_xml_char};
use thiserror::Error;

use crate::stroke::{
    Brush, Color, Effect, MAX_ANCHOR, MAX_BRUSH_CM, MAX_COORD_CM, MAX_EXTRA_NAME, MAX_EXTRA_PROPS, MAX_EXTRA_VALUE, MAX_POINTS, MAX_PRESSURE,
    MAX_SCALE, MIN_BRUSH_CM, Stroke, StrokePoint, TRACE_UNITS_PER_CM, Tool,
};

/// The InkML namespace.
pub const NS: &str = "http://www.w3.org/2003/InkML";
/// Content type an InkML part is declared under in `[Content_Types].xml`.
pub const CONTENT_TYPE: &str = "application/inkml+xml";
/// Most channels one trace format may declare.
const MAX_CHANNELS: usize = 16;
/// Default channel resolution (values per centimetre) when a context does not set one.
const DEFAULT_RESOLUTION: f64 = 1000.0;
/// Longest timestamp text read or written.
const MAX_TIMESTAMP: usize = 1024;
/// Deepest XML nesting [`read`] accepts, whatever [`Limits::max_depth`] a host sets. The tree is
/// walked and dropped recursively, so the host-set limit cannot be the only bound: a very large
/// one would exhaust the thread stack instead of returning an error.
const MAX_XML_DEPTH: usize = 256;
/// Input bytes one XML tree node is budgeted at. The reader's own default of 2,000,000 nodes
/// assumes a 256 MiB input; this codec's budget is [`Limits::max_bytes`], so its tree caps scale
/// with it. `write` emits at least 20 bytes per node (fixed, unindented element names), so a part
/// it saves at a given limit always parses at that limit.
const BYTES_PER_NODE: usize = 8;
/// Input bytes one XML attribute is budgeted at. An attribute occupies at least five bytes of
/// markup, so this is permissive for any producer.
const BYTES_PER_ATTRIBUTE: usize = 4;

/// Limits for one InkML part. [`Limits::default`] is the set Office ink is read under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(default))]
pub struct Limits {
    /// Most bytes of markup.
    pub max_bytes: usize,
    /// Most strokes (traces) in one part.
    pub max_strokes: usize,
    /// Most points in one part, over all its strokes.
    pub max_points: usize,
    /// Deepest `<traceGroup>` nesting.
    ///
    /// The reader caps effective XML nesting at 256 levels whatever this value says, so a deeper
    /// part is refused rather than parsed recursively into the thread stack.
    pub max_depth: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { max_bytes: 16 * 1024 * 1024, max_strokes: 1024, max_points: 20_000, max_depth: 8 }
    }
}

/// An ink part: its strokes and the optional timestamp Office may write.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(default))]
pub struct Ink {
    /// The strokes, in trace document order.
    pub strokes: Vec<Stroke>,
    /// The part's timestamp: the `timeString` attribute of its `<inkml:timestamp>` element, kept
    /// verbatim. Office accepts a part without one, and a clock would make saves
    /// non-deterministic, so [`write()`] emits the element only when asked.
    pub timestamp: Option<String>,
}

/// Why an ink part was not read or written.
#[derive(Clone, Debug, Error, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// The markup is longer than the byte limit.
    #[error("the InkML part is {size} bytes, over the {max}-byte limit")]
    TooLarge {
        /// The size that crossed the limit.
        size: usize,
        /// The configured limit.
        max: usize,
    },
    /// The XML could not be read.
    #[error("the InkML part does not parse: {0}")]
    Xml(#[from] craft_xml::Error),
    /// The root element is not `<inkml:ink>` in the InkML namespace.
    #[error("the part is not InkML: its root element is <{0}>")]
    NotInkml(String),
    /// More strokes than the limit allows.
    #[error("the part holds more than {max} strokes")]
    TooManyStrokes {
        /// The configured limit.
        max: usize,
    },
    /// More points than the limit allows.
    #[error("the ink holds more than {max} points")]
    TooManyPoints {
        /// The configured limit.
        max: usize,
    },
    /// One trace holds more points than a single stroke may carry.
    #[error("a stroke holds more than {max} points")]
    TooManyStrokePoints {
        /// [`MAX_POINTS`], the per-stroke limit.
        max: usize,
    },
    /// Trace groups nest deeper than the limit allows.
    #[error("trace groups nest deeper than {max} levels")]
    TooDeep {
        /// The configured limit.
        max: usize,
    },
    /// An element outside the supported Office subset.
    #[error("the element <{0}> is not part of the supported ink subset")]
    Unsupported(String),
    /// A required element is absent.
    #[error("the InkML part has no {0} element")]
    Missing(&'static str),
    /// A `#id` reference names no definition.
    #[error("the reference `{0}` names no definition")]
    DanglingRef(String),
    /// A value the format cannot store.
    #[error("{what} has the unusable value `{value}`")]
    BadValue {
        /// What was being read.
        what: &'static str,
        /// The offending text.
        value: String,
    },
    /// A stroke the writer refuses; writing it would lose data.
    #[error("stroke {index} cannot be written: {reason}")]
    InvalidStroke {
        /// The stroke's index in [`Ink::strokes`].
        index: usize,
        /// Why it is not writable.
        reason: &'static str,
    },
}

/// Reads an InkML part.
///
/// # Errors
///
/// [`Error::TooLarge`], [`Error::Xml`], [`Error::NotInkml`], the limit errors, and the markup
/// errors ([`Error::Unsupported`], [`Error::Missing`], [`Error::DanglingRef`],
/// [`Error::BadValue`]). Nothing is guessed: a part that names a brush or context it does not
/// define is refused rather than drawn with a default.
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Ink, Error> {
    if bytes.len() > limits.max_bytes {
        return Err(Error::TooLarge { size: bytes.len(), max: limits.max_bytes });
    }
    let options = Options {
        doctype: Doctype::Reject,
        ..Options::canonical(&CANONICAL).strict().with_limits(craft_xml::Limits {
            max_input: limits.max_bytes,
            max_depth: limits.max_depth.saturating_add(16).clamp(16, MAX_XML_DEPTH),
            max_nodes: limits.max_bytes / BYTES_PER_NODE + 1,
            max_attrs_total: limits.max_bytes / BYTES_PER_ATTRIBUTE + 1,
            ..craft_xml::Limits::default()
        })
    };
    let root = options.parse(bytes)?;
    if root.name != "inkml:ink" {
        return Err(Error::NotInkml(root.name));
    }
    only_children(&["inkml:definitions", "inkml:trace", "inkml:traceGroup", "inkml:timestamp", "inkml:annotation", "inkml:annotationXML"], &root)?;
    let timestamp = match only_child(&root, "inkml:timestamp")? {
        Some(element) => {
            only_children(&[], element)?;
            element.attr("timeString").map(str::to_owned)
        }
        None => None,
    };
    if let Some(text) = &timestamp
        && (text.len() > MAX_TIMESTAMP || !text.chars().all(is_xml_char))
    {
        return Err(Error::BadValue { what: "timestamp", value: text.chars().take(32).collect() });
    }
    let has_traces = root.child("inkml:trace").is_some() || root.child("inkml:traceGroup").is_some();
    if root.child("inkml:definitions").is_none() {
        if has_traces {
            return Err(Error::Missing("inkml:definitions"));
        }
        return Ok(Ink { strokes: Vec::new(), timestamp });
    }
    // InkML allows several top-level definitions blocks; they are indexed in document order, and
    // the first definition of an id still wins.
    let definitions = Definitions::read(&root)?;
    let mut traces = Vec::new();
    collect_traces(&root, None, None, 0, limits, &mut traces)?;
    let mut strokes = Vec::with_capacity(traces.len());
    let mut total = 0usize;
    // A brush is cloned into every stroke that references it, and a brush may carry ~260 KB of
    // extra properties. The clones are charged against the byte budget so a small part that
    // names one large brush a thousand times cannot retain far more than its own size.
    let mut retained = 0usize;
    // An inherited reference is the same borrowed slice for every child trace; cache by its
    // address and length so a long shared id is resolved and hashed once rather than per trace.
    let mut context_cache: HashMap<(usize, usize), &Context> = HashMap::new();
    let mut brush_cache: HashMap<(usize, usize), &BrushDef> = HashMap::new();
    for trace in traces {
        let context = match trace.context {
            Some(reference) => {
                let key = (reference.as_ptr() as usize, reference.len());
                if let Some(context) = context_cache.get(&key) {
                    *context
                } else {
                    let context = definitions.context(Some(reference))?;
                    context_cache.insert(key, context);
                    context
                }
            }
            None => definitions.context(None)?,
        };
        // A trace's own `brushRef` (or its groups') wins over the context's; without either, the
        // part's first brush stands. Resolve only the reference this trace actually uses, so an
        // override does not validate an unused inherited reference.
        let brush_ref = trace.brush.or(context.brush.as_deref());
        let brush_def = match brush_ref {
            Some(reference) => {
                let key = (reference.as_ptr() as usize, reference.len());
                if let Some(brush) = brush_cache.get(&key) {
                    *brush
                } else {
                    let brush = definitions.brush(Some(reference))?;
                    brush_cache.insert(key, brush);
                    brush
                }
            }
            None => definitions.brush(None)?,
        };
        let brush = brush_def.brush.clone();
        let (color, order) = (brush_def.color, brush_def.order);
        retained = retained.saturating_add(brush.extra.iter().map(|(name, value)| name.len().saturating_add(value.len())).sum::<usize>());
        if retained > limits.max_bytes {
            return Err(Error::TooLarge { size: retained, max: limits.max_bytes });
        }
        let allowance = limits.max_points.saturating_sub(total);
        let cap = allowance.min(MAX_POINTS);
        let points = decode_trace(trace.element, context, cap).map_err(|error| match error {
            Error::TooManyPoints { .. } if allowance < MAX_POINTS => Error::TooManyPoints { max: limits.max_points },
            Error::TooManyPoints { .. } => Error::TooManyStrokePoints { max: MAX_POINTS },
            other => other,
        })?;
        total = total.checked_add(points.len()).ok_or(Error::TooManyPoints { max: limits.max_points })?;
        if total > limits.max_points {
            return Err(Error::TooManyPoints { max: limits.max_points });
        }
        strokes.push(Stroke { points, brush, color, order, creation_id: None, pressure_max: context.pressure_max });
    }
    Ok(Ink { strokes, timestamp })
}

/// Writes an InkML part.
///
/// # Errors
///
/// The limit errors when the ink is too large ([`Error::TooLarge`] when the markup would exceed
/// [`Limits::max_bytes`], [`Error::TooManyStrokes`], [`Error::TooManyPoints`]), and
/// [`Error::InvalidStroke`] when a stroke holds values the format cannot store (no points,
/// out-of-range coordinates or brush dimensions, a pressure on only some points, an extra property
/// that shadows one this crate reads, is padded, exceeds its reader's count and length bounds, or
/// holds a character XML cannot carry). Clamping or stripping such a stroke silently would make a
/// save lossy.
pub fn write(ink: &Ink, limits: &Limits) -> Result<String, Error> {
    if ink.strokes.len() > limits.max_strokes {
        return Err(Error::TooManyStrokes { max: limits.max_strokes });
    }
    let mut total = 0usize;
    for (index, stroke) in ink.strokes.iter().enumerate() {
        if let Some(reason) = stroke.invalid_reason() {
            return Err(Error::InvalidStroke { index, reason });
        }
        // `esc_attr` drops characters XML 1.0 cannot carry; a save must refuse them instead of
        // silently changing a name or value the file meant to preserve.
        if !stroke.brush.extra.iter().all(|(name, value)| is_xml_text(name) && is_xml_text(value)) {
            return Err(Error::InvalidStroke { index, reason: "a brush property has a character XML cannot carry" });
        }
        total = total.checked_add(stroke.points.len()).ok_or(Error::TooManyPoints { max: limits.max_points })?;
    }
    if total > limits.max_points {
        return Err(Error::TooManyPoints { max: limits.max_points });
    }
    if let Some(text) = &ink.timestamp
        && (text.len() > MAX_TIMESTAMP || !is_xml_text(text))
    {
        return Err(Error::BadValue { what: "timestamp", value: text.chars().take(32).collect() });
    }

    let mut out = String::with_capacity(512usize.saturating_add(total.saturating_mul(12)).min(limits.max_bytes));
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    out.push_str("<inkml:ink xmlns:inkml=\"");
    out.push_str(NS);
    out.push_str("\">");
    within_bytes(&out, limits)?;
    if let Some(text) = &ink.timestamp {
        // InkML's timestamp is an empty element: its id is `xml:id` and its time an attribute.
        out.push_str("<inkml:timestamp xml:id=\"ts\" timeString=\"");
        out.push_str(&craft_xml::esc_attr(text));
        out.push_str("\"/>");
        within_bytes(&out, limits)?;
    }
    if !ink.strokes.is_empty() {
        out.push_str("<inkml:definitions>");
        // One context per channel set: a trace with pressure needs the F channel, one without
        // must not gain a zero-pressure channel it would read back as recorded. Each declared
        // device range gets its own context so imported samples keep their scale on save.
        let mut pressure_ranges: Vec<u16> = Vec::new();
        let mut pressure_ids: HashMap<u16, usize> = HashMap::new();
        for stroke in &ink.strokes {
            if stroke.has_pressure() && !pressure_ids.contains_key(&stroke.pressure_max) {
                let id = pressure_ranges.len() + 1;
                pressure_ids.insert(stroke.pressure_max, id);
                pressure_ranges.push(stroke.pressure_max);
            }
        }
        out.push_str(&context_xml("ctx0", None));
        within_bytes(&out, limits)?;
        for (i, &pressure_max) in pressure_ranges.iter().enumerate() {
            out.push_str(&context_xml(&format!("ctx{}", i + 1), Some(pressure_max)));
            within_bytes(&out, limits)?;
        }
        for (i, stroke) in ink.strokes.iter().enumerate() {
            out.push_str(&brush_xml(&format!("br{i}"), stroke));
            within_bytes(&out, limits)?;
        }
        out.push_str("</inkml:definitions>");
        within_bytes(&out, limits)?;
        for (i, stroke) in ink.strokes.iter().enumerate() {
            let context = if stroke.has_pressure() { pressure_ids.get(&stroke.pressure_max).copied().unwrap_or(0) } else { 0 };
            let trace = encode_trace(stroke);
            out.push_str("<inkml:trace contextRef=\"#ctx");
            let _ = std::fmt::Write::write_fmt(&mut out, format_args!("{context}\" brushRef=\"#br{i}\">"));
            out.push_str(&trace);
            out.push_str("</inkml:trace>");
            within_bytes(&out, limits)?;
        }
    }
    out.push_str("</inkml:ink>");
    within_bytes(&out, limits)?;
    Ok(out)
}

/// Refuses output that has outgrown the byte limit, before more of it is built, so an oversized
/// part is never fully allocated and a saved part is always one [`read`] accepts at these limits.
fn within_bytes(out: &str, limits: &Limits) -> Result<(), Error> {
    if out.len() > limits.max_bytes {
        return Err(Error::TooLarge { size: out.len(), max: limits.max_bytes });
    }
    Ok(())
}

/// Whether every character of `text` is one XML 1.0 carries, so escaping it loses nothing.
fn is_xml_text(text: &str) -> bool {
    text.chars().all(craft_xml::is_xml_char)
}

/// Canonical prefixes: every InkML element reads as `inkml:<local>`, whatever prefix the file
/// used, and an element in another namespace never matches.
static NAMESPACES: [(&str, &str); 1] = [("inkml", NS)];
const CANONICAL: Canonical<'static> = Canonical::new(&NAMESPACES);

/// The definitions of a part: its contexts and brushes, with each id's first definition indexed
/// so resolving a reference costs one lookup rather than a scan of every definition.
struct Definitions {
    contexts: Vec<Context>,
    brushes: Vec<BrushDef>,
    context_ids: HashMap<String, usize>,
    brush_ids: HashMap<String, usize>,
}

/// One context's trace format, and the brush its traces inherit when they name none.
struct Context {
    /// The context's `brushRef`, used when neither the trace nor its groups name a brush.
    brush: Option<String>,
    channels: Vec<ChannelDef>,
    x: usize,
    y: usize,
    f: Option<usize>,
    /// The device maximum declared by the F pressure channel, or [`MAX_PRESSURE`] when absent.
    pressure_max: u16,
}

/// One channel of a trace format.
struct ChannelDef {
    name: String,
    resolution: f64,
    min: Option<f64>,
    max: Option<f64>,
}

/// One brush element and the stroke data its properties carry.
struct BrushDef {
    brush: Brush,
    color: Color,
    order: u32,
}

/// A trace with the references in force at it, inherited from its groups.
struct TraceRef<'a> {
    element: &'a El,
    context: Option<&'a str>,
    brush: Option<&'a str>,
}

impl Definitions {
    /// Every top-level `inkml:definitions` block of `root`, in document order. An id keeps its
    /// first definition across blocks, and every block's children are validated.
    fn read(root: &El) -> Result<Definitions, Error> {
        let mut definitions = Definitions { contexts: Vec::new(), brushes: Vec::new(), context_ids: HashMap::new(), brush_ids: HashMap::new() };
        for block in root.children("inkml:definitions") {
            only_children(&["inkml:context", "inkml:brush"], block)?;
            for child in block.children("inkml:context") {
                if let Some(id) = element_id(child) {
                    definitions.context_ids.entry(id).or_insert(definitions.contexts.len());
                }
                definitions.contexts.push(read_context(child)?);
            }
            for child in block.children("inkml:brush") {
                if let Some(id) = element_id(child) {
                    definitions.brush_ids.entry(id).or_insert(definitions.brushes.len());
                }
                definitions.brushes.push(read_brush(child)?);
            }
        }
        Ok(definitions)
    }

    fn context(&self, reference: Option<&str>) -> Result<&Context, Error> {
        match reference {
            Some(reference) => {
                let id = reference_id(reference)?;
                self.context_ids.get(id).and_then(|index| self.contexts.get(*index)).ok_or_else(|| Error::DanglingRef(reference.to_owned()))
            }
            None => self.contexts.first().ok_or(Error::Missing("inkml:context")),
        }
    }

    fn brush(&self, reference: Option<&str>) -> Result<&BrushDef, Error> {
        match reference {
            Some(reference) => {
                let id = reference_id(reference)?;
                self.brush_ids.get(id).and_then(|index| self.brushes.get(*index)).ok_or_else(|| Error::DanglingRef(reference.to_owned()))
            }
            None => self.brushes.first().ok_or(Error::Missing("inkml:brush")),
        }
    }
}

/// The id a `#id` reference names.
fn reference_id(reference: &str) -> Result<&str, Error> {
    let trimmed = reference.trim();
    match trimmed.strip_prefix('#') {
        Some(id) if !id.is_empty() => Ok(id),
        _ => Err(Error::DanglingRef(reference.to_owned())),
    }
}

/// The element's id: `xml:id` as InkML defines it, or a plain `id` some writers use.
fn element_id(el: &El) -> Option<String> {
    el.attr("xml:id").or_else(|| el.attr("id")).map(str::to_owned)
}

/// The only child of `el` named `name`. A selector that took the first of two would silently drop
/// whatever the second holds, so a repeated container is refused.
fn only_child<'a>(el: &'a El, name: &'a str) -> Result<Option<&'a El>, Error> {
    let mut found = None;
    for child in el.children(name) {
        if found.replace(child).is_some() {
            return Err(Error::BadValue { what: "duplicate element", value: name.to_owned() });
        }
    }
    Ok(found)
}

/// Refuses any child element not named in `allowed`.
fn only_children(allowed: &[&str], el: &El) -> Result<(), Error> {
    for child in el.elements() {
        if !allowed.contains(&child.name.as_str()) {
            return Err(Error::Unsupported(child.name.clone()));
        }
    }
    Ok(())
}

fn read_context(el: &El) -> Result<Context, Error> {
    // MS-ODRAWXML places a timestamp beside `inkSource` inside a context; it is ignored and not
    // persisted, but it must be a leaf: a child would be dropped by a save.
    only_children(&["inkml:inkSource", "inkml:timestamp"], el)?;
    if let Some(timestamp) = only_child(el, "inkml:timestamp")? {
        only_children(&[], timestamp)?;
    }
    let source = only_child(el, "inkml:inkSource")?.ok_or(Error::Missing("inkml:inkSource"))?;
    only_children(&["inkml:traceFormat", "inkml:channelProperties"], source)?;
    let format = only_child(source, "inkml:traceFormat")?.ok_or(Error::Missing("inkml:traceFormat"))?;
    only_children(&["inkml:channel"], format)?;
    let properties = only_child(source, "inkml:channelProperties")?;
    if let Some(properties) = properties {
        only_children(&["inkml:channelProperty"], properties)?;
        // A channel property is a leaf: anything inside it would be dropped by a save.
        for property in properties.children("inkml:channelProperty") {
            only_children(&[], property)?;
        }
    }
    let mut channels: Vec<ChannelDef> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut pressure_max = MAX_PRESSURE;
    for channel in format.children("inkml:channel") {
        only_children(&[], channel)?;
        let name = channel.attr("name").ok_or(Error::BadValue { what: "channel", value: String::new() })?;
        let kind = channel.attr("type").unwrap_or("integer");
        if kind != "integer" {
            return Err(Error::BadValue { what: "channel type", value: kind.to_owned() });
        }
        if !seen.insert(name) {
            return Err(Error::BadValue { what: "duplicate channel", value: name.to_owned() });
        }
        // Refuse the seventeenth channel before the property scan runs for it: the scan is over
        // every `channelProperty`, so a later check would still pay it for every extra channel.
        if channels.len() == MAX_CHANNELS {
            return Err(Error::BadValue { what: "channel count", value: (MAX_CHANNELS + 1).to_string() });
        }
        let bound = |attribute: &str| -> Result<Option<f64>, Error> {
            let Some(text) = channel.attr(attribute) else { return Ok(None) };
            text.trim()
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
                .map(Some)
                .ok_or_else(|| Error::BadValue { what: "channel range", value: format!("{attribute} {text}") })
        };
        let (min, max) = (bound("min")?, bound("max")?);
        if name == "F" {
            // Pressure is stored as a device value in 0..=the declared maximum, and that maximum is
            // written back with the samples. A physical unit, a non-zero minimum or an empty range
            // cannot be represented and is refused rather than silently rewritten.
            if let Some(units) = channel.attr("units")
                && units.trim() != "dev"
            {
                return Err(Error::BadValue { what: "channel units", value: units.to_owned() });
            }
            if let Some(min) = min
                && min != 0.0
            {
                let text = channel.attr("min").unwrap_or_default();
                return Err(Error::BadValue { what: "channel range", value: format!("min {text}") });
            }
            if let Some(max) = max {
                if max.fract() != 0.0 || !(1.0..=f64::from(u16::MAX)).contains(&max) {
                    let text = channel.attr("max").unwrap_or_default();
                    return Err(Error::BadValue { what: "channel range", value: format!("max {text}") });
                }
                pressure_max = max as u16;
            }
        }
        channels.push(ChannelDef { name: name.to_owned(), resolution: DEFAULT_RESOLUTION, min, max });
    }
    if channels.is_empty() {
        return Err(Error::BadValue { what: "channel count", value: channels.len().to_string() });
    }
    // A resolution the part supplies must target a declared channel, be usable and unambiguous;
    // only an absent one takes the default, and two for one channel are refused rather than
    // resolved by document order.
    let mut supplied: Vec<Option<&El>> = vec![None; channels.len()];
    if let Some(properties) = properties {
        for property in properties.children("inkml:channelProperty") {
            if property.attr("name") != Some("resolution") {
                continue;
            }
            let target = property.attr("channel").ok_or(Error::BadValue { what: "channel resolution", value: String::new() })?;
            let Some(index) = channels.iter().position(|channel| channel.name == target) else {
                return Err(Error::BadValue { what: "channel resolution", value: target.to_owned() });
            };
            if supplied[index].replace(property).is_some() {
                return Err(Error::BadValue { what: "duplicate resolution", value: target.to_owned() });
            }
        }
    }
    for (channel, property) in channels.iter_mut().zip(supplied) {
        if let Some(property) = property {
            channel.resolution = channel_resolution(property, &channel.name)?;
        }
    }
    let position = |name: &str| channels.iter().position(|c| c.name == name);
    let (x, y) = (position("X").ok_or(Error::Missing("X channel"))?, position("Y").ok_or(Error::Missing("Y channel"))?);
    let f = position("F");
    Ok(Context { brush: el.attr("brushRef").map(str::to_owned), channels, x, y, f, pressure_max })
}

/// A channel's resolution in values per centimetre. `units` names either inverse lengths the
/// values count (`1/cm`, the default, `1/mm`, `1/in`, `1/pt`) or the length of one value (`cm`,
/// `mm`, `in`, `pt`). A device unit is only meaningful for a channel whose values are not
/// coordinates, so it is accepted there and the resolution is unused; any other unit is refused
/// rather than assumed to be `1/cm`.
fn channel_resolution(property: &El, channel: &str) -> Result<f64, Error> {
    let units = property.attr("units").unwrap_or("1/cm");
    if units.trim() == "1/dev" && channel != "X" && channel != "Y" {
        return Ok(DEFAULT_RESOLUTION);
    }
    let (scale, direct) = match units.trim() {
        "" | "1/cm" => (1.0, false),
        "1/mm" => (10.0, false),
        "1/in" => (1.0 / 2.54, false),
        "1/pt" => (72.0 / 2.54, false),
        "cm" => (1.0, true),
        "mm" => (0.1, true),
        "in" => (2.54, true),
        "pt" => (2.54 / 72.0, true),
        other => return Err(Error::BadValue { what: "channel units", value: other.to_owned() }),
    };
    let value = property.attr("value").ok_or(Error::BadValue { what: "channel resolution", value: String::new() })?;
    let number = value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 1e9)
        .ok_or_else(|| Error::BadValue { what: "channel resolution", value: value.to_owned() })?;
    let resolution = if direct { 1.0 / (number * scale) } else { number * scale };
    if !resolution.is_finite() || resolution <= 0.0 {
        return Err(Error::BadValue { what: "channel resolution", value: value.to_owned() });
    }
    Ok(resolution)
}

fn read_brush(el: &El) -> Result<BrushDef, Error> {
    only_children(&["inkml:brushProperty"], el)?;
    // A brush that inherits from another brush is not representable: refuse it rather than drop
    // the base brush's properties.
    if let Some(reference) = el.attr("brushRef") {
        return Err(Error::BadValue { what: "brushRef", value: reference.to_owned() });
    }
    let mut brush = Brush::default();
    let mut color = Color::BLACK;
    let mut order = 0u32;
    let mut explicit_tool: Option<Tool> = None;
    let mut pencil = false;
    let mut mask_pen = false;
    let mut height: Option<f32> = None;
    for property in el.children("inkml:brushProperty") {
        only_children(&[], property)?;
        // A name is matched trimmed, so a foreign part's `" width"` sets the width rather than
        // becoming an extra property this crate would refuse to write back.
        let name = property.attr("name").ok_or(Error::BadValue { what: "brush property", value: String::new() })?.trim();
        if name.is_empty() {
            return Err(Error::BadValue { what: "brush property", value: String::new() });
        }
        let value = property.attr("value").ok_or(Error::BadValue { what: "brush property value", value: name.to_owned() })?;
        match name {
            "width" => brush.width_cm = brush_cm(value, property.attr("units"))?,
            "height" => height = Some(brush_cm(value, property.attr("units"))?),
            "color" => color = Color::from_hex(value).ok_or_else(|| Error::BadValue { what: "brush colour", value: value.to_owned() })?,
            // Only the values the model can write back are accepted: anything else would be
            // dropped or changed by a save.
            "tip" => match value.trim() {
                "rectangle" => mask_pen = true,
                // Office defines `ellipse` as the default tip: a pen, written back without it.
                "ellipse" => {}
                other => return Err(Error::BadValue { what: "tip", value: other.to_owned() }),
            },
            "rasterOp" => match value.trim() {
                "maskPen" => mask_pen = true,
                "copyPen" => {}
                other => return Err(Error::BadValue { what: "rasterOp", value: other.to_owned() }),
            },
            "inkEffects" => {
                let name = value.trim().to_ascii_lowercase();
                if name == "pencil" {
                    pencil = true;
                } else {
                    brush.effect = Some(Effect::from_name(&name).ok_or(Error::BadValue { what: "inkEffects", value: value.to_owned() })?);
                }
            }
            "ignorePressure" => match value.trim() {
                "0" | "1" | "true" | "false" => {}
                other => return Err(Error::BadValue { what: "ignorePressure", value: other.to_owned() }),
            },
            "anchorX" => brush.anchor[0] = phase(value)?,
            "anchorY" => brush.anchor[1] = phase(value)?,
            "scaleFactor" => brush.scale = scale_factor(value)?,
            "craftOrder" | "gridcraftOrder" => {
                order = value.trim().parse::<u32>().map_err(|_| Error::BadValue { what: "craftOrder", value: value.to_owned() })?
            }
            "craftTool" | "gridcraftTool" => {
                explicit_tool = Some(Tool::from_name(value).ok_or_else(|| Error::BadValue { what: "craftTool", value: value.to_owned() })?);
            }
            other => {
                // The model keeps only a name and a value for an extra property; a unit would be
                // dropped by a save, so an extra that supplies one is refused rather than
                // written back without it.
                if property.attr("units").is_some() {
                    return Err(Error::BadValue { what: "brush property units", value: other.to_owned() });
                }
                if brush.extra.len() == MAX_EXTRA_PROPS
                    || other.len() > MAX_EXTRA_NAME
                    || value.len() > MAX_EXTRA_VALUE
                    || !other.chars().all(is_xml_char)
                    || !value.chars().all(is_xml_char)
                {
                    return Err(Error::BadValue { what: "brush property", value: other.to_owned() });
                }
                brush.extra.push((other.to_owned(), value.to_owned()));
            }
        }
    }
    // A brush without a `height` is round: its height is its width, not the default.
    brush.height_cm = height.unwrap_or(brush.width_cm);
    brush.tool = match explicit_tool {
        Some(tool) => tool,
        None if pencil => Tool::Pencil,
        None if mask_pen => Tool::Highlighter,
        None => Tool::Pen,
    };
    Ok(BrushDef { brush, color, order })
}

/// A texture phase value: finite, clamped to the range the format stores.
fn phase(value: &str) -> Result<f32, Error> {
    finite(value).map(|v| v.clamp(-MAX_ANCHOR, MAX_ANCHOR)).ok_or_else(|| Error::BadValue { what: "texture phase", value: value.to_owned() })
}

/// A texture scale: finite and at most the largest the format stores. A positive value keeps its
/// exact value (subnormals included); a finite non-positive one is meaningless and reads as the
/// default; a non-finite one is refused, not defaulted.
fn scale_factor(value: &str) -> Result<f32, Error> {
    match finite(value) {
        Some(v) if v > 0.0 => Ok(v.min(MAX_SCALE)),
        Some(_) => Ok(1.0),
        None => Err(Error::BadValue { what: "texture scale", value: value.to_owned() }),
    }
}

/// A brush dimension in centimetres, clamped to the range the format stores. `units` names the
/// length the value is in: `cm` (the default), `mm`, `in` or `pt`. A unit that cannot be
/// converted (including a device-relative one) is refused rather than stored as centimetres.
fn brush_cm(value: &str, units: Option<&str>) -> Result<f32, Error> {
    let per_unit = match units {
        None => 1.0,
        Some(units) => match units.trim() {
            "" | "cm" => 1.0,
            "mm" => 0.1,
            "in" => 2.54,
            "pt" => 2.54 / 72.0,
            other => return Err(Error::BadValue { what: "brush units", value: other.to_owned() }),
        },
    };
    let cm = finite(value).map(|v| f64::from(v) * per_unit).ok_or_else(|| Error::BadValue { what: "brush size", value: value.to_owned() })?;
    Ok((cm as f32).clamp(MIN_BRUSH_CM, MAX_BRUSH_CM))
}

/// The first finite `f32` in `value`, ignoring surrounding whitespace.
fn finite(value: &str) -> Option<f32> {
    value.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

/// Collects every trace below `el` in document order, with the references inherited from its
/// groups.
fn collect_traces<'a>(
    el: &'a El,
    context: Option<&'a str>,
    brush: Option<&'a str>,
    depth: usize,
    limits: &Limits,
    out: &mut Vec<TraceRef<'a>>,
) -> Result<(), Error> {
    if depth > limits.max_depth {
        return Err(Error::TooDeep { max: limits.max_depth });
    }
    for child in el.elements() {
        match child.name.as_str() {
            "inkml:trace" => {
                out.push(TraceRef { element: child, context: child.attr("contextRef").or(context), brush: child.attr("brushRef").or(brush) });
                if out.len() > limits.max_strokes {
                    return Err(Error::TooManyStrokes { max: limits.max_strokes });
                }
            }
            "inkml:traceGroup" => {
                collect_traces(child, child.attr("contextRef").or(context), child.attr("brushRef").or(brush), depth.saturating_add(1), limits, out)?
            }
            // A trace-group timestamp is ignored like the context's, but its children would be
            // dropped by a save, so it must be a leaf.
            "inkml:timestamp" => only_children(&[], child)?,
            "inkml:annotation" | "inkml:annotationXML" | "inkml:definitions" => {}
            other => return Err(Error::Unsupported(other.to_owned())),
        }
    }
    Ok(())
}

/// One channel's difference-decoding state: its last value, its last first difference (the
/// velocity), its last second difference (the acceleration a `*` continues), and the prefix
/// written for the last value, which a value without a prefix inherits.
#[derive(Clone, Copy, Default)]
struct Channel {
    value: i64,
    diff: i64,
    accel: i64,
    prefix: Option<char>,
}

/// The decoded points of a trace.
fn decode_trace(el: &El, context: &Context, max_points: usize) -> Result<Vec<StrokePoint>, Error> {
    // A channel the model cannot represent would have its samples dropped on save, so a trace that
    // names such a context is refused rather than read lossily.
    if let Some(channel) = context.channels.iter().find(|c| !matches!(c.name.as_str(), "X" | "Y" | "F")) {
        return Err(Error::BadValue { what: "channel", value: channel.name.clone() });
    }
    only_children(&[], el)?;
    let mut state = vec![Channel::default(); context.channels.len()];
    let mut points: Vec<StrokePoint> = Vec::new();
    let text = el.text();
    let mut samples = text.split(',').peekable();
    while let Some(point) = samples.next() {
        // InkML allows one optional final comma; an empty sample anywhere else carries no point.
        // The iterator is not collected: an 8 MiB comma-only trace would otherwise retain
        // millions of empty slices before the first one is rejected.
        if point.trim().is_empty() {
            if samples.peek().is_none() {
                continue;
            }
            return Err(Error::BadValue { what: "trace point", value: String::new() });
        }
        if points.len() == max_points {
            return Err(Error::TooManyPoints { max: max_points });
        }
        let mut rest = point;
        let mut values: Vec<i64> = Vec::with_capacity(context.channels.len());
        for channel in state.iter_mut() {
            let (written, raw, tail) = scan_value(rest).ok_or_else(|| Error::BadValue { what: "trace value", value: point.trim().to_owned() })?;
            rest = tail;
            if written == Some('*') {
                // The InkML wildcard: the value stays when the channel is explicit, and under
                // difference encoding it continues the previous velocity (`'`) or acceleration
                // (`"`). It changes no prefix, so following unprefixed values still inherit one.
                if channel.prefix.is_none() {
                    return Err(Error::BadValue { what: "trace value", value: point.trim().to_owned() });
                }
                let (value, diff, accel) = match channel.prefix {
                    None | Some('!') => (Some(channel.value), 0, 0),
                    Some('\'') => (channel.value.checked_add(channel.diff), channel.diff, 0),
                    Some('"') => match channel.diff.checked_add(channel.accel) {
                        Some(diff) => (channel.value.checked_add(diff), diff, channel.accel),
                        None => (None, channel.diff, channel.accel),
                    },
                    Some(_) => (None, channel.diff, channel.accel),
                };
                let value = value.ok_or_else(|| Error::BadValue { what: "trace value", value: point.trim().to_owned() })?;
                if i32::try_from(value).is_err() {
                    return Err(Error::BadValue { what: "trace value", value: point.trim().to_owned() });
                }
                *channel = Channel { value, diff, accel, prefix: channel.prefix };
                values.push(value);
                continue;
            }
            // A difference or wildcard with no earlier value has no history to apply to.
            if matches!(written, Some('\'') | Some('"')) && channel.prefix.is_none() {
                return Err(Error::BadValue { what: "trace value", value: point.trim().to_owned() });
            }
            // A value with no prefix of its own carries the channel's previous difference order.
            let prefix = written.or(channel.prefix).unwrap_or('!');
            let raw = raw.ok_or_else(|| Error::BadValue { what: "trace value", value: point.trim().to_owned() })?;
            let value = match prefix {
                '!' => Some(raw),
                '\'' => channel.value.checked_add(raw),
                '"' => channel.diff.checked_add(raw).and_then(|d| channel.value.checked_add(d)),
                _ => None,
            }
            .ok_or_else(|| Error::BadValue { what: "trace value", value: point.trim().to_owned() })?;
            if i32::try_from(value).is_err() {
                return Err(Error::BadValue { what: "trace value", value: point.trim().to_owned() });
            }
            let (diff, accel) = match prefix {
                '!' => {
                    let d =
                        value.checked_sub(channel.value).ok_or_else(|| Error::BadValue { what: "trace value", value: point.trim().to_owned() })?;
                    (if channel.prefix.is_none() { 0 } else { d }, 0)
                }
                '\'' => (raw, 0),
                '"' => (channel.diff.checked_add(raw).ok_or_else(|| Error::BadValue { what: "trace value", value: point.trim().to_owned() })?, raw),
                _ => (channel.diff, channel.accel),
            };
            *channel = Channel { value, diff, accel, prefix: Some(prefix) };
            values.push(value);
        }
        if !rest.bytes().all(is_wsp) {
            return Err(Error::BadValue { what: "trace point", value: point.trim().to_owned() });
        }
        let coordinate = |index: usize| -> Result<f64, Error> {
            let value = values.get(index).copied().unwrap_or(0);
            let channel = context.channels.get(index);
            let value = value as f64;
            if channel.is_some_and(|channel| channel.min.is_some_and(|min| value < min) || channel.max.is_some_and(|max| value > max)) {
                return Err(Error::BadValue { what: "trace coordinate", value: point.trim().to_owned() });
            }
            let resolution = channel.map_or(DEFAULT_RESOLUTION, |channel| channel.resolution);
            let cm = value / resolution;
            if !cm.is_finite() || cm.abs() > MAX_COORD_CM {
                return Err(Error::BadValue { what: "trace coordinate", value: point.trim().to_owned() });
            }
            Ok(cm)
        };
        let (x, y) = (coordinate(context.x)?, coordinate(context.y)?);
        let pressure = match context.f {
            Some(index) => {
                let value = values.get(index).copied().unwrap_or(0);
                let pressure = u16::try_from(value)
                    .ok()
                    .filter(|v| *v <= context.pressure_max)
                    .ok_or_else(|| Error::BadValue { what: "trace pressure", value: value.to_string() })?;
                Some(pressure)
            }
            None => None,
        };
        points.push(StrokePoint { x, y, pressure });
    }
    if points.is_empty() {
        return Err(Error::Missing("trace point"));
    }
    Ok(points)
}

/// An ASCII whitespace byte, as the trace grammar allows it between values.
fn is_wsp(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

/// Scans one value of a trace point as InkML allows it: an optional difference-order prefix
/// (`!`, `'`, `"` or `*`), optional whitespace, an optional minus sign and digits
/// (`value ::= difference_order? wsp* "-"? wsp* integer`). Whitespace before a value is optional,
/// so Excel's compact `'2117'529` holds two values; a prefix, a sign or whitespace separates them.
/// Returns the prefix (when written), its number (`None` for `*`) and the rest of the point.
fn scan_value(s: &str) -> Option<(Option<char>, Option<i64>, &str)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && is_wsp(bytes[i]) {
        i += 1;
    }
    let prefix = match bytes.get(i) {
        Some(b @ (b'!' | b'\'' | b'"' | b'*')) => {
            i += 1;
            Some(*b as char)
        }
        _ => None,
    };
    while i < bytes.len() && is_wsp(bytes[i]) {
        i += 1;
    }
    let rest = s.get(i..)?;
    if prefix == Some('*') {
        return Some((prefix, None, rest));
    }
    let b = rest.as_bytes();
    let negative = b.first() == Some(&b'-');
    let mut j = usize::from(negative);
    while j < b.len() && is_wsp(b[j]) {
        j += 1;
    }
    let digits = j;
    let number = if b.get(j) == Some(&b'#') {
        // InkML 1.0 section 3.2.1 also allows a hexadecimal number: `#` then uppercase hex digits.
        j += 1;
        let start = j;
        while j < b.len() && (b[j].is_ascii_digit() || matches!(b[j], b'A'..=b'F')) {
            j += 1;
        }
        if j == start {
            return None;
        }
        let magnitude = u64::from_str_radix(rest.get(start..j)?, 16).ok()?;
        let signed = if negative { -i128::from(magnitude) } else { i128::from(magnitude) };
        i64::try_from(signed).ok()?
    } else {
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j == digits {
            return None;
        }
        // Parse the sign with the digits (keeps i64::MIN representable); whitespace between them,
        // which Excel never writes, needs a tiny copy.
        if digits == usize::from(negative) {
            rest.get(..j)?.parse::<i64>().ok()?
        } else {
            let mut text = String::with_capacity(j - digits + 1);
            if negative {
                text.push('-');
            }
            text.push_str(rest.get(digits..j)?);
            text.parse::<i64>().ok()?
        }
    };
    Some((prefix, Some(number), rest.get(j..)?))
}

/// One context element: its trace format and channel properties.
fn context_xml(id: &str, pressure_max: Option<u16>) -> String {
    let mut out = String::with_capacity(900);
    out.push_str("<inkml:context xml:id=\"");
    out.push_str(id);
    out.push_str("\"><inkml:inkSource xml:id=\"src-");
    out.push_str(id);
    out.push_str("\"><inkml:traceFormat>");
    out.push_str(
        "<inkml:channel name=\"X\" type=\"integer\" min=\"-2147483647\" max=\"2147483647\" units=\"cm\"/><inkml:channel name=\"Y\" type=\"integer\" min=\"-2147483647\" max=\"2147483647\" units=\"cm\"/>",
    );
    if let Some(pressure_max) = pressure_max {
        out.push_str("<inkml:channel name=\"F\" type=\"integer\" min=\"0\" max=\"");
        out.push_str(&pressure_max.to_string());
        out.push_str("\" units=\"dev\"/>");
    }
    out.push_str("</inkml:traceFormat><inkml:channelProperties>");
    out.push_str(
        "<inkml:channelProperty channel=\"X\" name=\"resolution\" value=\"1000\" units=\"1/cm\"/><inkml:channelProperty channel=\"Y\" name=\"resolution\" value=\"1000\" units=\"1/cm\"/>",
    );
    if pressure_max.is_some() {
        out.push_str("<inkml:channelProperty channel=\"F\" name=\"resolution\" value=\"0\" units=\"1/dev\"/>");
    }
    out.push_str("</inkml:channelProperties></inkml:inkSource></inkml:context>");
    out
}

/// One brush element for a stroke: its dimensions and colour, the Office markers for the kinds
/// Office can draw, the texture and phase, and the two neutral properties Office cannot express.
fn brush_xml(id: &str, stroke: &Stroke) -> String {
    let brush = &stroke.brush;
    let mut out = String::with_capacity(400);
    out.push_str("<inkml:brush xml:id=\"");
    out.push_str(id);
    out.push_str("\"><inkml:brushProperty name=\"width\" value=\"");
    out.push_str(&brush.width_cm.to_string());
    out.push_str("\" units=\"cm\"/><inkml:brushProperty name=\"height\" value=\"");
    out.push_str(&brush.height_cm.to_string());
    out.push_str("\" units=\"cm\"/><inkml:brushProperty name=\"color\" value=\"");
    out.push_str(&stroke.color.to_hex());
    out.push_str("\"/>");
    match brush.tool {
        Tool::Pencil => out.push_str("<inkml:brushProperty name=\"ignorePressure\" value=\"1\"/>"),
        Tool::Highlighter => out.push_str(
            "<inkml:brushProperty name=\"tip\" value=\"rectangle\"/><inkml:brushProperty name=\"rasterOp\" value=\"maskPen\"/><inkml:brushProperty name=\"ignorePressure\" value=\"1\"/>",
        ),
        Tool::Pen | Tool::FountainPen | Tool::BrushPen => {}
    }
    if brush.tool == Tool::Pencil && brush.effect.is_none() {
        out.push_str("<inkml:brushProperty name=\"inkEffects\" value=\"pencil\"/>");
    }
    if let Some(effect) = brush.effect {
        out.push_str("<inkml:brushProperty name=\"inkEffects\" value=\"");
        out.push_str(effect.inkml_name());
        out.push_str("\"/>");
    }
    let phase = brush.anchor != [0.0, 0.0] || brush.scale != 1.0;
    if brush.effect.is_some() || phase {
        out.push_str("<inkml:brushProperty name=\"anchorX\" value=\"");
        out.push_str(&brush.anchor[0].to_string());
        out.push_str("\"/><inkml:brushProperty name=\"anchorY\" value=\"");
        out.push_str(&brush.anchor[1].to_string());
        out.push_str("\"/><inkml:brushProperty name=\"scaleFactor\" value=\"");
        out.push_str(&brush.scale.to_string());
        out.push_str("\"/>");
    }
    let tool = match brush.tool {
        Tool::FountainPen => Some("fountainPen"),
        Tool::BrushPen => Some("brushPen"),
        Tool::Pencil if brush.effect.is_some() => Some("pencil"),
        Tool::Pen | Tool::Pencil | Tool::Highlighter => None,
    };
    if let Some(tool) = tool {
        out.push_str("<inkml:brushProperty name=\"craftTool\" value=\"");
        out.push_str(tool);
        out.push_str("\"/>");
    }
    out.push_str("<inkml:brushProperty name=\"craftOrder\" value=\"");
    out.push_str(&stroke.order.to_string());
    out.push_str("\"/>");
    for (name, value) in &brush.extra {
        out.push_str("<inkml:brushProperty name=\"");
        out.push_str(&craft_xml::esc_attr(name));
        out.push_str("\" value=\"");
        out.push_str(&craft_xml::esc_attr(value));
        out.push_str("\"/>");
    }
    out.push_str("</inkml:brush>");
    out
}

/// The trace text: the W3C difference encoding. The first point is explicit, the second holds
/// its first differences, every later point its second differences (prefixed once per channel,
/// then inherited).
fn encode_trace(stroke: &Stroke) -> String {
    let pressure: Vec<i64> = stroke.points.iter().map(|p| i64::from(p.pressure.unwrap_or(0))).collect();
    let has_pressure = stroke.has_pressure();
    let channels = 2 + usize::from(has_pressure);
    let points: Vec<[i64; 2]> = stroke
        .points
        .iter()
        .map(|point| {
            let unit = |cm: f64| (cm * TRACE_UNITS_PER_CM).round() as i64;
            [unit(point.x), unit(point.y)]
        })
        .collect();
    let value = |i: usize, c: usize| -> i64 { if c < 2 { points.get(i).map_or(0, |q| q[c]) } else { pressure.get(i).copied().unwrap_or(0) } };
    let mut out = String::with_capacity(points.len() * channels * 5);
    for (i, _) in points.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        for c in 0..channels {
            if c > 0 {
                out.push(' ');
            }
            use std::fmt::Write as _;
            let _ = match i {
                0 => write!(out, "!{}", value(i, c)),
                1 => write!(out, "'{}", value(i, c).saturating_sub(value(0, c))),
                2 => {
                    let second = second_difference(&points, &pressure, c, 2);
                    write!(out, "\"{second}")
                }
                _ => {
                    let second = second_difference(&points, &pressure, c, i);
                    write!(out, "{second}")
                }
            };
        }
    }
    out
}

/// The second difference at index `i`: `(v[i] - v[i-1]) - (v[i-1] - v[i-2])`, saturating so a
/// point at the cap cannot wrap.
fn second_difference(points: &[[i64; 2]], pressure: &[i64], channel: usize, i: usize) -> i64 {
    let value = |k: usize| -> i64 { if channel < 2 { points.get(k).map_or(0, |q| q[channel]) } else { pressure.get(k).copied().unwrap_or(0) } };
    let prev = i.saturating_sub(1);
    let prev2 = i.saturating_sub(2);
    value(i).saturating_sub(value(prev)).saturating_sub(value(prev).saturating_sub(value(prev2)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_difference_grammar_scans_compact_and_spaced_values() {
        assert_eq!(scan_value("!12"), Some((Some('!'), Some(12), "")));
        assert_eq!(scan_value("'2117'529"), Some((Some('\''), Some(2117), "'529")));
        assert_eq!(scan_value(" - 42 rest"), Some((None, Some(-42), " rest")));
        assert_eq!(scan_value("*"), Some((Some('*'), None, "")));
        assert_eq!(scan_value(""), None);
        assert_eq!(scan_value("x"), None);
        assert_eq!(scan_value("!-"), None);
    }

    #[test]
    fn canonical_names_keep_the_inkml_namespace() {
        let doc = craft_xml::Options::canonical(&CANONICAL)
            .parse(br#"<i:ink xmlns:i="http://www.w3.org/2003/InkML"><i:definitions/></i:ink>"#)
            .expect("plain inkml");
        assert_eq!(doc.name, "inkml:ink");
        assert_eq!(doc.child("inkml:definitions").map(|e| e.name.as_str()), Some("inkml:definitions"));
    }
}
