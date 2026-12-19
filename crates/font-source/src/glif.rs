//! Editable GLIF 2 records, retaining outline order and source coordinates.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use craft_plist::Value;
use craft_xml::{El, Node};

use super::{Error, Limits, dictionary, parse_plist, text_name};

/// A glyph read from the default layer. The name is the key in `FontSource::glyphs`, rather than
/// the potentially stale name stored in the GLIF file itself.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Glyph {
    pub width: f64,
    pub height: f64,
    pub unicodes: Vec<char>,
    pub outline: Vec<OutlineElement>,
    pub anchors: Vec<Anchor>,
    pub note: Option<String>,
    pub lib: BTreeMap<String, Value>,
    /// Optional source elements the editor must disclose if it does not preserve them.
    pub omitted: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum OutlineElement {
    Contour(Contour),
    Component(Component),
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Contour {
    pub identifier: Option<String>,
    pub points: Vec<Point>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PointKind {
    Move,
    Line,
    Curve,
    QCurve,
    OffCurve,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Point {
    pub x: f64,
    pub y: f64,
    pub kind: PointKind,
    pub smooth: bool,
    pub name: Option<String>,
    pub identifier: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Component {
    pub base: String,
    /// Affine coefficients in UFO order: xScale, xyScale, yxScale, yScale, xOffset, yOffset.
    pub transform: [f64; 6],
    pub identifier: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Anchor {
    pub x: f64,
    pub y: f64,
    pub name: Option<String>,
    pub color: Option<String>,
    pub identifier: Option<String>,
}

pub(super) struct Budget {
    pub points: usize,
    pub components: usize,
}

pub(super) fn read(bytes: &[u8], limits: Limits, budget: &mut Budget) -> Result<Glyph, Error> {
    let xml = craft_xml::Limits {
        max_input: limits.max_file_bytes,
        max_depth: 64,
        max_nodes: 100_000,
        max_elements: 65_536,
        max_attrs: 32,
        max_attrs_total: 500_000,
    };
    let options = craft_xml::Options {
        strict: true,
        unknown_entity: craft_xml::UnknownEntity::Error,
        doctype: craft_xml::Doctype::Reject,
        ..Default::default()
    }
    .with_limits(xml);
    validate_utf16(bytes)?;
    let root = options.parse(bytes)?;
    if root.name != "glyph" || root.attr("format") != Some("2") || root.attr("formatMinor").is_some_and(|minor| minor != "0") {
        return Err(Error::Unsupported("only GLIF 2.0 glyphs are supported".into()));
    }
    validate_attributes(&root, limits)?;
    ensure_blank_text(&root)?;
    let mut glyph = Glyph::default();
    let mut single = BTreeSet::new();
    let mut unicode = BTreeSet::new();
    let mut omitted = BTreeSet::new();
    for el in elements(&root) {
        if matches!(el.name.as_str(), "advance" | "outline" | "note" | "lib" | "image") && !single.insert(el.name.as_str()) {
            return Err(Error::Malformed(format!("repeated GLIF {}", el.name)));
        }
        match el.name.as_str() {
            "advance" => {
                ensure_leaf(el)?;
                glyph.width = numeric(el, "width", Some(0.0))?;
                glyph.height = numeric(el, "height", Some(0.0))?;
            }
            "unicode" => {
                ensure_leaf(el)?;
                let character = el
                    .attr("hex")
                    .filter(|hex| !hex.is_empty() && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .and_then(char::from_u32);
                let character = character.ok_or_else(|| Error::Malformed("invalid glyph Unicode value".into()))?;
                if unicode.insert(character) {
                    glyph.unicodes.push(character);
                }
            }
            "anchor" => {
                ensure_leaf(el)?;
                glyph.anchors.push(Anchor {
                    x: numeric(el, "x", None)?,
                    y: numeric(el, "y", None)?,
                    name: optional_name(el, "name", limits)?,
                    color: optional_name(el, "color", limits)?,
                    identifier: optional_name(el, "identifier", limits)?,
                });
            }
            "outline" => glyph.outline = read_outline(el, limits, budget)?,
            "note" => {
                if elements(el).next().is_some() {
                    return Err(Error::Malformed("nested element in glyph note".into()));
                }
                glyph.note = Some(el.text().into_owned());
            }
            "lib" => glyph.lib = read_lib(el, bytes, &options, limits)?,
            // These are optional drawing aids. Don't imply that their data was imported.
            "guideline" | "image" => {
                ensure_leaf(el)?;
                omitted.insert(el.name.clone());
            }
            _ => return Err(Error::Unsupported(format!("GLIF element {}", el.name))),
        }
    }
    glyph.omitted = omitted.into_iter().collect();
    Ok(glyph)
}

/// Refuse UTF-16 that the XML reader would repair: it replaces an unpaired surrogate and drops an
/// odd last byte. `to_utf8` returns new text for UTF-16 only; the parser checks other input as UTF-8.
fn validate_utf16(bytes: &[u8]) -> Result<(), Error> {
    if let Cow::Owned(_) = craft_xml::to_utf8(bytes) {
        // Without a byte-order mark, the zero byte of the first character comes first.
        let big_endian = matches!(bytes, [0xFE, 0xFF, ..] | [0, ..]);
        let (pairs, rest) = bytes.as_chunks::<2>();
        let units = pairs.iter().map(|pair| if big_endian { u16::from_be_bytes(*pair) } else { u16::from_le_bytes(*pair) });
        if !rest.is_empty() || char::decode_utf16(units).any(|character| character.is_err()) {
            return Err(Error::Malformed("invalid UTF-16 in GLIF".into()));
        }
    }
    Ok(())
}

fn read_outline(el: &El, limits: Limits, budget: &mut Budget) -> Result<Vec<OutlineElement>, Error> {
    ensure_blank_text(el)?;
    let mut outline = Vec::new();
    for part in elements(el) {
        match part.name.as_str() {
            "contour" => {
                let contour = read_contour(part, limits, budget)?;
                if !contour.points.is_empty() {
                    outline.push(OutlineElement::Contour(contour));
                }
            }
            "component" => outline.push(OutlineElement::Component(read_component(part, limits, budget)?)),
            _ => return Err(Error::Unsupported(format!("GLIF outline element {}", part.name))),
        }
    }
    Ok(outline)
}

fn read_lib(el: &El, bytes: &[u8], options: &craft_xml::Options<'_>, limits: Limits) -> Result<BTreeMap<String, Value>, Error> {
    ensure_blank_text(el)?;
    let mut children = elements(el);
    if !children.next().is_some_and(|child| child.name == "dict") {
        return Err(Error::Malformed("GLIF lib must contain a dictionary".into()));
    }
    if children.next().is_some() {
        return Err(Error::Malformed("GLIF lib must contain one dictionary".into()));
    }
    // The tree was checked against the original file limit. Parse its dictionary directly from
    // the validated XML, keeping literal text at its original size instead of escaping it again.
    let utf8 = craft_xml::to_utf8(bytes);
    let mut reader = options.events(&utf8);
    let mut depth = 0;
    let mut in_lib = false;
    let mut start = None;
    while let Some(event) = reader.next()? {
        match event {
            craft_xml::Event::Start { name, .. } => {
                depth += 1;
                if depth == 2 {
                    in_lib = name == "lib";
                } else if depth == 3 && in_lib && name == "dict" {
                    start = Some(reader.span().start);
                }
            }
            craft_xml::Event::End { name } => {
                if depth == 3
                    && in_lib
                    && name == "dict"
                    && let Some(start) = start
                {
                    let dict = utf8.get(start..reader.span().end).ok_or_else(|| Error::Malformed("invalid GLIF lib range".into()))?;
                    return dictionary(parse_plist(dict, limits)?);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    Err(Error::Malformed("GLIF lib dictionary has no source range".into()))
}

fn elements(el: &El) -> impl Iterator<Item = &El> {
    el.children.iter().filter_map(|child| match child {
        Node::El(el) => Some(el),
        _ => None,
    })
}

fn ensure_leaf(el: &El) -> Result<(), Error> {
    if elements(el).next().is_some() {
        return Err(Error::Malformed(format!("unexpected content in GLIF {}", el.name)));
    }
    ensure_blank_text(el)
}

fn ensure_blank_text(el: &El) -> Result<(), Error> {
    if !el.text().trim().is_empty() {
        return Err(Error::Malformed(format!("unexpected text in GLIF {}", el.name)));
    }
    Ok(())
}

fn validate_attributes(root: &El, limits: Limits) -> Result<(), Error> {
    let mut todo = vec![root];
    let mut identifiers = BTreeSet::new();
    while let Some(el) = todo.pop() {
        let mut attrs = BTreeSet::new();
        for (name, _) in &el.attrs {
            if !attrs.insert(name) {
                return Err(Error::Malformed("repeated GLIF attribute".into()));
            }
        }
        if let Some(id) = el.attr("identifier") {
            text_name(id, limits)?;
            if id.len() > 100 || !id.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
                return Err(Error::Malformed("invalid GLIF object identifier".into()));
            }
            if !identifiers.insert(id) {
                return Err(Error::Malformed("repeated glyph identifier".into()));
            }
        }
        // A lib is a property list rather than GLIF object markup.
        if el.name != "lib" {
            todo.extend(elements(el));
        }
    }
    Ok(())
}

fn numeric(el: &El, name: &str, default: Option<f64>) -> Result<f64, Error> {
    let value = match el.attr(name) {
        Some(text) => text.parse::<f64>().ok(),
        None => default,
    };
    value.filter(|value| value.is_finite()).ok_or_else(|| Error::Malformed(format!("invalid GLIF {} {name}", el.name)))
}

fn optional_name(el: &El, name: &str, limits: Limits) -> Result<Option<String>, Error> {
    el.attr(name)
        .map(|value| {
            text_name(value, limits)?;
            Ok(value.to_owned())
        })
        .transpose()
}

fn read_contour(el: &El, limits: Limits, budget: &mut Budget) -> Result<Contour, Error> {
    ensure_blank_text(el)?;
    let mut points = Vec::new();
    for point in elements(el) {
        if point.name != "point" {
            return Err(Error::Malformed("contour must contain points".into()));
        }
        ensure_leaf(point)?;
        budget.points = budget.points.checked_sub(1).ok_or(Error::Limit("outline points"))?;
        let kind = match point.attr("type").unwrap_or("offcurve") {
            "move" => PointKind::Move,
            "line" => PointKind::Line,
            "curve" => PointKind::Curve,
            "qcurve" => PointKind::QCurve,
            "offcurve" => PointKind::OffCurve,
            _ => return Err(Error::Malformed("unknown GLIF point type".into())),
        };
        let smooth = match (kind, point.attr("smooth")) {
            (_, None) => false,
            (PointKind::OffCurve, Some(_)) => return Err(Error::Malformed("off-curve point has a smooth attribute".into())),
            (_, Some("yes")) => true,
            (_, Some("no")) => false,
            _ => return Err(Error::Malformed("invalid smooth attribute".into())),
        };
        points.push(Point {
            x: numeric(point, "x", None)?,
            y: numeric(point, "y", None)?,
            kind,
            smooth,
            name: optional_name(point, "name", limits)?,
            identifier: optional_name(point, "identifier", limits)?,
        });
    }
    validate_contour(&points)?;
    Ok(Contour { identifier: optional_name(el, "identifier", limits)?, points })
}

fn validate_contour(points: &[Point]) -> Result<(), Error> {
    let open = points.first().is_some_and(|point| point.kind == PointKind::Move);
    if points.iter().skip(1).any(|point| point.kind == PointKind::Move) {
        return Err(Error::Malformed("move point is not first in contour".into()));
    }
    let mut controls = 0usize;
    let mut check = |point: &Point| {
        match point.kind {
            PointKind::OffCurve => {
                controls += 1;
                return Ok(());
            }
            PointKind::Line if controls != 0 => return Err(Error::Malformed("line preceded by off-curve points".into())),
            PointKind::Curve if controls > 2 => return Err(Error::Malformed("cubic segment has too many controls".into())),
            _ => {}
        }
        controls = 0;
        Ok(())
    };
    if open {
        for point in points.iter().skip(1) {
            check(point)?;
        }
        if controls != 0 {
            return Err(Error::Malformed("open contour ends in off-curve points".into()));
        }
    } else if let Some(first) = points.iter().position(|point| point.kind != PointKind::OffCurve) {
        // A closed contour can start on any point, including the middle of a curve.
        for point in points.iter().cycle().skip(first + 1).take(points.len()) {
            check(point)?;
        }
    }
    // A closed all-off-curve contour denotes implied quadratic on-curve midpoints.
    Ok(())
}

fn read_component(el: &El, limits: Limits, budget: &mut Budget) -> Result<Component, Error> {
    ensure_leaf(el)?;
    budget.components = budget.components.checked_sub(1).ok_or(Error::Limit("outline components"))?;
    let base = el.attr("base").ok_or_else(|| Error::Malformed("missing component base".into()))?;
    text_name(base, limits)?;
    let transform = [
        numeric(el, "xScale", Some(1.0))?,
        numeric(el, "xyScale", Some(0.0))?,
        numeric(el, "yxScale", Some(0.0))?,
        numeric(el, "yScale", Some(1.0))?,
        numeric(el, "xOffset", Some(0.0))?,
        numeric(el, "yOffset", Some(0.0))?,
    ];
    Ok(Component { base: base.to_owned(), transform, identifier: optional_name(el, "identifier", limits)? })
}
