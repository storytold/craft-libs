//! Per-shape production metadata: what the machine does with a shape (operation, colour and
//! material keys for mats and cut groups), Attach groups, hidden contours, a manual mat, and the
//! retained source shapes of a non-destructive Combine or a Flatten. Everything defaults to
//! "unset" and is skipped when saving, so older files and files without production data are
//! unchanged.

use kurbo::{Affine, BezPath, PathEl};
use serde::{Deserialize, Serialize};

use crate::{DocError, LineCap, LineJoin, Shape, StrokeAlign, Tip};

/// The physical process a pass runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Process {
    Laser,
    Mill,
    Knife,
    Pen,
    Creaser,
    Punch,
    Print,
}

/// The cutting strategy within a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Strategy {
    Line,
    Fill,
    /// Raster a member image's luminance into laser power.
    Raster,
    Pocket,
    Drill,
    Score,
    KissCut,
    DieCut,
    Perforate,
    Guide,
}

/// One bridge tab keeping a cut part in the sheet: starts `offset_mm` along the
/// contour, `width_mm` wide.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub offset_mm: f64,
    pub width_mm: f64,
}

/// The complete per-operation settings snapshot an operation carries (D-09). Emission of
/// these settings is a later phase; here they are stored and validated only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OperationSettings {
    /// Laser power, percent.
    pub power: f64,
    pub speed_mm_per_min: f64,
    pub passes: u32,
    pub focus_mm: f64,
    pub kerf_mm: f64,
    pub tabs: Vec<Tab>,
    /// Score/emboss tip, when the pass uses one.
    pub tip: Option<Tip>,
    /// Emboss from the reverse side (deboss) instead of the front.
    pub deboss: bool,
    /// Punch diameter for `OperationKind::Punch`.
    pub punch_diameter_mm: Option<f64>,
    /// Strategy override, accepted only on Engrave with Fill or Raster.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<Strategy>,
    /// Sweep parameters used when the effective strategy is Fill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<SweepSettings>,
    /// Raster parameters used when the effective strategy is Raster.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raster: Option<RasterSettings>,
}

impl Default for OperationSettings {
    fn default() -> Self {
        Self {
            power: 0.0,
            speed_mm_per_min: 0.0,
            passes: 1,
            focus_mm: 0.0,
            kerf_mm: 0.0,
            tabs: Vec::new(),
            tip: None,
            deboss: false,
            punch_diameter_mm: None,
            strategy: None,
            fill: None,
            raster: None,
        }
    }
}

fn finite(value: f64, field: &str) -> Result<(), DocError> {
    if value.is_finite() { Ok(()) } else { Err(DocError::Model(format!("{field} must be finite"))) }
}

fn in_range(value: f64, low: f64, high: f64, field: &str) -> Result<(), DocError> {
    finite(value, field)?;
    if (low..=high).contains(&value) { Ok(()) } else { Err(DocError::Model(format!("{field} must be between {low} and {high}"))) }
}

/// Sweep fill parameters, mirroring the scan crate's spec A table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SweepSettings {
    pub line_interval_mm: f64,
    pub angle_deg: f64,
    pub bidirectional: bool,
    pub overscan_mm: f64,
    pub cross_hatch: bool,
    pub flatten_tolerance_mm: f64,
}

impl Default for SweepSettings {
    fn default() -> Self {
        Self { line_interval_mm: 0.1, angle_deg: 0.0, bidirectional: true, overscan_mm: 0.0, cross_hatch: false, flatten_tolerance_mm: 0.01 }
    }
}

impl SweepSettings {
    /// Check every parameter against spec A, naming the offending field.
    pub fn validate(&self) -> Result<(), DocError> {
        in_range(self.line_interval_mm, 0.01, 10.0, "line_interval_mm")?;
        in_range(self.angle_deg, -360.0, 360.0, "angle_deg")?;
        in_range(self.overscan_mm, 0.0, 50.0, "overscan_mm")?;
        in_range(self.flatten_tolerance_mm, 0.001, 1.0, "flatten_tolerance_mm")
    }
}

/// How an image's luminance becomes laser power.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RasterMode {
    Threshold,
    Dither,
    Grayscale,
}

/// The on/off pattern used by [`RasterMode::Dither`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DitherMethod {
    Bayer,
    ErrorDiffusion,
}

