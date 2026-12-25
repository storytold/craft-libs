//! The in-memory form of a craft-objects payload.
//!
//! Geometry is in points, `f64`, with y pointing down. Every node's geometry is in its own space;
//! its [`Node::transform`] maps that space into its parent's (the page for a top-level node).
//! Lengths (stroke widths, dashes, arrowheads, text sizes, leading, indents, insets, gutters) are
//! in the node's own space too, so they scale with its transform and its ancestors'.
//! Text nodes, stories and their attributes start at [`Story`]; tables at [`Table`] (tables in a
//! story's text flow at [`Paragraph::table`]); the path wire form is [`SubPath`].
//!
//! A decoded payload holds no `Unknown` enum value, unknown node kind or unknown requirement:
//! [`crate::bundle::decode`] replaces each node that has one by its fallback, or else uses the
//! value's documented default, and lists what it replaced in its report. The `Unknown` variants
//! exist so a later minor version's values parse; encoding one writes `unknown`.

mod path;
mod table;
mod text;

pub use path::{Anchor, AnchorKind, FillRule, SubPath};
pub use table::{CellBorders, CellFormat, HeightRule, LiftedTable, Table, TableCell, TableRow};

pub use text::{
    Caps, CharAttrs, CharStyle, Direction, FirstBaseline, Frame, Insets, Kerning, Leading, ParaAttrs, ParaStyle, Paragraph, Position, Run, Story,
    TabAlign, TabStop, Tag, Text, TextAlign, VerticalAlign,
};

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};

use kurbo::{Affine, Point, Rect, Size};
use serde::de::MapAccess;
use serde::{Deserialize, Deserializer, Serialize};

use crate::wire::{Tagged, is_default, is_false, is_one, is_zero, one, opt_point, point, rest, skip, tagged};

macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub u32);

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

id_type!(
    /// A node's id, unique within one payload. It means nothing outside the payload.
    NodeId
);
id_type!(
    /// An asset's id: its key in [`Payload::assets`] and the name of its bundle entry.
    AssetId
);
id_type!(
    /// An index into [`Payload::swatches`].
    SwatchId
);
id_type!(
    /// An index into [`Payload::fonts`].
    FontId
);
id_type!(
    /// An index into [`Payload::profiles`].
    ProfileId
);
id_type!(
    /// An index into [`Payload::stories`].
    StoryId
);
id_type!(
    /// An index into [`Payload::char_styles`].
    CharStyleId
);
id_type!(
    /// An index into [`Payload::para_styles`].
    ParaStyleId
);
id_type!(
    /// An index into a table's [`Table::formats`].
    CellFormatId
);

/// A format version. The major version names the format (it is in the MIME type); a minor version
/// only adds to the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Version {
    /// Changes when a reader of the previous version could not read the format.
    pub major: u32,
    /// Changes when the format gains fields, kinds or enum values that older readers skip.
    pub minor: u32,
}

/// The version this crate writes.
pub const VERSION: Version = Version { major: 1, minor: 0 };

/// The requirement names this crate understands, in [`Payload::requires`] and [`Node::requires`].
/// Version 1.0 defines none: every 1.0 feature is understood without being listed.
pub const KNOWN_REQUIREMENTS: &[&str] = &[];

/// The app that wrote a payload.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Generator {
    /// The app's name, such as `VectorCraft`.
    pub app: String,
    /// The app's version.
    pub version: String,
}

/// Where a payload was copied from. A paste back into the same document reuses its resources.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// The source document's unique id.
    pub document_uid: String,
    /// The page or artboard the objects were on.
    pub page_id: String,
}

/// A colour profile that colours refer to. sRGB and Display P3 are built into every reader; any
/// other profile carries its bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// The profile's description, such as `Coated FOGRA39`.
    pub name: String,
    /// The profile's ID as 32 lowercase hex digits: the ICC header's profile ID, or, when the
    /// header leaves it zero, the MD5 the ICC specification defines for it (over the whole profile
    /// with the header's flags, rendering intent and profile ID fields set to zero). Readers find
    /// the built-in profiles by it.
    pub icc_hash: String,
    /// The asset holding the ICC bytes; `None` only for sRGB and Display P3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<AssetId>,
}

/// One embedded file, stored byte for byte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    /// The file's MIME type, such as `image/png`.
    pub mime: String,
    /// The file's bytes.
    pub bytes: Vec<u8>,
}

/// The embedded files of a payload, keyed by id. [`Assets::add`] stores each distinct file once.
#[derive(Clone, Debug, Default)]
pub struct Assets {
    entries: BTreeMap<AssetId, Asset>,
    by_hash: HashMap<u64, Vec<AssetId>>,
}

