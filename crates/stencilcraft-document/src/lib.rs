//! StencilCraft document model and domain validation.
//!
//! A document holds an artboard in millimetres, kerf settings and layers of shapes.
//! Every read path returns `Result` with a calm, printable error: a malformed file
//! must never crash (`AGENTS.md` › "Never crash"), because it is untrusted input.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod canvas;
pub mod geom;
pub mod metadata;

use crate::geom::{GeomError, bounds_of_shape, check_finite_mm};
pub use canvas::{Grid, Group, GroupChild, Guide, GuideAxis, Metadata, Orientation, Page, PagePreset, PageSetup, SnapSettings};
/// The line style types of [`ShapeProduction`], shared with the stroke editor in `craft-draw`.
pub use craft_draw::stroke::{LineCap, LineJoin, StrokeAlign};
use kurbo::BezPath;
use serde::{Deserialize, Serialize};

pub mod production;
pub use metadata::{LibraryIndex, LibraryTrashEntry, MAX_RECENT_FILES, RecentFiles};
pub use production::{
    CombineOp, DitherMethod, FillGradient, FillPattern, GroupKind, MAX_PATTERN_DATA, Operation, OperationKind, OperationSettings, PATTERN_TILE_MM,
    Process, RasterMode, RasterSettings, SendAssign, ShapeProduction, SourceGroup, Strategy, SweepSettings, Tab,
};

/// Native format identity and supported version, defined by the shared wire-format crate.
pub use craft_stencilcraft_format::{
    FORMAT_NAME, FORMAT_VERSION, IMAGE_MEMBER_SINCE, LINE_STYLE_SINCE, NEWEST_FORMAT_VERSION, STRATEGY_SINCE, TURNED_IMAGE_SINCE,
};

#[derive(Debug, thiserror::Error)]
pub enum DocError {
    #[error("{path}: {source}")]
    Io { path: String, source: std::io::Error },

    #[error("{path}: not a stencilcraft file")]
    NotAStencilcraftFile { path: String },

    #[error("{path}: format version {found}, this build reads versions {FORMAT_VERSION} to {expected}")]
    FormatVersion { path: String, found: u64, expected: u64 },

    #[error("{path}: {source}")]
    Parse { path: String, source: serde_json::Error },

    #[error("{path}: {message}")]
    Structure { path: String, message: String },

    #[error("document: {0}")]
    Model(String),

    #[error(transparent)]
    Geom(#[from] GeomError),
}

/// Kerf settings held in the document; applying them is `stencilcraft-kerf`'s job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KerfSettings {
    /// Nominal kerf (material removed by the tool), in millimetres. Compensation
    /// offsets contours by `width_mm / 2`.
    pub width_mm: f64,
    /// Whether exports should carry compensated contours already.
    pub apply_to_exports: bool,
}

impl Default for KerfSettings {
    fn default() -> Self {
        Self { width_mm: 0.0, apply_to_exports: false }
    }
}

/// The cutting sheet: artboard size in millimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Board {
    pub width_mm: f64,
    pub height_mm: f64,
}

impl Default for Board {
    fn default() -> Self {
        // A default sheet for vinyl work: 100 × 150 mm.
        Self { width_mm: 100.0, height_mm: 150.0 }
    }
}

/// One geometry layer of the document: a named container of shapes (GEO-05).
/// Production lives in `Document::operations`; a layer only groups geometry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub name: String,
    pub visible: bool,
    /// A locked layer's shapes cannot be selected or edited.
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    /// Member shape ids, in intra-layer order (D-20). Geometry lives once in
    /// `Document::shapes`; a shape may be a member of many layers (D-02).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<u64>,
}

impl Layer {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), visible: true, locked: false, members: Vec::new() }
    }

    /// Whether newly created shapes may land here: not locked (D-18).
    pub fn takes_new_shapes(&self) -> bool {
        !self.locked
    }
}

/// A path. kurbo's `BezPath` serialises with the workspace's `serde` feature on —
/// no wrapper needed. Operation membership lives on the document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    pub id: u64,
    pub path: BezPath,
    /// Hidden shapes are not drawn, selected or exported.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    /// Locked shapes cannot be selected or edited until unlocked.
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    /// Live text: the parameters `path` was laid out from, so the text stays editable
    /// (`text.edit` lays it out again). Absent for plain paths and in older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Box<TextSpec>>,
    /// Production metadata (colours, attach, contours, combine sources).
    #[serde(default, skip_serializing_if = "ShapeProduction::is_default")]
    pub production: ShapeProduction,
}

/// Score and emboss tool tip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tip {
    #[default]
    Fine,
    Wide,
}

pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

/// A live text object's parameters. The shape's `path` always holds the laid-out outlines,
/// so readers that ignore `text` (older builds, every export) still cut the right thing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextSpec {
    pub text: String,
    pub font: FontSpec,
    /// Em size in points (1 pt = 25.4/72 mm).
    pub size: f64,
    /// Anchor in mm: the first line's baseline at the alignment point.
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub alignment: TextAlign,
    /// Space added between letters, in percent of the em (0 = the font's own spacing).
    #[serde(default)]
    pub letter_spacing: f64,
    /// Distance between lines in percent of the normal line distance (100 = normal).
    #[serde(default = "hundred")]
    pub line_spacing: f64,
    /// Pair kerning from the font's tables.
    #[serde(default = "yes")]
    pub kerning: bool,
    /// Top-to-bottom columns instead of left-to-right lines.
    #[serde(default, skip_serializing_if = "is_false")]
    pub vertical: bool,
    /// Merge overlapping letter outlines into one cut path (script fonts).
    #[serde(default, skip_serializing_if = "is_false")]
    pub weld: bool,
    #[serde(default, skip_serializing_if = "TextFlow::is_straight")]
    pub flow: TextFlow,
    /// Per-letter nudges, by character index into `text` (newlines count).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub letters: Vec<LetterOffset>,
    /// Affine `[a, b, c, d, e, f]` applied after layout: the moves, turns and scales made to
    /// the shape since its text was laid out.
    #[serde(default = "identity", skip_serializing_if = "is_identity")]
    pub transform: [f64; 6],
    /// Area text: lines wrap at this width in millimetres (Silhouette Studio's wrap bar).
    /// `None` is point text, which breaks only at newlines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap_width_mm: Option<f64>,
    /// An underline under every line, part of the cut outline.
    #[serde(default, skip_serializing_if = "is_false")]
    pub underline: bool,
}

/// A font by family and style, optionally from a font file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FontSpec {
    pub family: String,
    #[serde(default = "regular")]
    pub style: String,
    /// The font file the family came from, loaded again when the text is laid out again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextAlign {
    #[default]
    Left,
    #[serde(alias = "center", alias = "centre")]
    Centre,
    Right,
    /// Every line but the last is stretched to the widest line.
    Justify,
}

