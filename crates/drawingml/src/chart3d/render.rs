//! App-neutral 3-D rendering for charts (and WordArt outlines): the projection a `c:view3D`
//! describes, face shading from `a:scene3d`/`a:sp3d`, and back-to-front geometry for the chart
//! kinds Excel draws in 3-D. Everything is in points and degrees; callers map [`Face`]s to their
//! own drawing primitives (a chart renderer, a glyph renderer, a PDF exporter).

use super::{Scene3D, Shape3D, View3D};

/// An 8-bit RGBA colour, as the app renderers store them.
pub type Rgba = [u8; 4];

/// A point in the caller's plot space (points, origin top-left).
pub type Point = [f64; 2];

/// The rectangle a chart or glyph is projected into.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn center(&self) -> Point {
        [self.x + self.w / 2.0, self.y + self.h / 2.0]
    }
}

/// One painted shape. `Polygon` is a filled face; `Polyline` is a stroked run (a 3-D line series).
/// `depth` orders faces: larger is farther from the viewer, so a mesh is painted by descending
/// depth (back to front).
#[derive(Clone, Debug, PartialEq)]
pub enum Face {
    Polygon { points: Vec<Point>, fill: Rgba, stroke: Option<(Rgba, f64)>, depth: f64 },
    Polyline { points: Vec<Point>, color: Rgba, width: f64, depth: f64 },
}

impl Face {
    pub fn depth(&self) -> f64 {
        match self {
            Face::Polygon { depth, .. } | Face::Polyline { depth, .. } => *depth,
        }
    }
}

/// Faces collected in paint order by [`Mesh::finish`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub faces: Vec<Face>,
}

impl Mesh {
    pub fn push(&mut self, face: Face) {
        if valid(&face) {
            self.faces.push(face);
        }
    }

    /// Paints back to front: the farthest face first, ties in insertion order.
    pub fn finish(mut self) -> Mesh {
        self.faces.sort_by(|a, b| b.depth().partial_cmp(&a.depth()).unwrap_or(std::cmp::Ordering::Equal));
        self
    }
}

fn valid(face: &Face) -> bool {
    match face {
        Face::Polygon { points, .. } => points.len() >= 3 && points.iter().all(|p| p[0].is_finite() && p[1].is_finite()),
        Face::Polyline { points, width, .. } => points.len() >= 2 && *width > 0.0 && points.iter().all(|p| p[0].is_finite() && p[1].is_finite()),
    }
}

/// The screen-space offset from the front plane to the back plane (`d = 1`) for a chart drawn
/// into a plot of `width` × `height` points. The offset is oblique (rotation turns it right and
/// elevation lifts it) and its length stays between 0.18 and 0.25 of the plot's shorter side, so
/// depth stays visible without the back wall or a short bar's cap swallowing the plot.
pub fn depth_offset(view: &View3D, width: f64, height: f64) -> [f64; 2] {
    let side = width.min(height);
    if !(side.is_finite() && side > 0.0) {
        return [0.0, 0.0];
    }
    let scale = (f64::from(view.depth_percent) / 100.0).clamp(0.8, 1.15);
    let extent = (0.20 * side * scale).clamp(0.18 * side, 0.25 * side);
    let sin_y = f64::from(view.rot_y).to_radians().sin();
    let sin_x = f64::from(view.rot_x).to_radians().sin().abs() * 0.5;
    let norm = (sin_y * sin_y + sin_x * sin_x).sqrt();
    if norm < 1e-9 {
        return [0.0, 0.0];
    }
    [extent * sin_y / norm, -extent * sin_x / norm]
}

/// The plot's front plane maps 1:1 to the rectangle (category slots and values line up with the
/// axis labels); series depth is a screen-space offset up/right, so rotation stays visible without
/// shrinking the category pitch. Callers that need the receding walls inside a fixed frame reserve
/// [`depth_offset`] on the far sides before laying out the front plane.
#[derive(Clone, Copy, Debug)]
pub struct Projection {
    front: Rect,
    offset: [f64; 2],
}

impl Projection {
    pub fn new(view: &View3D, front: Rect) -> Self {
        Self { front, offset: depth_offset(view, front.w, front.h) }
    }

    pub fn project(&self, u: f64, v: f64, d: f64) -> Point {
        let [dx, dy] = self.offset;
        [self.front.x + u * self.front.w + d * dx, self.front.y + (1.0 - v) * self.front.h + d * dy]
    }

