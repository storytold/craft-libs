//! Standard aspect ratio presets, crop-to-shape presets, and shape outline geometry.

use std::f64::consts::TAU;

use crate::geom::{Pt2, Rect2};

/// Grouping of aspect ratio presets in the Crop › Aspect Ratio menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RatioGroup {
    Square,
    Portrait,
    Landscape,
}

/// An aspect ratio preset (`1:1`, `4:3`, `16:9`, ...).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AspectRatio {
    pub id: &'static str,
    pub w: f64,
    pub h: f64,
    pub group: RatioGroup,
}

impl AspectRatio {
    /// Numeric width / height ratio.
    pub const fn value(self) -> f64 {
        self.w / self.h
    }

    /// Finds a preset by `"w:h"` string (or parses arbitrary positive `"W:H"` ratios).
    pub fn parse(s: &str) -> Option<f64> {
        if let Some(found) = ASPECT_RATIOS.iter().find(|r| r.id == s) {
            return Some(found.value());
        }
        let (w_str, h_str) = s.split_once(':')?;
        let w: f64 = w_str.trim().parse().ok()?;
        let h: f64 = h_str.trim().parse().ok()?;
        (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then_some(w / h)
    }
}

/// Eleven standard Crop › Aspect Ratio presets.
pub const ASPECT_RATIOS: [AspectRatio; 11] = [
    AspectRatio { id: "1:1", w: 1.0, h: 1.0, group: RatioGroup::Square },
    AspectRatio { id: "2:3", w: 2.0, h: 3.0, group: RatioGroup::Portrait },
    AspectRatio { id: "3:4", w: 3.0, h: 4.0, group: RatioGroup::Portrait },
    AspectRatio { id: "3:5", w: 3.0, h: 5.0, group: RatioGroup::Portrait },
    AspectRatio { id: "4:5", w: 4.0, h: 5.0, group: RatioGroup::Portrait },
    AspectRatio { id: "3:2", w: 3.0, h: 2.0, group: RatioGroup::Landscape },
    AspectRatio { id: "4:3", w: 4.0, h: 3.0, group: RatioGroup::Landscape },
    AspectRatio { id: "5:3", w: 5.0, h: 3.0, group: RatioGroup::Landscape },
    AspectRatio { id: "5:4", w: 5.0, h: 4.0, group: RatioGroup::Landscape },
    AspectRatio { id: "16:9", w: 16.0, h: 9.0, group: RatioGroup::Landscape },
    AspectRatio { id: "16:10", w: 16.0, h: 10.0, group: RatioGroup::Landscape },
];

/// A common Crop to Shape preset carrying both OOXML `prstGeom` name and WordCraft shape key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CropShapePreset {
    pub ooxml: &'static str,
    pub key: &'static str,
    pub label: &'static str,
}

/// Curated Crop to Shape presets shared across document, presentation, and spreadsheet apps.
pub const PRESET_SHAPES: [CropShapePreset; 15] = [
    CropShapePreset { ooxml: "rect", key: "rectangle", label: "Rectangle" },
    CropShapePreset { ooxml: "roundRect", key: "roundedRectangle", label: "Rounded Rectangle" },
    CropShapePreset { ooxml: "ellipse", key: "ellipse", label: "Oval" },
    CropShapePreset { ooxml: "triangle", key: "triangle", label: "Triangle" },
    CropShapePreset { ooxml: "rtTriangle", key: "rightTriangle", label: "Right Triangle" },
    CropShapePreset { ooxml: "diamond", key: "diamond", label: "Diamond" },
    CropShapePreset { ooxml: "pentagon", key: "pentagon", label: "Pentagon" },
    CropShapePreset { ooxml: "hexagon", key: "hexagon", label: "Hexagon" },
    CropShapePreset { ooxml: "octagon", key: "octagon", label: "Octagon" },
    CropShapePreset { ooxml: "rightArrow", key: "arrow", label: "Right Arrow" },
    CropShapePreset { ooxml: "leftArrow", key: "arrowLeft", label: "Left Arrow" },
    CropShapePreset { ooxml: "upArrow", key: "arrowUp", label: "Up Arrow" },
    CropShapePreset { ooxml: "downArrow", key: "arrowDown", label: "Down Arrow" },
    CropShapePreset { ooxml: "star5", key: "star", label: "5-Point Star" },
    CropShapePreset { ooxml: "heart", key: "heart", label: "Heart" },
];

fn pt(r: Rect2, u: f64, v: f64) -> Pt2 {
    Pt2::new(r.x + u * r.w, r.y + v * r.h)
}

fn regular_polygon(r: Rect2, sides: usize, start_angle: f64) -> Vec<Pt2> {
    let c = r.center();
    let (rx, ry) = (r.w * 0.5, r.h * 0.5);
    (0..sides)
        .map(|i| {
            let a = start_angle + (i as f64) * TAU / (sides as f64);
            Pt2::new(c.x + rx * a.cos(), c.y + ry * a.sin())
        })
        .collect()
}