/// How the text runs: straight lines, one line bent round a circle, or one line along a path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TextFlow {
    #[default]
    Straight,
    /// One line bent into an arc of this diameter in mm: positive arches up, negative dips.
    Curve { diameter_mm: f64 },
    /// One line along `path` (mm). `start` is where the anchor sits, as a fraction of the
    /// path's length; `offset_mm` lifts the letters off the path; `flip` runs the text the
    /// other way round, on the other side. `shape` names the shape the path was copied from.
    OnPath {
        #[serde(default)]
        path: BezPath,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shape: Option<u64>,
        #[serde(default)]
        start: f64,
        #[serde(default)]
        offset_mm: f64,
        #[serde(default)]
        flip: bool,
    },
}

impl TextFlow {
    pub fn is_straight(&self) -> bool {
        matches!(self, TextFlow::Straight)
    }
}

/// A nudge to one letter: moved by `dx_mm`, `dy_mm` and turned `rotate_deg` about its origin.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct LetterOffset {
    pub index: usize,
    #[serde(default)]
    pub dx_mm: f64,
    #[serde(default)]
    pub dy_mm: f64,
    #[serde(default)]
    pub rotate_deg: f64,
}

fn hundred() -> f64 {
    100.0
}

fn yes() -> bool {
    true
}

fn regular() -> String {
    "Regular".to_string()
}

/// The identity affine in `TextSpec::transform` form.
pub const IDENTITY_TRANSFORM: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn identity() -> [f64; 6] {
    IDENTITY_TRANSFORM
}

fn is_identity(xf: &[f64; 6]) -> bool {
    *xf == IDENTITY_TRANSFORM
}

impl Shape {
    pub fn bounds(&self) -> Option<kurbo::Rect> {
        bounds_of_shape(&self.path)
    }
}

/// Most placed raster images one document may hold.
pub const MAX_IMAGES: usize = 256;
/// Most base64 PNG bytes one placed image may carry (about 96 MiB of PNG).
pub const MAX_IMAGE_DATA: usize = 128 * 1024 * 1024;

/// `rotation_deg` omitted from JSON when it is zero, so upright documents read as before.
fn rotation_is_zero(deg: &f64) -> bool {
    *deg == 0.0
}

/// A placed raster image (a trace source, never cut). Pixels are PNG, base64-encoded so
/// the document stays JSON; `Arc` keeps undo snapshots from copying the bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RasterImage {
    /// Shares the shape id counter, so an id names one object in the document.
    pub id: u64,
    pub name: String,
    pub x_mm: f64,
    pub y_mm: f64,
    pub width_mm: f64,
    pub height_mm: f64,
    /// Rotation about the image's centre, in degrees (0 upright). A positive angle turns the
    /// +x axis toward +y: clockwise where y grows downward, as the app draws it. Kept in
    /// (-180, 180] so a turned image stays stable across saves.
    #[serde(default, skip_serializing_if = "rotation_is_zero")]
    pub rotation_deg: f64,
    pub width_px: u32,
    pub height_px: u32,
    pub png_base64: std::sync::Arc<str>,
    /// The pixels as placed, before any erase or clean-up, so a restore brush can bring them
    /// back. Absent when the image was never edited (and in older files).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_png_base64: Option<std::sync::Arc<str>>,
}

impl RasterImage {
    /// The image's centre, the point it turns about.
    pub fn centre(&self) -> kurbo::Point {
        kurbo::Point::new(self.x_mm + self.width_mm / 2.0, self.y_mm + self.height_mm / 2.0)
    }

    /// The four corners in millimetres, in the order top left, top right, bottom right, bottom
    /// left before the turn, then turned by `rotation_deg`.
    pub fn corners(&self) -> [kurbo::Point; 4] {
        let turn = kurbo::Affine::rotate_about(self.rotation_deg.to_radians(), self.centre());
        [
            kurbo::Point::new(self.x_mm, self.y_mm),
            kurbo::Point::new(self.x_mm + self.width_mm, self.y_mm),
            kurbo::Point::new(self.x_mm + self.width_mm, self.y_mm + self.height_mm),
            kurbo::Point::new(self.x_mm, self.y_mm + self.height_mm),
        ]
        .map(|corner| turn * corner)
    }

    /// The axis-aligned bounds of the turned image.
    pub fn bounds(&self) -> kurbo::Rect {
        let corners = self.corners();
        let xs = corners.map(|p| p.x);
        let ys = corners.map(|p| p.y);
        let (x0, x1) = xs.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        let (y0, y1) = ys.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        kurbo::Rect::new(x0, y0, x1, y1)
    }

    /// A document point in the image's own millimetres (0..width, 0..height), undoing the turn.
    pub fn to_local(&self, point: kurbo::Point) -> kurbo::Point {
        let turn = kurbo::Affine::rotate_about(-self.rotation_deg.to_radians(), self.centre());
        let point = turn * point;
        kurbo::Point::new(point.x - self.x_mm, point.y - self.y_mm)
    }

    /// The document point of a point in the image's own millimetres, applying the turn.
    pub fn to_world(&self, local: kurbo::Point) -> kurbo::Point {
        let turn = kurbo::Affine::rotate_about(self.rotation_deg.to_radians(), self.centre());
        turn * kurbo::Point::new(self.x_mm + local.x, self.y_mm + local.y)
    }

    /// Whether a document point lies on the turned image.
    pub fn contains(&self, point: kurbo::Point) -> bool {
        let local = self.to_local(point);
        local.x >= 0.0 && local.y >= 0.0 && local.x <= self.width_mm && local.y <= self.height_mm
    }

    fn validate(&self) -> Result<(), DocError> {
        for (value, what) in [
            (self.x_mm, "image x"),
            (self.y_mm, "image y"),
            (self.width_mm, "image width"),
            (self.height_mm, "image height"),
            (self.rotation_deg, "image rotation"),
        ] {
            check_finite_mm(value, what)?;
        }
        if self.width_mm <= 0.0 || self.height_mm <= 0.0 || self.width_px == 0 || self.height_px == 0 {
            return Err(DocError::Model(format!("image {}: width and height must be positive", self.id)));
        }
        if self.png_base64.len() > MAX_IMAGE_DATA {
            return Err(DocError::Model(format!("image {}: pixel data exceeds the 128 MiB limit", self.id)));
        }
        if self.original_png_base64.as_ref().is_some_and(|o| o.len() > MAX_IMAGE_DATA) {
            return Err(DocError::Model(format!("image {}: original pixel data exceeds the 128 MiB limit", self.id)));
        }
        Ok(())
    }
}

/// A StencilCraft document: artboard, kerf configuration, geometry layers, production
/// operations, and the shape store. Geometry is stored once in `shapes`; layers and
/// operations reference shapes by id through `members` (D-02, GEO-05).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub board: Board,
    pub kerf: KerfSettings,
    /// Geometry-only layers (containers of shapes).
    pub layers: Vec<Layer>,
    /// Production operations, in pass order: the pass order is the operations order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub operations: Vec<Operation>,
    /// All shapes, stored once; layers and operations reference them by id.
    #[serde(default)]
    pub shapes: Vec<Shape>,
    /// Next free shape id; maintained by whoever mutates the document.
    #[serde(default)]
    pub next_shape_id: u64,
    /// Placed raster images, bottom first, drawn under the cut layers.
    #[serde(default)]
    pub images: Vec<RasterImage>,
    /// Mat, media, colour and name of the main board (page 0).
    #[serde(default)]
    pub board_setup: PageSetup,
    /// Extra pages beside the main board.
    #[serde(default)]
    pub pages: Vec<Page>,
    #[serde(default)]
    pub guides: Vec<Guide>,
    #[serde(default)]
    pub grid: Grid,
    #[serde(default)]
    pub snap: SnapSettings,
    /// Groups; members that no longer exist are ignored and dropped on save.
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub meta: Metadata,
}

