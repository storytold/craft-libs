//! What a drawing reads as. Lengths are in points (1/72 inch), from the centre of the page, with y
//! pointing up, as the file stores them.

use std::sync::Arc;

use crate::records::TileSize;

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

/// An arrowhead (R96, R105, R106), in widths of the outline it ends, so that it grows and shrinks
/// with the outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Arrowhead {
    /// The head's shape, with the end of the line at the origin. Negative x lies along the line
    /// and positive x past its end; positive y lies to the left of the way the line runs from its
    /// start to its end, at both ends. Closed subpaths are filled in the outline's color; open
    /// ones are lines in it, as wide as the outline.
    pub path: Path,
    /// How far from its end the line stops, from 0 to the back of the head.
    pub stop: f64,
}

/// The arrowheads at the ends of a shape's open subpaths, shared by the shapes that show them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arrowheads {
    pub start: Option<Arc<Arrowhead>>,
    pub end: Option<Arc<Arrowhead>>,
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

/// How the colors of a [`FountainFill`] run (R98).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FountainKind {
    /// Along a line, in bands square to it: [`Shape::fountain_ends`] gives its ends.
    Linear,
    /// From the edge of an ellipse to its center, as [`FountainFill::scale`] says.
    Radial,
}

/// One color of a [`FountainFill`] and where it lies.
#[derive(Clone, Debug, PartialEq)]
pub struct FountainStop {
    /// From 0 to 1: along the line of a linear fill, or from the edge to the center of a radial one.
    pub offset: f64,
    pub color: Color,
    /// Opacity from 0 (clear) to 1 (opaque). Stops without opacity data are opaque (R102).
    pub opacity: f32,
}

/// A linear or radial fountain fill (R98, R99): colors that blend into each other across a shape.
/// Shapes that use one fill record share it, and each shape's box places it. The box is that of the
/// shape's geometry, before [`Shape::matrix`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FountainFill {
    pub kind: FountainKind,
    /// Degrees counterclockwise from the shape's x axis, as the file stores it. The line of a linear
    /// fill is [`Shape::fountain_ends`]. A radial fill whose placement record turns its ellipse to
    /// another angle has that one (R99).
    pub angle: f64,
    /// How far the fill's center lies from the center of the shape's box, as shares of the box's
    /// width and height, y up.
    pub center_offset: [f64; 2],
    /// The width and height of a radial fill's ellipse as shares of the box's, along the fill's own
    /// axes.
    pub scale: [f64; 2],
    /// The run of a linear fill and the direction of its bands, as the two columns of a matrix in
    /// units of the box's width and height (R101).
    pub(crate) frame: Option<Matrix>,
    /// Where between two stops their colors mix half and half, in percent from the first one. It is
    /// not applied to the stops. A stop's own midpoint other than this one, 50 and 0 is
    /// left out with [`Warning::UnsupportedFills`], and so are midpoints that differ between stops
    /// (R102).
    pub midpoint: u8,
    /// The share of the fill, in percent, that keeps the end color at each end.
    /// [`Shape::fountain_ends`] applies it only when the ends come from the angle.
    pub edge_offset: i16,
    /// At least two, by increasing offset; stops at the same offset keep their order in the file.
    pub stops: Box<[FountainStop]>,
}

/// A graded transparency of a whole object, its outline included (R103): a linear grayscale fountain
/// whose light parts show the object and whose dark parts hide it.
#[derive(Clone, Debug, PartialEq)]
pub struct OpacityMask {
    /// The fountain fill whose stops make the mask. Every stop's color is a [`Color::Gray`].
    pub fill: Arc<FountainFill>,
    /// The opaque end and the transparent end of the mask's run, in the object's own space.
    pub ends: [Pt; 2],
}

