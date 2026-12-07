//! [`Symmetry`]: a painting symmetry's straight axes and their geometry. No egui.

use craft_behavior::kurbo::{Line, Point, Size, Vec2};

/// The largest centre coordinate a symmetry keeps, in document units (PhotoCraft's).
pub const MAX_COORDINATE: f64 = 1_000_000.0;
/// ⇧ turns the axes in steps of this many degrees, absolute from 0.
pub const TURN_STEP_DEGREES: f64 = 15.0;

/// The symmetry modes PhotoCraft has (lead call 23): the straight axes, and Radial and Mandala with
/// their segment count ([`Symmetry::count`]). Photoshop's Wavy, Circle, Spiral and Parallel Lines
/// modes need engine work and are not built.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, craft_ui::contract::MemoProps)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum SymmetryMode {
    /// One vertical axis (90° before the rotation).
    Vertical,
    /// One horizontal axis (0°).
    Horizontal,
    /// A vertical and a horizontal axis: three mirrored copies.
    Dual,
    /// One diagonal axis (45°).
    Diagonal,
    /// [`Symmetry::count`] copies turned 360°/count apart about the centre; the guides are as many
    /// spokes, the first straight up.
    Radial,
    /// [`Symmetry::count`] turned copies, each also mirrored: twice the count. The guides are
    /// spokes as Radial's.
    Mandala,
}

impl SymmetryMode {
    /// Every mode, in menu order.
    pub const ALL: [SymmetryMode; 6] =
        [SymmetryMode::Vertical, SymmetryMode::Horizontal, SymmetryMode::Dual, SymmetryMode::Diagonal, SymmetryMode::Radial, SymmetryMode::Mandala];

    /// The segment counts the mode takes: Radial 2 to 12, Mandala 3 to 10; `None` for the straight
    /// modes, whose axes are fixed.
    pub fn count_range(self) -> Option<std::ops::RangeInclusive<u8>> {
        match self {
            SymmetryMode::Radial => Some(2..=12),
            SymmetryMode::Mandala => Some(3..=10),
            _ => None,
        }
    }

    /// The segment count a new symmetry of the mode starts with: Radial 5, Mandala 3, 0 for the
    /// straight modes.
    pub fn default_count(self) -> u8 {
        match self {
            SymmetryMode::Radial => 5,
            SymmetryMode::Mandala => 3,
            _ => 0,
        }
    }
}

/// The spokes' length as a share of the page's shorter side: the half of the centred 75 % box.
const SPOKE_SHARE: f64 = 0.375;

/// A painting symmetry: its mode, the centre the axes run through (document units) and the
/// rotation in degrees clockwise (document y points down), 0 to 360.
/// Serialises camelCase, the centre as kurbo's point: brush presets store the symmetry.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", from = "StoredSymmetry")]
#[non_exhaustive]
pub struct Symmetry {
    /// Which axes the symmetry has.
    pub mode: SymmetryMode,
    /// The point the axes run through, in document units.
    pub center: Point,
    /// Rotation in degrees clockwise, 0 to 360.
    pub rotation: f64,
    /// Radial's and Mandala's segment count, inside [`SymmetryMode::count_range`]; 0 for the
    /// straight modes. A stored symmetry without one, or with one outside the range, reads as the
    /// mode's default.
    pub count: u8,
}

/// A [`Symmetry`] as stored: the count may be missing (stored before Radial and Mandala) or out of
/// range, and reading it puts the mode's default in its place.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSymmetry {
    mode: SymmetryMode,
    center: Point,
    rotation: f64,
    /// Any number: one that is no whole count inside the mode's range, `-1` or `256` too, reads
    /// as the default instead of failing the load.
    #[serde(default)]
    count: Option<f64>,
}

impl From<StoredSymmetry> for Symmetry {
    fn from(stored: StoredSymmetry) -> Symmetry {
        let StoredSymmetry { mode, center, rotation, count } = stored;
        let count = match (mode.count_range(), count) {
            (Some(range), Some(count)) => range.clone().find(|&n| f64::from(n) == count).unwrap_or_else(|| mode.default_count()),
            _ => mode.default_count(),
        };
        Symmetry { mode, center, rotation, count }
    }
}

