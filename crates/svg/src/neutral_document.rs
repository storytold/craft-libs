//! A bounded SVG document walk that preserves geometric primitive kinds for CAD import.
//!
//! Coordinates remain in SVG user units. Each shape carries the composed transform into
//! millimetres with the page Y axis pointing up; consumers map shapes into their own model.
use crate::path_data::{self, Point, Subpath};
use quick_xml::events::{BytesStart, Event as XmlEvent};
use quick_xml::{Reader, XmlVersion};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

const MAX_DEPTH: usize = 64;
const MAX_SHAPES: usize = 500_000;
const MAX_POINTS: usize = 8_000_000;
/// `<use>` copies one document may draw, and the bytes of text re-read to draw them: copies can
/// hold copies, so a short file could otherwise ask for unbounded work. Past either, a `<use>` is
/// counted as left out.
const MAX_USES: usize = 100_000;
const MAX_REREAD: usize = 256 << 20;
const MAX_POLY_POINTS: usize = 100_001;
const SKIP: &[&[u8]] = &[
    b"defs",
    b"symbol",
    b"clipPath",
    b"mask",
    b"pattern",
    b"marker",
    b"linearGradient",
    b"radialGradient",
    b"filter",
    b"style",
    b"text",
    b"image",
    b"title",
    b"desc",
    b"metadata",
];
const CONTAINERS: &[&[u8]] = &[b"g", b"svg", b"a", b"switch"];

/// Input failure or resource bound.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);
/// A shape's original geometry before its affine transform.
#[derive(Debug, Clone, PartialEq)]
pub enum Primitive {
    /// `rx` and `ry` are the corner radii, resolved as SVG says: a missing, negative or
    /// unreadable radius takes the other one's value, and each is at most half the side it
    /// rounds. Both are 0 for square corners: both missing, or either one 0 (SVG draws a
    /// zero-radius corner square).
    Rect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        rx: f64,
        ry: f64,
    },
    Circle {
        center: Point,
        radius: f64,
    },
    Ellipse {
        center: Point,
        rx: f64,
        ry: f64,
    },
    Line {
        a: Point,
        b: Point,
    },
    Polyline {
        points: Vec<Point>,
        closed: bool,
    },
    Path(Vec<Subpath>),
}
/// A primitive with its layer and SVG affine matrix `[a,b,c,d,e,f]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub primitive: Primitive,
    pub transform: [f64; 6],
    pub layer: String,
}
/// The shapes, encountered layer names, and skipped-feature counts. `visit` streams shapes
/// to its sink, so its returned `shapes` is empty; `import` collects them.
#[derive(Debug, Default, PartialEq)]
pub struct Document {
    pub shapes: Vec<Shape>,
    pub layers: Vec<String>,
    pub skipped: BTreeMap<Skipped, usize>,
}
/// Features left out by this geometry-only import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Skipped {
    Text,
    Image,
    /// A `<use>` that draws nothing here: its target is missing, in another file or around the
    /// `<use>` itself, its size is out of range, or the document has more copies than this reader draws.
    Use,
    Style,
    /// A `rect` corner radius given as a percentage when the root has no viewport size to
    /// refer it to; those corners are left square.
    RoundedCorners,
}