impl PartialEq for Assets {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

fn content_hash(mime: &str, bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    mime.hash(&mut hasher);
    bytes.hash(&mut hasher);
    hasher.finish()
}

impl Assets {
    /// Store a file and return its id. A file with the same MIME type and bytes as one already
    /// stored returns that one's id.
    pub fn add(&mut self, mime: impl Into<String>, bytes: Vec<u8>) -> AssetId {
        let mime = mime.into();
        let hash = content_hash(&mime, &bytes);
        let same = |id: &&AssetId| self.entries.get(*id).is_some_and(|a| a.mime == mime && a.bytes == bytes);
        if let Some(id) = self.by_hash.get(&hash).and_then(|ids| ids.iter().find(same)) {
            return *id;
        }
        let id = self.free_id();
        self.insert_hashed(id, hash, Asset { mime, bytes });
        id
    }

    fn free_id(&self) -> AssetId {
        let next = self.entries.last_key_value().map_or(Some(0), |(id, _)| id.0.checked_add(1));
        // The ids are dense in practice; a gap is only needed after a decoded id of u32::MAX.
        AssetId(next.unwrap_or_else(|| (0..u32::MAX).find(|n| !self.entries.contains_key(&AssetId(*n))).unwrap_or(u32::MAX)))
    }

    pub(crate) fn insert(&mut self, id: AssetId, asset: Asset) {
        let hash = content_hash(&asset.mime, &asset.bytes);
        self.insert_hashed(id, hash, asset);
    }

    fn insert_hashed(&mut self, id: AssetId, hash: u64, asset: Asset) {
        self.entries.insert(id, asset);
        self.by_hash.entry(hash).or_default().push(id);
    }

    /// The file with this id.
    pub fn get(&self, id: AssetId) -> Option<&Asset> {
        self.entries.get(&id)
    }

    /// Every file, in id order.
    pub fn iter(&self) -> impl Iterator<Item = (AssetId, &Asset)> {
        self.entries.iter().map(|(id, asset)| (*id, asset))
    }

    /// How many files there are.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no files.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// A copied selection: its header, resource tables, nodes and embedded files.
#[derive(Clone, Debug, PartialEq)]
pub struct Payload {
    /// The version the payload was read as. [`crate::bundle::encode`] always writes [`VERSION`].
    pub version: Version,
    /// Features a reader must understand to draw the payload correctly, for rules outside nodes
    /// (the resource lists, profiles, stories). A reader that does not know a name refuses the payload, so the
    /// paste falls through to the next clipboard flavour. Names are snake_case.
    pub requires: Vec<String>,
    /// The app that wrote the payload.
    pub generator: Generator,
    /// The document the objects came from.
    pub source: Option<Source>,
    /// The source page's size in points, for Paste in Place.
    pub page: Option<Size>,
    /// The geometric bounds of the copied objects in source page points, without strokes or
    /// effects, for Paste in Place.
    pub bounds: Option<Rect>,
    /// Colour profiles, referred to by [`ProfileId`].
    pub profiles: Vec<Profile>,
    /// Swatches, referred to by [`SwatchId`].
    pub swatches: Vec<Swatch>,
    /// Fonts, referred to by [`FontId`].
    pub fonts: Vec<Font>,
    /// Character styles, referred to by [`CharStyleId`].
    pub char_styles: Vec<CharStyle>,
    /// Paragraph styles, referred to by [`ParaStyleId`].
    pub para_styles: Vec<ParaStyle>,
    /// The stories that text nodes show and table cells hold, referred to by [`StoryId`].
    pub stories: Vec<Story>,
    /// The top-level nodes, bottom first.
    pub nodes: Vec<Node>,
    /// The tables that stories hold in their text flow, each named by one paragraph's
    /// [`Paragraph::table`] and placed by the story's layout. Each is a table node with no
    /// transform, outside [`Payload::nodes`] and every group and fallback, and its cells' stories hold
    /// no inline tables of their own. [`Payload::lift_inline_tables`] takes them out of their
    /// stories for an app that keeps tables only as objects.
    pub inline_tables: Vec<Node>,
    /// The embedded files.
    pub assets: Assets,
}

impl Payload {
    /// An empty payload written by `generator`, at [`VERSION`].
    pub fn new(generator: Generator) -> Self {
        Self {
            version: VERSION,
            requires: Vec::new(),
            generator,
            source: None,
            page: None,
            bounds: None,
            profiles: Vec::new(),
            swatches: Vec::new(),
            fonts: Vec::new(),
            char_styles: Vec::new(),
            para_styles: Vec::new(),
            stories: Vec::new(),
            nodes: Vec::new(),
            inline_tables: Vec::new(),
            assets: Assets::default(),
        }
    }