    /// The front-to-back offset in points, `d = 1`.
    pub fn offset(&self) -> [f64; 2] {
        self.offset
    }

    /// Larger values are farther from the viewer.
    pub fn depth(&self, _u: f64, _v: f64, d: f64) -> f64 {
        d
    }

    /// How much of the depth axis a series can use (Excel's `c:depthPercent`).
    pub fn depth_extent(&self, view: &View3D) -> f64 {
        0.72 * (f64::from(view.depth_percent) / 100.0).clamp(0.6, 1.2)
    }
}

pub fn shade(color: Rgba, factor: f64) -> Rgba {
    let k = |v: u8| (f64::from(v) * factor).clamp(0.0, 255.0) as u8;
    [k(color[0]), k(color[1]), k(color[2]), color[3]]
}

pub fn mix(color: Rgba, toward: Rgba, t: f64) -> Rgba {
    let k = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t.clamp(0.0, 1.0)) as u8;
    [k(color[0], toward[0]), k(color[1], toward[1]), k(color[2], toward[2]), color[3]]
}

/// A face's role when shading a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceKind {
    Front,
    Top,
    Side,
}

/// Face shading from the chart's `a:scene3d` light rig and `a:sp3d` material.
#[derive(Clone, Copy, Debug)]
pub struct Shading {
    top: f64,
    side: f64,
    front: f64,
    bevel: bool,
}

impl Shading {
    pub fn new(shape: Option<&Shape3D>, scene: Option<&Scene3D>) -> Self {
        let (mut top, mut side, mut front) = (1.18f64, 0.74f64, 1.0f64);
        if let Some(scene) = scene {
            match scene.light.direction.as_str() {
                "t" | "tl" | "tr" => {
                    top += 0.10;
                    front -= 0.04;
                }
                "b" | "bl" | "br" => {
                    top -= 0.14;
                    front += 0.06;
                }
                "l" => side += 0.10,
                "r" => side -= 0.10,
                _ => {}
            }
            match scene.light.rig.as_str() {
                "harsh" | "contrasting" | "glow" | "sunrise" | "sunset" => {
                    top += 0.10;
                    side -= 0.10;
                }
                "flat" | "flood" | "balanced" => {
                    top = 1.05;
                    side = 0.92;
                }
                _ => {}
            }
        }
        if let Some(material) = shape.and_then(|s| s.material.as_deref()) {
            match material {
                "metal" | "legacyMetal" | "softmetal" => {
                    top += 0.06;
                    side -= 0.14;
                }
                "clear" | "translucentPowder" => {
                    top -= 0.05;
                    side += 0.12;
                }
                "matte" | "legacyMatte" | "warmMatte" | "powder" => {
                    top = top.min(1.08);
                    side = side.max(0.78);
                }
                _ => {}
            }
        }
        let bevel = shape.and_then(|s| s.bevel_top.as_ref()).is_some_and(|b| b.width > 0.0 && b.height > 0.0);
        Self { top: top.clamp(0.45, 1.55), side: side.clamp(0.35, 1.35), front: front.clamp(0.7, 1.2), bevel }
    }

    pub fn color(&self, base: Rgba, face: FaceKind) -> Rgba {
        match face {
            FaceKind::Front => shade(base, self.front),
            FaceKind::Top => shade(base, self.top * 1.08),
            FaceKind::Side => shade(base, self.side),
        }
    }

    /// Whether `a:bevelT` asks for a lifted top-face rim.
    pub fn has_bevel(&self) -> bool {
        self.bevel
    }
}

/// One plotted bar: `spans[series][category] = (base, top)` in normalized 0–1 units.
pub struct Bars<'a> {
    pub plot: Rect,
    pub view: &'a View3D,
    pub shading: Shading,
    pub spans: &'a [Vec<(f64, f64)>],
    pub colors: &'a [Rgba],
    /// Horizontal bars run their categories up the plot.
    pub horizontal: bool,
    /// Excel's `c:shape`.
    pub shape: BarShape,
}

/// The 3-D bar shape Excel draws (`c:shape`). Cone/pyramid fall back to a box where the shared
/// geometry has no tapered body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BarShape {
    #[default]
    Box,
    Cylinder,
    Cone,
    ConeToMax,
    Pyramid,
}

