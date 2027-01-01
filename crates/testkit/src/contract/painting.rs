//! What holds for every kind of art and every effect that an app paints.

use super::{Part, Report, caught, short};

/// Every painted pixel lies inside the bounds that the app reports.
pub const INSIDE: &str = "paint inside the bounds";
/// The reported bounds are not much larger than what is painted.
pub const TIGHT: &str = "bounds close to the paint";
/// A picture drawn in parts equals the picture drawn whole.
pub const PARTS: &str = "parts equal the whole";
/// The scene stays away from the edge of the picture, so that the other rules see all of it, and paints something
/// when the app says that it does.
pub const SCENE: &str = "a scene that can be checked";
/// No scene panics.
pub const PANIC: &str = "no panic";

/// A rectangle of the document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    /// The left edge.
    pub x0: f64,
    /// The top edge.
    pub y0: f64,
    /// The right edge.
    pub x1: f64,
    /// The bottom edge.
    pub y1: f64,
}

impl Area {
    /// The edges: left, top, right, bottom.
    #[must_use]
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Self { x0, y0, x1, y1 }
    }
}

/// A picture with premultiplied color, four bytes for a pixel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// Pixels in a row.
    pub width: usize,
    /// Rows.
    pub height: usize,
    /// Red, green, blue and alpha of each pixel, row after row.
    pub rgba: Vec<u8>,
}

impl Picture {
    /// The pixel in column `x` of row `y`.
    fn pixel(&self, x: usize, y: usize) -> Option<&[u8]> {
        let at = (y * self.width + x) * 4;
        if x < self.width { self.rgba.get(at..at + 4) } else { None }
    }

    /// The columns and rows that hold a pixel with at least [`SEEN`] of alpha, as the first ones and those after the last.
    fn painted(&self) -> Option<[usize; 4]> {
        let mut found: Option<[usize; 4]> = None;
        for y in 0..self.height {
            for x in (0..self.width).filter(|x| self.pixel(*x, y).is_some_and(|p| p[3] >= SEEN)) {
                let [x0, y0, x1, y1] = found.unwrap_or([x, y, x + 1, y + 1]);
                found = Some([x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1)]);
            }
        }
        found
    }

    /// How many pixels have at least [`SEEN`] of alpha.
    fn painted_pixels(&self) -> usize {
        self.rgba.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] >= SEEN).count()
    }
}

/// The least alpha that counts as paint. Fainter pixels are the last bit of a blur or of an antialiased edge.
const SEEN: u8 = 8;

/// How far in pixels paint may lie outside the bounds: the pixel that an edge cuts.
const EDGE: f64 = 1.0;

/// How much a channel of a pixel drawn in a part may differ from the pixel of the whole picture.
const CHANNEL: u8 = 24;

/// How many pixels of a picture may differ more, as a share of the painted ones: edges that antialiasing rounds another
/// way where the parts meet.
const DIFFERENT: f64 = 0.002;

/// How many pixels of a picture may differ more besides [`DIFFERENT`], for a small one. Parts that have none of its paint
/// differ from it however small or faint it is.
const ROUNDED: f64 = 4.0;

/// An app that paints scenes.
pub trait Paints {
    /// A document, or a part of it, to paint.
    type Scene;

    /// The names of the scenes: each kind of art, each effect, and the places that change how they are painted
    /// (turned, in a group, in a clip, as a symbol).
    fn scenes(&self) -> Vec<String>;

    /// The scene `name`.
    fn scene(&self, name: &str) -> Self::Scene;

    /// The part of the document that holds all that a scene paints, with whole numbers for its edges.
    fn canvas(&self) -> Area;

    /// The bounds of what `scene` paints, as the app uses them to leave art out of a picture. `None` when it paints
    /// nothing.
    fn bounds(&self, scene: &Self::Scene) -> Option<Area>;

    /// The picture of `area` of `scene` on a clear background, one pixel for each unit of the document.
    fn paint(&self, scene: &Self::Scene, area: Area) -> Picture;