    /// Store a file in [`Payload::assets`] and return its id; see [`Assets::add`].
    pub fn add_asset(&mut self, mime: impl Into<String>, bytes: Vec<u8>) -> AssetId {
        self.assets.add(mime, bytes)
    }
}

/// One object: the fields every kind shares, and its kind.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// The node's id within the payload.
    pub id: NodeId,
    /// The name the user gave the object; empty when it has none.
    pub name: String,
    /// Whether the object is shown.
    pub visible: bool,
    /// Whether the object is locked against editing.
    pub locked: bool,
    /// The object's opacity, 0 to 1. It applies to the node's rendered result as one layer (as SVG
    /// `opacity` does) and multiplies with paint and stop opacity.
    pub opacity: f64,
    /// How the object composites onto what is below it. A group's blend applies to its composite.
    pub blend: BlendMode,
    /// Maps the node's space into its parent's; `None` is the identity. Lengths in the node scale
    /// with it.
    pub transform: Option<Affine>,
    /// Features a reader must understand to draw this node and its subtree correctly. A reader
    /// that does not know a name draws the node's fallback, so a node with requirements must have
    /// one. Names are snake_case.
    pub requires: Vec<String>,
    /// What a reader uses when it cannot show the node as written.
    pub fallback: Option<Fallback>,
    /// The kind of object and its own fields.
    pub kind: NodeKind,
}

impl Node {
    /// A visible, unlocked, opaque, unnamed node with no transform, requirements or fallback.
    pub fn new(id: NodeId, kind: NodeKind) -> Self {
        Self {
            id,
            name: String::new(),
            visible: true,
            locked: false,
            opacity: 1.0,
            blend: BlendMode::Normal,
            transform: None,
            requires: Vec::new(),
            fallback: None,
            kind,
        }
    }
}

/// The kinds of node.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum NodeKind {
    /// Nodes drawn together.
    Group(Group),
    /// A vector path with fills and strokes.
    Path(Path),
    /// An embedded raster image.
    Image(Image),
    /// A frame of a story.
    Text(Text),
    /// A table of cells holding text.
    Table(Table),
    /// A kind a later minor version added. Decoding replaces the node by its fallback, or else
    /// leaves it out (of its parent and of any story's frames). Encoding writes it with the type
    /// `unknown` and its name in `kind`.
    Unknown {
        /// The kind's name as the payload gave it.
        kind: String,
    },
}

/// Nodes drawn together, bottom first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    /// The members, bottom first.
    pub children: Vec<Node>,
    /// How the first child clips the rest.
    pub clip: ClipMode,
    /// The group composites as one layer before blending with what is below it: its children do
    /// not see the backdrop.
    pub isolate: bool,
    /// The members knock out each other instead of compositing onto each other.
    pub knockout: bool,
}

/// How a group's first child clips the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ClipMode {
    /// No clipping: every child is drawn.
    #[default]
    None,
    /// The first child is not drawn; the rest are drawn only inside its region. The region is the
    /// union of the filled areas of the first child (paths by their fill rule, images by their
    /// rectangle and own clip, text by its glyph outlines, tables by their rectangle, groups by
    /// their members), ignoring paint, strokes and opacity.
    Outline,
    /// A mode a later minor version added. Decoding replaces the group by its fallback, or else
    /// reads it as [`ClipMode::None`].
    #[serde(other)]
    Unknown,
}

/// A vector path: one or more subpaths, painted by fills and then strokes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Path {
    /// The subpaths.
    pub subpaths: Vec<SubPath>,
    /// How overlapping subpaths fill.
    #[serde(default, skip_serializing_if = "is_default")]
    pub fill_rule: FillRule,
    /// Fills, bottom first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fills: Vec<Paint>,
    /// Strokes, bottom first, drawn over the fills.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<Stroke>,
}

/// An embedded raster image. The node's space has one unit per pixel, with the origin at the
/// image's top-left corner; the node's transform places the image.
///
/// The asset is a PNG or JPEG file, its pixels as stored: a writer bakes EXIF orientation in. An
/// embedded ICC profile applies, and an untagged image is sRGB. An asset of any other format is an
/// implicit requirement: decoding replaces the node by its fallback, or else leaves it out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Image {
    /// The encoded image file.
    pub asset: AssetId,
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// A clipping path in the image's pixel space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<ClipPath>,
    /// Where the image was linked from in the source document. The bytes are always embedded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<ImageLink>,
}

impl Image {
    /// The image file `asset`, `width` by `height` pixels, without a clipping path or link.
    pub fn new(asset: AssetId, width: u32, height: u32) -> Self {
        Self { asset, width, height, clip: None, link: None }
    }
}

/// A clipping path.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClipPath {
    /// The subpaths.
    pub subpaths: Vec<SubPath>,
    /// How overlapping subpaths fill.
    #[serde(default, skip_serializing_if = "is_default")]
    pub fill_rule: FillRule,
}

/// The file an image was linked from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageLink {
    /// The link's location as a URI, such as `file:///Users/me/photo.jpg`.
    pub uri: String,
}