/// Raster parameters, mirroring the scan crate's spec B table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RasterSettings {
    pub line_interval_mm: f64,
    pub mode: RasterMode,
    pub threshold: u8,
    pub min_power_pct: f64,
    pub max_power_pct: f64,
    pub invert: bool,
    pub scan_angle_deg: f64,
    pub bidirectional: bool,
    pub overscan_mm: f64,
    pub dither: DitherMethod,
}

impl Default for RasterSettings {
    fn default() -> Self {
        Self {
            line_interval_mm: 0.1,
            mode: RasterMode::Grayscale,
            threshold: 128,
            min_power_pct: 0.0,
            max_power_pct: 100.0,
            invert: false,
            scan_angle_deg: 0.0,
            bidirectional: true,
            overscan_mm: 2.0,
            dither: DitherMethod::Bayer,
        }
    }
}

impl RasterSettings {
    /// Check every parameter against spec B, naming the offending field.
    pub fn validate(&self) -> Result<(), DocError> {
        in_range(self.line_interval_mm, 0.02, 5.0, "line_interval_mm")?;
        in_range(self.min_power_pct, 0.0, 100.0, "min_power_pct")?;
        in_range(self.max_power_pct, 0.0, 100.0, "max_power_pct")?;
        if self.min_power_pct > self.max_power_pct {
            return Err(DocError::Model("min_power_pct must not exceed max_power_pct".to_string()));
        }
        if !matches!(self.scan_angle_deg, 0.0 | 90.0) {
            return Err(DocError::Model(format!("scan_angle_deg must be 0 or 90 (got {})", self.scan_angle_deg)));
        }
        in_range(self.overscan_mm, 0.0, 50.0, "overscan_mm")
    }
}

/// The kind of a production pass: what the machine does with the member shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OperationKind {
    /// Cut the outline.
    Cut,
    /// Sticker kiss cut: through the face material only, the backing stays whole.
    KissCut,
    /// Sticker die cut: through the face material and the backing.
    DieCut,
    /// Draw the outline with a pen.
    Draw,
    /// Crease a fold line.
    Score,
    /// Engrave the surface.
    Engrave,
    /// A dashed tear line.
    Perforate,
    /// Print on a home printer, then cut around the print using registration marks.
    PrintThenCut,
    /// One punch per contour.
    Punch,
    /// Shown on the canvas only, never sent to the machine or printer.
    Guide,
}

impl OperationKind {
    /// The physical process this pass runs on; `None` for `Guide`.
    pub fn process(&self) -> Option<Process> {
        Some(match self {
            OperationKind::Cut | OperationKind::KissCut | OperationKind::DieCut | OperationKind::Engrave | OperationKind::Perforate => Process::Laser,
            OperationKind::Draw => Process::Pen,
            OperationKind::Score => Process::Creaser,
            OperationKind::Punch => Process::Punch,
            OperationKind::PrintThenCut => Process::Print,
            OperationKind::Guide => return None,
        })
    }

    /// The cutting strategy within the process.
    pub fn strategy(&self) -> Strategy {
        match self {
            OperationKind::Cut | OperationKind::Draw | OperationKind::PrintThenCut => Strategy::Line,
            OperationKind::KissCut => Strategy::KissCut,
            OperationKind::DieCut => Strategy::DieCut,
            OperationKind::Score => Strategy::Score,
            OperationKind::Engrave => Strategy::Fill,
            OperationKind::Perforate => Strategy::Perforate,
            OperationKind::Punch => Strategy::Drill,
            OperationKind::Guide => Strategy::Guide,
        }
    }

    /// Whether this pass is canvas-only guidance and excluded from production output.
    pub fn is_guide(&self) -> bool {
        matches!(self, OperationKind::Guide)
    }

    /// Kebab-case wire name of the pass.
    pub fn kind_name(&self) -> &'static str {
        match self {
            OperationKind::Cut => "cut",
            OperationKind::KissCut => "kiss-cut",
            OperationKind::DieCut => "die-cut",
            OperationKind::Draw => "draw",
            OperationKind::Score => "score",
            OperationKind::Engrave => "engrave",
            OperationKind::Perforate => "perforate",
            OperationKind::PrintThenCut => "print-then-cut",
            OperationKind::Punch => "punch",
            OperationKind::Guide => "guide",
        }
    }
}

