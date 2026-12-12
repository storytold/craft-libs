//! What a drawing reads as. Lengths are in points (1/72 inch), from the centre of the page, with y
//! pointing up, as the file stores them.

use std::sync::Arc;

/// A point in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

/// An affine map `[a, b, c, d, e, f]`: x' = a x + c y + e, y' = b x + d y + f.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f64; 6]);

impl Matrix {
    pub const IDENTITY: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// `self` after `first`: the map that applies `first`, then `self`.
    pub fn after(&self, first: &Matrix) -> Matrix {
        let [a, b, c, d, e, f] = self.0;
        let [p, q, r, s, t, u] = first.0;
        Matrix([a * p + c * q, b * p + d * q, a * r + c * s, b * r + d * s, a * t + c * u + e, b * t + d * u + f])
    }

    pub fn apply(&self, p: Pt) -> Pt {
        let [a, b, c, d, e, f] = self.0;
        Pt { x: a * p.x + c * p.y + e, y: b * p.x + d * p.y + f }
    }
}

/// One segment after the previous point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    Line(Pt),
    /// Two control points, then the end point.
    Cubic(Pt, Pt, Pt),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubPath {
    pub start: Pt,
    pub segments: Vec<Segment>,
    pub closed: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub subpaths: Vec<SubPath>,
}

/// The shape of an object, in its own space ([`Shape::matrix`] places it).
#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    Path(Path),
    /// A rectangle from the origin to (`w`, `h`) (either may be negative). `radii` round its
    /// corners counterclockwise from the one at (`w`, 0): (`w`, 0), (`w`, `h`), (0, `h`), (0, 0).
    Rect {
        w: f64,
        h: f64,
        radii: [f64; 4],
    },
    /// A whole ellipse in the box from the origin to (`w`, `h`).
    Ellipse {
        w: f64,
        h: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Color {
    Rgb([f32; 3]),
    Cmyk([f32; 4]),
    /// Ink: 0 is white, 1 black.
    Gray(f32),
    /// Every ink at full strength.
    Registration,
    /// A color of a named library, printed on its own plate. `look` is its full-strength color
    /// when the file stores one (an approximation in sRGB); `tint` is 0 to 1.
    Spot {
        name: String,
        tint: f32,
        look: Option<[f32; 3]>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub width: f64,
    pub color: Color,
    pub cap: Cap,
    pub join: Join,
    /// Dash and gap lengths, in outline widths; empty for a solid line.
    pub dashes: Vec<f64>,
    /// Drawn behind the fill, so that a filled shape shows only the outer half of it.
    pub behind_fill: bool,
    /// Scaled with the shape: the shape's matrix scales the width and dashes as it scales the
    /// geometry.
    pub scale_with: bool,
}

/// Whether a layer, group or shape is hidden or locked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub hidden: bool,
    pub locked: bool,
}

/// How a shape's colors combine with the art below it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    SoftLight,
    HardLight,
    ColorDodge,
    ColorBurn,
    Darken,
    Lighten,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

/// One color of a [`Gradient`] and where it lies.
#[derive(Clone, Debug, PartialEq)]
pub struct GradientStop {
    /// 0 to 1 along the gradient, as [`GradientKind`] says.
    pub offset: f64,
    pub color: Color,
}

/// How a [`Gradient`] runs, in the space of the shape's geometry (before [`Shape::matrix`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum GradientKind {
    /// Offset 0 lies at `start` and offset 1 at `end`, on a line across the shape; the colors
    /// continue unchanged beyond each end.
    Linear { start: Pt, end: Pt },
    /// Offset 0 lies at `center` and offset 1 on the ellipse around it with the semi-axes `rx`,
    /// along the direction `rotation` degrees counterclockwise from the x axis, and `ry` across
    /// it; the colors continue unchanged beyond the ellipse.
    Radial { center: Pt, rx: f64, ry: f64, rotation: f64 },
}

/// A fountain fill (R86, R87, R88): colors that blend into each other across a shape.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub kind: GradientKind,
    /// At least two, by increasing offset, the first at 0 and the last at 1.
    pub stops: Vec<GradientStop>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub geometry: Geometry,
    pub matrix: Matrix,
    /// The solid fill. For a shape with a [`Shape::gradient`] it is the color of the gradient's
    /// first stop, for a reader that draws no gradients.
    pub fill: Option<Color>,
    /// A fountain fill, drawn in place of [`Shape::fill`] by a reader that draws gradients. Only
    /// the readers of `.cdr` files give one.
    pub gradient: Option<Gradient>,
    pub outline: Option<Outline>,
    /// The fill covers every area its subpaths wind around (nonzero); otherwise subpaths that
    /// overlap leave holes (even-odd).
    pub nonzero: bool,
    /// 1 opaque, 0 clear.
    pub opacity: f32,
    pub blend: Blend,
    pub flags: Flags,
}