/// What a reader uses in place of a node it cannot show as written.
///
/// A fallback sits in the node's own space and replaces the node's kind only: the node's transform,
/// opacity, blend, visibility and name apply to it as to a group. A writer adds one wherever it
/// knows the core loses something. A fallback of a form a reader does not know counts as none.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Fallback {
    /// Nodes of the version 1.0 kinds and fields that draw the same result: no text nodes, no
    /// tables, no requirements and no fallback of their own. Decoding draws them as a group.
    Nodes(Vec<Node>),
    /// A rendered PNG. `transform` maps its pixel space (one unit per pixel, origin at the top-left)
    /// into the node's space. Decoding draws it as an image node whose transform is the node's
    /// transform times this one.
    Image {
        /// The PNG asset.
        asset: AssetId,
        /// Maps the PNG's pixel space into the node's space.
        transform: Affine,
    },
}

/// The 16 PDF blend modes. `blend` always holds the nearest of them; an exact mode from a later
/// version goes in a field added beside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BlendMode {
    /// The source covers the backdrop.
    #[default]
    Normal,
    /// PDF Multiply.
    Multiply,
    /// PDF Screen.
    Screen,
    /// PDF Overlay.
    Overlay,
    /// PDF Darken.
    Darken,
    /// PDF Lighten.
    Lighten,
    /// PDF ColorDodge.
    ColorDodge,
    /// PDF ColorBurn.
    ColorBurn,
    /// PDF HardLight.
    HardLight,
    /// PDF SoftLight.
    SoftLight,
    /// PDF Difference.
    Difference,
    /// PDF Exclusion.
    Exclusion,
    /// PDF Hue.
    Hue,
    /// PDF Saturation.
    Saturation,
    /// PDF Color.
    Color,
    /// PDF Luminosity.
    Luminosity,
    /// A mode a later minor version added. Decoding replaces the node by its fallback, or else reads
    /// it as [`BlendMode::Normal`].
    #[serde(other)]
    Unknown,
}

/// A colour space. A colour's space is always one of the version 1.0 spaces; an exact colour in a
/// space a later version adds goes in a field added beside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ColourSpace {
    /// Red, green, blue, each 0 to 1. Without a profile it is sRGB.
    #[default]
    Rgb,
    /// Cyan, magenta, yellow, black, each 0 to 1. Without a profile it is the reader's working CMYK.
    Cmyk,
    /// Gray, 0 (black) to 1 (white). Without a profile it has sRGB's tone curve.
    Gray,
    /// CIE L*a*b* (D50): L 0 to 100, a and b about -128 to 127.
    Lab,
    /// A space no 1.x writer writes. Its components are not checked, and decoding replaces the node
    /// by its fallback, or else reads the colour as sRGB black.
    #[serde(other)]
    Unknown,
}

impl ColourSpace {
    /// How many components a colour in this space has; `None` for [`ColourSpace::Unknown`].
    pub fn components(self) -> Option<usize> {
        match self {
            Self::Rgb | Self::Lab => Some(3),
            Self::Cmyk => Some(4),
            Self::Gray => Some(1),
            Self::Unknown => None,
        }
    }
}

/// A colour, given in full. Alpha belongs to the paint that uses it. The default is sRGB black.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Colour {
    /// The colour space.
    pub space: ColourSpace,
    /// The components, as many as the space has.
    pub components: Vec<f64>,
    /// The profile the components are in. RGB without one is sRGB; Display P3 is RGB with the
    /// Display P3 profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileId>,
    /// The spot ink's name when the colour is a spot colour; the space and components then give
    /// the ink's alternate colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spot: Option<String>,
}

impl Default for Colour {
    fn default() -> Self {
        Self { space: ColourSpace::Rgb, components: vec![0.0; 3], profile: None, spot: None }
    }
}

/// How a fill or stroke is painted.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Paint {
    /// Nothing is painted.
    #[default]
    None,
    /// One colour.
    Solid(Solid),
    /// A linear or radial gradient.
    Gradient(Gradient),
    /// A paint a later minor version added. Decoding replaces the node by its fallback, or else reads
    /// it as [`Paint::None`].
    Unknown,
}

impl Tagged for Paint {
    const EXPECTING: &'static str = "a paint object";

    fn read<'de, A: MapAccess<'de>>(name: &str, fields: A) -> Result<Self, A::Error> {
        Ok(match name {
            "solid" => Self::Solid(rest(fields)?),
            "gradient" => Self::Gradient(rest(fields)?),
            "none" => {
                skip(fields)?;
                Self::None
            }
            _ => {
                skip(fields)?;
                Self::Unknown
            }
        })
    }
}

impl<'de> Deserialize<'de> for Paint {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        tagged(d)
    }
}