/// A transparency of a whole shape, its outline included, that a grayscale picture grades (R117). A
/// pixel's opacity runs in a straight line from `black` for a pixel of 0 to `white` for one of 255.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct OpacityPicture {
    /// The picture, whose pixels are [`Pixels::Gray`].
    pub raster: Arc<Raster>,
    /// Places the picture from pixel space, as [`Image::matrix`], to the shape's own space, where
    /// [`Shape::matrix`] then applies to it as it does to the shape. Its bottom left corner is the
    /// one of the shape's box. The picture repeats from there in rows and columns without gaps. It
    /// may be far smaller than the shape: a caller that draws each one bounds their number.
    pub matrix: Matrix,
    /// The opacity where the picture is black, 1 opaque and 0 clear.
    pub black: f32,
    /// The opacity where it is white.
    pub white: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub geometry: Geometry,
    pub matrix: Matrix,
    /// The color of a uniform fill. `None` for a shape without a fill, and for one filled with
    /// `fountain`, `tiles` or `vector_tiles`.
    pub fill: Option<Color>,
    /// A fountain fill of a `.cdr` drawing, shared by the shapes that use its record.
    pub fountain: Option<Arc<FountainFill>>,
    /// Where the first and the last color of a linear `fountain` lie (R101), in the space of
    /// `geometry`, where the bands are square to the line between them; each color goes on beyond its
    /// end. `None` for other fills, and on a shape without an extent along the line.
    pub fountain_ends: Option<[Pt; 2]>,
    /// A graded transparency of the shape. `opacity` is 1 then.
    pub opacity_mask: Option<Arc<OpacityMask>>,
    /// A transparency that a picture grades, which only [`crate::read_with_effects`] gives.
    /// `opacity` is 1 then.
    pub opacity_picture: Option<Box<OpacityPicture>>,
    /// A two-color pattern, a color bitmap or a texture that fills the shape.
    pub tiles: Option<Tiles>,
    /// A vector pattern that fills the shape.
    pub vector_tiles: Option<VectorTiles>,
    pub outline: Option<Outline>,
    /// The outline's arrowheads; none on a shape without an outline or without open subpaths.
    pub arrowheads: Arrowheads,
    /// The fill covers every area its subpaths wind around (nonzero); otherwise subpaths that
    /// overlap leave holes (even-odd).
    pub nonzero: bool,
    /// 1 opaque, 0 clear.
    pub opacity: f32,
    pub blend: Blend,
    pub flags: Flags,
}

impl Shape {
    /// An opaque, shown shape filled even-odd, without arrowheads.
    pub fn new(geometry: Geometry, matrix: Matrix, fill: Option<Color>, outline: Option<Outline>) -> Shape {
        Shape {
            geometry,
            matrix,
            fill,
            fountain: None,
            fountain_ends: None,
            opacity_mask: None,
            opacity_picture: None,
            tiles: None,
            vector_tiles: None,
            outline,
            arrowheads: Arrowheads::default(),
            nonzero: false,
            opacity: 1.0,
            blend: Blend::Normal,
            flags: Flags::default(),
        }
    }
}

/// A fill that repeats a picture in rows and columns of tiles without gaps, each the size of the
/// first one (R89, R90). A tile may be far smaller than the shape: a caller that draws the tiles
/// one by one bounds their number.
#[derive(Clone, Debug, PartialEq)]
pub struct Tiles {
    /// The picture on each tile, shared by every shape whose fill shows it.
    pub raster: Arc<Raster>,
    /// Places the first tile, whose bottom left corner is the one of the shape's box in the
    /// drawing: from pixel space, as [`Image::matrix`], to the drawing. The shape's own matrix
    /// does not apply to it.
    pub matrix: Matrix,
    /// The colors of a 1-bit picture's pixels: a two-color pattern's two colors, or black and
    /// white. `None` for other color models.
    pub mono: Option<Mono>,
    /// The size the file gives each tile, and whether the tiles change with the shape: what places
    /// the tiles of a shape in linked groups once those have placed it (R95).
    pub(crate) size: TileSize,
    pub(crate) transforms: bool,
}