/// Typed fields in the native v2 wire format. Field names and defaults are owned by
/// `craft-stencilcraft-format`; this alias supplies only StencilCraft's domain types.
type NativeFileFields = craft_stencilcraft_format::DocumentFields<
    Board,
    KerfSettings,
    Vec<Layer>,
    Vec<Operation>,
    RasterImage,
    PageSetup,
    Vec<Page>,
    Vec<Guide>,
    Grid,
    SnapSettings,
    Vec<Group>,
    Metadata,
    Vec<Shape>,
>;

impl Default for Document {
    fn default() -> Self {
        Self {
            board: Board::default(),
            kerf: KerfSettings::default(),
            // One base geometry layer: a workspace container that accepts new
            // shapes (D-18). Production starts empty in `operations`.
            layers: vec![Layer::new("base")],
            operations: Vec::new(),
            shapes: Vec::new(),
            next_shape_id: 1,
            images: Vec::new(),
            board_setup: PageSetup::default(),
            pages: Vec::new(),
            guides: Vec::new(),
            grid: Grid::default(),
            snap: SnapSettings::default(),
            groups: Vec::new(),
            meta: Metadata::default(),
        }
    }
}

impl Document {
    /// All shapes in document order.
    pub fn shapes(&self) -> impl Iterator<Item = &Shape> {
        self.shapes.iter()
    }

    pub fn shape_count(&self) -> usize {
        self.shapes.len()
    }

    pub fn get_shape(&self, id: u64) -> Option<&Shape> {
        self.shapes.iter().find(|s| s.id == id)
    }

    pub fn get_shape_mut(&mut self, id: u64) -> Option<&mut Shape> {
        self.shapes.iter_mut().find(|s| s.id == id)
    }

    /// Shapes that belong to no operation (D-04). A shape that is a member of any
    /// operation — a Guide operation included — counts as assigned; a shape in a
    /// geometry layer only is unassigned.
    pub fn unassigned_shapes(&self) -> impl Iterator<Item = &Shape> {
        let assigned: std::collections::BTreeSet<u64> = self.operations.iter().flat_map(|o| o.members.iter().copied()).collect();
        self.shapes.iter().filter(move |s| !assigned.contains(&s.id))
    }

    /// The production passes in document order (D-19): every visible, non-Guide
    /// operation, paired with its visible member shapes in membership order. Pass order is
    /// the `operations` order.
    pub fn production_sequence(&self) -> impl Iterator<Item = (&Operation, Vec<&Shape>)> {
        let shapes: std::collections::HashMap<_, _> = self.shapes.iter().map(|s| (s.id, s)).collect();
        self.operations.iter().filter(|o| o.is_output()).map(move |op| {
            let members = op.members.iter().filter_map(|id| shapes.get(id).copied()).filter(|shape| !shape.hidden).collect();
            (op, members)
        })
    }

    /// A free operation id.
    pub fn next_operation_id(&self) -> u64 {
        let max = self.operations.iter().map(|o| o.id).max().unwrap_or(0);
        if let Some(next) = max.checked_add(1) {
            return next;
        }
        // At the upper limit, reuse a free ID instead of returning a duplicate.
        // A Vec cannot contain all u64 IDs, so this search must find a gap.
        let ids: std::collections::BTreeSet<_> = self.operations.iter().map(|o| o.id).collect();
        let mut next = 1;
        for id in ids {
            if id > next {
                break;
            }
            if id == next {
                next += 1;
            }
        }
        next
    }

    /// The operation whose members contain shape `id`, first in pass order. Image ids are
    /// never shapes, so they have no operation here.
    pub fn operation_of_shape(&self, id: u64) -> Option<&Operation> {
        if self.images.iter().any(|image| image.id == id) {
            return None;
        }
        self.operations.iter().find(|o| o.members.contains(&id))
    }

    /// Union of the member shapes' bounds; `None` for an unknown or empty layer.
    pub fn layer_bounds(&self, layer_index: usize) -> Option<kurbo::Rect> {
        let layer = self.layers.get(layer_index)?;
        let mut bounds: Option<kurbo::Rect> = None;
        let shapes: std::collections::HashMap<_, _> = self.shapes.iter().map(|s| (s.id, s)).collect();
        for id in &layer.members {
            if let Some(b) = shapes.get(id).and_then(|shape| shape.bounds()) {
                bounds = Some(match bounds {
                    Some(acc) => acc.union(b),
                    None => b,
                });
            }
        }
        bounds
    }

    /// Removes a layer and its memberships, keeping every shape's geometry in `shapes`
    /// and leaving operation memberships intact (MODEL-07). Removing the last layer is
    /// allowed; the model has no minimum-layer invariant.
    pub fn remove_layer(&mut self, layer_index: usize) -> Result<Layer, DocError> {
        if layer_index >= self.layers.len() {
            return Err(DocError::Model(format!("layer {layer_index}: no such layer (document has {})", self.layers.len())));
        }
        Ok(self.layers.remove(layer_index))
    }

    /// Drops member ids that reference no shape (layers) or no shape or image (operations)
    /// and deduplicates repeats, keeping first-seen order within each layer and operation.
    pub fn prune_members(&mut self) {
        let shape_ids: std::collections::BTreeSet<u64> = self.shapes.iter().map(|s| s.id).collect();
        let live: std::collections::BTreeSet<u64> = shape_ids.iter().copied().chain(self.images.iter().map(|i| i.id)).collect();
        for layer in &mut self.layers {
            let mut seen = std::collections::BTreeSet::new();
            layer.members.retain(|id| shape_ids.contains(id) && seen.insert(*id));
        }
        for op in &mut self.operations {
            let mut seen = std::collections::BTreeSet::new();
            op.members.retain(|id| live.contains(id) && seen.insert(*id));
        }
    }

    /// Members that would fail validation if `op_id` had `settings`. Membership is
    /// geometry, not a strategy decision: a shape and an image both belong to any
    /// operation, and the strategy decides what it burns. Kept as an empty answer so the
    /// "switch and drop members" flows stay quiet.
    pub fn incompatible_members(&self, _op_id: u64, _settings: &OperationSettings) -> Vec<u64> {
        Vec::new()
    }

    /// Allocates the next shape id, stores the shape once in `self.shapes`, and records
    /// its membership in `layer_index`. Errors come out printable: messages name the
    /// layer and the fault.
    pub fn push_shape(&mut self, layer_index: usize, path: BezPath) -> Result<Shape, DocError> {
        if layer_index >= self.layers.len() {
            return Err(DocError::Model(format!("layer {layer_index}: no such layer (document has {})", self.layers.len())));
        }
        let Some(layer) = self.layers.get_mut(layer_index) else {
            return Err(DocError::Model(format!("layer {layer_index}: disappeared")));
        };
        let id = self.next_shape_id;
        self.next_shape_id = self.next_shape_id.checked_add(1).ok_or_else(|| DocError::Model("shape ids exhausted".to_string()))?;
        let shape = Shape { id, path, hidden: false, locked: false, text: None, production: ShapeProduction::default() };
        layer.members.push(id);
        self.shapes.push(shape.clone());
        Ok(shape)
    }