/// A solid colour paint. The default is opaque sRGB black.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Solid {
    /// The colour, with any tint already applied.
    pub colour: Colour,
    /// The paint's opacity, 0 to 1. It multiplies with the node's opacity.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f64,
    /// The swatch the colour came from, a hint for linking it on paste.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swatch: Option<SwatchId>,
    /// The tint of the swatch, 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<f64>,
}

/// The shape of a gradient.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GradientShape {
    /// Colour changes along the line from `start` to `end`.
    #[default]
    Linear,
    /// Colour changes from the centre `start` out to the circle through `end`.
    Radial,
    /// A shape a later minor version added. Decoding replaces the node by its fallback, or else reads
    /// it as [`GradientShape::Linear`].
    #[serde(other)]
    Unknown,
}

/// A gradient paint. Its coordinates are in the gradient's own space, which [`Gradient::transform`]
/// maps into the node's space (for a text run's fill, the text node's space). Every stop uses the
/// same colour space and profile, and colours interpolate in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Gradient {
    /// Linear or radial. Default: linear.
    #[serde(default, skip_serializing_if = "is_default")]
    pub shape: GradientShape,
    /// The colour stops, in offset order, all in one colour space with one profile.
    pub stops: Vec<Stop>,
    /// A linear gradient's start, or a radial gradient's centre.
    #[serde(with = "point")]
    pub start: Point,
    /// A linear gradient's end, or a point on a radial gradient's outer circle.
    #[serde(with = "point")]
    pub end: Point,
    /// A radial gradient's focal point, when it is not the centre.
    #[serde(default, with = "opt_point", skip_serializing_if = "Option::is_none")]
    pub focal: Option<Point>,
    /// The swatch the gradient came from, a hint for linking it on paste.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swatch: Option<SwatchId>,
    /// Maps the gradient's own space into the node's; `None` is the identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<Affine>,
}

impl Default for Solid {
    fn default() -> Self {
        Self { colour: Colour::default(), opacity: 1.0, swatch: None, tint: None }
    }
}

/// One colour stop of a gradient. The default is an opaque sRGB black stop at offset 0 with its
/// midpoint halfway.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    /// Where the stop is along the gradient, 0 to 1.
    pub offset: f64,
    /// The stop's colour.
    pub colour: Colour,
    /// The stop's opacity, 0 to 1. It multiplies with the node's opacity.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f64,
    /// Where between this stop and the next the colours mix half and half, 0 to 1.
    #[serde(default = "half", skip_serializing_if = "is_half")]
    pub midpoint: f64,
}

impl Default for Stop {
    fn default() -> Self {
        Self { offset: 0.0, colour: Colour::default(), opacity: 1.0, midpoint: half() }
    }
}

fn half() -> f64 {
    0.5
}

fn is_half(v: &f64) -> bool {
    *v == 0.5
}

fn four() -> f64 {
    4.0
}

fn is_four(v: &f64) -> bool {
    *v == 4.0
}

/// The shape at the open ends of a stroke.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Cap {
    /// Ends at the end point.
    #[default]
    Butt,
    /// A half circle past the end point.
    Round,
    /// A half square past the end point.
    Square,
    /// A cap a later minor version added. Decoding replaces the node by its fallback, or else reads
    /// it as [`Cap::Butt`].
    #[serde(other)]
    Unknown,
}

/// The shape at the corners of a stroke.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Join {
    /// A sharp corner, cut off past the miter limit.
    #[default]
    Miter,
    /// A rounded corner.
    Round,
    /// A cut-off corner.
    Bevel,
    /// A join a later minor version added. Decoding replaces the node by its fallback, or else reads
    /// it as [`Join::Miter`].
    #[serde(other)]
    Unknown,
}

/// Where a stroke lies relative to its path. Inside and outside apply to closed subpaths; on an
/// open subpath they draw as centre.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Align {
    /// Centred on the path.
    #[default]
    Centre,
    /// Inside a closed path.
    Inside,
    /// Outside a closed path.
    Outside,
    /// An alignment a later minor version added. Decoding replaces the node by its fallback, or else
    /// reads it as [`Align::Centre`].
    #[serde(other)]
    Unknown,
}

/// The shared list of arrowhead shapes. A shape enters it when two apps draw it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ArrowheadShape {
    /// Two lines meeting at the tip, not filled.
    #[default]
    OpenArrow,
    /// A filled triangle.
    Triangle,
    /// A filled arrowhead with barbs swept back.
    Barbed,
    /// A filled circle.
    Circle,
    /// An outlined circle.
    CircleOpen,
    /// A filled square.
    Square,
    /// An outlined square.
    SquareOpen,
    /// A line across the end.
    Bar,
    /// A shape a later minor version added. Decoding replaces the node by its fallback, or else
    /// removes the arrowhead.
    #[serde(other)]
    Unknown,
}