/// Projected columns or bars, far series first.
pub fn bar_faces(spec: &Bars<'_>) -> Mesh {
    let mut mesh = Mesh::default();
    let nser = spec.spans.len().min(spec.colors.len().max(1));
    let n = spec.spans.iter().map(Vec::len).max().unwrap_or(0);
    if n == 0 || nser == 0 {
        return mesh;
    }
    let projection = Projection::new(spec.view, spec.plot);
    let depth = projection.depth_extent(spec.view);
    let slot = depth / nser as f64;
    for si in (0..nser).rev() {
        let Some(spans) = spec.spans.get(si) else { continue };
        let color = spec.colors.get(si).copied().unwrap_or([64, 64, 64, 255]);
        let z0 = 0.02 + slot * si as f64;
        let z1 = z0 + slot * 0.8;
        let front = spec.shading.color(color, FaceKind::Front);
        let top_fill = spec.shading.color(color, FaceKind::Top);
        let side_fill = spec.shading.color(color, FaceKind::Side);
        for (j, &(base, top)) in spans.iter().enumerate() {
            let (c0, c1) = ((j as f64 + 0.16) / n as f64, (j as f64 + 0.84) / n as f64);
            let (u0, u1, w0, w1) = if spec.horizontal { (base.min(top), base.max(top), c0, c1) } else { (c0, c1, base.min(top), base.max(top)) };
            if u1 - u0 <= 0.0 || w1 - w0 <= 0.0 {
                continue;
            }
            // Box/cone bodies share the front-face outline; a cylinder gets an elliptical top.
            if spec.shape == BarShape::Cylinder {
                let uc = (u0 + u1) / 2.0;
                let zc = (z0 + z1) / 2.0;
                let (ru, rz) = ((u1 - u0) / 2.0, (z1 - z0) / 2.0);
                let arc = |from: f64, to: f64, w: f64, n: usize| -> Vec<Point> {
                    (0..=n)
                        .map(|k| {
                            let a = from + (to - from) * k as f64 / n as f64;
                            projection.project(uc + ru * a.cos(), w, zc + rz * a.sin())
                        })
                        .collect()
                };
                // The full top ellipse sits behind the body; the body's curved top edge covers its
                // near half, so the cap reads as one continuous rim instead of a floating disc.
                mesh.push(Face::Polygon {
                    points: arc(0.0, std::f64::consts::TAU, w1, 24),
                    fill: top_fill,
                    stroke: None,
                    depth: projection.depth(uc, w1, z1),
                });
                // The right/back sliver of the curved wall, from the right silhouette to the back.
                let mut band = arc(0.0, std::f64::consts::FRAC_PI_2, w1, 6);
                band.push(projection.project(uc, w0, z1));
                band.append(&mut arc(std::f64::consts::FRAC_PI_2, 0.0, w0, 6));
                mesh.push(Face::Polygon { points: band, fill: side_fill, stroke: None, depth: projection.depth(uc, w0, z1) });
                // The near half of the base rim, up the right silhouette, then the near half of
                // the top rim. Both rims share the silhouette's mid-depth, so the body stays a
                // cylinder instead of flaring out to the front plane's corners.
                let mut body = arc(-std::f64::consts::PI, 0.0, w0, 24);
                body.extend(arc(0.0, -std::f64::consts::PI, w1, 24));
                // No outline: the body, cap and side band meet along shared rims, and a stroke
                // would draw the near half of the cap as a separate white arc.
                mesh.push(Face::Polygon { points: body, fill: front, stroke: None, depth: projection.depth(uc, w0, zc) });
            } else {
                mesh.push(Face::Polygon {
                    points: vec![
                        projection.project(u1, w0, z0),
                        projection.project(u1, w1, z0),
                        projection.project(u1, w1, z1),
                        projection.project(u1, w0, z1),
                    ],
                    fill: side_fill,
                    stroke: None,
                    depth: projection.depth(u1, w1, z1),
                });
                mesh.push(Face::Polygon {
                    points: vec![
                        projection.project(u0, w1, z0),
                        projection.project(u1, w1, z0),
                        projection.project(u1, w1, z1),
                        projection.project(u0, w1, z1),
                    ],
                    fill: top_fill,
                    stroke: None,
                    depth: projection.depth(u0, w1, z1),
                });
            }
            // The box's front face sits at the front of the series slot and is stroked; the
            // cylinder's body already is its front face.
            if spec.shape != BarShape::Cylinder {
                mesh.push(Face::Polygon {
                    points: vec![
                        projection.project(u0, w0, z0),
                        projection.project(u1, w0, z0),
                        projection.project(u1, w1, z0),
                        projection.project(u0, w1, z0),
                    ],
                    fill: front,
                    stroke: Some(([255, 255, 255, 255], 0.75)),
                    depth: projection.depth(u0, w0, z0),
                });
            }
            if spec.shading.has_bevel() && spec.shape != BarShape::Cylinder {
                let (iu, iw) = ((u1 - u0) * 0.16, (w1 - w0) * 0.16);
                mesh.push(Face::Polygon {
                    points: vec![
                        projection.project(u0 + iu, w1 - iw, z0),
                        projection.project(u1 - iu, w1 - iw, z0),
                        projection.project(u1 - iu, w1 - iw, (z0 + z1) / 2.0),
                        projection.project(u0 + iu, w1 - iw, (z0 + z1) / 2.0),
                    ],
                    fill: shade(top_fill, 1.12),
                    stroke: None,
                    depth: projection.depth(u0, w1, z1) - 0.01,
                });
            }
        }
    }
    mesh.finish()
}