/// A fill that repeats a part of a drawing in rows and columns of tiles without gaps, each the size
/// of the first one (R107). A tile may be far smaller than the shape: a caller that draws the tiles
/// one by one bounds their number.
#[derive(Clone, Debug, PartialEq)]
pub struct VectorTiles {
    /// The drawing, front to back, shared by every shape whose fill shows it. Its shapes have
    /// uniform fills or none.
    pub objects: Arc<Vec<Object>>,
    /// The part of the drawing that each tile shows: its left, bottom, right and top edges in the
    /// space of `objects`. The drawing may reach past it, and a tile does not show what does.
    pub part: [f64; 4],
    /// Places the drawing so that `part` covers the first tile, whose bottom left corner is the one
    /// of the shape's box. The shape's own matrix does not apply to it.
    pub matrix: Matrix,
    /// As in [`Tiles`].
    pub(crate) size: TileSize,
    pub(crate) transforms: bool,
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
    /// The distance between lines as a fraction of the font's own line height (1.0 is 100 %), from
    /// version 16 text (R112); `None` where the file gives none. The reader has no font metrics: the
    /// application applies the fraction to the line height of the run's font.
    pub line_spacing: Option<f64>,
    /// In reading order.
    pub runs: Vec<Run>,
}

/// The path text is set along, and where on it (R114, R115). The path's own object, when the file
/// shows it, is among the drawing's objects like any other.
#[derive(Clone, Debug, PartialEq)]
pub struct TextPath {
    /// The path, whose direction and start the text follows. A whole ellipse is a closed
    /// [`Geometry::Path`] that starts where the file's ellipse does.
    pub geometry: Arc<Geometry>,
    /// Places the path, as [`Shape::matrix`] places a shape.
    pub matrix: Matrix,
    /// How far along the placed path the text is, in points, measured on the line that lies
    /// `distance` from it.
    pub offset: f64,
    /// How far the baseline lies from the placed path, in points: above 0 to the left of the path's
    /// direction, below 0 to its right.
    pub distance: f64,
    /// Whether `offset` is where the text's middle lies, as on a closed path, rather than where it
    /// starts.
    pub centered: bool,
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
    /// Places the text, as [`Shape::matrix`] places a shape. For paragraph text, the scale sizes
    /// the frame (R114). A scale that flattens a side stays in the matrix.
    pub matrix: Matrix,
    /// The path the text is set along. `matrix` places the text as it is without the path. The read
    /// gives no warning for a path it is sure of, so an application that draws the text straight
    /// reports it.
    pub on_path: Option<TextPath>,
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
    /// The outline the bitmap is cropped to (R100), in pixel space as `matrix` takes it, by the
    /// even-odd rule. Parts of the stored lines that cancel each other are left out, and so are two
    /// equal curves, but not a curve and the pieces of the same curve. The pixels outside it are kept
    /// and do not show. A path without subpaths, for outlines that all cancel, shows none of the
    /// bitmap. `None` for a bitmap that shows whole.
    pub clip: Option<Path>,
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

/// The way the colors of a blend's steps run between those of its two objects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlendColors {
    /// Straight from one color to the other.
    #[default]
    Direct,
    /// Around the hue circle from the back object to the front one, the hue rising: red, yellow,
    /// green.
    HuesRising,
    /// The other way around: red, magenta, blue.
    HuesFalling,
}

/// The path that a blend's steps follow, that of another object of the drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct BlendPath {
    pub geometry: Geometry,
    /// Places `geometry`, as [`Shape::matrix`] does.
    pub matrix: Matrix,
}

/// The steps between two neighboring objects of a [`BlendChain`] (R113). The file stores no
/// step, only these settings. They run from the back object to the front one.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct BlendSteps {
    /// The number of steps between the two objects, 1 to 999.
    pub count: u16,
    /// How far the steps turn from the back object to the front one, in degrees counterclockwise.
    pub rotation: f64,
    /// Each step turns about its own center. Otherwise the steps turn along a loop, about the
    /// middle between the two objects.
    pub turn_in_place: bool,
    /// How unevenly the steps are spread, from -1 to 1: above 0 they lie closer to the front
    /// object, below 0 closer to the back one. A step `t` of the way (0 to 1) lies
    /// `ln(1 + (f - 1) t) / ln f` of the way, with `f` as `1.3 ^ (25 a)` for the acceleration `a`,
    /// and `t` of the way for an acceleration of 0.
    pub object_acceleration: f64,
    /// The same for the colors of the steps.
    pub color_acceleration: f64,
    /// The sizes and outlines of the steps follow `object_acceleration` too, not only their places.
    pub sizes_follow: bool,
    pub colors: BlendColors,
    /// The path the steps follow, when the blend has one that the reader found.
    pub path: Option<Arc<BlendPath>>,
    /// Whether the steps are hidden or locked.
    pub flags: Flags,
}