/// An arrowhead at one end of a stroke. The default is the default shape at scale 1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Arrowhead {
    /// The shape.
    pub shape: ArrowheadShape,
    /// The size as a multiple of the stroke width: the shape at scale 1 is as wide as the stroke.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub scale: f64,
}

impl Default for Arrowhead {
    fn default() -> Self {
        Self::new(ArrowheadShape::default())
    }
}

impl Arrowhead {
    /// `shape` at scale 1.
    pub fn new(shape: ArrowheadShape) -> Self {
        Self { shape, scale: 1.0 }
    }
}

/// The arrowheads at the two ends of an open path's stroke.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Arrowheads {
    /// At the first anchor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Arrowhead>,
    /// At the last anchor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Arrowhead>,
}

/// One stroke of a path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    /// How the stroke is painted.
    pub paint: Paint,
    /// The width in points, in the node's space.
    pub width: f64,
    /// The shape at open ends.
    #[serde(default, skip_serializing_if = "is_default")]
    pub cap: Cap,
    /// The shape at corners.
    #[serde(default, skip_serializing_if = "is_default")]
    pub join: Join,
    /// The miter limit, as a multiple of the width. Default: 4.
    #[serde(default = "four", skip_serializing_if = "is_four")]
    pub miter: f64,
    /// Where the stroke lies relative to the path.
    #[serde(default, skip_serializing_if = "is_default")]
    pub align: Align,
    /// Dash and gap lengths in points, in the node's space, alternating; empty for a solid stroke.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dash: Vec<f64>,
    /// How far into the dash pattern the stroke starts, in points.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dash_offset: f64,
    /// The arrowheads at the ends of an open path.
    #[serde(default, skip_serializing_if = "is_default")]
    pub arrowheads: Arrowheads,
}

impl Stroke {
    /// A solid, centred stroke with butt caps, miter joins and a miter limit of 4.
    pub fn new(paint: Paint, width: f64) -> Self {
        Self {
            paint,
            width,
            cap: Cap::Butt,
            join: Join::Miter,
            miter: 4.0,
            align: Align::Centre,
            dash: Vec::new(),
            dash_offset: 0.0,
            arrowheads: Arrowheads::default(),
        }
    }
}

/// A named colour or gradient of the source document, with its paint resolved.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Swatch {
    /// The swatch's name.
    pub name: String,
    /// The paint the swatch stands for.
    pub paint: Paint,
    /// Editing the swatch changes every object that uses it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub global: bool,
    /// The swatch is a spot ink. Its paint's colour names the ink in [`Colour::spot`] and gives the
    /// ink's alternate colour in its space and components.
    #[serde(default, skip_serializing_if = "is_false")]
    pub spot: bool,
}

/// Whether a face is upright or slanted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Slope {
    /// Upright.
    #[default]
    Upright,
    /// A designed italic.
    Italic,
    /// A slanted upright.
    Oblique,
    /// A slope a later minor version added. Decoding reads it as [`Slope::Upright`].
    #[serde(other)]
    Unknown,
}

/// A font face, named without its bytes. Readers look it up by PostScript name, then by family
/// and style, and report it missing when neither finds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Font {
    /// The face's PostScript name, when the writer resolved the face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub postscript_name: Option<String>,
    /// The family name, such as `Source Serif`.
    pub family: String,
    /// The style name, such as `Bold Italic`.
    pub style: String,
    /// The weight, 1 to 1000 (400 regular, 700 bold). Default: 400.
    #[serde(default = "regular_weight", skip_serializing_if = "is_regular_weight")]
    pub weight: f64,
    /// The width as a percentage of normal (75 condensed, 125 expanded). Default: 100.
    #[serde(default = "normal_width", skip_serializing_if = "is_normal_width")]
    pub width: f64,
    /// Upright or slanted.
    #[serde(default, skip_serializing_if = "is_default")]
    pub slope: Slope,
}

impl Font {
    /// A face of `family` and `style` without a PostScript name, at regular weight and normal width,
    /// upright.
    pub fn new(family: impl Into<String>, style: impl Into<String>) -> Self {
        Self {
            postscript_name: None,
            family: family.into(),
            style: style.into(),
            weight: regular_weight(),
            width: normal_width(),
            slope: Slope::Upright,
        }
    }
}

fn regular_weight() -> f64 {
    400.0
}

fn normal_width() -> f64 {
    100.0
}

fn is_regular_weight(v: &f64) -> bool {
    *v == regular_weight()
}

fn is_normal_width(v: &f64) -> bool {
    *v == normal_width()
}