/// A first-class production entity (GEO-05): one pass over its `members`, in
/// `Document::operations` order. Geometry is never duplicated here — `members`
/// holds shape ids only, and a shape may belong to many operations (N:M).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    /// Stable identity; unique within the document.
    pub id: u64,
    pub name: String,
    pub kind: OperationKind,
    /// The full settings snapshot for the pass (D-09). Emission is a later phase.
    #[serde(default)]
    pub settings: OperationSettings,
    /// Material colour label, `#rrggbb`; display/filter only, never identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Whether exports and cuts include this operation.
    #[serde(default = "crate::yes")]
    pub visible: bool,
    /// A locked operation's shapes cannot be selected or edited.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub locked: bool,
    /// Member shape ids, in pass order (D-20). Geometry lives once in
    /// `Document::shapes`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<u64>,
    /// Optional icon name for the operations panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

impl Operation {
    /// Whether exports and cuts include this operation: visible, not Guide.
    pub fn is_output(&self) -> bool {
        self.visible && !self.kind.is_guide()
    }

    /// Kebab-case wire name of the pass kind.
    pub fn kind_name(&self) -> &'static str {
        self.kind.kind_name()
    }

    /// The strategy this operation runs: the explicit override if set, else the kind's default.
    pub fn effective_strategy(&self) -> Strategy {
        self.settings.strategy.unwrap_or_else(|| self.kind.strategy())
    }

    /// Rejects non-finite or nonsensical settings before they reach a file or machine.
    pub fn validate(&self) -> Result<(), DocError> {
        let s = &self.settings;
        let finite = |value: f64, field: &'static str| {
            if value.is_finite() { Ok(()) } else { Err(DocError::Model(format!("{field} must be finite"))) }
        };
        finite(s.power, "power")?;
        finite(s.speed_mm_per_min, "speed")?;
        finite(s.focus_mm, "focus")?;
        finite(s.kerf_mm, "kerf")?;
        if !(0.0..=100.0).contains(&s.power) {
            return Err(DocError::Model("power must be between 0 and 100".to_string()));
        }
        if s.speed_mm_per_min < 0.0 {
            return Err(DocError::Model("speed cannot be negative".to_string()));
        }
        if s.kerf_mm < 0.0 {
            return Err(DocError::Model("kerf cannot be negative".to_string()));
        }
        if s.passes < 1 {
            return Err(DocError::Model("passes must be at least 1".to_string()));
        }
        if let Some(diameter) = s.punch_diameter_mm {
            finite(diameter, "punch diameter")?;
            if diameter <= 0.0 {
                return Err(DocError::Model("punch diameter must be positive".to_string()));
            }
        }
        for (i, tab) in s.tabs.iter().enumerate() {
            finite(tab.offset_mm, "tab offset")?;
            finite(tab.width_mm, "tab width")?;
            if tab.offset_mm < 0.0 {
                return Err(DocError::Model(format!("tab {i} offset cannot be negative")));
            }
            if tab.width_mm < 0.0 {
                return Err(DocError::Model(format!("tab {i} width cannot be negative")));
            }
        }
        if let Some(strategy) = s.strategy {
            if self.kind != OperationKind::Engrave {
                return Err(DocError::Model("strategy overrides are only supported on engrave operations".to_string()));
            }
            if !matches!(strategy, Strategy::Fill | Strategy::Raster) {
                return Err(DocError::Model("engrave strategy must be fill or raster".to_string()));
            }
        }
        if let Some(fill) = &s.fill {
            if self.kind != OperationKind::Engrave {
                return Err(DocError::Model("fill settings are only supported by engrave operations".to_string()));
            }
            fill.validate()?;
        }
        if let Some(raster) = &s.raster {
            if self.kind != OperationKind::Engrave {
                return Err(DocError::Model("raster settings are only supported by engrave operations".to_string()));
            }
            raster.validate()?;
        }
        Ok(())
    }
}

/// A per-shape tool assignment from the send preview, overriding the group settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SendAssign {
    /// Every line of the shape with tool 1.
    Tool1,
    /// Only the shape's outer outline with tool 1 (inner contours are skipped).
    Tool1Outline,
    Tool2,
    Tool2Outline,
    /// Leave the shape out of the job.
    Ignore,
}

/// A Combine's shape operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CombineOp {
    Unite,
    /// The back-most member minus every other member.
    Subtract,
    Intersect,
    /// Area covered by an odd number of members.
    Exclude,
}