impl Symmetry {
    /// The symmetry, or `None` for a rotation or centre that is not finite or a centre coordinate
    /// beyond ±[`MAX_COORDINATE`]. The rotation wraps into 0 to 360.
    pub fn new(mode: SymmetryMode, center: Point, rotation: f64) -> Option<Symmetry> {
        // pc: crates/paint/src/symmetry.rs:41 `PresetSymmetry::new`.
        if !rotation.is_finite()
            || !center.x.is_finite()
            || !center.y.is_finite()
            || center.x.abs() > MAX_COORDINATE
            || center.y.abs() > MAX_COORDINATE
        {
            return None;
        }
        Some(Symmetry { mode, center, rotation: rotation.rem_euclid(360.0), count: mode.default_count() })
    }

    /// The symmetry with `count` segments, or `None` outside [`SymmetryMode::count_range`]. A
    /// straight mode keeps its fixed axes and ignores `count`.
    pub fn with_count(self, count: u8) -> Option<Symmetry> {
        match self.mode.count_range() {
            Some(range) if range.contains(&count) => Some(Symmetry { count, ..self }),
            Some(_) => None,
            None => Some(self),
        }
    }

    /// The segment count in force: [`Self::count`], or the mode's default when it is out of range
    /// (a symmetry stored without one).
    fn segment_count(&self) -> u8 {
        match self.mode.count_range() {
            Some(range) if range.contains(&self.count) => self.count,
            _ => self.mode.default_count(),
        }
    }

    /// The axes' unit directions: the first at 90° (Vertical, Dual), 0° (Horizontal) or 45°
    /// (Diagonal) plus the rotation, clockwise on screen; Dual adds the perpendicular. Radial and
    /// Mandala give one spoke per segment, 360°/count apart, the first straight up (270°).
    pub fn axes(&self) -> Vec<Vec2> {
        // pc: crates/paint/src/symmetry.rs:47 `directions`.
        let initial: f64 = match self.mode {
            SymmetryMode::Horizontal => 0.0,
            SymmetryMode::Diagonal => 45.0,
            SymmetryMode::Vertical | SymmetryMode::Dual => 90.0,
            SymmetryMode::Radial | SymmetryMode::Mandala => 270.0,
        };
        if self.mode.count_range().is_some() {
            let n = self.segment_count();
            let step = 360.0 / f64::from(n.max(1));
            return (0..n).map(|k| Vec2::from_angle((initial + self.rotation + step * f64::from(k)).to_radians())).collect();
        }
        let angle = (initial + self.rotation).to_radians();
        let first = Vec2::new(angle.cos(), angle.sin());
        if self.mode == SymmetryMode::Dual { vec![first, Vec2::new(-first.y, first.x)] } else { vec![first] }
    }

    /// Each axis clipped to the document `size` (`(0, 0)` to `size`), whether or not the centre is
    /// inside it; an axis that misses the document gives no segment. Radial's and Mandala's spokes
    /// run out from the centre, 0.375 of the shorter side long (225 on 800 x 600), clipped the same way.
    pub fn segments(&self, size: Size) -> Vec<Line> {
        let spokes = self.mode.count_range().is_some();
        let reach = size.width.min(size.height) * SPOKE_SHARE;
        // pc: crates/paint/src/symmetry.rs:73 `segments`.
        self.axes()
            .into_iter()
            .filter_map(|d| {
                let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
                for ((origin, direction), extent) in [(self.center.x, d.x), (self.center.y, d.y)].into_iter().zip([size.width, size.height]) {
                    if direction.abs() < 1e-12 {
                        if origin < 0.0 || origin > extent {
                            return None;
                        }
                    } else {
                        let (a, b) = (-origin / direction, (extent - origin) / direction);
                        lo = lo.max(a.min(b));
                        hi = hi.min(a.max(b));
                    }
                }
                if spokes {
                    (lo, hi) = (lo.max(0.0), hi.min(reach));
                }
                if !lo.is_finite() || !hi.is_finite() || hi < lo {
                    return None;
                }
                Some(Line::new(self.center + d * lo, self.center + d * hi))
            })
            .collect()
    }

    /// The rotation handle: along the first axis from the centre, at `share` of the document's
    /// shorter side (the handle share, 0.35), at least 1 unit.
    pub fn rotation_handle(&self, size: Size, share: f64) -> Point {
        // pc: crates/ui-egui/src/tools/symmetry_ui.rs:227 `rotation_handle`.
        let d = self.axes().into_iter().next().unwrap_or(Vec2::from_angle(0.0));
        let r = (size.width.min(size.height) * share).max(1.0);
        self.center + d * r
    }
}