impl Shape {
    /// An opaque, shown shape filled even-odd.
    pub fn new(geometry: Geometry, matrix: Matrix, fill: Option<Color>, outline: Option<Outline>) -> Shape {
        Shape { geometry, matrix, fill, gradient: None, outline, nonzero: false, opacity: 1.0, blend: Blend::Normal, flags: Flags::default() }
    }
}

/// How a paragraph's lines line up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    /// No alignment set: the lines start at the left.
    #[default]
    None,
    Left,
    Center,
    Right,
    /// Lines spread to both edges, all but the last.
    Justify,
    /// Every line spread to both edges, the last included.
    ForceJustify,
}

/// A stretch of characters that look the same.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// The characters. A line break inside the paragraph is `\n`.
    pub text: String,
    /// The font family's name, when the file names the font. Runs in the same font share one
    /// copy of the name.
    pub font: Option<Arc<str>>,
    /// The size in points, when the file gives one.
    pub size: Option<f64>,
    /// The weight, 100 (thin) to 900 (heavy); 400 is regular.
    pub weight: u16,
    pub italic: bool,
    pub fill: Option<Color>,
    pub outline: Option<Outline>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Paragraph {
    pub align: Align,
    /// In reading order.
    pub runs: Vec<Run>,
}

/// Artistic text, set from a point, or paragraph text, set in a frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    /// `None` for artistic text, whose first line's baseline passes through the origin: the line
    /// starts there unless its paragraph is centered, which puts the line's middle at the origin,
    /// or aligned right, which ends the line there (R84). For paragraph
    /// text, the frame's width and height: the frame spans from the origin, its top left corner,
    /// to (`w`, -`h`).
    pub frame: Option<(f64, f64)>,
    /// Places the text, as [`Shape::matrix`] places a shape.
    pub matrix: Matrix,
    pub paragraphs: Vec<Paragraph>,
    /// 1 opaque, 0 clear.
    pub opacity: f32,
    pub blend: Blend,
    pub flags: Flags,
}

/// The pixels of a bitmap, row after row from the top, each row left to right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pixels {
    /// Red, green and blue, 3 bytes a pixel. Bitmaps of indexed colors read as their palette's
    /// colors.
    Rgb(Vec<u8>),
    /// Cyan, magenta, yellow and black, 4 bytes a pixel, 0 no ink and 255 full ink.
    Cmyk(Vec<u8>),
    /// 1 byte a pixel, 0 black and 255 white.
    Gray(Vec<u8>),
    /// 1 bit a pixel, the most significant bit first, each row `width.div_ceil(8)` bytes: 0 a
    /// black (foreground) pixel and 1 a white (background) pixel. [`Image::mono`] gives the
    /// colors they show.
    Mono(Vec<u8>),
    /// CIE L\*a\*b\*, 3 bytes a pixel: L\* from 0 to 100 as 0 to 255, then a\* and b\* plus 128.
    Lab(Vec<u8>),
}

/// A bitmap's pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
    /// 1 byte a pixel, in the order of `pixels`: 0 clear, 255 opaque. `None` for an opaque
    /// bitmap.
    pub alpha: Option<Vec<u8>>,
}

/// A bitmap placed in the drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    /// Shared by every object that shows the same bitmap.
    pub raster: Arc<Raster>,
    /// Places the bitmap: pixel space, with (0, 0) at the top left corner of the first pixel and
    /// (`width`, `height`) at the bottom right corner of the last, to the drawing.
    pub matrix: Matrix,
    /// The fill and outline the object carries, read as a shape's are. They are not drawn around
    /// the bitmap; on a 1-bit bitmap they give [`Image::mono`].
    pub fill: Option<Color>,
    pub outline: Option<Outline>,
    /// The colors of a 1-bit bitmap's pixels on this object (R79); `None` for other color models.
    pub mono: Option<Mono>,
    /// 1 opaque, 0 clear.
    pub opacity: f32,
    pub blend: Blend,
    pub flags: Flags,
}