/// Why a shape keeps its sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind", content = "operation")]
pub enum GroupKind {
    /// Non-destructive Combine: the path is the operation's result; Uncombine restores the
    /// members.
    Combine(CombineOp),
    /// Flatten: the members are the print artwork, the path is its cut outline.
    Flatten,
}

/// The shapes a Combine or Flatten replaced, kept so the action can be undone later.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceGroup {
    pub kind: GroupKind,
    pub members: Vec<Shape>,
    /// The grouped shape's path when the group was made. Comparing it with the current path
    /// tells how the group was moved, rotated or scaled since, so the members follow.
    pub path: BezPath,
}

impl SourceGroup {
    /// The members moved the way the grouped shape moved since grouping (`current` is its
    /// path now). An edit that is not an affine map of the old outline (node edits) falls back
    /// to mapping the old bounds onto the new ones.
    pub fn members_now(&self, current: &BezPath) -> Vec<Shape> {
        let map = fit_affine(&self.path, current).unwrap_or_else(|| bounds_map(&self.path, current));
        self.members
            .iter()
            .map(|m| {
                let mut m = m.clone();
                m.path = map * m.path;
                m
            })
            .collect()
    }
}

fn endpoints(path: &BezPath) -> Vec<kurbo::Point> {
    path.elements().iter().filter_map(|el| el.end_point()).collect()
}

/// The affine map taking `old` onto `new` point for point, when the two have the same
/// structure and one exists (within 0.01 mm).
fn fit_affine(old: &BezPath, new: &BezPath) -> Option<Affine> {
    let (a, b) = (endpoints(old), endpoints(new));
    if a.len() != b.len() || a.len() < 3 {
        return None;
    }
    let p0 = *a.first()?;
    // The point farthest from p0, then the one making the largest triangle.
    let i = (0..a.len()).max_by(|&i, &j| (a[i] - p0).hypot2().total_cmp(&(a[j] - p0).hypot2()))?;
    let j = (0..a.len()).max_by(|&j, &k| (a[i] - p0).cross(a[j] - p0).abs().total_cmp(&(a[i] - p0).cross(a[k] - p0).abs()))?;
    let (u, v) = (a[i] - p0, a[j] - p0);
    let det = u.cross(v);
    if det.abs() < 1e-9 {
        // Collinear outline (or no movement information): a pure translation still works.
        let t = Affine::translate(*b.first()? - p0);
        return a.iter().zip(&b).all(|(p, q)| (t * *p - *q).hypot() < 0.01).then_some(t);
    }
    let q0 = *b.first()?;
    let (s, t) = (b[i] - q0, b[j] - q0);
    // M maps u→s and v→t: M = [s t]·[u v]⁻¹.
    let inv = [v.y / det, -v.x / det, -u.y / det, u.x / det];
    let m = [s.x * inv[0] + t.x * inv[2], s.y * inv[0] + t.y * inv[2], s.x * inv[1] + t.x * inv[3], s.y * inv[1] + t.y * inv[3]];
    let linear = Affine::new([m[0], m[1], m[2], m[3], 0.0, 0.0]);
    let map = Affine::translate(q0.to_vec2()) * linear * Affine::translate(-p0.to_vec2());
    a.iter().zip(&b).all(|(p, q)| (map * *p - *q).hypot() < 0.01).then_some(map)
}