    /// Places a raster image with the next object id and returns that id.
    pub fn push_image(&mut self, mut image: RasterImage) -> Result<u64, DocError> {
        if self.images.len() >= MAX_IMAGES {
            return Err(DocError::Model(format!("a document holds at most {MAX_IMAGES} images")));
        }
        image.id = self.next_shape_id;
        image.validate()?;
        self.next_shape_id = self.next_shape_id.checked_add(1).ok_or_else(|| DocError::Model("shape ids exhausted".to_string()))?;
        let id = image.id;
        self.images.push(image);
        Ok(id)
    }

    pub fn get_image(&self, id: u64) -> Option<&RasterImage> {
        self.images.iter().find(|image| image.id == id)
    }

    /// Full validation: model invariants, then canvas fields.
    pub fn validate(&self) -> Result<(), DocError> {
        self.validate_model()?;
        self.validate_canvas()
    }

    /// Model-level invariants: a sane board and kerf, sane images, unique object ids with
    /// `next_shape_id` above them all, unique memberships referencing existing shapes, and valid
    /// operation settings on every operation.
    pub fn validate_model(&self) -> Result<(), DocError> {
        check_finite_mm(self.board.width_mm, "board width")?;
        check_finite_mm(self.board.height_mm, "board height")?;
        check_finite_mm(self.kerf.width_mm, "kerf width")?;
        if self.board.width_mm <= 0.0 || self.board.height_mm <= 0.0 {
            return Err(DocError::Model("board: width and height must be positive".to_string()));
        }
        if self.kerf.width_mm < 0.0 {
            return Err(DocError::Model("kerf: width cannot be negative".to_string()));
        }
        if self.images.len() > MAX_IMAGES {
            return Err(DocError::Model(format!("a document holds at most {MAX_IMAGES} images")));
        }
        self.images.iter().try_for_each(RasterImage::validate)?;
        let mut fills = self.shapes.iter().collect::<Vec<_>>();
        while let Some(shape) = fills.pop() {
            if let Some(pattern) = &shape.production.fill_pattern {
                pattern.validate()?;
            }
            if let Some(gradient) = &shape.production.fill_gradient {
                gradient.validate()?;
            }
            if let Some(group) = &shape.production.group {
                fills.extend(&group.members);
            }
        }
        let mut ids = std::collections::BTreeSet::new();
        for shape in &self.shapes {
            if !ids.insert(shape.id) {
                return Err(DocError::Model(format!("shape {}: duplicate id", shape.id)));
            }
        }
        let mut object_ids = ids.clone();
        for image in &self.images {
            if !object_ids.insert(image.id) {
                return Err(DocError::Model(format!("image {}: duplicate object id", image.id)));
            }
        }
        if let Some(max) = object_ids.last()
            && self.next_shape_id <= *max
        {
            return Err(DocError::Model(format!("next_shape_id {}: not above the highest object id {max}", self.next_shape_id)));
        }
        for (i, layer) in self.layers.iter().enumerate() {
            let mut seen = std::collections::BTreeSet::new();
            for id in &layer.members {
                if !ids.contains(id) {
                    return Err(DocError::Model(format!("layer {i} ({}): member {id} is not a shape", layer.name)));
                }
                if !seen.insert(*id) {
                    return Err(DocError::Model(format!("layer {i} ({}): duplicate member {id}", layer.name)));
                }
            }
        }
        let object_ids: std::collections::BTreeSet<u64> =
            self.shapes.iter().map(|shape| shape.id).chain(self.images.iter().map(|image| image.id)).collect();
        let mut op_ids = std::collections::BTreeSet::new();
        for (i, op) in self.operations.iter().enumerate() {
            if !op_ids.insert(op.id) {
                return Err(DocError::Model(format!("operation {}: duplicate id {}", i, op.id)));
            }
            let mut seen = std::collections::BTreeSet::new();
            for id in &op.members {
                if !object_ids.contains(id) {
                    return Err(DocError::Model(format!("operation {i} ({}): member {id} is not a shape or image", op.name)));
                }
                if !seen.insert(*id) {
                    return Err(DocError::Model(format!("operation {i} ({}): duplicate member {id}", op.name)));
                }
            }
            op.validate().map_err(|e| match e {
                DocError::Model(m) => DocError::Model(format!("operation {i} ({}): {m}", op.name)),
                other => other,
            })?;
        }
        Ok(())
    }

    /// The content of this document that a reader of the base version ([`FORMAT_VERSION`]) would
    /// lose, each as its name and the first version that holds it, from the rows of
    /// `FEATURES`. Empty when the document uses only what the base version has.
    pub fn newer_format_features(&self) -> Vec<(&'static str, u64)> {
        FEATURES.iter().filter(|(_, _, used)| used(self)).map(|(name, since, _)| (*name, *since)).collect()
    }

    /// The lowest format version that can hold this document without a reader of an older
    /// version losing part of it: [`FORMAT_VERSION`] unless [`Document::newer_format_features`]
    /// finds something, then the newest `since` among them. Such a reader refuses the newer file
    /// by its version instead of ignoring what it does not understand.
    pub fn required_format_version(&self) -> u64 {
        self.newer_format_features().into_iter().map(|(_, since)| since).max().unwrap_or(FORMAT_VERSION)
    }

    /// Serialises with the format header. The header wraps the document so a reader
    /// knows what it is before reading the rest. Canvas fields are written only when
    /// set, so a plain document saves exactly as it did before they existed, and the
    /// header names the lowest version that holds the document
    /// ([`Document::required_format_version`]).
    pub fn save_json(&self) -> Result<String, DocError> {
        self.save_json_with(None)
    }

    /// Like [`Document::save_json`], under the format version `version`, from [`FORMAT_VERSION`]
    /// to [`NEWEST_FORMAT_VERSION`]. A version below what the document needs is refused, naming
    /// the content that needs more: nothing is dropped to fit, because the newer content has no
    /// form in the older version. A version above what it needs is written as asked.
    pub fn save_json_at(&self, version: u64) -> Result<String, DocError> {
        self.save_json_with(Some(version))
    }

    fn save_json_with(&self, at: Option<u64>) -> Result<String, DocError> {
        // Stale members are repaired, not rejected: validate and serialise a pruned
        // clone so `save_json` can stay `&self`.
        let mut clean = self.clone();
        clean.prune_members();
        clean.validate()?;
        let needed = clean.required_format_version();
        let version = at.unwrap_or(needed);
        if !(FORMAT_VERSION..=NEWEST_FORMAT_VERSION).contains(&version) {
            return Err(DocError::FormatVersion { path: "output".to_string(), found: version, expected: NEWEST_FORMAT_VERSION });
        }
        if version < needed {
            let names: Vec<&str> = clean.newer_format_features().into_iter().filter(|(_, since)| *since > version).map(|(name, _)| name).collect();
            return Err(DocError::Model(format!("format version {version} cannot hold {}; it needs version {needed}", names.join(", "))));
        }
        let groups = clean.pruned_groups();
        let fields = NativeFileFields {
            board: clean.board,
            kerf: clean.kerf,
            layers: clean.layers,
            operations: clean.operations,
            shapes: clean.shapes,
            next_shape_id: clean.next_shape_id,
            images: clean.images,
            board_setup: clean.board_setup,
            pages: clean.pages,
            guides: clean.guides,
            grid: clean.grid,
            snap: clean.snap,
            groups,
            meta: clean.meta,
        };
        craft_stencilcraft_format::File::<NativeFileFields>::new(fields)
            .to_json_pretty_at(version)
            .map_err(|e| DocError::Structure { path: "output".to_string(), message: e.to_string() })
    }