fn attr(e: &BytesStart<'_>, name: &[u8]) -> Option<String> {
    for a in e.attributes() {
        let Ok(a) = a else { return None };
        if a.key.into_inner() == name {
            return a.normalized_value(XmlVersion::Explicit1_0).ok().map(|v| v.into_owned());
        }
    }
    None
}
fn hidden(e: &BytesStart<'_>) -> bool {
    attr(e, b"display").as_deref() == Some("none") || attr(e, b"style").is_some_and(|s| s.replace(' ', "").contains("display:none"))
}
/// Splits a length into its number and its unit. An `e` or `E` belongs to the number only when
/// an exponent follows it (`3e2px`), so the `e` of `em` and `ex` stays with the unit.
fn number_and_unit(s: &str) -> (&str, &str) {
    let b = s.as_bytes();
    let digits = |mut i: usize| {
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    i = digits(i);
    if b.get(i) == Some(&b'.') {
        i = digits(i + 1);
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        if b.get(i + 1 + sign).is_some_and(u8::is_ascii_digit) {
            i = digits(i + 1 + sign);
        }
    }
    s.split_at(i)
}
fn length(s: &str) -> Option<f64> {
    let (n, unit) = number_and_unit(s.trim());
    let v: f64 = n.parse().ok()?;
    // CSS reads units without regard to case.
    let scaled = v * match unit.trim().to_ascii_lowercase().as_str() {
        "" | "px" | "mm" => 1.0,
        "cm" => 10.0,
        "in" => 25.4,
        "pt" => 25.4 / 72.0,
        "pc" => 25.4 / 6.0,
        // The CSS initial font size, as `doc_style::length` uses when no font is set.
        "em" => 16.0,
        "ex" => 8.0,
        "%" => 25.4 / 96.0,
        // Not a unit SVG defines, or not one number (`1.2.3`, `1e`): invalid.
        _ => return None,
    };
    // Checked after the unit, which can carry a huge number past f64's range (`1e308em`).
    scaled.is_finite().then_some(scaled)
}
fn num(e: &BytesStart<'_>, name: &[u8], default: f64) -> f64 {
    attr(e, name).as_deref().and_then(length).unwrap_or(default)
}
const ID: [f64; 6] = [1., 0., 0., 1., 0., 0.];
fn mul(a: [f64; 6], b: [f64; 6]) -> [f64; 6] {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}
fn translate(x: f64, y: f64) -> [f64; 6] {
    [1., 0., 0., 1., x, y]
}
fn scale(x: f64, y: f64) -> [f64; 6] {
    [x, 0., 0., y, 0., 0.]
}
fn rotate(a: f64) -> [f64; 6] {
    let (s, c) = a.to_radians().sin_cos();
    [c, s, -s, c, 0., 0.]
}
fn numbers(s: &str) -> impl Iterator<Item = f64> + '_ {
    path_data::Numbers::new(s)
}
fn transform(s: &str) -> Option<[f64; 6]> {
    let mut out = None;
    let mut rest = s.trim();
    while !rest.is_empty() {
        let open = rest.find('(')?;
        let name = rest[..open].trim();
        let close = rest[open..].find(')')? + open;
        // No transform function accepts more than six arguments.
        let args: Vec<_> = numbers(&rest[open + 1..close]).take(7).collect();
        let m = match (name, args.as_slice()) {
            ("matrix", [a, b, c, d, e, f]) => [*a, *b, *c, *d, *e, *f],
            ("translate", [x]) => translate(*x, 0.),
            ("translate", [x, y]) => translate(*x, *y),
            ("scale", [x]) => scale(*x, *x),
            ("scale", [x, y]) => scale(*x, *y),
            ("rotate", [a]) => rotate(*a),
            ("rotate", [a, x, y]) => mul(mul(translate(*x, *y), rotate(*a)), translate(-x, -y)),
            ("skewX", [a]) => [1., 0., a.to_radians().tan(), 1., 0., 0.],
            ("skewY", [a]) => [1., a.to_radians().tan(), 0., 1., 0., 0.],
            _ => return None,
        };
        out = Some(out.map_or(m, |prev| mul(prev, m)));
        rest = rest[close + 1..].trim_start_matches(|c: char| c == ',' || c.is_whitespace());
    }
    out
}
fn viewport(e: &BytesStart<'_>) -> [f64; 6] {
    let vb = attr(e, b"viewBox").and_then(|raw| {
        let n: Vec<_> = numbers(&raw).take(5).collect();
        match n.as_slice() {
            [x, y, w, h] if *w > 0. && *h > 0. => Some((*x, *y, *w, *h)),
            _ => None,
        }
    });
    let root = |name: &[u8]| {
        let raw = attr(e, name)?;
        let unit = number_and_unit(raw.trim()).1.trim().to_ascii_lowercase();
        // A percentage is of a viewport the file doesn't give, so it is no size at all.
        if unit == "%" {
            return None;
        }
        let mm = length(&raw)?;
        // `length` reads `em` and `ex` in px, like a bare number.
        Some(if matches!(unit.as_str(), "" | "px" | "em" | "ex") { mm * 25.4 / 96. } else { mm })
    };
    let unit = match (vb, root(b"width"), root(b"height")) {
        (Some((_, _, w, _)), Some(x), _) if x > 0. => x / w,
        (Some((_, _, _, h)), _, Some(y)) if y > 0. => y / h,
        _ => 25.4 / 96.,
    };
    let (x, y, h) = vb.map_or((0., 0., 0.), |(x, y, _, h)| (x, y, h));
    [unit, 0., 0., -unit, -x * unit, (y + h) * unit]
}
/// The root viewport's width and height in user units: the `viewBox`'s, else each of `width`
/// and `height` that is not a percentage. Each is kept on its own, since a
/// percentage `rx` needs only the width and a percentage `ry` only the height.
fn viewport_size(e: &BytesStart<'_>) -> (Option<f64>, Option<f64>) {
    let positive = |v: f64| v.is_finite() && v > 0.;
    if let Some(raw) = attr(e, b"viewBox")
        && let [_, _, w, h] = numbers(&raw).take(5).collect::<Vec<_>>()[..]
        && positive(w)
        && positive(h)
    {
        return (Some(w), Some(h));
    }
    // A user unit is one px. `length` reads a bare, `px`, `em` or `ex` length in px and an
    // absolute one in mm; a percentage has no size to refer to here.
    let px = |name: &[u8]| {
        let raw = attr(e, name)?;
        let unit = number_and_unit(raw.trim()).1.trim().to_ascii_lowercase();
        let per = match unit.as_str() {
            "" | "px" | "em" | "ex" => 1.,
            "mm" | "cm" | "in" | "pt" | "pc" => 96. / 25.4,
            _ => return None,
        };
        length(&raw).map(|v| v * per).filter(|v| positive(*v))
    };
    (px(b"width"), px(b"height"))
}
/// A `rect`'s corner radii, and whether a percentage radius could not be resolved for want of
/// a viewport, in which case the corners stay square. A percentage is of the root viewport's
/// width (`rx`) or height (`ry`), also inside a nested `svg`. A zero radius, `0%` included,
/// makes the corners square whatever the other radius is, so nothing is left unresolved.
fn corner_radii(e: &BytesStart<'_>, w: f64, h: f64, viewport: (Option<f64>, Option<f64>)) -> (f64, f64, bool) {
    let mut unresolved = false;
    let mut radius = |name: &[u8], of: Option<f64>| {
        let raw = attr(e, name)?;
        let r = match raw.trim().strip_suffix('%') {
            Some(pct) => {
                // A negative percentage is invalid like any negative radius, whether or not
                // there is a viewport to resolve it against.
                let pct = pct.trim().parse::<f64>().ok().filter(|p| p.is_finite() && *p >= 0.)?;
                if pct == 0. {
                    return Some(0.);
                }
                let Some(of) = of else {
                    unresolved = true;
                    return None;
                };
                pct / 100. * of
            }
            // `length` refuses a unit SVG does not define, which makes the radius invalid.
            None => length(&raw)?,
        };
        (r >= 0.).then_some(r)
    };
    let (rx, ry) = (radius(b"rx", viewport.0), radius(b"ry", viewport.1));
    if rx == Some(0.) || ry == Some(0.) {
        return (0., 0., false);
    }
    if unresolved {
        return (0., 0., true);
    }
    let (rx, ry) = match (rx, ry) {
        (Some(rx), Some(ry)) => (rx, ry),
        (Some(r), None) | (None, Some(r)) => (r, r),
        (None, None) => (0., 0.),
    };
    if rx <= 0. || ry <= 0. {
        return (0., 0., false);
    }
    (rx.min(w / 2.), ry.min(h / 2.), unresolved)
}
/// The local element id a `<use>` names, from `href` or else the older `xlink:href`.
fn use_target(e: &BytesStart<'_>) -> Option<String> {
    let href = attr(e, b"href").or_else(|| attr(e, b"xlink:href"))?;
    href.trim().strip_prefix('#').filter(|id| !id.is_empty()).map(str::to_owned)
}
/// The byte range of every element a `<use>` in `text` names. An id given twice is its first
/// element's. It stops quietly at malformed XML, which the walk then reports.
fn use_targets(text: &str) -> HashMap<String, Range<usize>> {
    let mut wanted = HashSet::new();
    let mut found = HashMap::new();
    if !text.contains("<use") {
        return found;
    }
    let mut reader = Reader::from_str(text);
    while let Ok(event) = reader.read_event() {
        match event {
            XmlEvent::Start(e) if e.name().into_inner() == b"metadata" => {
                if reader.read_to_end(e.name()).is_err() {
                    break;
                }
            }
            XmlEvent::Start(e) | XmlEvent::Empty(e) if e.name().into_inner() == b"use" => {
                wanted.extend(use_target(&e));
            }
            XmlEvent::Eof => break,
            _ => {}
        }
    }
    // The elements being read that a `<use>` names: nesting depth, start and id.
    let mut open: Vec<(usize, usize, String)> = Vec::new();
    let mut depth = 0_usize;
    let mut reader = Reader::from_str(text);
    while !(wanted.is_empty() && open.is_empty()) {
        let start = reader.buffer_position() as usize;
        match reader.read_event() {
            // A shape name inside application metadata is not a drawing definition.
            Ok(XmlEvent::Start(e)) if e.name().into_inner() == b"metadata" => {
                if reader.read_to_end(e.name()).is_err() {
                    break;
                }
            }
            Ok(XmlEvent::Start(e)) => {
                if let Some(id) = attr(&e, b"id").and_then(|id| wanted.take(&id)) {
                    open.push((depth, start, id));
                }
                depth += 1;
            }
            Ok(XmlEvent::Empty(e)) => {
                if let Some(id) = attr(&e, b"id").and_then(|id| wanted.take(&id)) {
                    found.insert(id, start..reader.buffer_position() as usize);
                }
            }
            Ok(XmlEvent::End(_)) => {
                depth = depth.saturating_sub(1);
                if let Some((_, start, id)) = open.pop_if(|(at, ..)| *at == depth) {
                    found.insert(id, start..reader.buffer_position() as usize);
                }
            }
            Ok(XmlEvent::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    found
}
/// A `width`, `height`, `x` or `y` in user units, a percentage being of `whole`.
fn extent(e: &BytesStart<'_>, name: &[u8], whole: Option<f64>) -> Option<f64> {
    let raw = attr(e, name)?;
    match raw.trim().strip_suffix('%') {
        Some(pct) => {
            let pct = pct.trim().parse::<f64>().ok().filter(|p| p.is_finite())?;
            // Nothing is nothing of any viewport, also of one the file doesn't give.
            if pct == 0. { Some(0.) } else { whole.map(|whole| pct / 100. * whole).filter(|v| v.is_finite()) }
        }
        None => length(&raw),
    }
}
/// The size a `<use>` gives the `symbol` or `svg` it copies.
type Size = (Option<f64>, Option<f64>);
/// The matrix from a copied `symbol`'s or `svg`'s content to the `<use>`'s user units and the
/// size its content's percentages are of, or `None` when nothing of it is drawn. A size neither
/// element gives is the whole viewport around it, `outer` (SVG 1.1 §5.6); when that is unknown
/// the `viewBox` keeps its own size.
fn copied_viewport(e: &BytesStart<'_>, size: Size, outer: Size) -> Option<([f64; 6], Size)> {
    let place = translate(extent(e, b"x", outer.0).unwrap_or(0.), extent(e, b"y", outer.1).unwrap_or(0.));
    let side = |given: Option<f64>, name, outer: Option<f64>| given.or_else(|| extent(e, name, outer)).filter(|v| *v >= 0.).or(outer);
    let (width, height) = (side(size.0, b"width", outer.0), side(size.1, b"height", outer.1));
    if width == Some(0.) || height == Some(0.) {
        return None;
    }
    let raw = attr(e, b"viewBox").unwrap_or_default();
    let view: Vec<_> = numbers(&raw).take(5).collect();
    let [x, y, w, h] = view[..] else { return Some((place, (width, height))) };
    if !view.iter().all(|v| v.is_finite()) || w < 0. || h < 0. {
        return Some((place, (width, height)));
    }
    if w == 0. || h == 0. {
        return None;
    }
    let (width, height) = (width.unwrap_or(w), height.unwrap_or(h));
    let (sx, sy) = (width / w, height / h);
    let fit = attr(e, b"preserveAspectRatio").unwrap_or_default();
    // `defer` is only for images.
    let mut fit = fit.split_ascii_whitespace().filter(|word| *word != "defer");
    let align = fit.next().unwrap_or_default();
    let fitted = if align == "none" {
        scale(sx, sy)
    } else {
        let s = if fit.next() == Some("slice") { sx.max(sy) } else { sx.min(sy) };
        let share = |min, max| {
            if align.contains(min) {
                0.
            } else if align.contains(max) {
                1.
            } else {
                0.5
            }
        };
        mul(translate((width - w * s) * share("xMin", "xMax"), (height - h * s) * share("YMin", "YMax")), scale(s, s))
    };
    let matrix = mul(place, mul(fitted, translate(-x, -y)));
    Some((matrix, (Some(w), Some(h))))
}
fn layer_name(raw: &str) -> String {
    let s: String = raw.trim().chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '$') { c } else { '_' }).take(128).collect();
    let s = s.trim_matches('_');
    if s.is_empty() { "SVG".into() } else { s.into() }
}
/// A layer declaration or a drawable primitive in document order.
pub enum Event {
    Layer(String),
    Shape(Shape),
}

struct Walker<'a> {
    text: &'a str,
    targets: HashMap<String, Range<usize>>,
    /// Where in `text` the element being read starts.
    at: usize,
    /// Where the `<use>` targets being drawn start, outermost first.
    drawing: Vec<usize>,
    uses: usize,
    reread: usize,
    doc: Document,
    stack: Vec<[f64; 6]>,
    /// The width and height in user units that percentages refer to: the root viewport's, or inside
    /// a copied `symbol` or `svg` that one's.
    viewport_size: (Option<f64>, Option<f64>),
    layer: String,
    skip: usize,
    points: usize,
    shapes: usize,
    sink: &'a mut dyn FnMut(Event) -> Result<(), Error>,
}
impl Walker<'_> {
    fn current(&self) -> [f64; 6] {
        self.stack.last().copied().unwrap_or(ID)
    }
    fn note(&mut self, what: Skipped) {
        *self.doc.skipped.entry(what).or_default() += 1;
    }
    fn skipped(name: &[u8]) -> Option<Skipped> {
        match name {
            b"text" => Some(Skipped::Text),
            b"image" => Some(Skipped::Image),
            _ => None,
        }
    }
    fn start(&mut self, name: &[u8], e: &BytesStart<'_>) -> Result<(), Error> {
        // A sheet inside a `<use>` target was counted where it stands.
        if name == b"style" && self.drawing.is_empty() {
            self.note(Skipped::Style);
        }
        if self.skip > 0 {
            self.skip += 1;
            return Ok(());
        }
        if hidden(e) {
            self.skip = 1;
            return Ok(());
        }
        if SKIP.contains(&name) {
            if let Some(s) = Self::skipped(name) {
                self.note(s);
            }
            self.skip = 1;
            return Ok(());
        }
        if !CONTAINERS.contains(&name) {
            return self.element(name, e);
        }
        if name == b"svg"
            && self.stack.len() == 1
            && let Some(root) = self.stack.first_mut()
        {
            *root = viewport(e);
            self.viewport_size = viewport_size(e);
        }
        // A copy goes on the layer its `<use>` is on, also when it is a copy of a layer.
        if name == b"g"
            && self.drawing.is_empty()
            && attr(e, b"inkscape:groupmode").as_deref() == Some("layer")
            && let Some(raw) = attr(e, b"inkscape:label").or_else(|| attr(e, b"id"))
        {
            let layer = layer_name(&raw);
            if layer == "0" || self.doc.layers.contains(&layer) {
                self.layer = layer;
            } else if self.doc.layers.len() < 255 {
                self.doc.layers.push(layer.clone());
                (self.sink)(Event::Layer(layer.clone()))?;
                self.layer = layer;
            }
        }
        self.enter(e, ID)
    }
    /// The matrix inside `e`: its `transform`, if it has one, on top of the current one.
    fn matrix(&self, e: &BytesStart<'_>) -> [f64; 6] {
        attr(e, b"transform").as_deref().and_then(transform).map_or(self.current(), |t| mul(self.current(), t))
    }
    /// Opens a level of nesting with `e`'s `transform` and then `inner`.
    fn enter(&mut self, e: &BytesStart<'_>, inner: [f64; 6]) -> Result<(), Error> {
        if self.stack.len() >= MAX_DEPTH {
            return Err(Error(format!("SVG: more than {MAX_DEPTH} nested groups")));
        }
        self.stack.push(mul(self.matrix(e), inner));
        Ok(())
    }
    /// Draws the element a `<use>` names, as if it stood in the `<use>`'s place.
    fn copy(&mut self, e: &BytesStart<'_>) -> Result<(), Error> {
        let target = use_target(e).and_then(|id| self.targets.get(&id)).cloned().filter(|t| {
            // A target around this `<use>`, or being drawn already, would never end.
            !t.contains(&self.at) && !self.drawing.contains(&t.start) && self.uses < MAX_USES && t.len() <= MAX_REREAD - self.reread
        });
        let Some(target) = target else {
            self.note(Skipped::Use);
            return Ok(());
        };
        self.uses += 1;
        self.reread += target.len();
        let (width, height) = self.viewport_size;
        let place = translate(extent(e, b"x", width).unwrap_or(0.), extent(e, b"y", height).unwrap_or(0.));
        let size = (extent(e, b"width", width).filter(|v| *v >= 0.), extent(e, b"height", height).filter(|v| *v >= 0.));
        let (at, depth, layer, viewport) = (self.at, self.stack.len(), self.layer.clone(), self.viewport_size);
        self.enter(e, place)?;
        self.drawing.push(target.start);
        self.walk(target, Some(size))?;
        self.drawing.pop();
        self.stack.truncate(depth);
        (self.at, self.layer, self.viewport_size) = (at, layer, viewport);
        Ok(())
    }
    /// Reads the elements in one range of the text. For a `<use>` target, `size` is the size the
    /// `<use>` gives it, which only a `symbol` or an `svg` takes.
    fn walk(&mut self, range: Range<usize>, mut size: Option<Size>) -> Result<(), Error> {
        let text = self.text;
        let base = range.start;
        let mut reader = Reader::from_str(text.get(range).unwrap_or_default());
        loop {
            self.at = base + reader.buffer_position() as usize;
            match reader.read_event().map_err(|e| Error(format!("SVG: {e}")))? {
                XmlEvent::Start(e) => match (size.take(), e.name().into_inner()) {
                    (Some(size), b"symbol" | b"svg") => match copied_viewport(&e, size, self.viewport_size) {
                        Some((inner, _)) if !hidden(&e) && !mul(self.matrix(&e), inner).iter().all(|v| v.is_finite()) => {
                            self.note(Skipped::Use);
                            self.skip = 1;
                        }
                        Some((inner, viewport)) if !hidden(&e) => {
                            self.enter(&e, inner)?;
                            self.viewport_size = viewport;
                        }
                        _ => self.skip = 1,
                    },
                    (_, name) => self.start(name, &e)?,
                },
                XmlEvent::Empty(e) => self.element(e.name().into_inner(), &e)?,
                XmlEvent::End(e) => {
                    if self.skip > 0 {
                        self.skip -= 1;
                    } else if CONTAINERS.contains(&e.name().into_inner()) && self.stack.len() > 1 {
                        self.stack.pop();
                    }
                }
                XmlEvent::Eof => return Ok(()),
                _ => {}
            }
        }
    }
    fn element(&mut self, name: &[u8], e: &BytesStart<'_>) -> Result<(), Error> {
        if self.skip > 0 {
            return Ok(());
        }
        if SKIP.contains(&name) || hidden(e) {
            if !hidden(e)
                && let Some(s) = Self::skipped(name)
            {
                self.note(s);
            }
            return Ok(());
        }
        let (width, height) = self.viewport_size;
        let coordinate = |name: &[u8], side| {
            if self.drawing.is_empty() { num(e, name, 0.) } else { extent(e, name, side).unwrap_or(0.) }
        };
        let p = |x, y| Point::new(coordinate(x, width), coordinate(y, height));
        let primitive = match name {
            b"use" => return self.copy(e),
            b"rect" => {
                let (x, y, w, h) = (coordinate(b"x", width), coordinate(b"y", height), coordinate(b"width", width), coordinate(b"height", height));
                if w <= 0. || h <= 0. {
                    return Ok(());
                }
                let (rx, ry, unresolved) = corner_radii(e, w, h, self.viewport_size);
                if unresolved {
                    self.note(Skipped::RoundedCorners);
                }
                Primitive::Rect { x, y, width: w, height: h, rx, ry }
            }
            b"circle" => {
                // SVG percentage radii use the normalized viewport diagonal.
                let diagonal = width.zip(height).map(|(w, h)| w.hypot(h) / std::f64::consts::SQRT_2);
                let r = coordinate(b"r", diagonal);
                if r <= 0. {
                    return Ok(());
                }
                Primitive::Circle { center: p(b"cx", b"cy"), radius: r }
            }
            b"ellipse" => {
                let (rx, ry) = (coordinate(b"rx", width), coordinate(b"ry", height));
                if rx <= 0. || ry <= 0. {
                    return Ok(());
                }
                Primitive::Ellipse { center: p(b"cx", b"cy"), rx, ry }
            }
            b"line" => Primitive::Line { a: p(b"x1", b"y1"), b: p(b"x2", b"y2") },
            b"polyline" | b"polygon" => {
                let Some(raw) = attr(e, b"points") else { return Ok(()) };
                let n: Vec<_> = numbers(&raw).take(MAX_POLY_POINTS * 2).collect();
                let pts: Vec<_> = n.as_chunks::<2>().0.iter().map(|[x, y]| Point::new(*x, *y)).collect();
                if pts.len() < 2 {
                    return Ok(());
                }
                Primitive::Polyline { points: pts, closed: name == b"polygon" }
            }
            b"path" => {
                let Some(raw) = attr(e, b"d") else { return Ok(()) };
                Primitive::Path(path_data::parse_path(&raw).map_err(|e| Error(e.to_string()))?)
            }
            _ => return Ok(()),
        };
        let cost = match &primitive {
            Primitive::Polyline { points, .. } => points.len(),
            Primitive::Path(paths) => paths.iter().map(|p| p.segs.len()).sum(),
            _ => 1,
        };
        self.points = self.points.checked_add(cost).filter(|n| *n <= MAX_POINTS).ok_or_else(|| Error("SVG: too much generated geometry".into()))?;
        if self.shapes >= MAX_SHAPES {
            return Err(Error(format!("SVG: more than {MAX_SHAPES} elements")));
        }
        let matrix = self.matrix(e);
        if !self.drawing.is_empty() && !matrix.iter().all(|v| v.is_finite()) {
            self.note(Skipped::Use);
            return Ok(());
        }
        self.shapes += 1;
        (self.sink)(Event::Shape(Shape { primitive, transform: matrix, layer: self.layer.clone() }))
    }
}
/// Walk supported SVG geometry without retaining a second copy of the document's shapes.
/// The sink receives each layer before its first shape and each shape in input order, a
/// `<use>` drawing its target's shapes again where the `<use>` stands.
pub fn visit(text: &str, sink: &mut dyn FnMut(Event) -> Result<(), Error>) -> Result<Document, Error> {
    // The reader drops a leading byte order mark without counting it in its positions.
    let text = text.trim_start_matches('\u{feff}');
    let mut walker = Walker {
        text,
        targets: use_targets(text),
        at: 0,
        drawing: Vec::new(),
        uses: 0,
        reread: 0,
        doc: Document::default(),
        stack: vec![ID],
        viewport_size: (None, None),
        layer: "0".into(),
        skip: 0,
        points: 0,
        shapes: 0,
        sink,
    };
    walker.walk(0..text.len(), None)?;
    Ok(walker.doc)
}
/// Read the supported geometry into an owned document.
pub fn import(text: &str) -> Result<Document, Error> {
    let mut shapes = Vec::new();
    let mut doc = visit(text, &mut |event| {
        if let Event::Shape(shape) = event {
            shapes.push(shape);
        }
        Ok(())
    })?;
    doc.shapes = shapes;
    Ok(doc)
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    #[test]
    fn keeps_primitives_transform_layers_and_skips() {
        let svg = r##"<svg width="20mm" height="10mm" viewBox="0 0 20 10"><g inkscape:groupmode="layer" inkscape:label="cut" transform="translate(2,1)"><circle cx="3" cy="4" r="2"/><ellipse cx="1" cy="2" rx="3" ry="1"/><path d="M0 0 A1 1 0 011 1"/></g><text>x</text><use href="#x"/></svg>"##;
        let d = import(svg).unwrap();
        assert_eq!(d.layers, ["cut"]);
        assert_eq!(d.shapes.len(), 3);
        assert_eq!(d.shapes[0].primitive, Primitive::Circle { center: Point::new(3., 4.), radius: 2. });
        assert_eq!(d.shapes[0].transform, [1., 0., 0., -1., 2., 9.]);
        assert!(matches!(d.shapes[1].primitive, Primitive::Ellipse { .. }));
        assert!(matches!(&d.shapes[2].primitive,Primitive::Path(p) if matches!(p[0].segs[0],path_data::Segment::Arc { .. })));
        assert_eq!(d.skipped.get(&Skipped::Text), Some(&1));
        assert_eq!(d.skipped.get(&Skipped::Use), Some(&1));
    }
    #[test]
    fn streaming_delivers_layers_before_shapes_and_stops_on_error() {
        let s = r#"<svg><g inkscape:groupmode="layer" inkscape:label="cut"><circle r="1"/><circle r="2"/></g></svg>"#;
        let mut events = Vec::new();
        let result = visit(s, &mut |event| {
            match event {
                Event::Layer(name) => events.push(name),
                Event::Shape(_) => {
                    events.push("shape".into());
                    return Err(Error("stop".into()));
                }
            }
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(events, ["cut", "shape"]);
    }

    #[test]
    fn rect_corner_radii_follow_svg() {
        let radii = |rect: &str| {
            let d = import(&format!(r#"<svg viewBox="0 0 200 100">{rect}</svg>"#)).unwrap();
            match d.shapes[0].primitive {
                Primitive::Rect { rx, ry, .. } => (rx, ry),
                _ => panic!("{rect}"),
            }
        };
        assert_eq!(radii(r#"<rect width="40" height="20"/>"#), (0., 0.));
        // One radius given: the other takes its value.
        assert_eq!(radii(r#"<rect width="40" height="20" rx="3"/>"#), (3., 3.));
        assert_eq!(radii(r#"<rect width="40" height="20" ry="4"/>"#), (4., 4.));
        assert_eq!(radii(r#"<rect width="40" height="20" rx="3" ry="5"/>"#), (3., 5.));
        // A negative or unreadable radius counts as missing.
        assert_eq!(radii(r#"<rect width="40" height="20" rx="-2" ry="5"/>"#), (5., 5.));
        assert_eq!(radii(r#"<rect width="40" height="20" rx="auto" ry="5"/>"#), (5., 5.));
        // Each radius is at most half the side it rounds.
        assert_eq!(radii(r#"<rect width="40" height="20" rx="30" ry="30"/>"#), (20., 10.));
        // A percentage is of the viewport's width (rx) or height (ry).
        assert_eq!(radii(r#"<rect width="40" height="20" rx="5%" ry="10%"/>"#), (10., 10.));
        // A negative percentage, or an unknown unit, is invalid and takes the other radius.
        assert_eq!(radii(r#"<rect width="40" height="20" rx="3oops" ry="5"/>"#), (5., 5.));
        let d = import(r#"<svg><rect width="40" height="20" rx="-5%" ry="2"/></svg>"#).unwrap();
        assert!(matches!(d.shapes[0].primitive, Primitive::Rect { rx: 2., ry: 2., .. }));
        assert_eq!(d.skipped.get(&Skipped::RoundedCorners), None);
        // Either radius 0 means square corners.
        assert_eq!(radii(r#"<rect width="40" height="20" rx="0" ry="5"/>"#), (0., 0.));
        assert_eq!(radii(r#"<rect width="40" height="20" rx="1" ry="0"/>"#), (0., 0.));
        // The `e` of `em` and `ex` is the unit's, not an exponent; `3e1` is still one.
        assert_eq!(radii(r#"<rect width="40" height="20" rx="1em" ry="5"/>"#), (16., 5.));
        assert_eq!(radii(r#"<rect width="40" height="20" rx="1ex"/>"#), (8., 8.));
        assert_eq!(radii(r#"<rect width="80" height="80" rx="3e1" ry="2E+1px"/>"#), (30., 20.));
    }
    #[test]
    fn a_length_is_one_number_and_a_unit_svg_defines() {
        for (raw, want) in
            [("3", Some(3.)), ("1.5em", Some(24.)), ("2ex", Some(16.)), ("3e2px", Some(300.)), ("-.5e1", Some(-5.)), ("2E+1", Some(20.))]
        {
            assert_eq!(length(raw), want, "{raw}");
        }
        assert_eq!(length("10PX"), Some(10.));
        // A unit can carry a finite number past f64's range.
        assert_eq!(length("1e308em"), None);
        assert_eq!(length("1e308in"), None);
        assert_eq!(length("1Em"), Some(16.));
        for raw in ["1.2.3", "1e", "3e", "1-2", "3oops", "e5", "", "+"] {
            assert_eq!(length(raw), None, "{raw}");
        }
        let d = import(r#"<svg viewBox="0 0 100 100"><rect x="1.2.3" width="2em" height="10"/></svg>"#).unwrap();
        assert!(matches!(d.shapes[0].primitive, Primitive::Rect { x: 0., width: 32., .. }));
    }
    #[test]
    fn an_em_root_width_is_read_in_px() {
        // 2em is 32px, so a 16-unit viewBox maps one unit to two px (2 * 25.4/96 mm).
        let d = import(r#"<svg width="2em" viewBox="0 0 16 8"><rect width="4" height="2"/></svg>"#).unwrap();
        let t = d.shapes[0].transform;
        assert!((t[0] - 2. * 25.4 / 96.).abs() < 1e-12, "{t:?}");
        // A percentage radius resolves against an em root size too: 5% of 320px, with ry at
        // most half the height.
        let d = import(r#"<svg width="20em" height="10em"><rect width="40" height="20" rx="5%"/></svg>"#).unwrap();
        assert!(matches!(d.shapes[0].primitive, Primitive::Rect { rx: 16., ry: 10., .. }));
        assert_eq!(d.skipped.get(&Skipped::RoundedCorners), None);
    }
    #[test]
    fn a_percentage_radius_needs_only_its_own_viewport_side() {
        let radii = |svg: &str, rect: &str| {
            let d = import(&format!(r#"<svg {svg}><rect width="40" height="20" {rect}/></svg>"#)).unwrap();
            match d.shapes[0].primitive {
                Primitive::Rect { rx, ry, .. } => (rx, ry, d.skipped.get(&Skipped::RoundedCorners).copied()),
                _ => panic!("{rect}"),
            }
        };
        // Below the half-side cap, so the scale itself is checked.
        assert_eq!(radii(r#"width="400""#, r#"rx="2%" ry="2""#), (8., 2., None));
        assert_eq!(radii(r#"height="200""#, r#"rx="3" ry="2%""#), (3., 4., None));
        // No ry: it takes rx's resolved value.
        assert_eq!(radii(r#"width="400""#, r#"rx="2%""#), (8., 8., None));
        // An absolute root size is a size too: 1in is 96 user units, 2.54cm the same.
        for (svg, rect, want) in
            [(r#"width="1in""#, r#"rx="5%" ry="2""#, (4.8, 2.)), (r#"width="2.54cm" height="72pt""#, r#"rx="5%" ry="5%""#, (4.8, 4.8))]
        {
            let (rx, ry, skipped) = radii(svg, rect);
            assert!((rx - want.0).abs() < 1e-9 && (ry - want.1).abs() < 1e-9 && skipped.is_none(), "{svg}: {rx} {ry} {skipped:?}");
        }
        // The side a percentage needs is missing: square corners, counted.
        assert_eq!(radii(r#"width="400""#, r#"rx="3" ry="5%""#), (0., 0., Some(1)));
    }
    #[test]
    fn a_zero_radius_is_square_corners_without_a_viewport() {
        for rect in [r#"rx="0%" ry="2""#, r#"rx="0%""#, r#"rx="5%" ry="0""#, r#"rx="0" ry="5%""#] {
            let d = import(&format!(r#"<svg><rect width="40" height="20" {rect}/></svg>"#)).unwrap();
            assert!(matches!(d.shapes[0].primitive, Primitive::Rect { rx: 0., ry: 0., .. }), "{rect}");
            assert_eq!(d.skipped.get(&Skipped::RoundedCorners), None, "{rect}");
        }
    }
    #[test]
    fn a_percentage_radius_without_a_viewport_leaves_square_corners_and_is_counted() {
        let d = import(r#"<svg><rect width="40" height="20" rx="5%" ry="2"/></svg>"#).unwrap();
        assert!(matches!(d.shapes[0].primitive, Primitive::Rect { rx: 0., ry: 0., .. }));
        assert_eq!(d.skipped.get(&Skipped::RoundedCorners), Some(&1));
        let d = import(r#"<svg width="400" height="200"><rect width="40" height="20" rx="5%"/></svg>"#).unwrap();
        assert!(matches!(d.shapes[0].primitive, Primitive::Rect { rx: 20., ry: 10., .. }));
        assert_eq!(d.skipped.get(&Skipped::RoundedCorners), None);
    }
    #[test]
    fn a_percentage_root_size_reads_the_view_box_as_px() {
        let scale = |svg: &str| import(svg).unwrap().shapes[0].transform[0];
        let no_size = scale(r#"<svg viewBox="0 0 200 100"><rect width="10" height="10"/></svg>"#);
        for root in [r#"width="100%""#, r#"height="50%""#, r#"width="100%" height="100%""#] {
            let svg = format!(r#"<svg {root} viewBox="0 0 200 100"><rect width="10" height="10"/></svg>"#);
            assert_eq!(scale(&svg), no_size, "{root}");
        }
    }

    /// Each circle's centre in the root's user units, with its scale across and down.
    fn circles(svg: &str) -> (Vec<[f64; 4]>, Document) {
        let doc = import(&format!(r#"<svg viewBox="0 0 100 100" width="100mm">{svg}</svg>"#)).unwrap();
        let round = |v: f64| (v * 1000.).round() / 1000. + 0.;
        let placed = doc.shapes.iter().map(|s| {
            let (Primitive::Circle { center, .. }, m) = (&s.primitive, s.transform) else { panic!("{s:?}") };
            [m[0] * center.x + m[2] * center.y + m[4], 100. - (m[1] * center.x + m[3] * center.y + m[5]), m[0], -m[3]].map(round)
        });
        (placed.collect(), doc)
    }

    #[test]
    fn a_use_draws_its_target_in_its_own_place_and_layer() {
        // The target comes after the first `<use>`, and `pair` is made of copies itself.
        let (got, doc) = circles(
            r##"<use href="#dot" x="10" y="20"/>
            <defs><circle id="dot" cx="1" cy="2" r="1"/><g id="pair" inkscape:groupmode="layer" inkscape:label="copied" transform="scale(2)"><use href="#dot"/><use xlink:href="#dot" x="5"/></g></defs>
            <g inkscape:groupmode="layer" inkscape:label="valves"><use xlink:href="#pair" x="3" transform="translate(30,40)"></use></g>"##,
        );
        assert_eq!(got, [[11., 22., 1., 1.], [35., 44., 2., 2.], [45., 44., 2., 2.]]);
        assert_eq!(doc.shapes.iter().map(|s| s.layer.as_str()).collect::<Vec<_>>(), ["0", "valves", "valves"]);
        assert_eq!(doc.layers, ["valves"]);
        assert!(doc.skipped.is_empty(), "{:?}", doc.skipped);
    }

    #[test]
    fn copies_skip_metadata_but_still_find_definitions() {
        let (placed, doc) = circles(
            r##"<metadata><data xmlns="urn:example"><circle id="data" r="8"/></data></metadata>
            <defs><circle id="dot" r="1"/></defs><use href="#data"/><use href="#dot"/>"##,
        );
        assert_eq!(placed.len(), 1);
        assert_eq!(doc.skipped.get(&Skipped::Use), Some(&1));
    }

    #[test]
    fn copied_geometry_uses_the_inner_axes_and_normalized_diagonal() {
        let copy = |shapes: &str| {
            import(&format!(
                r##"<svg viewBox="0 0 300 200"><symbol id="s" viewBox="0 0 70 10">{shapes}</symbol>
                <use href="#s" width="140" height="20"/></svg>"##
            ))
            .unwrap()
        };
        let relative = copy(
            r#"<rect x="10%" y="20%" width="50%" height="50%"/><circle cx="50%" cy="50%" r="10%"/>
            <ellipse cx="20%" cy="10%" rx="10%" ry="20%"/><line x1="10%" y1="20%" x2="50%" y2="50%"/>"#,
        );
        let absolute = copy(
            r#"<rect x="7" y="2" width="35" height="5"/><circle cx="35" cy="5" r="5"/>
            <ellipse cx="14" cy="1" rx="7" ry="2"/><line x1="7" y1="2" x2="35" y2="5"/>"#,
        );
        assert_eq!(absolute.shapes.len(), 4);
        assert_eq!(relative, absolute);
    }

    #[test]
    fn a_copied_symbol_fits_the_size_its_use_gives() {
        let place = |fit: &str, size: &str| {
            circles(&format!(r##"<symbol id="s" viewBox="10 10 20 10" {fit}><circle cx="10" cy="10" r="1"/></symbol><use href="#s" x="5" {size}/>"##))
                .0
        };
        let square = r#"width="40" height="40""#;
        assert_eq!(place("", square), [[5., 10., 2., 2.]], "centred by default");
        assert_eq!(place(r#"preserveAspectRatio="xMidYMax""#, square), [[5., 20., 2., 2.]]);
        assert_eq!(place(r#"preserveAspectRatio="xMinYMin slice""#, square), [[5., 0., 4., 4.]]);
        assert_eq!(place(r#"preserveAspectRatio="none meet""#, square), [[5., 0., 2., 4.]]);
        assert_eq!(place("", ""), [[5., 25., 5., 5.]], "no size is the whole page");
        assert_eq!(place(r#"width="40" height="40""#, r#"width="50%""#), [[5., 7.5, 2.5, 2.5]], "the use's size comes first");
        assert!(place("", r#"width="0""#).is_empty());
        let inner = r##"<symbol id="i" viewBox="0 0 10 10"><circle cx="5" cy="5" r="1"/></symbol>"##;
        let nested = format!(r##"{inner}<symbol id="o" viewBox="0 0 10 10"><use href="#i"/></symbol><use href="#o" width="20" height="20"/>"##);
        assert_eq!(circles(&nested).0, [[10., 10., 2., 2.]], "a copy inside a copy fills the one around it");
    }

    #[test]
    fn a_use_without_a_drawable_target_is_counted() {
        let (got, doc) = circles(
            r##"<use href="#gone"/><use href="other.svg#a"/>
            <use id="self" href="#self"/>
            <g id="a"><circle r="1"/><use href="#a"/></g>
            <defs><g id="b"><use href="#c"/></g><g id="c"><circle r="1"/><use href="#b"/></g></defs><use href="#b"/>"##,
        );
        assert_eq!(got.len(), 2, "each cycle is drawn once");
        assert_eq!(doc.skipped, BTreeMap::from([(Skipped::Use, 5)]));
    }

    #[test]
    fn a_copy_whose_view_box_overflows_is_counted_not_drawn() {
        for (view_box, transform) in [("0 0 1e-308 10", ""), ("1e308 0 1e-3 10", ""), ("0 0 1e10 10", "scale(1e200)")] {
            let doc = import(&format!(
                r##"<svg><symbol id="s" viewBox="{view_box}" preserveAspectRatio="none"><circle r="1"/></symbol><use href="#s" width="1e308" height="10" transform="{transform}"/></svg>"##
            ))
            .unwrap();
            assert!(doc.shapes.is_empty(), "{view_box}");
            assert_eq!(doc.skipped, BTreeMap::from([(Skipped::Use, 1)]), "{view_box}");
        }
    }

    #[test]
    fn a_shape_whose_own_transform_overflows_in_a_copy_is_counted_not_drawn() {
        let doc = import(
            r##"<svg><defs><g id="g"><circle r="1"/><circle r="1" transform="scale(1e200)"/></g></defs><use href="#g" transform="scale(1e200)"/></svg>"##,
        )
        .unwrap();
        assert_eq!(doc.shapes.len(), 1);
        assert_eq!(doc.skipped, BTreeMap::from([(Skipped::Use, 1)]));
    }

    #[test]
    fn a_byte_order_mark_does_not_move_the_target() {
        for mark in ["", "\u{feff}", "\u{feff}\u{feff}"] {
            let doc = import(&format!(r##"{mark}<svg><circle id="c" r="1"/><use href="#c"/></svg>"##)).unwrap();
            assert_eq!(doc.shapes.len(), 2, "{mark:?}");
        }
    }

    #[test]
    fn copies_of_copies_stay_bounded() {
        let nest = |leaf: &str| {
            let levels: String =
                (1..=30).map(|n| format!(r##"<g id="l{n}">{}</g>"##, format!(r##"<use href="#l{}"/>"##, n - 1).repeat(10))).collect();
            import(&format!(r##"<svg><defs><g id="l0">{leaf}</g>{levels}</defs><use href="#l30"/></svg>"##))
        };
        assert!(nest("").unwrap().skipped[&Skipped::Use] > 0);
        assert!(nest(&r#"<circle r="1"/>"#.repeat(20)).is_err());
    }

    #[test]
    fn refuses_excessive_nesting() {
        let s = format!("<svg>{}{}</svg>", "<g>".repeat(100), "</g>".repeat(100));
        assert!(import(&s).is_err());
    }
}