/// The visible back wall, side wall and floor (or ceiling) of a 3-D plot, in paint order. `plot`
/// is the front plane; every wall recedes by [`Projection::offset`], so the returned mesh fits in
/// the rectangle expanded by that offset. Callers reserve that space before laying out the axes.
pub fn wall_faces(plot: Rect, view: &View3D, base: Rgba) -> Mesh {
    let projection = Projection::new(view, plot);
    let [dx, dy] = projection.offset();
    let mut mesh = Mesh::default();
    mesh.push(Face::Polygon {
        points: vec![
            projection.project(0.0, 0.0, 1.0),
            projection.project(1.0, 0.0, 1.0),
            projection.project(1.0, 1.0, 1.0),
            projection.project(0.0, 1.0, 1.0),
        ],
        fill: shade(base, 0.97),
        stroke: None,
        depth: 1.0,
    });
    // The side wall the receding back plane exposes: left when depth runs right, else the right.
    let u = if dx >= 0.0 { 0.0 } else { 1.0 };
    mesh.push(Face::Polygon {
        points: vec![
            projection.project(u, 0.0, 0.0),
            projection.project(u, 0.0, 1.0),
            projection.project(u, 1.0, 1.0),
            projection.project(u, 1.0, 0.0),
        ],
        fill: shade(base, 0.90),
        stroke: None,
        depth: 0.9,
    });
    // A positive elevation looks down onto the floor; a negative one sees the ceiling.
    let v = if dy <= 0.0 { 0.0 } else { 1.0 };
    mesh.push(Face::Polygon {
        points: vec![
            projection.project(0.0, v, 0.0),
            projection.project(1.0, v, 0.0),
            projection.project(1.0, v, 1.0),
            projection.project(0.0, v, 1.0),
        ],
        fill: shade(base, 0.94),
        stroke: None,
        depth: 0.8,
    });
    mesh.finish()
}

/// One 3-D line series: `(u, v)` points in normalized plot units.
pub struct LineSeries {
    pub points: Vec<(f64, f64)>,
    pub color: Rgba,
}

/// Projected line series, each at its own depth, far series first.
pub fn line_faces(plot: Rect, view: &View3D, series: &[LineSeries], width: f64) -> Mesh {
    let mut mesh = Mesh::default();
    let nser = series.len();
    if nser == 0 {
        return mesh;
    }
    let projection = Projection::new(view, plot);
    for (si, line) in series.iter().enumerate().rev() {
        let d = if nser == 1 { 0.45 } else { 0.1 + 0.8 * si as f64 / (nser - 1) as f64 };
        let points: Vec<Point> = line.points.iter().map(|&(u, v)| projection.project(u, v, d)).collect();
        mesh.push(Face::Polyline { points, color: line.color, width, depth: projection.depth(0.0, 0.0, d) });
    }
    mesh.finish()
}