    /// Parses a document from JSON with calm, positioned error messages.
    pub fn load_json(json: &str) -> Result<Document, DocError> {
        load_json_named(json, "input")
    }
}

/// Whether a document uses a feature of a format version newer than the base one.
type Detector = fn(&Document) -> bool;

/// The features of the newer format versions: a name for messages, the first version that holds
/// the feature, and whether a document uses it. A document needs the newest `since` among the
/// rows it uses ([`Document::required_format_version`]).
///
/// To add a feature: add its row, with a `*_SINCE` constant in `craft-stencilcraft-format`. A
/// field added to `Document`, `Operation`, `OperationSettings`, `RasterImage` or
/// `ShapeProduction` without a row does not compile: the detectors below take those structs apart field by field, with no `..`,
/// so the field has to be placed as base content or as a row. A forgotten field would otherwise
/// be written under the base version, and a build that reads only that version would ignore it
/// and save the shorter document over the user's file.
const FEATURES: &[(&str, u64, Detector)] = &[
    ("a turned image", TURNED_IMAGE_SINCE, |doc| objects(doc).1.iter().any(image_is_turned)),
    ("a strategy override or Fill or Raster settings", STRATEGY_SINCE, |doc| objects(doc).0.iter().any(operation_has_strategy)),
    ("an image held by an operation", IMAGE_MEMBER_SINCE, |doc| {
        let (operations, images) = objects(doc);
        let image_ids: std::collections::BTreeSet<u64> = images.iter().map(|image| image.id).collect();
        operations.iter().any(|op| op.members.iter().any(|id| image_ids.contains(id)))
    }),
    ("a line style", LINE_STYLE_SINCE, |doc| doc.shapes.iter().any(has_line_style)),
];

/// The operations and images of a document, taking `Document` apart with no `..`.
fn objects(doc: &Document) -> (&[Operation], &[RasterImage]) {
    let Document {
        board: _,
        kerf: _,
        layers: _,
        operations,
        shapes: _,
        next_shape_id: _,
        images,
        board_setup: _,
        pages: _,
        guides: _,
        grid: _,
        snap: _,
        groups: _,
        meta: _,
    } = doc;
    (operations, images)
}

fn image_is_turned(image: &RasterImage) -> bool {
    let RasterImage {
        id: _,
        name: _,
        x_mm: _,
        y_mm: _,
        width_mm: _,
        height_mm: _,
        rotation_deg,
        width_px: _,
        height_px: _,
        png_base64: _,
        original_png_base64: _,
    } = image;
    *rotation_deg != 0.0
}

fn operation_has_strategy(op: &Operation) -> bool {
    let Operation { id: _, name: _, kind: _, settings, color: _, visible: _, locked: _, members: _, icon: _ } = op;
    let OperationSettings {
        power: _,
        speed_mm_per_min: _,
        passes: _,
        focus_mm: _,
        kerf_mm: _,
        tabs: _,
        tip: _,
        deboss: _,
        punch_diameter_mm: _,
        strategy,
        fill,
        raster,
    } = settings;
    strategy.is_some() || fill.is_some() || raster.is_some()
}

/// Whether the shape, or a shape a Combine or Flatten keeps inside it, has a line style other
/// than the default.
fn has_line_style(shape: &Shape) -> bool {
    let ShapeProduction {
        line_color: _,
        fill_color: _,
        material: _,
        attach: _,
        mat: _,
        send: _,
        hidden_contours: _,
        group,
        stroke_width_mm: _,
        line_join,
        line_cap,
        line_position,
        line_dash_mm,
        fill_pattern: _,
        fill_gradient: _,
    } = &shape.production;
    *line_join != LineJoin::default()
        || *line_cap != LineCap::default()
        || *line_position != StrokeAlign::default()
        || !line_dash_mm.is_empty()
        || group.as_ref().is_some_and(|group| group.members.iter().any(has_line_style))
}

fn format_err(path: &str, e: craft_stencilcraft_format::Error) -> DocError {
    match e {
        craft_stencilcraft_format::Error::Json(source) => DocError::Parse { path: path.to_string(), source },
        craft_stencilcraft_format::Error::NotStencilCraft => DocError::NotAStencilcraftFile { path: path.to_string() },
        craft_stencilcraft_format::Error::Version { found, supported } => {
            DocError::FormatVersion { path: path.to_string(), found, expected: supported }
        }
        craft_stencilcraft_format::Error::Document { source } => structure_err(path, &source),
        _ => DocError::NotAStencilcraftFile { path: path.to_string() },
    }
}

fn load_json_named(json: &str, path: &str) -> Result<Document, DocError> {
    let fields = craft_stencilcraft_format::File::<NativeFileFields>::read_typed(json).map_err(|e| format_err(path, e))?.document;
    let mut doc = Document {
        board: fields.board,
        kerf: fields.kerf,
        layers: fields.layers,
        operations: fields.operations,
        shapes: fields.shapes,
        next_shape_id: fields.next_shape_id,
        images: fields.images,
        board_setup: fields.board_setup,
        pages: fields.pages,
        guides: fields.guides,
        grid: fields.grid,
        snap: fields.snap,
        groups: fields.groups,
        meta: fields.meta,
    };
    // Dangling and duplicate memberships are pruned, never fatal, before validation.
    doc.prune_members();
    doc.validate()?;
    doc.groups = doc.pruned_groups();
    Ok(doc)
}

fn structure_err(path: &str, e: &serde_json::Error) -> DocError {
    DocError::Structure { path: path.to_string(), message: e.to_string() }
}

/// File helpers: errors keep the path so the message names the file.
///
/// The document is saved once its file is in place. When only the folder could not be flushed, the log says that the
/// save may not survive a power loss.
pub fn save_to(doc: &Document, path: &str) -> Result<(), DocError> {
    let json = doc.save_json()?;
    write_file(&craft_atomic::RealFs, std::path::Path::new(path), json.as_bytes()).map_err(|source| DocError::Io { path: path.to_string(), source })
}

/// Replaces `path` atomically. A file that is in place counts as written; a folder that could not be flushed is logged.
pub(crate) fn write_file(fs: &dyn craft_atomic::AtomicFs, path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    match craft_atomic::atomic_write_custom(fs, craft_atomic::RenameRetry::platform(), path, bytes) {
        Err(e) if craft_atomic::written_but_not_flushed(&e) => {
            log::warn!("{e}");
            Ok(())
        }
        written => written,
    }
}