/// The colors of a 1-bit bitmap's pixels (R79): the object's outline color for the black
/// (foreground) pixels and its fill for the white (background) pixels. `None` leaves those pixels
/// clear. Black and white are the defaults only for an object that carries no fill, no outline and
/// no style; otherwise the colors are the fill and outline the object resolves to, and a color it
/// resolves to none of is `None`.
#[derive(Clone, Debug, PartialEq)]
pub struct Mono {
    pub foreground: Option<Color>,
    pub background: Option<Color>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Object {
    Shape(Box<Shape>),
    Image(Box<Image>),
    Text(Box<Text>),
    Group {
        objects: Vec<Object>,
        flags: Flags,
    },
    /// A clipping container and the objects it clips: `objects` (front to back) show only
    /// inside the container's shape, with its fill behind them and its outline over them.
    Clip {
        container: Box<Shape>,
        objects: Vec<Object>,
    },
}

/// A guideline through `at`, at `angle` degrees counterclockwise from horizontal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guideline {
    pub at: Pt,
    pub angle: f64,
    /// The guideline, a group around it or its layer is hidden.
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerKind {
    Drawing,
    /// The objects left beside the pages.
    Desktop,
    Guides,
    Grid,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub name: String,
    pub kind: LayerKind,
    pub flags: Flags,
    /// Front to back, as the file lists them.
    pub objects: Vec<Object>,
    pub guides: Vec<Guideline>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// Width and height in points, when the page gives its own.
    pub size: Option<(f64, f64)>,
    /// Front to back, as the file lists them.
    pub layers: Vec<Layer>,
}

/// What was left out or changed while reading. Each kind is listed once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warning {
    /// Text before version 7 or from version 16, bitmaps before version 6 or in color models not
    /// read, splines and other objects not read yet; text set along a path, which is read as
    /// straight text; and characters turned or shifted by their style, which are read in place.
    /// Underlines, overlines, strikethrough, superscript, subscript, nonzero paragraph indents and
    /// the tab, bullet, hyphenation and drop cap entries of paragraph styles in text are not read,
    /// nor are bytes of a multibyte character set, which read as Windows-1252. The case (all
    /// capitals, small capitals) and paragraph spacing are not read either, and give no warning.
    /// [`Drawing::left_out`] counts the objects left out by kind; text set along a path, turned or
    /// shifted characters and the text formatting not read belong to objects that are read, and
    /// it does not count them.
    UnsupportedObjects,
    /// Pattern, texture and PostScript fills, and fountain fills that are not linear or radial,
    /// that sweep the hue, or that are of a version before 15; and fountain fills on text and
    /// bitmaps, which are not drawn.
    UnsupportedFills,
    /// Colors in models not read; shown black.
    UnknownColors,
    /// Library spot colors whose look the file doesn't store; shown black.
    SpotLooks,
    /// Outline arrowheads.
    Arrowheads,
    /// Envelopes, which are not applied: the shapes under them keep their outlines.
    Envelopes,
    /// Lenses, and object transparency that isn't read, which are not applied: the objects show
    /// opaque.
    Lenses,
    /// Content nested deeper, or past the counts, that a read takes.
    TooDeep,
    /// Chunks or records that end early or don't parse.
    Damaged,
}

/// What a read left out, counted. A read counts each object of a kind it does not read, and
/// counts the copies of a clipped group's objects once for each container that clips that group.
/// When the reader cannot tell how many objects it passed over (the records after an object of
/// unknown length in a version 1 or 2 file, the images a `.cmx` page jumps over), the
/// unsupported-objects warning is listed with no count for them. Objects the reader skips at its
/// limits are not counted by kind either: an object it stops at the object limit, the records
/// after it in a version 1 or 2 file, and the objects in groups or content it skips at the depth,
/// chunk or object limits. The too-deep warning is listed for them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// Text objects the reader leaves out: those before version 7 or from version 16, and those
    /// without a `txsm` chunk, with a damaged one, or past the text limits.
    pub text: usize,
    /// Bitmap objects the reader leaves out: those before version 6, and those whose bitmap is
    /// damaged, of a color model or bit depth not read, or past the bitmap limits.
    pub bitmaps: usize,
    /// Linked groups: blends, contours, brush strokes and other groups that place their objects
    /// with a matrix of their own.
    pub linked_groups: usize,
    /// Objects of the other kinds the reader does not read, such as arcs and pies in a version 1
    /// or 2 file, and ellipses and rectangles in a `.cmx` file.
    pub other: usize,
    /// Clipping containers that read as a plain [`Object::Shape`] because nothing they clip was
    /// read: the objects of their clipped group were all left out (by kind, as damage or at a
    /// limit), or the group is missing, is one of the groups around the container, lies past
    /// the depth or chunk limits, or its argument for the group is too short to name one. A
    /// container whose clipped group holds no objects is not counted. The objects of a group left
    /// out at the chunk limit count only with its container, not by kind. A bitmap or text object
    /// that names a group to clip, which holds objects or is missing, counts here too: a readable
    /// one reads as an [`Object::Image`] or [`Object::Text`] without that group, and one that is
    /// left out counts here as well as by kind in [`LeftOut::bitmaps`] or [`LeftOut::text`].
    pub emptied_clips: usize,
}

impl LeftOut {
    /// The objects counted by kind: every count but [`LeftOut::emptied_clips`].
    pub fn objects(&self) -> usize {
        self.text + self.bitmaps + self.linked_groups + self.other
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    /// In hundreds, as a RIFF file stores it: 300 to 2799. A file of version 1 or 2 stores no
    /// number: it gives 200 when its marker byte is the one of version 2, and 100 otherwise. A
    /// `.cmx` file gives 0.
    pub version: u16,
    /// Page size from the document settings, in points.
    pub page_size: Option<(f64, f64)>,
    pub pages: Vec<Page>,
    /// Layers every page shows, from the master page.
    pub master: Vec<Layer>,
    /// Guidelines every page shows, kept outside any layer.
    pub guides: Vec<Guideline>,
    pub warnings: Vec<Warning>,
    /// How many objects of each kind were left out, and how many clipping containers lost what
    /// they clip.
    pub left_out: LeftOut,
}