impl BlendSteps {
    /// `count` even steps in a straight line, without a turn.
    pub fn new(count: u16) -> BlendSteps {
        BlendSteps {
            count,
            rotation: 0.0,
            turn_in_place: true,
            object_acceleration: 0.0,
            color_acceleration: 0.0,
            sizes_follow: false,
            colors: BlendColors::Direct,
            path: None,
            flags: Flags::default(),
        }
    }
}

/// A drawing and the blend chains, live drop shadows and live extrusions found in its object lists.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Blended {
    pub drawing: Drawing,
    pub blends: Vec<BlendChain>,
    /// The live drop shadows, which only [`crate::read_with_effects`] gives.
    pub shadows: Vec<DropShadow>,
    /// The live extrusions, which only [`crate::read_with_effects`] gives.
    pub extrusions: Vec<Extrusion>,
}

/// A live drop shadow of one object (R116). The file stores no picture of it, only these settings.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DropShadow {
    pub layer: BlendLayer,
    /// The indexes of the groups or clips that contain the object's list, starting at the layer.
    pub parents: Vec<usize>,
    /// The index of the object that casts the shadow, in its list. The shadow lies just behind it.
    pub object: usize,
    /// How far the shadow lies from the object in the drawing, in points, y up.
    pub offset: Pt,
    /// 1 opaque, 0 clear.
    pub opacity: f32,
    /// How soft the shadow's edge is, as the file stores it: 0 is sharp. The file does not say its
    /// unit. The public notes this reader follows take it as tenths of a millimeter.
    pub feather: u32,
    pub color: Color,
    pub blend: Blend,
    /// How the shadow falls away from the object; `None` for one that has the object's own shape.
    pub perspective: Option<ShadowPerspective>,
    /// Whether the shadow is hidden or locked.
    pub flags: Flags,
}

impl DropShadow {
    /// The object that casts the shadow, or `None` if the layer, a parent or the object is
    /// missing.
    pub fn caster<'a>(&self, drawing: &'a Drawing) -> Option<&'a Object> {
        objects_in(drawing, self.layer, &self.parents)?.get(self.object)
    }
}

/// A live extrusion of one object (R120). The file stores no faces, only these settings.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Extrusion {
    pub layer: BlendLayer,
    /// The indexes of the groups or clips that contain the object's list, starting at the layer.
    pub parents: Vec<usize>,
    /// The index of the extruded object, whose outline is the near face, in its list.
    pub object: usize,
    /// Where the faces converge, in the object's own space before the matrix that places it.
    pub vanishing: Pt,
    /// How far the far face lies from the object towards `vanishing`, from 0 to 1: each point of
    /// the near face moves this share of the way to the vanishing point (0.2 when the far face is
    /// 80 % of the near one).
    pub depth: f64,
    /// The colour of the faces when they take one colour; `None` when they are shaded or the
    /// record holds no colour. A colour in a model the reader does not know is shown black, with
    /// [`Warning::UnknownColors`].
    pub color: Option<Color>,
    /// The two colours the faces shade from, at the object and at the far face; `None` when they
    /// take one colour. A colour in a model the reader does not know is shown black, with
    /// [`Warning::UnknownColors`].
    pub shade: Option<[Color; 2]>,
    /// Whether the extrusion is hidden or locked.
    pub flags: Flags,
}

impl Extrusion {
    /// The object that is extruded, or `None` if the layer, a parent or the object is missing.
    pub fn extruded<'a>(&self, drawing: &'a Drawing) -> Option<&'a Object> {
        objects_in(drawing, self.layer, &self.parents)?.get(self.object)
    }
}

/// How a shadow falls away from its object, as the file stores it: in the object's own space, before
/// the transform the file gives the object. For a shape that is the space before its matrix. For a
/// bitmap or text it is not: an [`Image`]'s matrix also fits the pixels into their rectangle, and a
/// text's can leave out the scale of its frame. [`DropShadow::offset`] is in the drawing's space.
/// The reader leaves out the fade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowPerspective {
    /// The edge of the object that the shadow starts from.
    pub edge: ShadowEdge,
    /// The turn of the shadow in degrees counterclockwise, 0 for one that points straight up.
    pub angle: f64,
    /// How far the shadow moves along the edge, as a share of the object's size across the edge.
    pub reach: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadowEdge {
    Bottom,
    Left,
    Right,
}