/// Projected areas: each series' top edge and its baseline, at its own depth, far series first.
pub fn area_faces(plot: Rect, view: &View3D, spans: &[Vec<(f64, f64)>], colors: &[Rgba], shading: Shading) -> Mesh {
    let mut mesh = Mesh::default();
    let nser = spans.len().min(colors.len());
    if nser == 0 {
        return mesh;
    }
    let projection = Projection::new(view, plot);
    for si in (0..nser).rev() {
        let spans = &spans[si];
        let n = spans.len();
        if n == 0 {
            continue;
        }
        let d = if nser == 1 { 0.45 } else { 0.1 + 0.8 * si as f64 / (nser - 1) as f64 };
        let mut points = Vec::with_capacity(n * 2);
        for (j, &(_, top)) in spans.iter().enumerate() {
            points.push(projection.project((j as f64 + 0.5) / n as f64, top, d));
        }
        for (j, &(base, _)) in spans.iter().enumerate().rev() {
            points.push(projection.project((j as f64 + 0.5) / n as f64, base, d));
        }
        let fill = mix(shading.color(colors[si], FaceKind::Front), [255, 255, 255, 255], 0.05);
        mesh.push(Face::Polygon { points, fill, stroke: Some((shade(colors[si], 0.8), 1.0)), depth: projection.depth(0.0, 0.0, d) });
    }
    mesh.finish()
}

/// Projected pie or doughnut wedges, back to front. `values` are non-negative slice sizes; the
/// first slice starts at `first_slice_deg` clockwise from 12 o'clock.
pub fn pie_faces(plot: Rect, view: &View3D, values: &[f64], colors: &[Rgba], first_slice_deg: f64) -> Mesh {
    let mut mesh = Mesh::default();
    let total: f64 = values.iter().copied().filter(|v| *v > 0.0).sum();
    if !(total > 0.0) {
        return mesh;
    }
    let rx = (plot.w * 0.36).min(plot.h * 0.72 * 1.6).max(8.0);
    let ry = rx * 0.45;
    let depth = (plot.h * 0.06).clamp(4.0, 28.0) * (f64::from(view.depth_percent) / 100.0).clamp(0.4, 2.0);
    let [cx, cy] = plot.center();
    let top_cy = cy - depth * 0.35;
    let mut a = first_slice_deg.to_radians() - std::f64::consts::FRAC_PI_2;
    let mut wedges = Vec::with_capacity(values.len());
    for (j, v) in values.iter().enumerate() {
        let sweep = (v / total) * std::f64::consts::TAU;
        wedges.push((j, a, a + sweep));
        a += sweep;
    }
    // The visible walls: the front half of each wedge's outer arc, before the top faces.
    for &(j, a0, a1) in &wedges {
        let color = shade(colors.get(j).copied().unwrap_or([64, 64, 64, 255]), 0.62);
        let steps = (((a1 - a0).abs() / 0.12).ceil() as usize).clamp(2, 96);
        let mut side = Vec::with_capacity(steps * 2 + 2);
        for k in 0..=steps {
            let t = a0 + (a1 - a0) * k as f64 / steps as f64;
            side.push([cx + rx * t.cos(), top_cy + ry * t.sin()]);
        }
        for k in (0..=steps).rev() {
            let t = a0 + (a1 - a0) * k as f64 / steps as f64;
            side.push([cx + rx * t.cos(), top_cy + ry * t.sin() + depth]);
        }
        mesh.push(Face::Polygon { points: side, fill: color, stroke: None, depth: 1.0 });
    }
    // Top faces, painted from the back of the ellipse to the front.
    let mut order: Vec<(f64, usize)> = wedges.iter().enumerate().map(|(i, &(_, a0, a1))| (((a0 + a1) / 2.0).sin(), i)).collect();
    order.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for (_, i) in order {
        let (j, a0, a1) = wedges[i];
        let color = colors.get(j).copied().unwrap_or([64, 64, 64, 255]);
        let steps = (((a1 - a0).abs() / 0.08).ceil() as usize).clamp(2, 160);
        let mut points = vec![[cx, top_cy]];
        for k in 0..=steps {
            let t = a0 + (a1 - a0) * k as f64 / steps as f64;
            points.push([cx + rx * t.cos(), top_cy + ry * t.sin()]);
        }
        mesh.push(Face::Polygon { points, fill: color, stroke: Some(([255, 255, 255, 255], 0.75)), depth: 0.0 });
    }
    mesh.finish()
}