/// Something a reader could not keep when it pasted a payload.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Feature {
    /// A blend mode other than normal.
    BlendMode,
    /// Opacity below 1.
    Opacity,
    /// An isolated group.
    Isolate,
    /// A knockout group.
    Knockout,
    /// A clip group.
    ClipGroup,
    /// More than one fill on a path.
    MultipleFills,
    /// More than one stroke on a path.
    MultipleStrokes,
    /// A gradient.
    Gradient,
    /// A radial gradient.
    RadialGradient,
    /// A gradient stop's midpoint.
    GradientMidpoint,
    /// A CMYK colour.
    CmykColour,
    /// A Lab colour.
    LabColour,
    /// A spot colour.
    SpotColour,
    /// A colour profile.
    Profile,
    /// A stroke inside or outside its path.
    StrokeAlign,
    /// A dashed stroke.
    Dash,
    /// An arrowhead.
    Arrowheads,
    /// An image.
    Image,
    /// An image's clipping path.
    ImageClip,
    /// An image's link.
    ImageLink,
    /// A swatch link.
    Swatch,
    /// A font.
    Font,
    /// Editable text, kept as its fallback or not at all.
    Text,
    /// Text along a path.
    TextOnPath,
    /// A story that flows through more than one frame.
    ThreadedText,
    /// An area frame with more than one column.
    TextColumns,
    /// An area frame's insets.
    TextInsets,
    /// An area frame's vertical alignment.
    VerticalAlign,
    /// An area frame's first baseline rule.
    FirstBaseline,
    /// Tracking.
    Tracking,
    /// Kerning other than the font's pairs.
    Kerning,
    /// Baseline shift.
    BaselineShift,
    /// Horizontal or vertical scaling of characters.
    CharScale,
    /// A stroke on characters.
    TextStroke,
    /// Underline or strikethrough.
    TextDecoration,
    /// Small or all capitals.
    Caps,
    /// Superscript or subscript.
    CharPosition,
    /// OpenType features.
    OpenTypeFeatures,
    /// Font variation axes.
    VariationAxes,
    /// A paragraph's alignment.
    TextAlign,
    /// Paragraph indents or space before and after.
    ParagraphSpacing,
    /// Tab stops.
    TabStops,
    /// A tab stop's leader.
    TabLeaders,
    /// Right-to-left text.
    RightToLeft,
    /// Hyphenation.
    Hyphenation,
    /// A character style link.
    CharStyle,
    /// A paragraph style link.
    ParaStyle,
    /// A table, kept as separate objects, as its fallback or not at all.
    Table,
    /// A table in a story's text flow, lifted out of it or left out.
    InlineTable,
    /// Cells merged across rows or columns.
    MergedCells,
    /// A row height rule the reader does not know.
    RowHeightRule,
    /// A node of a kind the reader does not know, with no fallback it could use.
    UnknownNodeKind,
    /// A paint the reader does not know.
    UnknownPaint,
    /// A text frame the reader does not know, with no fallback it could use.
    UnknownTextFrame,
    /// A gradient shape the reader does not know.
    GradientShape,
    /// A colour space the reader does not know.
    ColourSpace,
    /// A fill rule the reader does not know.
    FillRule,
    /// A stroke cap the reader does not know.
    StrokeCap,
    /// A stroke join the reader does not know.
    StrokeJoin,
    /// Leading the reader does not know.
    Leading,
    /// A writing direction the reader does not know.
    TextDirection,
    /// An image format other than PNG and JPEG.
    ImageFormat,
    /// Anything else, named by the reader, or a feature a later version added.
    Other(String),
}