pub fn load_from(path: &str) -> Result<Document, DocError> {
    let json = std::fs::read_to_string(path).map_err(|source| DocError::Io { path: path.to_string(), source })?;
    load_json_named(&json, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_atomic::{AtomicFs, NewFilePermissions, RealFs};
    use std::fs::{File, Permissions};
    use std::io;
    use std::path::Path;

    /// The real file system with every folder flush failing.
    struct NoDirSync;

    impl AtomicFs for NoDirSync {
        fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
            RealFs.create_new(path, permissions)
        }
        fn sync(&self, file: &File) -> io::Result<()> {
            RealFs.sync(file)
        }
        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            RealFs.rename(from, to)
        }
        fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
            RealFs.hard_link(from, to)
        }
        fn remove(&self, path: &Path) -> io::Result<()> {
            RealFs.remove(path)
        }
        fn sync_dir(&self, _: &Path) -> io::Result<()> {
            Err(io::Error::other("folder flush failed"))
        }
        fn set_permissions(&self, file: &File, perms: Permissions) -> io::Result<()> {
            RealFs.set_permissions(file, perms)
        }
        #[cfg(unix)]
        fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
            RealFs.set_group(file, gid)
        }
    }

    #[test]
    fn a_file_in_a_folder_that_cannot_be_flushed_is_written() {
        let path = std::env::temp_dir().join(format!("craft-stencilcraft-unflushed-{}.json", std::process::id()));
        write_file(&NoDirSync, &path, b"{}").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn pattern_fills_round_trip_and_bad_ones_are_refused() {
        let mut doc = Document::default();
        let mut square = BezPath::new();
        square.move_to((0.0, 0.0));
        square.line_to((10.0, 0.0));
        square.line_to((10.0, 10.0));
        square.close_path();
        let id = doc.push_shape(0, square).unwrap().id;
        let pattern = FillPattern { png_base64: "iVBORw0KGgo=".into(), tile_mm: 25.0, angle_deg: 15.0 };
        doc.get_shape_mut(id).unwrap().production.fill_pattern = Some(Box::new(pattern.clone()));
        let back = Document::load_json(&doc.save_json().unwrap()).unwrap();
        assert_eq!(back.get_shape(id).unwrap().production.fill_pattern.as_deref(), Some(&pattern));
        for bad in [
            FillPattern { tile_mm: f64::NAN, ..pattern.clone() },
            FillPattern { tile_mm: 0.0, ..pattern.clone() },
            FillPattern { angle_deg: f64::INFINITY, ..pattern.clone() },
            FillPattern { png_base64: "".into(), ..pattern.clone() },
        ] {
            doc.get_shape_mut(id).unwrap().production.fill_pattern = Some(Box::new(bad));
            assert!(doc.validate().is_err());
        }
        doc.get_shape_mut(id).unwrap().production.fill_pattern = None;
        let gradient = FillGradient { from: "#ff0000".into(), to: "#0000ff".into(), angle_deg: 90.0 };
        doc.get_shape_mut(id).unwrap().production.fill_gradient = Some(Box::new(gradient.clone()));
        let back = Document::load_json(&doc.save_json().unwrap()).unwrap();
        assert_eq!(back.get_shape(id).unwrap().production.fill_gradient.as_deref(), Some(&gradient));
        let mut nested = doc.clone();
        let mut member = nested.get_shape(id).unwrap().clone();
        member.production.fill_pattern = Some(Box::new(pattern.clone()));
        let path = member.path.clone();
        nested.get_shape_mut(id).unwrap().production.group =
            Some(Box::new(SourceGroup { kind: GroupKind::Combine(CombineOp::Unite), members: vec![member], path }));
        assert_eq!(Document::load_json(&nested.save_json().unwrap()).unwrap(), nested);
        for bad in [
            FillGradient { from: "red".into(), ..gradient.clone() },
            FillGradient { to: "#12345g".into(), ..gradient.clone() },
            FillGradient { angle_deg: f64::NAN, ..gradient.clone() },
        ] {
            doc.get_shape_mut(id).unwrap().production.fill_gradient = Some(Box::new(bad));
            assert!(doc.validate().is_err());
        }
    }
    use crate::geom::Point;

    fn rect_path(x: f64, y: f64, w: f64, h: f64) -> BezPath {
        let mut p = BezPath::new();
        p.move_to(Point::new(x, y));
        p.line_to(Point::new(x + w, y));
        p.line_to(Point::new(x + w, y + h));
        p.line_to(Point::new(x, y + h));
        p.close_path();
        p
    }

    fn sample() -> Document {
        let mut doc = Document::default();
        doc.kerf.width_mm = 0.2;
        let op_id = doc.next_operation_id();
        doc.operations.push(Operation {
            id: op_id,
            name: "cut".to_string(),
            kind: OperationKind::Cut,
            settings: OperationSettings::default(),
            color: None,
            visible: true,
            locked: false,
            members: Vec::new(),
            icon: None,
        });
        doc.push_shape(0, rect_path(10.0, 20.0, 30.0, 40.0)).unwrap();
        doc.operations[0].members.push(1);
        doc
    }

    #[test]
    fn round_trip() {
        let doc = sample();
        let json = doc.save_json().unwrap();
        let back = Document::load_json(&json).unwrap();
        assert_eq!(doc, back);
    }

    #[test]
    fn flags_round_trip_and_default_off() {
        let mut doc = sample();
        let plain = doc.save_json().unwrap();
        assert!(!plain.contains("hidden") && !plain.contains("locked"));
        doc.shapes[0].hidden = true;
        doc.shapes[0].locked = true;
        let back = Document::load_json(&doc.save_json().unwrap()).unwrap();
        assert_eq!(doc, back);
    }

    #[test]
    fn text_round_trips_and_minimal_text_loads() {
        let mut doc = sample();
        let plain = doc.save_json().unwrap();
        assert!(!plain.contains("\"text\""));
        doc.shapes[0].text = Some(Box::new(TextSpec {
            text: "Hi".into(),
            font: FontSpec { family: "Sans".into(), style: "Bold".into(), file: None },
            size: 72.0,
            x: 1.0,
            y: 2.0,
            alignment: TextAlign::Centre,
            letter_spacing: -5.0,
            line_spacing: 120.0,
            kerning: false,
            vertical: false,
            weld: true,
            flow: TextFlow::Curve { diameter_mm: 50.0 },
            letters: vec![LetterOffset { index: 1, dx_mm: 1.0, ..LetterOffset::default() }],
            transform: IDENTITY_TRANSFORM,
            wrap_width_mm: Some(80.0),
            underline: true,
        }));
        let back = Document::load_json(&doc.save_json().unwrap()).unwrap();
        assert_eq!(doc, back);
        // A minimal hand-written text object fills in the defaults.
        let mut value: serde_json::Value = serde_json::from_str(&plain).unwrap();
        value["shapes"][0]["text"] = serde_json::json!({"text": "A", "font": {"family": "X"}, "size": 12, "x": 0, "y": 0});
        let spec = Document::load_json(&serde_json::to_string(&value).unwrap()).unwrap().shapes[0].text.clone().unwrap();
        assert_eq!(spec.line_spacing, 100.0);
        assert!(spec.kerning && spec.flow.is_straight());
        assert_eq!(spec.font.style, "Regular");
    }

    #[test]
    fn header_written() {
        let json = sample().save_json().unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let h = &v["stencilcraft"];
        assert_eq!(h["name"].as_str(), Some(FORMAT_NAME));
        assert_eq!(h["version"].as_u64(), Some(FORMAT_VERSION));
    }

    #[test]
    fn junk_is_an_error_not_a_crash() {
        assert!(Document::load_json("not json at all").is_err());
        assert!(matches!(Document::load_json("{}"), Err(DocError::NotAStencilcraftFile { .. })));
    }

    #[test]
    fn future_version_is_rejected_calmly() {
        let json = r#"{"stencilcraft": {"name": "stencilcraft", "version": 99}}"#;
        assert!(matches!(Document::load_json(json), Err(DocError::FormatVersion { found: 99, expected: NEWEST_FORMAT_VERSION, .. })));
    }

    #[test]
    fn missing_field_has_structure_error() {
        let json = r#"{"stencilcraft": {"name": "stencilcraft", "version": 2},
            "board": {"width_mm": 1, "height_mm": 1}}"#;
        assert!(matches!(
            Document::load_json(json),
            Err(DocError::Structure { ref message, .. }) if message.contains("kerf")
        ));
    }

    #[test]
    fn parity_fields_round_trip_stay_out_of_plain_files_and_are_checked() {
        let mut doc = sample();
        let plain = doc.save_json().unwrap();
        for key in [
            "stroke_width_mm",
            "line_join",
            "line_cap",
            "line_position",
            "line_dash_mm",
            "isometric",
            "wrap_width_mm",
            "underline",
            "original_png_base64",
        ] {
            assert!(!plain.contains(key), "a plain document saves as before: {key}");
        }
        doc.shapes[0].production.stroke_width_mm = Some(0.5);
        doc.shapes[0].production.line_join = LineJoin::Round;
        doc.shapes[0].production.line_cap = LineCap::Square;
        doc.shapes[0].production.line_position = StrokeAlign::Outside;
        doc.shapes[0].production.line_dash_mm = vec![2.0, 1.0];
        doc.grid.isometric = true;
        doc.push_image(RasterImage {
            id: 0,
            name: "photo".to_string(),
            x_mm: 0.0,
            y_mm: 0.0,
            width_mm: 10.0,
            height_mm: 5.0,
            rotation_deg: 0.0,
            width_px: 2,
            height_px: 1,
            png_base64: "AAAA".into(),
            original_png_base64: Some("BBBB".into()),
        })
        .unwrap();
        let back = Document::load_json(&doc.save_json().unwrap()).unwrap();
        assert_eq!(back, doc);
        // Out-of-range values are refused, not saved.
        let mut bad = doc.clone();
        bad.shapes[0].production.stroke_width_mm = Some(f64::NAN);
        assert!(bad.validate().is_err());
        bad.shapes[0].production.stroke_width_mm = Some(-1.0);
        assert!(bad.validate().is_err());
        for dashes in [vec![-1.0, 2.0], vec![f64::NAN], vec![0.0, 0.0]] {
            let mut bad = doc.clone();
            bad.shapes[0].production.line_dash_mm = dashes;
            assert!(bad.validate().is_err());
        }
        let mut shortest = doc.clone();
        shortest.shapes[0].production.line_dash_mm = vec![f64::from(0.001_f32), f64::from(0.009_f32)];
        assert!(shortest.validate().is_ok(), "the smallest total the stroke editor accepts");
        // A bad width inside a Combine's kept members is caught too.
        let mut nested = doc.clone();
        let mut member = nested.shapes[0].clone();
        member.production.stroke_width_mm = Some(-1.0);
        nested.shapes[0].production.group =
            Some(Box::new(SourceGroup { kind: GroupKind::Combine(CombineOp::Unite), members: vec![member], path: nested.shapes[0].path.clone() }));
        assert!(nested.validate().is_err());
    }

    #[test]
    fn images_round_trip_and_share_the_id_counter() {
        let mut doc = canvas_sample();
        let id = doc
            .push_image(RasterImage {
                id: 0,
                name: "photo".to_string(),
                x_mm: 0.0,
                y_mm: 0.0,
                width_mm: 10.0,
                height_mm: 5.0,
                rotation_deg: 0.0,
                width_px: 2,
                height_px: 1,
                png_base64: "AAAA".into(),
                original_png_base64: None,
            })
            .unwrap();
        assert_eq!(id, 3);
        let back = Document::load_json(&doc.save_json().unwrap()).unwrap();
        assert_eq!(back, doc);
        let mut bad = doc.clone();
        bad.images[0].width_mm = -1.0;
        assert!(bad.validate().is_err());
        let mut duplicate = doc.clone();
        duplicate.images[0].id = duplicate.shapes[0].id;
        assert!(duplicate.validate().is_err(), "shape and image IDs share a namespace");
        let mut duplicate = doc.clone();
        duplicate.images.push(duplicate.images[0].clone());
        assert!(duplicate.validate().is_err(), "image IDs are unique");
        let mut stale = doc.clone();
        stale.next_shape_id = id;
        assert!(stale.validate().is_err(), "next ID must exceed image IDs too");
        let mut member = doc.clone();
        member.layers[0].members.push(id);
        assert!(member.validate_model().is_err(), "an image cannot satisfy a shape membership");
        member.prune_members();
        assert!(member.validate_model().is_ok(), "pruning leaves a layer a model check accepts");
        assert!(!member.layers[0].members.contains(&id), "a layer keeps shapes only");
    }

    #[test]
    fn push_shape_assigns_ids_and_records_membership() {
        let mut doc = Document::default();
        // The base geometry layer accepts new shapes (D-18).
        assert!(doc.layers[0].takes_new_shapes());
        let s = doc.push_shape(0, rect_path(0.0, 0.0, 5.0, 5.0)).unwrap();
        assert_eq!(s.id, 1);
        let s2 = doc.push_shape(0, rect_path(5.0, 5.0, 5.0, 5.0)).unwrap();
        assert_eq!(s2.id, 2);
        assert_eq!(doc.layers[0].members, vec![1, 2]);
        assert_eq!(doc.shape_count(), 2);
        assert!(matches!(doc.push_shape(9, rect_path(0.0, 0.0, 1.0, 1.0)), Err(DocError::Model(_))));
        // One shape id can be a member of more than one layer and of many
        // operations (N:M); geometry is stored once.
        doc.layers.push(Layer::new("second"));
        doc.layers[1].members.push(1);
        doc.operations.push(Operation {
            id: doc.next_operation_id(),
            name: "score".to_string(),
            kind: OperationKind::Score,
            settings: OperationSettings::default(),
            color: None,
            visible: true,
            locked: false,
            members: vec![1],
            icon: None,
        });
        let back = Document::load_json(&doc.save_json().unwrap()).unwrap();
        assert_eq!(back.layers[1].members, vec![1]);
        assert_eq!(back.operations.len(), 1);
        assert_eq!(back.operations[0].members, vec![1]);
        assert_eq!(back.shapes.len(), 2);
    }

    #[test]
    fn operations_round_trip_with_multi_pass_order_and_n_m_membership() {
        let mut doc = sample();
        doc.push_shape(0, rect_path(0.0, 0.0, 5.0, 5.0)).unwrap();
        doc.operations.push(Operation {
            id: doc.next_operation_id(),
            name: "engrave".to_string(),
            kind: OperationKind::Engrave,
            settings: OperationSettings { power: 40.0, ..OperationSettings::default() },
            color: Some("#c02020".to_string()),
            visible: true,
            locked: false,
            members: vec![2, 1], // shape 1 is in both passes (N:M)
            icon: Some("pen".to_string()),
        });
        doc.operations.push(Operation {
            id: doc.next_operation_id(),
            name: "guide".to_string(),
            kind: OperationKind::Guide,
            settings: OperationSettings::default(),
            color: None,
            visible: true,
            locked: true,
            members: vec![2],
            icon: None,
        });
        let json = doc.save_json().unwrap();
        let back = Document::load_json(&json).unwrap();
        assert_eq!(doc, back);
        // Pass order is the operations order; Guide is not an output pass.
        let passes: Vec<&str> = back.production_sequence().map(|(op, _)| op.kind_name()).collect();
        assert_eq!(passes, vec!["cut", "engrave"]);
        // Geometry is unchanged and stored once.
        assert_eq!(back.shapes.len(), 2);
        assert!(back.unassigned_shapes().next().is_none());
    }

    fn canvas_sample() -> Document {
        let mut doc = sample();
        doc.push_shape(0, rect_path(50.0, 50.0, 5.0, 5.0)).unwrap();
        doc.operations[0].members.push(2);
        doc.board_setup.mat = Some("12x12".to_string());
        doc.pages.push(Page {
            x_mm: 120.0,
            y_mm: 0.0,
            width_mm: 210.0,
            height_mm: 297.0,
            setup: PageSetup { name: "A4".to_string(), color: Some("#ffeedd".to_string()), ..PageSetup::default() },
        });
        doc.guides.push(Guide { axis: GuideAxis::Vertical, position_mm: 12.5, locked: true });
        doc.grid.spacing_mm = 5.0;
        doc.grid.subdivisions = 4;
        doc.snap.grid = true;
        doc.operations[0].color = Some("#112233".to_string());
        doc.layers.push(Layer { locked: true, ..Layer::new("guide") });
        doc.operations.push(Operation {
            id: doc.next_operation_id(),
            name: "guide".to_string(),
            kind: OperationKind::Guide,
            settings: OperationSettings::default(),
            color: None,
            visible: true,
            locked: true,
            members: vec![1],
            icon: None,
        });
        doc.groups = vec![
            Group { id: 1, name: "inner".to_string(), children: vec![GroupChild::Shape(1)] },
            Group { id: 2, name: String::new(), children: vec![GroupChild::Group(1), GroupChild::Shape(2)] },
        ];
        doc.meta.title = "Card".to_string();
        doc.meta.notes = "for mum".to_string();
        doc.meta.thumbnail_svg = Some(doc.render_thumbnail(4096));
        doc
    }

    #[test]
    fn canvas_fields_round_trip() {
        let doc = canvas_sample();
        let back = Document::load_json(&doc.save_json().unwrap()).unwrap();
        assert_eq!(doc, back);
        assert_eq!(back.group_chain(GroupChild::Shape(1)), vec![2, 1]);
        assert_eq!(back.group_shapes(2), vec![1, 2]);
    }

    #[test]
    fn plain_documents_save_without_canvas_keys() {
        let json = sample().save_json().unwrap();
        for key in ["pages", "guides", "grid", "snap", "groups", "meta", "board-setup", "template"] {
            assert!(!json.contains(key), "{key} written for a plain document");
        }
    }

    #[test]
    fn obsolete_version_is_rejected_calmly() {
        let json = r#"{"stencilcraft":{"name":"stencilcraft","version":1}}"#;
        assert!(matches!(Document::load_json(json), Err(DocError::FormatVersion { found: 1, expected: NEWEST_FORMAT_VERSION, .. })));
    }

    #[test]
    fn dangling_group_members_are_pruned_not_fatal() {
        let mut doc = canvas_sample();
        doc.shapes.retain(|s| s.id != 1);
        // Group 1 loses its only member and disappears; group 2 keeps shape 2.
        let back = Document::load_json(&doc.save_json().unwrap()).unwrap();
        assert_eq!(back.groups.len(), 1);
        assert_eq!(back.groups[0].children, vec![GroupChild::Shape(2)]);
    }

    #[test]
    fn bad_canvas_data_is_rejected_calmly() {
        type DocumentMutation = Box<dyn Fn(&mut Document)>;
        let cases: Vec<DocumentMutation> = vec![
            Box::new(|d| d.groups[0].children.push(GroupChild::Group(2))),
            Box::new(|d| d.groups[1].children.push(GroupChild::Shape(1))),
            Box::new(|d| d.groups[0].id = 2),
            Box::new(|d| d.pages[0].width_mm = f64::NAN),
            Box::new(|d| d.guides[0].position_mm = f64::INFINITY),
            Box::new(|d| d.grid.subdivisions = 0),
            Box::new(|d| d.operations[0].color = Some("red".to_string())),
            Box::new(|d| d.operations[0].icon = Some("x".repeat(canvas::MAX_NAME_BYTES + 1))),
            Box::new(|d| d.meta.notes = "x".repeat(canvas::MAX_NOTES_BYTES + 1)),
            Box::new(|d| d.snap.tolerance_mm = f64::NAN),
        ];
        for (i, corrupt) in cases.iter().enumerate() {
            let mut doc = canvas_sample();
            corrupt(&mut doc);
            assert!(doc.validate().is_err(), "case {i} validated");
            assert!(doc.save_json().is_err(), "case {i} saved");
        }
        // The same faults in a file are load errors.
        let json = canvas_sample().save_json().unwrap().replace("#112233", "#zz");
        assert!(Document::load_json(&json).is_err());
    }

    #[test]
    fn page_document_takes_the_shapes_on_that_page() {
        let mut doc = canvas_sample();
        doc.push_shape(0, rect_path(130.0, 10.0, 10.0, 10.0)).unwrap();
        let page = doc.page_document(1).unwrap();
        assert_eq!((page.board.width_mm, page.board.height_mm), (210.0, 297.0));
        assert_eq!(page.shape_count(), 1);
        assert_eq!(page.layers[0].members, vec![3]);
        let b = page.shapes[0].bounds().unwrap();
        assert!((b.x0 - 10.0).abs() < 1e-9 && (b.y0 - 10.0).abs() < 1e-9);
        assert_eq!(doc.page_document(0).unwrap().shape_count(), 2);
        assert!(doc.page_document(5).is_none());
    }

    #[test]
    fn thumbnail_respects_its_budget() {
        let doc = canvas_sample();
        let full = doc.render_thumbnail(64 * 1024);
        assert!(full.starts_with("<svg") && full.ends_with("</svg>"));
        assert_eq!(full.matches("<path").count(), 2);
        let small = doc.render_thumbnail(full.len() - 1);
        assert!(small.len() < full.len() && small.ends_with("</svg>"));
    }
}