/// Extrudes a 2-D glyph outline into a WordArt-style 3-D solid: the filled front face, one side
/// quad per outline edge and, when `a:bevelT` is set, a lifted rim highlight. `depth` is the
/// extrusion length in points; the side offset runs down and slightly right, so the solid reads
/// as light coming from the upper left. Faces come back to front (sides first, front last).
pub fn extrude_outline(outline: &[Point], depth: f64, shape: Option<&Shape3D>, scene: Option<&Scene3D>, fill: Rgba) -> Mesh {
    let mut mesh = Mesh::default();
    if outline.len() < 3 {
        return mesh;
    }
    let shading = Shading::new(shape, scene);
    let offset = [depth * 0.35, depth.max(0.0)];
    let back: Vec<Point> = outline.iter().map(|p| [p[0] + offset[0], p[1] + offset[1]]).collect();
    let side_fill = shading.color(fill, FaceKind::Side);
    for i in 0..outline.len() {
        let j = (i + 1) % outline.len();
        let quad = vec![outline[i], outline[j], back[j], back[i]];
        if quad.iter().all(|p| p[0].is_finite() && p[1].is_finite()) {
            mesh.push(Face::Polygon { points: quad, fill: side_fill, stroke: None, depth: 1.0 });
        }
    }
    if let Some(bevel) = shape.and_then(|s| s.bevel_top.as_ref()).filter(|b| b.width > 0.0 && b.height > 0.0) {
        let [cx, cy] = centroid(outline);
        let inset = (bevel.width.min(bevel.height) / 4.0).clamp(0.5, 6.0);
        let rim: Vec<Point> = outline
            .iter()
            .map(|p| {
                let dx = p[0] - cx;
                let dy = p[1] - cy;
                let len = (dx * dx + dy * dy).sqrt().max(1e-6);
                let k = (len - inset) / len;
                [cx + dx * k, cy + dy * k]
            })
            .collect();
        if rim.len() >= 3 {
            mesh.push(Face::Polygon { points: rim, fill: shade(shading.color(fill, FaceKind::Top), 1.12), stroke: None, depth: 0.5 });
        }
    }
    mesh.push(Face::Polygon { points: outline.to_vec(), fill: shading.color(fill, FaceKind::Front), stroke: None, depth: 0.0 });
    mesh.finish()
}