    /// How much farther than the paint the bounds of scene `name` may reach on each side: an app keeps room for what
    /// it does not measure, such as the end of a blur.
    fn room(&self, name: &str) -> f64;

    /// The area that the bounds of scene `name` may fill although less of it is painted: the shape that clips the
    /// art, or the one that a mask or a pattern with gaps covers.
    fn frame(&self, _name: &str) -> Option<Area> {
        None
    }
}

/// Paints the scenes of `part` and compares each picture with the reported bounds and with the same picture drawn in
/// parts. A scene whose picture cannot be compared is in [`Report::unchecked`] too.
pub fn check<P: Paints>(app: &P, part: Part) -> Report {
    let names: Vec<String> = app.scenes().into_iter().enumerate().filter(|(at, _)| part.takes(*at)).map(|(_, name)| name).collect();
    let mut report = Report::new(names.iter().cloned());
    for name in &names {
        report.calls += 1;
        let found = caught(|| problems(app, name)).unwrap_or_else(|panic| vec![(PANIC, short(&panic))]);
        for (rule, what) in found {
            // After these two the other rules are not checked.
            if rule == SCENE || rule == PANIC {
                report.unchecked.insert(name.clone(), format!("{rule}: {what}"));
            }
            report.fail(rule, name, "", what);
        }
    }
    report
}

/// The rules that the scene `name` breaks.
fn problems<P: Paints>(app: &P, name: &str) -> Vec<(&'static str, String)> {
    let scene = app.scene(name);
    let canvas = app.canvas();
    let whole = app.paint(&scene, canvas);
    if let Some(what) = misshapen(&whole, [canvas.x1 - canvas.x0, canvas.y1 - canvas.y0]) {
        return vec![(SCENE, what)];
    }
    let bounds = app.bounds(&scene);
    let Some([x0, y0, x1, y1]) = whole.painted() else {
        let found = match bounds {
            Some(bounds) => Some((SCENE, format!("paints nothing, and the bounds are {}", told(bounds)))),
            None => in_parts(app, &scene, &whole, None).map(|what| (PARTS, what)),
        };
        return found.into_iter().collect();
    };
    if x0 == 0 || y0 == 0 || x1 == whole.width || y1 == whole.height {
        return vec![(SCENE, format!("paints up to the edge of the picture of {canvas:?}"))];
    }
    let at = |x: usize, y: usize| (canvas.x0 + to_f64(x), canvas.y0 + to_f64(y));
    let ((left, top), (right, bottom)) = (at(x0, y0), at(x1, y1));
    let painted = Area::new(left, top, right, bottom);
    let mut found = Vec::new();
    match bounds {
        None => found.push((INSIDE, format!("paints {} and reports no bounds", told(painted)))),
        Some(bounds) => found.extend(compared(painted, bounds, app.room(name), app.frame(name))),
    }
    found.extend(in_parts(app, &scene, &whole, Some([x0, y0, x1, y1])).map(|what| (PARTS, what)));
    found
}

/// The rules on the bounds that the paint in `painted` breaks, with what [`Paints::room`] and [`Paints::frame`] give.
fn compared(painted: Area, bounds: Area, room: f64, frame: Option<Area>) -> Vec<(&'static str, String)> {
    // How far the bounds reach past `area` on each side, less than 0 where a part of it lies outside.
    let beyond = |area: Area| [area.x0 - bounds.x0, area.y0 - bounds.y0, bounds.x1 - area.x1, bounds.y1 - area.y1];
    let past = beyond(painted);
    let sides = ["left", "top", "right", "bottom"];
    let mut found = Vec::new();
    let boxes = format!("paints {}, and the bounds are {}", told(painted), told(bounds));
    let out: Vec<String> =
        sides.iter().zip(past).filter(|(_, by)| *by < -EDGE || by.is_nan()).map(|(side, by)| format!("{:.1} past the {side}", -by)).collect();
    if !out.is_empty() {
        found.push((INSIDE, format!("{}: {boxes}", out.join(", "))));
    }
    let framed = frame.map_or(past, |frame| {
        let with = Area::new(painted.x0.min(frame.x0), painted.y0.min(frame.y0), painted.x1.max(frame.x1), painted.y1.max(frame.y1));
        beyond(with)
    });
    let wide: Vec<String> = sides.iter().zip(framed).filter(|(_, by)| *by > room + EDGE).map(|(side, by)| format!("{by:.1} at the {side}")).collect();
    if !wide.is_empty() {
        found.push((TIGHT, format!("more than {room} of room, {}: {boxes}", wide.join(", "))));
    }
    found
}