fn bounds_map(old: &BezPath, new: &BezPath) -> Affine {
    use kurbo::Shape as _;
    let (a, b) = (old.bounding_box(), new.bounding_box());
    let sx = if a.width() > 1e-9 { b.width() / a.width() } else { 1.0 };
    let sy = if a.height() > 1e-9 { b.height() / a.height() } else { 1.0 };
    Affine::translate((b.x0, b.y0)) * Affine::scale_non_uniform(sx, sy) * Affine::translate((-a.x0, -a.y0))
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Metadata of one shape. Every field is optional; operation membership lives on the document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ShapeProduction {
    /// Canonical `#rrggbb` line colour: the cut-by-line-colour key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_color: Option<String>,
    /// Canonical `#rrggbb` fill colour: the print colour and cut-by-fill-colour key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_color: Option<String>,
    /// Material name; shapes on different materials go on different mats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Attach group: shapes sharing it keep their relative positions on one mat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attach: Option<u64>,
    /// Manual mat: the piece goes on this mat index instead of its automatic one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mat: Option<u32>,
    /// Tool assignment from the send preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send: Option<SendAssign>,
    /// Contours (subpath indices) hidden by Contour: kept in the path, left out of exports.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_contours: Vec<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Box<SourceGroup>>,
    /// Line weight in millimetres (Silhouette Studio's line width): how thick the line draws
    /// and prints, and the width Outline Stroke outlines at. `None` is a hairline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_width_mm: Option<f64>,
    /// The shape of the line's corners. Like the other line style fields it changes how the
    /// line looks and prints, never the cut path.
    #[serde(default, skip_serializing_if = "is_default")]
    pub line_join: LineJoin,
    /// The shape at the ends of an open path and of each dash.
    #[serde(default, skip_serializing_if = "is_default")]
    pub line_cap: LineCap,
    /// Where the line lies on a closed path; on an open path it is always centred.
    #[serde(default, skip_serializing_if = "is_default")]
    pub line_position: StrokeAlign,
    /// Dash and gap lengths in millimetres, alternating. Empty is a solid line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub line_dash_mm: Vec<f64>,
    /// A picture repeated inside the shape instead of a plain fill (Silhouette's pattern
    /// fill). Printed and shown; the cut follows the path as always.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_pattern: Option<Box<FillPattern>>,
    /// A two-colour linear gradient instead of a plain fill (Silhouette's gradient fill).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_gradient: Option<Box<FillGradient>>,
}

/// A gradient fill: `from` blends into `to` across the shape along `angle_deg` (0 runs left
/// to right, 90 bottom to top).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FillGradient {
    /// Canonical `#rrggbb` colours at the start and end.
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub angle_deg: f64,
}

impl FillGradient {
    /// Both colours are `#rrggbb` and the angle is finite.
    pub fn validate(&self) -> Result<(), crate::DocError> {
        let hex = |c: &str| c.len() == 7 && c.starts_with('#') && c.get(1..).is_some_and(|d| d.bytes().all(|b| b.is_ascii_hexdigit()));
        if !hex(&self.from) || !hex(&self.to) {
            return Err(crate::DocError::Model("gradient fill: colours must be #rrggbb".to_string()));
        }
        if !self.angle_deg.is_finite() {
            return Err(crate::DocError::Model("gradient fill: angle must be a number".to_string()));
        }
        Ok(())
    }
}

/// A pattern fill: a picture tiled across the shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FillPattern {
    /// The tile's pixels as base64 PNG, like placed images.
    pub png_base64: std::sync::Arc<str>,
    /// Width of one tile in millimetres (its height follows the picture's aspect).
    pub tile_mm: f64,
    /// Rotation of the tiling in degrees.
    #[serde(default)]
    pub angle_deg: f64,
}

/// The smallest and largest pattern tile, in millimetres.
pub const PATTERN_TILE_MM: std::ops::RangeInclusive<f64> = 0.5..=2000.0;
/// The most pixel data one pattern holds (base64 bytes).
pub const MAX_PATTERN_DATA: usize = 16 * 1024 * 1024;

impl FillPattern {
    /// Tile size and angle are finite and in range, and the data within [`MAX_PATTERN_DATA`].
    pub fn validate(&self) -> Result<(), crate::DocError> {
        if !(self.tile_mm.is_finite() && PATTERN_TILE_MM.contains(&self.tile_mm)) {
            return Err(crate::DocError::Model("pattern fill: tile size must be 0.5 to 2000 mm".to_string()));
        }
        if !self.angle_deg.is_finite() {
            return Err(crate::DocError::Model("pattern fill: angle must be a number".to_string()));
        }
        if self.png_base64.is_empty() || self.png_base64.len() > MAX_PATTERN_DATA {
            return Err(crate::DocError::Model("pattern fill: pixel data must be 1 byte to 16 MiB".to_string()));
        }
        Ok(())
    }
}

impl ShapeProduction {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Shape {
    /// The path the machine sees: the shape's path without the contours Contour hid.
    pub fn cut_path(&self) -> std::borrow::Cow<'_, BezPath> {
        if self.production.hidden_contours.is_empty() {
            return std::borrow::Cow::Borrowed(&self.path);
        }
        let mut out = BezPath::new();
        let mut contour = 0usize;
        let mut started = false;
        for el in self.path.elements() {
            if matches!(el, PathEl::MoveTo(_)) {
                if started {
                    contour += 1;
                }
                started = true;
            }
            if !self.production.hidden_contours.contains(&contour) {
                out.push(*el);
            }
        }
        std::borrow::Cow::Owned(out)
    }
}