fn centroid(points: &[Point]) -> Point {
    let n = points.len().max(1) as f64;
    [points.iter().map(|p| p[0]).sum::<f64>() / n, points.iter().map(|p| p[1]).sum::<f64>() / n]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart3d::{Bevel, LightRig};

    fn colored_series() -> Vec<Rgba> {
        vec![[20, 96, 130, 255], [200, 80, 40, 255]]
    }

    #[test]
    fn projection_stays_inside_the_plot_and_moves_with_the_view() {
        let plot = Rect::new(10.0, 20.0, 400.0, 300.0);
        let mut view = View3D::default();
        let proj = Projection::new(&view, plot);
        // The front plane is the caller's rectangle exactly: category slots and values line up
        // with the axis labels.
        let [x0, y1] = proj.project(0.0, 0.0, 0.0);
        let [x1, y0] = proj.project(1.0, 1.0, 0.0);
        assert!((x0 - plot.x).abs() < 1e-9 && (x1 - (plot.x + plot.w)).abs() < 1e-9);
        assert!((y1 - (plot.y + plot.h)).abs() < 1e-9 && (y0 - plot.y).abs() < 1e-9);
        // The oblique depth is visible but bounded to 0.18–0.25 of the shorter side.
        let [dx, dy] = proj.offset();
        let reach = (dx * dx + dy * dy).sqrt();
        let side = plot.w.min(plot.h);
        assert!(reach >= 0.18 * side - 1e-6 && reach <= 0.25 * side + 1e-6, "{reach} of {side}");
        for u in [0.0, 0.5, 1.0] {
            for v in [0.0, 0.5, 1.0] {
                for d in [0.0, 0.5, 1.0] {
                    let p = proj.project(u, v, d);
                    assert!(p[0] >= plot.x - 1.0 && p[0] <= plot.x + plot.w + dx.abs() + 1.0, "{p:?}");
                    assert!(p[1] >= plot.y - dy.abs() - 1.0 && p[1] <= plot.y + plot.h + dy.abs() + 1.0, "{p:?}");
                }
            }
        }
        let before = proj.project(0.5, 0.5, 0.5);
        view.rot_y = 60;
        let after = Projection::new(&view, plot).project(0.5, 0.5, 0.5);
        assert_ne!(before, after);
    }

    #[test]
    fn walls_fill_the_recessed_box() {
        let plot = Rect::new(10.0, 20.0, 400.0, 300.0);
        let view = View3D::default();
        let mesh = wall_faces(plot, &view, [250, 250, 250, 255]);
        assert_eq!(mesh.faces.len(), 3, "back, side and floor");
        let [dx, dy] = Projection::new(&view, plot).offset();
        for face in &mesh.faces {
            let Face::Polygon { points, .. } = face else { panic!("walls are polygons") };
            for p in points {
                assert!(p[0] >= plot.x - 1e-6 && p[0] <= plot.x + plot.w + dx.abs() + 1e-6, "{p:?}");
                assert!(p[1] >= plot.y - dy.abs() - 1e-6 && p[1] <= plot.y + plot.h + 1e-6, "{p:?}");
            }
        }
    }

    #[test]
    fn cylinder_cap_joins_the_front_body() {
        let view = View3D::default();
        let spans = vec![vec![(0.0, 0.6)]];
        let mesh = bar_faces(&Bars {
            plot: Rect::new(0.0, 0.0, 400.0, 300.0),
            view: &view,
            shading: Shading::new(None, None),
            spans: &spans,
            colors: &colored_series(),
            horizontal: false,
            shape: BarShape::Cylinder,
        });
        assert_eq!(mesh.faces.len(), 3, "cap, side band and body");
        // The body's top edge is the near half of the cap's rim, not a detached rectangle.
        let Face::Polygon { points: body, .. } = &mesh.faces[2] else { panic!() };
        let Face::Polygon { points: cap, .. } = &mesh.faces[0] else { panic!() };
        let near = cap.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
        assert!(body[2..].iter().any(|p| (p[1] - near).abs() < 1e-6));
    }

    #[test]
    fn bars_emit_back_to_front_faces_and_bevel_rim() {
        let view = View3D::default();
        let spans = vec![vec![(0.0, 0.4), (0.0, 0.8)], vec![(0.0, 0.2), (0.0, 0.6)]];
        let colors = colored_series();
        let shape = Shape3D { bevel_top: Some(Bevel::circle()), ..Shape3D::default() };
        let shading = Shading::new(Some(&shape), None);
        let mesh = bar_faces(&Bars {
            plot: Rect::new(0.0, 0.0, 400.0, 300.0),
            view: &view,
            shading,
            spans: &spans,
            colors: &colors,
            horizontal: false,
            shape: BarShape::Box,
        });
        assert!(!mesh.faces.is_empty());
        assert!(mesh.faces.windows(2).all(|w| w[0].depth() >= w[1].depth()), "back to front");
        let polygons = mesh.faces.iter().filter(|f| matches!(f, Face::Polygon { .. })).count();
        // Two series × two categories: three box faces each, plus a bevel rim each.
        assert_eq!(polygons, 2 * 2 * 4);
    }

    #[test]
    fn pie_and_outline_extrusion_produce_faces() {
        let view = View3D::default();
        let mesh = pie_faces(Rect::new(0.0, 0.0, 300.0, 240.0), &view, &[3.0, 1.0, 0.0], &colored_series(), 0.0);
        assert!(mesh.faces.iter().filter(|f| matches!(f, Face::Polygon { .. })).count() >= 3);
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]];
        let shape = Shape3D { bevel_top: Some(Bevel { width: 2.0, height: 2.0, preset: "circle".into() }), ..Shape3D::default() };
        let scene = Scene3D { light: LightRig { rig: "flood".into(), direction: "tl".into(), rotation: None }, ..Scene3D::default() };
        let mesh = extrude_outline(&outline, 6.0, Some(&shape), Some(&scene), [240, 200, 20, 255]);
        // Four side quads, the bevel rim and the front face; the front face is last.
        assert_eq!(mesh.faces.len(), 6);
        assert_eq!(mesh.faces.last().unwrap().depth(), 0.0);
    }

    #[test]
    fn shading_follows_material_and_light() {
        let base = [100, 100, 100, 255];
        let flat = Shading::new(None, None);
        let metal = Shading::new(Some(&Shape3D { material: Some("legacyMetal".into()), ..Shape3D::default() }), None);
        assert_ne!(flat.color(base, FaceKind::Side), metal.color(base, FaceKind::Side));
        let harsh = Shading::new(
            None,
            Some(&Scene3D { light: LightRig { rig: "harsh".into(), direction: "tl".into(), rotation: None }, ..Scene3D::default() }),
        );
        assert!(harsh.color(base, FaceKind::Top)[0] >= flat.color(base, FaceKind::Top)[0]);
    }
}