const FEATURE_NAMES: [(Feature, &str); 62] = [
    (Feature::BlendMode, "blend_mode"),
    (Feature::Opacity, "opacity"),
    (Feature::Isolate, "isolate"),
    (Feature::Knockout, "knockout"),
    (Feature::ClipGroup, "clip_group"),
    (Feature::MultipleFills, "multiple_fills"),
    (Feature::MultipleStrokes, "multiple_strokes"),
    (Feature::Gradient, "gradient"),
    (Feature::RadialGradient, "radial_gradient"),
    (Feature::GradientMidpoint, "gradient_midpoint"),
    (Feature::CmykColour, "cmyk_colour"),
    (Feature::LabColour, "lab_colour"),
    (Feature::SpotColour, "spot_colour"),
    (Feature::Profile, "profile"),
    (Feature::StrokeAlign, "stroke_align"),
    (Feature::Dash, "dash"),
    (Feature::Arrowheads, "arrowheads"),
    (Feature::Image, "image"),
    (Feature::ImageClip, "image_clip"),
    (Feature::ImageLink, "image_link"),
    (Feature::Swatch, "swatch"),
    (Feature::Font, "font"),
    (Feature::Text, "text"),
    (Feature::TextOnPath, "text_on_path"),
    (Feature::ThreadedText, "threaded_text"),
    (Feature::TextColumns, "text_columns"),
    (Feature::TextInsets, "text_insets"),
    (Feature::VerticalAlign, "vertical_align"),
    (Feature::FirstBaseline, "first_baseline"),
    (Feature::Tracking, "tracking"),
    (Feature::Kerning, "kerning"),
    (Feature::BaselineShift, "baseline_shift"),
    (Feature::CharScale, "char_scale"),
    (Feature::TextStroke, "text_stroke"),
    (Feature::TextDecoration, "text_decoration"),
    (Feature::Caps, "caps"),
    (Feature::CharPosition, "char_position"),
    (Feature::OpenTypeFeatures, "opentype_features"),
    (Feature::VariationAxes, "variation_axes"),
    (Feature::TextAlign, "text_align"),
    (Feature::ParagraphSpacing, "paragraph_spacing"),
    (Feature::TabStops, "tab_stops"),
    (Feature::TabLeaders, "tab_leaders"),
    (Feature::RightToLeft, "right_to_left"),
    (Feature::Hyphenation, "hyphenation"),
    (Feature::CharStyle, "char_style"),
    (Feature::ParaStyle, "para_style"),
    (Feature::Table, "table"),
    (Feature::InlineTable, "inline_table"),
    (Feature::MergedCells, "merged_cells"),
    (Feature::RowHeightRule, "row_height_rule"),
    (Feature::UnknownNodeKind, "unknown_node_kind"),
    (Feature::UnknownPaint, "unknown_paint"),
    (Feature::UnknownTextFrame, "unknown_text_frame"),
    (Feature::GradientShape, "gradient_shape"),
    (Feature::ColourSpace, "colour_space"),
    (Feature::FillRule, "fill_rule"),
    (Feature::StrokeCap, "stroke_cap"),
    (Feature::StrokeJoin, "stroke_join"),
    (Feature::Leading, "leading"),
    (Feature::TextDirection, "text_direction"),
    (Feature::ImageFormat, "image_format"),
];

impl Feature {
    /// Longest name, in bytes, that decoding keeps for a requirement or node kind this crate does
    /// not know: a longer one is cut there, at a character boundary, as it is read. Such names
    /// only go in the report, so the cut bounds the work a payload's names cost while each still
    /// shows which feature was dropped.
    pub const MAX_NAME_LEN: usize = 256;

    /// The feature's name in snake case, as it is serialized.
    pub fn name(&self) -> &str {
        match self {
            Self::Other(name) => name,
            known => FEATURE_NAMES.iter().find(|(f, _)| f == known).map_or("", |(_, name)| *name),
        }
    }

    /// The feature with this name; a name not in the list becomes [`Feature::Other`].
    pub fn from_name(name: &str) -> Self {
        FEATURE_NAMES.iter().find(|(_, n)| *n == name).map_or_else(|| Self::Other(name.to_owned()), |(f, _)| f.clone())
    }
}

impl Serialize for Feature {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Feature {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self::from_name(&String::deserialize(d)?))
    }
}

/// What a paste could not keep. [`crate::bundle::decode`] starts it with the nodes it replaced by
/// their fallbacks and the values it read as their defaults; apps add to it while they convert the
/// payload, and show it as a short notice.
///
/// A report keeps at most [`Report::MAX_OTHER`] [`Feature::Other`] names, the first met, so a
/// payload that names millions of unknown features makes a short report.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    dropped: Vec<Feature>,
    #[serde(skip)]
    noted: HashSet<Feature>,
    #[serde(skip)]
    others: usize,
}

impl<'de> Deserialize<'de> for Report {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            dropped: Vec<Feature>,
        }
        let mut report = Report::default();
        for feature in Wire::deserialize(d)?.dropped {
            report.drop_feature(feature);
        }
        Ok(report)
    }
}

impl Report {
    /// Most [`Feature::Other`] names a report keeps.
    pub const MAX_OTHER: usize = 64;

    /// The features dropped, each once, in the order first met.
    pub fn dropped(&self) -> &[Feature] {
        &self.dropped
    }

    /// Note that `feature` was dropped; a feature already noted is not added again, nor a
    /// [`Feature::Other`] past [`Report::MAX_OTHER`].
    pub fn drop_feature(&mut self, feature: Feature) {
        let other = matches!(feature, Feature::Other(_));
        if (other && self.others >= Self::MAX_OTHER) || self.noted.contains(&feature) {
            return;
        }
        self.others += usize::from(other);
        self.noted.insert(feature.clone());
        self.dropped.push(feature);
    }

    /// Note every feature of `other`, as [`Report::drop_feature`] does.
    pub fn merge(&mut self, other: &Report) {
        for feature in &other.dropped {
            self.drop_feature(feature.clone());
        }
    }

    /// Whether nothing was dropped.
    pub fn is_empty(&self) -> bool {
        self.dropped.is_empty()
    }
}