/// Draws the picture in four parts and tells where it differs from `whole`. The parts meet inside the paint (`painted`, in
/// pixels), and in the middle of a picture without any.
fn in_parts<P: Paints>(app: &P, scene: &P::Scene, whole: &Picture, painted: Option<[usize; 4]>) -> Option<String> {
    let canvas = app.canvas();
    let (cut_x, cut_y) = match painted {
        // Not in the middle, where the scene can be symmetrical.
        Some([x0, y0, x1, y1]) => (x0 + (x1 - x0) * 2 / 5, y0 + (y1 - y0) * 3 / 5),
        None => (whole.width / 2, whole.height / 2),
    };
    let mut parts = Vec::new();
    for (from_x, to_x) in [(0, cut_x), (cut_x, whole.width)] {
        for (from_y, to_y) in [(0, cut_y), (cut_y, whole.height)] {
            if from_x == to_x || from_y == to_y {
                continue;
            }
            let at = |x: usize, y: usize| (canvas.x0 + to_f64(x), canvas.y0 + to_f64(y));
            let ((left, top), (right, bottom)) = (at(from_x, from_y), at(to_x, to_y));
            let part = app.paint(scene, Area::new(left, top, right, bottom));
            if let Some(what) = misshapen(&part, [to_x - from_x, to_y - from_y].map(to_f64)) {
                return Some(format!("the part from column {from_x}, row {from_y} is {what}"));
            }
            parts.push((from_x, from_y, part));
        }
    }
    let (channel, room) = if painted.is_some() && parts.iter().any(|(_, _, part)| part.painted_pixels() > 0) {
        (CHANNEL, ROUNDED + to_f64(whole.painted_pixels()) * DIFFERENT)
    } else {
        // Antialiasing rounds the edges of paint. It does not add paint to a picture without any, or take all of it away.
        (SEEN - 1, 0.0)
    };
    let (mut different, mut first) = (0_usize, None);
    for (from_x, from_y, part) in &parts {
        for (x, y) in (0..part.height).flat_map(|y| (0..part.width).map(move |x| (x, y))) {
            let (column, row) = (from_x + x, from_y + y);
            let pair = (whole.pixel(column, row), part.pixel(x, y));
            if !alike(pair, channel) {
                different += 1;
                first = first.or(Some((column, row, format!("{pair:?}"))));
            }
        }
    }
    let (x, y, pair) = first.filter(|_| to_f64(different) > room)?;
    Some(format!("{different} pixels differ, the first at column {x}, row {y}: {pair}, with the parts meeting at column {cut_x}, row {cut_y}"))
}

/// What `picture` is when it does not have the `wanted` columns and rows, with four bytes for each pixel.
fn misshapen(picture: &Picture, wanted: [f64; 2]) -> Option<String> {
    let (size, bytes) = ([picture.width, picture.height].map(to_f64), picture.rgba.len());
    let right = size == wanted && bytes == picture.width * picture.height * 4;
    (!right).then(|| format!("a picture of {size:?} pixels with {bytes} bytes instead of one of {wanted:?}"))
}

/// Whether no channel of two pixels differs by more than `most`.
fn alike(pair: (Option<&[u8]>, Option<&[u8]>), most: u8) -> bool {
    let (Some(a), Some(b)) = pair else { return false };
    a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= most)
}

/// A number of pixels as a length.
fn to_f64(n: usize) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "the side of a picture, or its pixels")]
    let n = n as f64;
    n
}

/// `area`, for a message.
fn told(area: Area) -> String {
    format!("({:.1}, {:.1}) to ({:.1}, {:.1})", area.x0, area.y0, area.x1, area.y1)
}