fn rounded_rect(r: Rect2, segs_per_corner: usize) -> Vec<Pt2> {
    let rad = (r.w.min(r.h) * 0.16).max(0.0);
    if rad <= 0.0 {
        return rect_points(r);
    }
    let segs = segs_per_corner.max(2);
    let corners = [
        (r.max_x() - rad, r.min_y() + rad, -TAU * 0.25, 0.0),
        (r.max_x() - rad, r.max_y() - rad, 0.0, TAU * 0.25),
        (r.min_x() + rad, r.max_y() - rad, TAU * 0.25, TAU * 0.5),
        (r.min_x() + rad, r.min_y() + rad, TAU * 0.5, TAU * 0.75),
    ];
    let mut out = Vec::with_capacity(4 * (segs + 1));
    for (cx, cy, a0, a1) in corners {
        for i in 0..=segs {
            let a = a0 + (a1 - a0) * (i as f64 / segs as f64);
            out.push(Pt2::new(cx + rad * a.cos(), cy + rad * a.sin()));
        }
    }
    out
}

fn rect_points(r: Rect2) -> Vec<Pt2> {
    vec![Pt2::new(r.min_x(), r.min_y()), Pt2::new(r.max_x(), r.min_y()), Pt2::new(r.max_x(), r.max_y()), Pt2::new(r.min_x(), r.max_y())]
}

fn star5(r: Rect2) -> Vec<Pt2> {
    let c = r.center();
    let (rx, ry) = (r.w * 0.5, r.h * 0.5);
    let inner = 0.382;
    (0..10)
        .map(|i| {
            let a = -TAU * 0.25 + (i as f64) * TAU / 10.0;
            let k = if i % 2 == 0 { 1.0 } else { inner };
            Pt2::new(c.x + rx * k * a.cos(), c.y + ry * k * a.sin())
        })
        .collect()
}

fn heart(r: Rect2, segs: usize) -> Vec<Pt2> {
    let n = segs.max(24);
    (0..n)
        .map(|i| {
            let t = (i as f64 / n as f64) * TAU;
            let x = 16.0 * t.sin().powi(3);
            let y = -(13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos());
            let u = (x + 16.0) / 32.0;
            let v = (y + 12.0) / 29.0;
            pt(r, u, v)
        })
        .collect()
}

/// Maximum polygon vertex count produced by [`shape_outline`].
pub const MAX_OUTLINE_SEGMENTS: usize = 512;

/// Returns a closed polygon approximating the shape outline inside `rect`, suitable for drawing the
/// crop-to-shape mask guide in an overlay.
pub fn shape_outline(preset_or_key: &str, rect: Rect2, segments: usize) -> Vec<Pt2> {
    if !rect.is_finite_positive() {
        return Vec::new();
    }
    let segs = segments.clamp(12, MAX_OUTLINE_SEGMENTS);
    match preset_or_key {
        "ellipse" | "oval" => regular_polygon(rect, segs, 0.0),
        "roundRect" | "roundedRectangle" => rounded_rect(rect, (segs / 8).max(3)),
        "triangle" => vec![pt(rect, 0.5, 0.0), pt(rect, 1.0, 1.0), pt(rect, 0.0, 1.0)],
        "rtTriangle" | "rightTriangle" => vec![pt(rect, 0.0, 0.0), pt(rect, 1.0, 1.0), pt(rect, 0.0, 1.0)],
        "diamond" => vec![pt(rect, 0.5, 0.0), pt(rect, 1.0, 0.5), pt(rect, 0.5, 1.0), pt(rect, 0.0, 0.5)],
        "pentagon" => regular_polygon(rect, 5, -TAU * 0.25),
        "hexagon" => regular_polygon(rect, 6, 0.0),
        "octagon" => regular_polygon(rect, 8, TAU / 16.0),
        "rightArrow" | "arrow" => vec![
            pt(rect, 0.0, 0.25),
            pt(rect, 0.55, 0.25),
            pt(rect, 0.55, 0.0),
            pt(rect, 1.0, 0.5),
            pt(rect, 0.55, 1.0),
            pt(rect, 0.55, 0.75),
            pt(rect, 0.0, 0.75),
        ],
        "leftArrow" | "arrowLeft" => vec![
            pt(rect, 1.0, 0.25),
            pt(rect, 0.45, 0.25),
            pt(rect, 0.45, 0.0),
            pt(rect, 0.0, 0.5),
            pt(rect, 0.45, 1.0),
            pt(rect, 0.45, 0.75),
            pt(rect, 1.0, 0.75),
        ],
        "upArrow" | "arrowUp" => vec![
            pt(rect, 0.25, 1.0),
            pt(rect, 0.25, 0.45),
            pt(rect, 0.0, 0.45),
            pt(rect, 0.5, 0.0),
            pt(rect, 1.0, 0.45),
            pt(rect, 0.75, 0.45),
            pt(rect, 0.75, 1.0),
        ],
        "downArrow" | "arrowDown" => vec![
            pt(rect, 0.25, 0.0),
            pt(rect, 0.25, 0.55),
            pt(rect, 0.0, 0.55),
            pt(rect, 0.5, 1.0),
            pt(rect, 1.0, 0.55),
            pt(rect, 0.75, 0.55),
            pt(rect, 0.75, 0.0),
        ],
        "star" | "star5" => star5(rect),
        "heart" => heart(rect, segs),
        _ => rect_points(rect),
    }
}