/// The object list in `layer` that `parents` lead to.
fn objects_in<'a>(drawing: &'a Drawing, layer: BlendLayer, parents: &[usize]) -> Option<&'a [Object]> {
    let layer = match layer {
        BlendLayer::Page { page, layer } => drawing.pages.get(page)?.layers.get(layer)?,
        BlendLayer::Master(layer) => drawing.master.get(layer)?,
    };
    let mut objects = layer.objects.as_slice();
    for &parent in parents {
        objects = match objects.get(parent)? {
            Object::Group { objects, .. } | Object::Clip { objects, .. } => objects,
            _ => return None,
        };
    }
    Some(objects)
}

/// The layer that holds a blend chain or the object of a drop shadow or extrusion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendLayer {
    /// A layer on a drawing page, by index within that page.
    Page { page: usize, layer: usize },
    /// A layer in [`Drawing::master`], by index.
    Master(usize),
}

/// Blends between consecutive objects in one list, in front to back order.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct BlendChain {
    pub layer: BlendLayer,
    /// The indexes of the groups or clips that contain the list, starting at the layer.
    pub parents: Vec<usize>,
    /// The index of the front object in its list.
    pub first: usize,
    /// Each entry runs between the object at `first + i` and the one immediately behind it.
    pub steps: Vec<BlendSteps>,
}

impl BlendChain {
    /// The objects of the chain in front to back order, one more than its steps, or `None`
    /// if the layer, a parent, or the object range is missing.
    pub fn objects<'a>(&self, drawing: &'a Drawing) -> Option<&'a [Object]> {
        let last = self.first.checked_add(self.steps.len())?;
        objects_in(drawing, self.layer, &self.parents)?.get(self.first..=last)
    }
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
    /// Text before version 7, bitmaps before version 6 or in color models not
    /// read, blends and the other linked groups that hold no objects, splines and other objects not
    /// read yet, and characters turned or shifted by their style, which are read in place.
    /// This warning also covers text along a path. Text reads straight when its path is missing
    /// or cannot be read. When its place on the path is uncertain, it reads straight or keeps
    /// [`Text::on_path`].
    /// Underlines, overlines, strikethrough, superscript, subscript, nonzero paragraph indents and
    /// the tab, bullet, hyphenation and drop cap entries of paragraph styles in text are not read,
    /// nor are bytes of a multibyte character set, which read as Windows-1252. In text of version
    /// 16 and later the spacing between characters and words, indents, bullets, drop caps,
    /// hyphenation, tab characters, dashed text outlines and text colors with a palette or tint are
    /// not read either, and East Asian letters in a style that gives them a size of their own, in
    /// another language than theirs, read in the size of the Latin ones (R110). A frame's columns
    /// and vertical alignment there are not read, and its text is one column from the top (R118).
    /// The case (all capitals, small capitals) and paragraph spacing in versions
    /// 7 to 15 are not read, and give no warning. Paragraph text of those versions in several
    /// columns reads as one column (R81).
    /// [`Drawing::left_out`] counts the objects left out by kind, including text from version 16
    /// on in more than one frame or with a nonzero value after its paragraphs.
    UnsupportedObjects,
    /// PostScript fills. Linear and radial fountain fills are read as [`Shape::fountain`] from
    /// version 13, two-color pattern, color bitmap and texture fills as [`Shape::tiles`] from version
    /// 6, and vector patterns as [`Shape::vector_tiles`]. They give this warning for what is not
    /// read: conical and square fountain fills, those that sweep the hue and radial ones that are
    /// slanted, all left out; midpoints of single stops that [`FountainFill::midpoint`] does not
    /// give; tiles that start away from the corner of the shape's box,
    /// whose next row or column is moved along, that are mirrored or that turned or scaled with the
    /// shape, and a vector pattern that the shape moves, turns or scales on its own, which read as
    /// plain tiles; a texture, bitmap or pattern drawing the file does not hold, a bitmap in a color
    /// model not read and a pattern drawing in a `.cmx` layout not read; fills inside a pattern
    /// drawing that are not uniform; tiles whose place is past what an f64 holds; and any of these
    /// fills on text, on a bitmap or in an earlier version.
    UnsupportedFills,
    /// Colors in models not read; shown black.
    UnknownColors,
    /// Library spot colors whose look the file doesn't store; shown black.
    SpotLooks,
    /// An outline arrowhead that the file does not hold, named by the outline of a shape with an
    /// open subpath. Those the file holds are read as [`Shape::arrowheads`]. Arrowheads of versions
    /// 1 and 2 are not looked for and give no warning.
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
/// The objects left out of a vector pattern's drawing count once, however many shapes it fills.
/// When the reader cannot tell how many objects it passed over (the records after an object of
/// unknown length in a version 1 or 2 file, the images a `.cmx` page jumps over), the
/// unsupported-objects warning is listed with no count for them. Objects the reader skips at its
/// limits are not counted by kind either: an object it stops at the object limit, the records
/// after it in a version 1 or 2 file, and the objects in groups or content it skips at the depth,
/// chunk or object limits. The same holds for a vector pattern's drawing that is left out whole at
/// the chunk limit, with every object in it. The too-deep warning is listed for them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// Text objects the reader leaves out: those before version 7, those without a `txsm` chunk,
    /// with a damaged one or one in a layout not read, and those past the text limits. From
    /// version 16, text in more than one frame or with a nonzero value after its paragraphs is
    /// left out.
    pub text: usize,
    /// Bitmap objects the reader leaves out: those before version 6, and those whose bitmap is
    /// damaged, of a color model or bit depth not read, or past the bitmap limits.
    pub bitmaps: usize,
    /// Linked groups that hold no objects: the settings of blends, drop shadows and extrusions,
    /// whose steps and faces the file does not store. A linked group that holds objects, such as
    /// the steps of a contour or the strokes of a brush, reads as an [`Object::Group`].
    pub linked_groups: usize,
    /// Objects of the other kinds the reader does not read, such as arcs and pies in a version 1
    /// or 2 file, and ellipses and rectangles in a `.cmx` file.
    pub other: usize,
    /// Clipping containers that lost what they clip. Most read as a plain [`Object::Shape`], because
    /// nothing they clip was read: the objects of their clipped group were all left out (by kind,
    /// as damage or at a limit), or the group is missing, is one of the groups around the
    /// container, lies past the depth or chunk limits, or its argument for the group is too short
    /// to name one. A group that lost lists to damage or a limit counts as having held objects,
    /// since the reader can't tell what they were. A container that lost objects and keeps only
    /// text without characters or 1-bit bitmaps whose pixels are all clear counts too, and reads as
    /// an [`Object::Clip`] of those. A container whose clipped group holds no objects is not
    /// counted. The objects of a group left out at the chunk limit count only with its container,
    /// not by kind. A bitmap or text object that names a group to clip, which holds objects or is
    /// missing, counts here too: a readable one reads as an [`Object::Image`] or [`Object::Text`]
    /// without that group, and one that is left out counts here as well as by kind in
    /// [`LeftOut::bitmaps`] or [`LeftOut::text`].
    pub emptied_clips: usize,
}

impl LeftOut {
    /// The objects counted by kind: every count but [`LeftOut::emptied_clips`].
    pub fn objects(&self) -> usize {
        self.text + self.bitmaps + self.linked_groups + self.other
    }

    /// Adds the counts of `more`.
    pub(crate) fn add(&mut self, more: &LeftOut) {
        let LeftOut { text, bitmaps, linked_groups, other, emptied_clips } = more;
        self.text += text;
        self.bitmaps += bitmaps;
        self.linked_groups += linked_groups;
        self.other += other;
        self.emptied_clips += emptied_clips;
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
    /// Whether the drawing shows the fills of open curves, from the document settings (R119).
    /// `None` when the file does not hold the setting, and with [`Warning::Damaged`] when its value
    /// is not one the reader knows. The sample files hold it from version 15; a `.cmx` file never
    /// does. An open curve keeps the fill its record names whatever the setting is, and the
    /// application decides what to draw.
    pub open_curves_filled: Option<bool>,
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
