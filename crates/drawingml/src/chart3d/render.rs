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
/// elevation lifts it, a negative elevation pushing the back plane down) and its length stays
/// between 0.18 and 0.25 of the plot's shorter side, so depth stays visible without the back wall
/// or a short bar's cap swallowing the plot. The chart's depth percentage scales the length
/// within that band (see `depth_share`).
pub fn depth_offset(view: &View3D, width: f64, height: f64) -> [f64; 2] {
    let side = width.min(height);
    if !(side.is_finite() && side > 0.0) {
        return [0.0, 0.0];
    }
    let extent = depth_share(view) * side;
    let sin_y = f64::from(view.rot_y).to_radians().sin();
    let sin_x = f64::from(view.rot_x).to_radians().sin() * 0.5;
    let norm = (sin_y * sin_y + sin_x * sin_x).sqrt();
    if norm < 1e-9 {
        return [0.0, 0.0];
    }
    [extent * sin_y / norm, -extent * sin_x / norm]
}

/// The chart's depth (`c:depthPercent`, 20…2000) as a share of the plot's shorter side: the whole
/// supported range maps monotonically onto the 0.18…0.25 band the renderer keeps the 3-D scene
/// inside, so every percentage gives its own depth without pushing geometry out of the plot.
fn depth_share(view: &View3D) -> f64 {
    let percent = f64::from(view.depth_percent).clamp(20.0, 2000.0);
    let t = (percent / 20.0).ln() / 100.0f64.ln();
    0.18 * (0.25f64 / 0.18).powf(t)
}

/// How fast the depth axis converges: 1 for right-angle (orthographic) axes, up to 2 as the
/// perspective angle grows. A larger factor pulls the far end of the depth axis toward the front
/// plane, so bars, lines, areas and walls at depth stay inside the scene the offset fits.
fn foreshorten(view: &View3D) -> f64 {
    if view.right_angle_axes {
        return 1.0;
    }
    // Excel's `c:perspective` (0…240) defaults to 30 degrees when right-angle axes are off.
    1.0 + f64::from(view.perspective.unwrap_or(30)).clamp(0.0, 240.0) / 240.0
}

fn signed_pow(d: f64, p: f64) -> f64 {
    if p == 1.0 { d } else { d.signum() * d.abs().powf(p) }
}

/// The plot's front plane maps 1:1 to the rectangle (category slots and values line up with the
/// axis labels); series depth is a screen-space offset up/right, so rotation stays visible without
/// shrinking the category pitch. Callers that need the receding walls inside a fixed frame reserve
/// [`depth_offset`] on the far sides before laying out the front plane.
#[derive(Clone, Copy, Debug)]
pub struct Projection {
    front: Rect,
    offset: [f64; 2],
    foreshorten: f64,
}

impl Projection {
    pub fn new(view: &View3D, front: Rect) -> Self {
        Self { front, offset: depth_offset(view, front.w, front.h), foreshorten: foreshorten(view) }
    }

    pub fn project(&self, u: f64, v: f64, d: f64) -> Point {
        let [dx, dy] = self.offset;
        let t = signed_pow(d, self.foreshorten);
        [self.front.x + u * self.front.w + t * dx, self.front.y + (1.0 - v) * self.front.h + t * dy]
    }

    /// The front-to-back offset in points, `d = 1`.
    pub fn offset(&self) -> [f64; 2] {
        self.offset
    }

    /// The length of the depth axis in points, `d = 1`.
    pub fn depth_len(&self) -> f64 {
        let [dx, dy] = self.offset;
        (dx * dx + dy * dy).sqrt()
    }

    /// Larger values are farther from the viewer.
    pub fn depth(&self, _u: f64, _v: f64, d: f64) -> f64 {
        d
    }

    /// How much of the depth axis a series can use: the rest is the gap behind the last series.
    /// The depth percentage scales the whole axis (in [`depth_offset`]), not the slot layout.
    pub fn depth_extent(&self) -> f64 {
        0.72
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
    let nser = spec.spans.len();
    let n = spec.spans.iter().map(Vec::len).max().unwrap_or(0);
    if n == 0 || nser == 0 {
        return mesh;
    }
    let projection = Projection::new(spec.view, spec.plot);
    let [dx, dy] = projection.offset();
    let slot = projection.depth_extent() / nser as f64;
    for si in (0..nser).rev() {
        let Some(spans) = spec.spans.get(si) else { continue };
        // A palette shorter than the series list keeps every series; missing entries share one
        // neutral fallback colour.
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
            // Box/cone bodies share the front-face outline; a cylinder gets an elliptical cap.
            if spec.shape == BarShape::Cylinder {
                // The cylinder's axis runs along the bar's value axis: a vertical bar puts the
                // cap on its top edge and a horizontal bar at its value end. The cap is an
                // ellipse in the plane perpendicular to that axis.
                let (lat0, lat1, ax0, ax1) = if spec.horizontal { (w0, w1, u0, u1) } else { (u0, u1, w0, w1) };
                let lat_c = (lat0 + lat1) / 2.0;
                let lat_r = (lat1 - lat0) / 2.0;
                let zc = (z0 + z1) / 2.0;
                let rz = (z1 - z0) / 2.0;
                // The end the view sees is the one the depth offset moves away from the body: the
                // top (or right) end when the back plane recedes up/right, the bottom (or left)
                // end when the elevation or rotation is negative.
                let (cap_end, base_end) = if spec.horizontal {
                    if dx < 0.0 { (ax0, ax1) } else { (ax1, ax0) }
                } else if dy < 0.0 {
                    (ax1, ax0)
                } else {
                    (ax0, ax1)
                };
                let rim_at = |a: f64, along: f64| -> Point {
                    let lat = lat_c + lat_r * a.cos();
                    let z = zc + rz * a.sin();
                    if spec.horizontal { projection.project(along, lat, z) } else { projection.project(lat, along, z) }
                };
                let arc = |from: f64, to: f64, along: f64, n: usize| -> Vec<Point> {
                    (0..=n).map(|k| rim_at(from + (to - from) * k as f64 / n as f64, along)).collect()
                };
                let across = |along: f64, z: f64| -> Point {
                    if spec.horizontal { projection.project(along, lat_c, z) } else { projection.project(lat_c, along, z) }
                };
                // The rim's two screen extremes across the bar's axis (x for a column, y for a
                // bar), sampled on the projected rim so a nonlinear perspective depth mapping is
                // handled too. They bound the visible shaft on either side.
                let (mut lo_a, mut hi_a) = (0.0f64, 0.0f64);
                let (mut lo_v, mut hi_v) = (f64::INFINITY, f64::NEG_INFINITY);
                for k in 0..180 {
                    let a = std::f64::consts::TAU * k as f64 / 180.0;
                    let p = rim_at(a, cap_end);
                    let v = if spec.horizontal { p[1] } else { p[0] };
                    if v < lo_v {
                        lo_v = v;
                        lo_a = a;
                    }
                    if v > hi_v {
                        hi_v = v;
                        hi_a = a;
                    }
                }
                // The near arc between the extremes: the one passing through the near point
                // `-pi/2`, split into two ends that run the same way as the rim.
                let rel = |a: f64| -> f64 {
                    let x = (a + std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::TAU);
                    if x > std::f64::consts::PI { x - std::f64::consts::TAU } else { x }
                };
                let (start, end) = if rel(lo_a) < rel(hi_a) { (lo_a, hi_a) } else { (hi_a, lo_a) };
                let end = if end < start { end + std::f64::consts::TAU } else { end };
                let band_a = if spec.horizontal { lo_a } else { hi_a };
                // Take the signed equivalent (e.g. 358° to -2°) so both far-band arcs run the
                // short way to the back centre instead of wrapping around the rim.
                let band_a = if band_a > std::f64::consts::PI { band_a - std::f64::consts::TAU } else { band_a };
                // The far/back sliver of the curved wall, from the silhouette to the back center.
                // It shares the rim's depth with the cap, so it is pushed first.
                let mut band = arc(band_a, std::f64::consts::FRAC_PI_2, cap_end, 6);
                band.push(across(base_end, z1));
                band.append(&mut arc(std::f64::consts::FRAC_PI_2, band_a, base_end, 6));
                mesh.push(Face::Polygon { points: band, fill: side_fill, stroke: None, depth: projection.depth(lat_c, base_end, z1) });
                // The full cap ellipse sits behind the body; the body's curved edge covers its
                // near half, so the cap reads as one continuous rim instead of a floating disc. It
                // is pushed after the band so it paints over the band where their depths tie.
                mesh.push(Face::Polygon {
                    points: arc(0.0, std::f64::consts::TAU, cap_end, 24),
                    fill: top_fill,
                    stroke: None,
                    depth: projection.depth(lat_c, cap_end, z1),
                });
                // The near half of the rim between the two silhouettes, up one side and back down
                // the other. Both rims share the silhouette's mid-depth, so the body stays a
                // cylinder instead of flaring out to the front plane's corners.
                let mut body = arc(start, end, base_end, 24);
                body.extend(arc(end, start, cap_end, 24));
                // No outline: the body, cap and side band meet along shared rims, and a stroke
                // would draw the near half of the cap as a separate white arc.
                mesh.push(Face::Polygon { points: body, fill: front, stroke: None, depth: projection.depth(lat_c, base_end, zc) });
            } else {
                // The same rule picks the exposed vertical and horizontal ends of the box.
                let side_u = if dx < 0.0 { u0 } else { u1 };
                let top_w = if dy < 0.0 { w1 } else { w0 };
                mesh.push(Face::Polygon {
                    points: vec![
                        projection.project(side_u, w0, z0),
                        projection.project(side_u, w1, z0),
                        projection.project(side_u, w1, z1),
                        projection.project(side_u, w0, z1),
                    ],
                    fill: side_fill,
                    stroke: None,
                    depth: projection.depth(side_u, w1, z1),
                });
                mesh.push(Face::Polygon {
                    points: vec![
                        projection.project(u0, top_w, z0),
                        projection.project(u1, top_w, z0),
                        projection.project(u1, top_w, z1),
                        projection.project(u0, top_w, z1),
                    ],
                    fill: top_fill,
                    stroke: None,
                    depth: projection.depth(u0, top_w, z1),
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
                let rim_w = if dy < 0.0 { w1 - iw } else { w0 + iw };
                mesh.push(Face::Polygon {
                    points: vec![
                        projection.project(u0 + iu, rim_w, z0),
                        projection.project(u1 - iu, rim_w, z0),
                        projection.project(u1 - iu, rim_w, (z0 + z1) / 2.0),
                        projection.project(u0 + iu, rim_w, (z0 + z1) / 2.0),
                    ],
                    fill: shade(top_fill, 1.12),
                    stroke: None,
                    // The rim lies inside the bar's outline, so it must be nearer than the opaque
                    // front face at `z0` to paint on top of it. Scaling the lift with the series
                    // slot keeps it behind every face of the nearer series even with many series.
                    depth: projection.depth(u0, w1, z0) - slot * 0.1,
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
    let slot = projection.depth_extent() / nser as f64;
    for (si, line) in series.iter().enumerate().rev() {
        let d = 0.02 + slot * (si as f64 + 0.4);
        let points: Vec<Point> = line.points.iter().map(|&(u, v)| projection.project(u, v, d)).collect();
        mesh.push(Face::Polyline { points, color: line.color, width, depth: projection.depth(0.0, 0.0, d) });
    }
    mesh.finish()
}

/// Projected areas: each series' top edge and its baseline, at its own depth, far series first.
pub fn area_faces(plot: Rect, view: &View3D, spans: &[Vec<(f64, f64)>], colors: &[Rgba], shading: Shading) -> Mesh {
    let mut mesh = Mesh::default();
    let nser = spans.len();
    // Categories line up across series, so every series uses the longest one's pitch.
    let n = spans.iter().map(Vec::len).max().unwrap_or(0);
    if nser == 0 || n == 0 {
        return mesh;
    }
    let projection = Projection::new(view, plot);
    let slot = projection.depth_extent() / nser as f64;
    for si in (0..nser).rev() {
        let spans = &spans[si];
        if spans.is_empty() {
            continue;
        }
        let color = colors.get(si).copied().unwrap_or([64, 64, 64, 255]);
        let d = 0.02 + slot * (si as f64 + 0.4);
        let mut points = Vec::with_capacity(spans.len() * 2);
        for (j, &(_, top)) in spans.iter().enumerate() {
            points.push(projection.project((j as f64 + 0.5) / n as f64, top, d));
        }
        for (j, &(base, _)) in spans.iter().enumerate().rev() {
            points.push(projection.project((j as f64 + 0.5) / n as f64, base, d));
        }
        let fill = mix(shading.color(color, FaceKind::Front), [255, 255, 255, 255], 0.05);
        mesh.push(Face::Polygon { points, fill, stroke: Some((shade(color, 0.8), 1.0)), depth: projection.depth(0.0, 0.0, d) });
    }
    mesh.finish()
}

/// Projected pie wedges, back to front. `values` are non-negative slice sizes; the first slice
/// starts at `first_slice_deg` clockwise from 12 o'clock. The pie is solid: every wedge fans from
/// the disc's centre.
///
/// The pie is a flat horizontal disc seen from the view's elevation: `c:rotX` is how high the
/// chart is viewed from (0 is edge-on, 90 is directly overhead and shows the full disc),
/// `c:rotY` turns the disc, and the depth percentage sets how thick the side wall the near rim
/// shows is.
pub fn pie_faces(plot: Rect, view: &View3D, values: &[f64], colors: &[Rgba], first_slice_deg: f64) -> Mesh {
    let mut mesh = Mesh::default();
    // Scale by the largest slice first, so a sum of huge finite values cannot overflow.
    let largest = values.iter().copied().filter(|v| v.is_finite() && *v > 0.0).fold(0.0f64, f64::max);
    if largest <= 0.0 {
        return mesh;
    }
    let total: f64 = values.iter().copied().filter(|v| v.is_finite() && *v > 0.0).map(|v| v / largest).sum();
    let projection = Projection::new(view, plot);
    let [cx, cy] = plot.center();
    let yaw = f64::from(view.rot_y).to_radians();
    let pitch = f64::from(view.rot_x).to_radians();
    // The radius never exceeds the plot: a plot too small to hold a disc draws nothing.
    let radius = (plot.w * 0.36).min(plot.h * 0.45);
    if !(radius.is_finite() && radius > 0.0) {
        return mesh;
    }
    // The wall thickness follows the same bounded depth mapping as the 3-D scene, so the whole
    // 20…2000 % range stays distinct without the wall swallowing the plot.
    let thickness = plot.h * 0.3 * depth_share(view);
    // A vertical thickness shows as `thickness * cos(elevation)` on screen, so an overhead view
    // has no side wall at all; the near rim is the lower one when looking down and the upper one
    // when looking up, so the band hangs away from the exposed face.
    let wall = thickness * pitch.cos();
    let wall_shift = if pitch.sin() < 0.0 { -wall } else { wall };
    // A rim point at `a` radians clockwise from 12 o'clock on the horizontal disc: the view's
    // turn and elevation place it on the screen, and its far side recedes into the depth.
    let rim = |a: f64| -> (f64, f64, f64) {
        let x = radius * a.cos();
        let z = -radius * a.sin();
        let turned = x * yaw.cos() + z * yaw.sin();
        let deep = -x * yaw.sin() + z * yaw.cos();
        let up = deep * pitch.sin();
        let u = (cx + turned - plot.x) / plot.w;
        let v = 1.0 - (cy - up - plot.y) / plot.h;
        let d = 0.25 * deep * pitch.cos() / radius;
        (u, v, d)
    };
    // Reduce the starting angle to one turn before it reaches the period bounds below.
    let start = if first_slice_deg.is_finite() { first_slice_deg.rem_euclid(360.0) } else { 0.0 };
    let mut a = start.to_radians() - std::f64::consts::FRAC_PI_2;
    let mut wedges = Vec::with_capacity(values.len());
    for (j, v) in values.iter().enumerate() {
        // Keep the slice's original index for its colour; a non-finite or empty slice has no
        // wedge and must not reach the period bounds below.
        if !(v.is_finite() && *v > 0.0) {
            continue;
        }
        let sweep = (v / largest / total) * std::f64::consts::TAU;
        wedges.push((j, a, a + sweep));
        a += sweep;
    }
    // The visible walls: the near half of each wedge's outer arc (the half toward the viewer),
    // split at the visibility boundary so a rear wall never paints over an exposed front one.
    // With the disc horizontal the near half is `sin(a + yaw) > 0`, i.e. `a` within a quarter
    // turn of `delta`.
    let delta = std::f64::consts::FRAC_PI_2 - yaw;
    if wall > 1e-6 {
        for &(j, a0, a1) in &wedges {
            let color = shade(colors.get(j).copied().unwrap_or([64, 64, 64, 255]), 0.62);
            let k0 = ((a0 - delta) / std::f64::consts::TAU).floor() as i64 - 1;
            let k1 = ((a1 - delta) / std::f64::consts::TAU).ceil() as i64 + 1;
            for k in k0..=k1 {
                let lo = delta - std::f64::consts::FRAC_PI_2 + k as f64 * std::f64::consts::TAU;
                let hi = delta + std::f64::consts::FRAC_PI_2 + k as f64 * std::f64::consts::TAU;
                let (from, to) = (a0.max(lo), a1.min(hi));
                if to - from <= 1e-6 {
                    continue;
                }
                let steps = (((to - from) / 0.12).ceil() as usize).clamp(2, 96);
                let mut side = Vec::with_capacity(steps * 2 + 2);
                for step in 0..=steps {
                    let t = from + (to - from) * step as f64 / steps as f64;
                    let (u, v, d) = rim(t);
                    side.push(projection.project(u, v, d));
                }
                for step in (0..=steps).rev() {
                    let t = from + (to - from) * step as f64 / steps as f64;
                    let (u, v, d) = rim(t);
                    let p = projection.project(u, v, d);
                    side.push([p[0], p[1] + wall_shift]);
                }
                let depth = rim((from + to) / 2.0).2;
                mesh.push(Face::Polygon { points: side, fill: color, stroke: None, depth: projection.depth(0.0, 0.0, depth) });
            }
        }
    }
    // Top faces, painted from the back of the disc to the front.
    let mut order: Vec<(f64, usize)> = wedges.iter().enumerate().map(|(i, &(_, a0, a1))| (rim((a0 + a1) / 2.0).2, i)).collect();
    order.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for (_, i) in order {
        let (j, a0, a1) = wedges[i];
        let color = colors.get(j).copied().unwrap_or([64, 64, 64, 255]);
        let steps = (((a1 - a0).abs() / 0.08).ceil() as usize).clamp(2, 160);
        let mut points = Vec::with_capacity(steps + 2);
        points.push(projection.project(0.5, 0.5, 0.0));
        for k in 0..=steps {
            let t = a0 + (a1 - a0) * k as f64 / steps as f64;
            let (u, v, d) = rim(t);
            points.push(projection.project(u, v, d));
        }
        let depth = rim((a0 + a1) / 2.0).2;
        mesh.push(Face::Polygon { points, fill: color, stroke: Some(([255, 255, 255, 255], 0.75)), depth: projection.depth(0.0, 0.0, depth) });
    }
    mesh.finish()
}

/// Extrudes a 2-D glyph outline into a WordArt-style 3-D solid: the filled front face, one side
/// quad per outline edge and, when `a:bevelT` is set, a lifted rim highlight. `depth` is the
/// extrusion length in points; the side offset runs down and slightly right, so the solid reads
/// as light coming from the upper left. Faces come back to front: the sides, the front face,
/// then the bevel highlight on top of it.
pub fn extrude_outline(outline: &[Point], depth: f64, shape: Option<&Shape3D>, scene: Option<&Scene3D>, fill: Rgba) -> Mesh {
    let mut mesh = Mesh::default();
    let outline = clean_outline(outline);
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
        // The rim must stay inside the outline: shrink the inset until the offset polygon is
        // contained and keeps its edge directions, so a thin neck or a tight curve cannot push
        // the highlight past the front face.
        let mut inset = (bevel.width.min(bevel.height) / 4.0).clamp(0.5, 6.0);
        let mut rim = inset_inside(&outline, inset);
        for _ in 0..8 {
            if rim.is_some() {
                break;
            }
            inset *= 0.5;
            if inset < 1e-3 {
                break;
            }
            rim = inset_inside(&outline, inset);
        }
        if let Some(rim) = rim.filter(|r| r.len() >= 3) {
            // The highlight is a rim band: one quad per outline edge joining it to the matching
            // inset edge, so the front face shows through the interior. It is nearer than the
            // opaque front face, so it paints on top of it.
            let highlight = shade(shading.color(fill, FaceKind::Top), 1.12);
            for i in 0..outline.len() {
                let j = (i + 1) % outline.len();
                let quad = vec![outline[i], outline[j], rim[j], rim[i]];
                if quad.iter().all(|p| p[0].is_finite() && p[1].is_finite()) {
                    mesh.push(Face::Polygon { points: quad, fill: highlight, stroke: None, depth: -0.1 });
                }
            }
        }
    }
    mesh.push(Face::Polygon { points: outline, fill: shading.color(fill, FaceKind::Front), stroke: None, depth: 0.0 });
    mesh.finish()
}

/// Drops repeated vertices (including a closing point that repeats the first), so an outline
/// with a duplicated end closes cleanly.
fn clean_outline(outline: &[Point]) -> Vec<Point> {
    let same = |a: Point, b: Point| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9;
    let mut out: Vec<Point> = Vec::with_capacity(outline.len());
    for &p in outline {
        if out.last().copied().is_some_and(|last| same(last, p)) {
            continue;
        }
        out.push(p);
    }
    while out.len() > 1 && same(out[0], *out.last().unwrap_or(&out[0])) {
        out.pop();
    }
    out
}

/// Whether `p` is inside the simple polygon `polygon` (ray casting).
fn point_in_polygon(p: Point, polygon: &[Point]) -> bool {
    let n = polygon.len();
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (polygon[i], polygon[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0];
            if p[0] < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// The signed area of the triangle `a`-`b`-`c`; its sign is the turn from `a`-`b` to `b`-`c`.
fn orient(a: Point, b: Point, c: Point) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Whether the segments `a`-`b` and `c`-`d` cross strictly inside both (touching at an endpoint
/// does not count).
fn segments_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    let eps = 1e-9;
    let (o1, o2) = (orient(a, b, c), orient(a, b, d));
    let (o3, o4) = (orient(c, d, a), orient(c, d, b));
    ((o1 > eps && o2 < -eps) || (o1 < -eps && o2 > eps)) && ((o3 > eps && o4 < -eps) || (o3 < -eps && o4 > eps))
}

/// Whether the segment `a`-`b` leaves the simple polygon `polygon`: its midpoint is outside or it
/// crosses an outline edge. Endpoints may sit on the boundary.
fn segment_leaves(polygon: &[Point], a: Point, b: Point) -> bool {
    let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    if !point_in_polygon(mid, polygon) {
        return true;
    }
    let n = polygon.len();
    (0..n).any(|i| segments_cross(a, b, polygon[i], polygon[(i + 1) % n]))
}

/// The inward offset of `points` by `inset`, or `None` when it would leave the outline, turn an
/// edge around, or let a rim or connector edge cross outside (a thin neck or a tight concave
/// corner).
fn inset_inside(points: &[Point], inset: f64) -> Option<Vec<Point>> {
    let rim = inward_offset(points, inset);
    let n = rim.len();
    if n < 3 {
        return None;
    }
    for i in 0..n {
        if !rim[i][0].is_finite() || !rim[i][1].is_finite() || !point_in_polygon(rim[i], points) {
            return None;
        }
        let j = (i + 1) % n;
        let outline_edge = [points[j][0] - points[i][0], points[j][1] - points[i][1]];
        let rim_edge = [rim[j][0] - rim[i][0], rim[j][1] - rim[i][1]];
        let along = outline_edge[0] * rim_edge[0] + outline_edge[1] * rim_edge[1];
        let turned = outline_edge[0] * rim_edge[1] - outline_edge[1] * rim_edge[0];
        if along <= 0.0 || turned.abs() > along.abs() * 2.0 {
            return None;
        }
        if segment_leaves(points, rim[i], rim[j]) || segment_leaves(points, points[i], rim[i]) {
            return None;
        }
    }
    Some(rim)
}

/// Moves every vertex of a closed polygon inward by `inset`, following each edge's inward normal
/// and mitring the corners, so concave outlines keep the offset inside the shape.
fn inward_offset(points: &[Point], inset: f64) -> Vec<Point> {
    let n = points.len();
    if n < 3 {
        return Vec::new();
    }
    let mut twice = 0.0;
    for i in 0..n {
        let j = (i + 1) % n;
        twice += points[i][0] * points[j][1] - points[j][0] * points[i][1];
    }
    let sign = if twice >= 0.0 { 1.0 } else { -1.0 };
    let normal = |a: Point, b: Point| -> Option<Point> {
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = dx.hypot(dy);
        if !(len > 0.0 && len.is_finite()) {
            return None;
        }
        Some([-dy / len * sign, dx / len * sign])
    };
    (0..n)
        .map(|i| {
            let cur = points[i];
            let prev = points[(i + n - 1) % n];
            let next = points[(i + 1) % n];
            match (normal(prev, cur), normal(cur, next)) {
                (Some(a), Some(b)) => {
                    let bx = a[0] + b[0];
                    let by = a[1] + b[1];
                    let len = bx.hypot(by);
                    if len < 0.25 {
                        [cur[0] + a[0] * inset, cur[1] + a[1] * inset]
                    } else {
                        let dot = ((bx / len) * a[0] + (by / len) * a[1]).max(0.25);
                        let miter = (inset / dot).min(inset * 4.0);
                        [cur[0] + bx / len * miter, cur[1] + by / len * miter]
                    }
                }
                (Some(a), None) => [cur[0] + a[0] * inset, cur[1] + a[1] * inset],
                (None, Some(b)) => [cur[0] + b[0] * inset, cur[1] + b[1] * inset],
                (None, None) => cur,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart3d::{Bevel, LightRig};

    fn colored_series() -> Vec<Rgba> {
        vec![[20, 96, 130, 255], [200, 80, 40, 255]]
    }

    /// A perspective view (right-angle axes off).
    fn facing() -> View3D {
        View3D { rot_x: 15, height_percent: None, rot_y: 20, depth_percent: 100, right_angle_axes: false, perspective: Some(30) }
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
        let before = proj.project(0.25, 0.75, 0.5);
        view.rot_y = 60;
        let after = Projection::new(&view, plot).project(0.25, 0.75, 0.5);
        let moved = (after[0] - before[0]).hypot(after[1] - before[1]);
        assert!(moved > 1.0, "rotation moves an off-center point by {moved} pt");
    }

    #[test]
    fn negative_elevation_mirrors_the_depth_offset() {
        let plot = Rect::new(10.0, 20.0, 400.0, 300.0);
        let mut view = View3D { rot_x: 30, height_percent: None, rot_y: 0, depth_percent: 100, right_angle_axes: true, perspective: None };
        let up = depth_offset(&view, plot.w, plot.h);
        view.rot_x = -30;
        let down = depth_offset(&view, plot.w, plot.h);
        assert!(up[1] < 0.0 && down[1] > 0.0, "elevation sign sets the back plane's side: {up:?} vs {down:?}");
        assert!((up[1] + down[1]).abs() < 1e-9);
        // A view from below exposes the ceiling at the top of the plot.
        let mesh = wall_faces(plot, &view, [250, 250, 250, 255]);
        let Face::Polygon { points, .. } = &mesh.faces[2] else { panic!("walls are polygons") };
        let top = points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
        assert!((top - plot.y).abs() < 1e-6, "the ceiling sits on the plot's top edge: {top}");
    }

    #[test]
    fn perspective_moves_depth_and_right_angle_axes_ignores_it() {
        let plot = Rect::new(0.0, 0.0, 400.0, 300.0);
        let mut view = facing();
        view.perspective = Some(30);
        let a = Projection::new(&view, plot).project(0.25, 0.75, 0.8);
        view.perspective = Some(90);
        let b = Projection::new(&view, plot).project(0.25, 0.75, 0.8);
        assert_ne!(a, b, "the perspective angle shapes geometry at depth");
        view.right_angle_axes = true;
        let orthographic = Projection::new(&view, plot).project(0.25, 0.75, 0.8);
        view.perspective = Some(30);
        assert_eq!(orthographic, Projection::new(&view, plot).project(0.25, 0.75, 0.8), "right-angle axes are orthographic");
    }

    #[test]
    fn depth_percentage_scales_the_scene_once() {
        let plot = Rect::new(0.0, 0.0, 400.0, 300.0);
        let spans = vec![vec![(0.0, 1.0)]];
        let bars = |view: &View3D| {
            bar_faces(&Bars {
                plot,
                view,
                shading: Shading::new(None, None),
                spans: &spans,
                colors: &colored_series(),
                horizontal: false,
                shape: BarShape::Box,
            })
        };
        let mut view = View3D::default();
        let hundred = bars(&view);
        let reach = Projection::new(&view, plot).offset();
        view.depth_percent = 200;
        let two_hundred = bars(&view);
        // The slots keep their place on the depth axis; only the axis itself (the offset) grows.
        let depths = |m: &Mesh| m.faces.iter().map(|f| f.depth()).collect::<Vec<_>>();
        assert_eq!(depths(&hundred), depths(&two_hundred));
        assert_ne!(Projection::new(&view, plot).offset(), reach);
        assert_ne!(hundred, two_hundred);
        // The whole supported range is distinct: 1000% is not 200%.
        view.depth_percent = 1000;
        let thousand = bars(&view);
        let wide = Projection::new(&view, plot).offset();
        view.depth_percent = 200;
        let narrow = Projection::new(&view, plot).offset();
        assert_ne!(wide, narrow, "1000% and 200% give different depths");
        assert_ne!(thousand, two_hundred);
    }

    #[test]
    fn bars_stay_inside_the_reserved_depth_band() {
        let plot = Rect::new(0.0, 0.0, 300.0, 300.0);
        let view = View3D { rot_x: 90, height_percent: None, rot_y: 0, depth_percent: 200, right_angle_axes: true, perspective: None };
        let spans = vec![vec![(0.0, 1.0)]];
        let mesh = bar_faces(&Bars {
            plot,
            view: &view,
            shading: Shading::new(None, None),
            spans: &spans,
            colors: &colored_series(),
            horizontal: false,
            shape: BarShape::Box,
        });
        let [dx, dy] = Projection::new(&view, plot).offset();
        for face in &mesh.faces {
            let Face::Polygon { points, .. } = face else { panic!("bars are polygons") };
            for p in points {
                assert!(p[0] >= plot.x - dx.abs() - 1e-6 && p[0] <= plot.x + plot.w + dx.abs() + 1e-6, "{p:?}");
                assert!(p[1] >= plot.y - dy.abs() - 1e-6 && p[1] <= plot.y + plot.h + dy.abs() + 1e-6, "{p:?}");
            }
        }
    }

    #[test]
    fn a_short_palette_keeps_every_series() {
        let plot = Rect::new(0.0, 0.0, 400.0, 300.0);
        let view = View3D::default();
        let spans = vec![vec![(0.0, 0.5); 2]; 2];
        let shading = Shading::new(None, None);
        let bars = |colors: &[Rgba]| bar_faces(&Bars { plot, view: &view, shading, spans: &spans, colors, horizontal: false, shape: BarShape::Box });
        let full = bars(&colored_series());
        assert_eq!(bars(&colored_series()[..1]).faces.len(), full.faces.len(), "one colour keeps both series");
        assert_eq!(bars(&[]).faces.len(), full.faces.len(), "an empty palette keeps both series");
        let areas = |colors: &[Rgba]| area_faces(plot, &view, &spans, colors, shading);
        let full = areas(&colored_series()).faces.len();
        assert_eq!(areas(&colored_series()[..1]).faces.len(), full, "one colour keeps both area series");
        assert_eq!(areas(&[]).faces.len(), full, "an empty palette keeps both area series");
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
        let shading = Shading::new(None, None);
        let color = colored_series()[0];
        let mesh = bar_faces(&Bars {
            plot: Rect::new(0.0, 0.0, 400.0, 300.0),
            view: &view,
            shading,
            spans: &spans,
            colors: &colored_series(),
            horizontal: false,
            shape: BarShape::Cylinder,
        });
        assert_eq!(mesh.faces.len(), 3, "cap, side band and body");
        let index = |fill: Rgba| mesh.faces.iter().position(|f| matches!(f, Face::Polygon { fill: f, .. } if *f == fill)).unwrap();
        let band = index(shading.color(color, FaceKind::Side));
        let cap = index(shading.color(color, FaceKind::Top));
        let body = index(shading.color(color, FaceKind::Front));
        // The cap and the side band tie on depth, so the cap is pushed after the band.
        assert!(cap > band, "cap {cap} after band {band}");
        let Face::Polygon { points: body_points, .. } = &mesh.faces[body] else { panic!() };
        let Face::Polygon { points: cap_points, .. } = &mesh.faces[cap] else { panic!() };
        // The body's top edge is the near half of the cap's rim, not a detached rectangle; the
        // arc is sampled every 15°, so allow a fraction of a point for the unsampled extreme.
        let near = cap_points.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
        assert!(body_points[2..].iter().any(|p| (p[1] - near).abs() < 0.25), "body top edge touches the cap rim");
    }

    #[test]
    fn horizontal_cylinders_cap_their_value_end() {
        let view = View3D::default();
        let shading = Shading::new(None, None);
        let spans = vec![vec![(0.0, 1.0)]];
        let top = shading.color(colored_series()[0], FaceKind::Top);
        let build = |horizontal: bool| -> Vec<Point> {
            let mesh = bar_faces(&Bars {
                plot: Rect::new(0.0, 0.0, 400.0, 300.0),
                view: &view,
                shading,
                spans: &spans,
                colors: &colored_series(),
                horizontal,
                shape: BarShape::Cylinder,
            });
            let cap = mesh.faces.into_iter().find(|f| matches!(f, Face::Polygon { fill, .. } if *fill == top)).unwrap();
            let Face::Polygon { points, .. } = cap else { panic!() };
            points
        };
        let spread = |points: &[Point]| -> (f64, f64) {
            let (mut x0, mut x1, mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
            for p in points {
                x0 = x0.min(p[0]);
                x1 = x1.max(p[0]);
                y0 = y0.min(p[1]);
                y1 = y1.max(p[1]);
            }
            (x1 - x0, y1 - y0)
        };
        let (vx, vy) = spread(&build(false));
        let (hx, hy) = spread(&build(true));
        // A vertical cylinder's cap spans the category slot; a horizontal one's sits at the value
        // end, narrow across the plot and tall along the value axis.
        assert!(vx > vy, "vertical cap spread {vx} x {vy}");
        assert!(hy > hx, "horizontal cap spread {hx} x {hy}");
        assert!(build(true).iter().all(|p| p[0] >= 400.0 - 1e-6), "the horizontal cap sits at the value end");
    }

    #[test]
    fn cylinder_shaft_meets_the_cap_silhouette() {
        let plot = Rect::new(0.0, 0.0, 400.0, 300.0);
        let orthographic = View3D { rot_x: 30, height_percent: None, rot_y: 90, depth_percent: 100, right_angle_axes: true, perspective: None };
        let perspective = View3D { right_angle_axes: false, perspective: Some(60), ..orthographic };
        let shading = Shading::new(None, None);
        let spans = vec![vec![(0.0, 1.0); 10]];
        let color = colored_series()[0];
        let top = shading.color(color, FaceKind::Top);
        let front = shading.color(color, FaceKind::Front);
        for view in [orthographic, perspective] {
            for horizontal in [false, true] {
                let mesh =
                    bar_faces(&Bars { plot, view: &view, shading, spans: &spans, colors: &colored_series(), horizontal, shape: BarShape::Cylinder });
                let collect = |fill: Rgba| -> Vec<Point> {
                    mesh.faces
                        .iter()
                        .filter_map(|f| match f {
                            Face::Polygon { points, fill: f, .. } if *f == fill => Some(points.iter().copied()),
                            _ => None,
                        })
                        .flatten()
                        .collect()
                };
                let caps = collect(top);
                let body = collect(front);
                // A column's silhouette is across x, a bar's across y.
                let axis = usize::from(horizontal);
                let span = |points: &[Point]| -> (f64, f64) {
                    let lo = points.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min);
                    let hi = points.iter().map(|p| p[axis]).fold(f64::NEG_INFINITY, f64::max);
                    (lo, hi)
                };
                let (c0, c1) = span(&caps);
                let (b0, b1) = span(&body);
                // The cap's arc is sampled every 15°, so its extreme is within a point of the
                // exact silhouette the shaft reaches.
                assert!((c0 - b0).abs() < 1.0 && (c1 - b1).abs() < 1.0, "horizontal={horizontal}: cap {c0}..{c1} vs shaft {b0}..{b1}");
            }
        }

        // A steep perspective view separates a sampled silhouette from a linear-depth tangent:
        // the projected rim's true extreme must match the shaft's within a fraction of a point.
        let steep = View3D { rot_x: 0, height_percent: None, rot_y: 20, depth_percent: 2000, right_angle_axes: false, perspective: Some(240) };
        let spans = vec![vec![(0.0, 1.0)]];
        let mesh =
            bar_faces(&Bars { plot, view: &steep, shading, spans: &spans, colors: &colored_series(), horizontal: false, shape: BarShape::Cylinder });
        let body = mesh
            .faces
            .iter()
            .filter_map(|f| match f {
                Face::Polygon { points, fill: f, .. } if *f == front => Some(points.iter().copied()),
                _ => None,
            })
            .flatten()
            .map(|p| p[0])
            .fold(f64::NEG_INFINITY, f64::max);
        // One bar in one category: u in 0.16..0.84, z in 0.02..0.596 (slot 0.72).
        let proj = Projection::new(&steep, plot);
        let rim = (0..720)
            .map(|k| {
                let a = std::f64::consts::TAU * k as f64 / 720.0;
                proj.project(0.5 + 0.34 * a.cos(), 0.84, 0.308 + 0.288 * a.sin())[0]
            })
            .fold(f64::NEG_INFINITY, f64::max);
        assert!((body - rim).abs() < 0.08, "shaft extreme {body} vs projected rim extreme {rim}");
    }

    #[test]
    fn cylinder_far_band_takes_the_short_arc() {
        let plot = Rect::new(0.0, 0.0, 400.0, 300.0);
        // The reported case: a horizontal cylinder with a 358° silhouette, whose far band used to
        // interpolate 268° the long way around the rim.
        let view = View3D { rot_x: -30, height_percent: None, rot_y: 90, depth_percent: 100, right_angle_axes: true, perspective: None };
        let shading = Shading::new(None, None);
        let spans = vec![vec![(0.0, 1.0)]];
        let color = colored_series()[0];
        let side = shading.color(color, FaceKind::Side);
        let mesh =
            bar_faces(&Bars { plot, view: &view, shading, spans: &spans, colors: &colored_series(), horizontal: true, shape: BarShape::Cylinder });
        let Face::Polygon { points: band, .. } =
            mesh.faces.iter().find(|f| matches!(f, Face::Polygon { fill, .. } if *fill == side)).expect("the cylinder has a side band")
        else {
            panic!()
        };
        // The cap-side arc has six 15° steps here; a long-way interpolation makes each chord
        // several times longer.
        for w in band[..7].windows(2) {
            let step = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
            assert!(step < 40.0, "far-band step is {step} pt, so the arc wrapped the long way");
        }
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
        // The bevel rim is nearer than the opaque front face, so it paints on top of it.
        let top_fill = shading.color(colors[0], FaceKind::Top);
        assert!(mesh.faces.last().unwrap().depth() < 0.02, "the rim is nearer than the front faces");
        assert!(matches!(mesh.faces.last(), Some(Face::Polygon { fill, .. }) if *fill == shade(top_fill, 1.12)));
    }

    #[test]
    fn many_series_bevels_stay_behind_the_nearer_fronts() {
        let plot = Rect::new(0.0, 0.0, 400.0, 300.0);
        let view = View3D::default();
        let nser = 100;
        let spans = vec![vec![(0.0, 1.0)]; nser];
        let color = colored_series()[0];
        let colors = vec![color; nser];
        let shape = Shape3D { bevel_top: Some(Bevel::circle()), ..Shape3D::default() };
        let shading = Shading::new(Some(&shape), None);
        let mesh = bar_faces(&Bars { plot, view: &view, shading, spans: &spans, colors: &colors, horizontal: false, shape: BarShape::Box });
        assert_eq!(mesh.faces.len(), nser * 4);
        let highlight = shade(shading.color(color, FaceKind::Top), 1.12);
        let (groups, rest) = mesh.faces.as_chunks::<4>();
        assert!(rest.is_empty());
        // Every series' four faces stay grouped in back-to-front order: the two far faces
        // (`z1`), the opaque front at `z0` and the bevel rim just ahead of its own front.
        for group in groups {
            assert!(group[0].depth() >= group[1].depth() && group[1].depth() >= group[2].depth());
            assert!(matches!(group[2], Face::Polygon { stroke: Some(_), .. }), "the third face is the front");
            assert!(matches!(group[3], Face::Polygon { fill, .. } if fill == highlight), "the bevel rim paints on its own front");
            assert!(group[2].depth() > group[3].depth());
        }
        for pair in groups.windows(2) {
            let (far, near) = (&pair[0], &pair[1]);
            assert!(far[3].depth() > near[0].depth(), "a farther series' bevel paints over the nearer series: {far:?} vs {near:?}");
        }
    }

    #[test]
    fn pie_follows_the_view_and_walls_only_the_near_half() {
        let plot = Rect::new(0.0, 0.0, 300.0, 240.0);
        let values = [1.0, 1.0, 1.0, 1.0];
        let colors = colored_series();
        let base = View3D::default();
        let mesh = pie_faces(plot, &base, &values, &colors, 0.0);
        let wall = |c: Rgba| shade(c, 0.62);
        let walls =
            mesh.faces.iter().filter(|f| matches!(f, Face::Polygon { fill, .. } if *fill == wall(colors[0]) || *fill == wall(colors[1]))).count();
        assert!((1..values.len()).contains(&walls), "only the near slices show a wall, got {walls}");
        assert!(mesh.faces.iter().filter(|f| matches!(f, Face::Polygon { .. })).count() >= values.len());

        // Elevation, rotation and perspective each change the pie's faces.
        let mut flat = base;
        flat.rot_x = 90;
        assert_ne!(mesh, pie_faces(plot, &flat, &values, &colors, 0.0));
        let mut spun = base;
        spun.rot_y = 120;
        assert_ne!(mesh, pie_faces(plot, &spun, &values, &colors, 0.0));
        let mut perspective = facing();
        perspective.perspective = Some(30);
        let a = pie_faces(plot, &perspective, &values, &colors, 0.0);
        perspective.perspective = Some(90);
        assert_ne!(a, pie_faces(plot, &perspective, &values, &colors, 0.0));
    }

    #[test]
    fn outline_extrusion_paints_the_bevel_highlight_above_the_front() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]];
        let shape = Shape3D { bevel_top: Some(Bevel { width: 2.0, height: 2.0, preset: "circle".into() }), ..Shape3D::default() };
        let scene = Scene3D { light: LightRig { rig: "flood".into(), direction: "tl".into(), rotation: None }, ..Scene3D::default() };
        let mesh = extrude_outline(&outline, 6.0, Some(&shape), Some(&scene), [240, 200, 20, 255]);
        // Four side quads, the front face and one bevel quad per outline edge, painted last.
        assert_eq!(mesh.faces.len(), 9);
        assert!(mesh.faces.last().unwrap().depth() < 0.0, "the highlight follows the front face");
        let front = mesh.faces.iter().find(|f| f.depth() == 0.0).unwrap();
        let Face::Polygon { points: front_points, .. } = front else { panic!() };
        let area = |points: &[Point]| -> f64 {
            let mut twice = 0.0;
            for i in 0..points.len() {
                let j = (i + 1) % points.len();
                twice += points[i][0] * points[j][1] - points[j][0] * points[i][1];
            }
            twice.abs() / 2.0
        };
        let rim: Vec<&Face> = mesh.faces.iter().filter(|f| f.depth() < 0.0).collect();
        assert_eq!(rim.len(), 4, "one rim quad per outline edge");
        let band: f64 = rim
            .iter()
            .map(|f| {
                let Face::Polygon { points, .. } = f else { panic!() };
                area(points)
            })
            .sum();
        let front_area = area(front_points);
        assert!(band > front_area * 0.02, "the highlight keeps a visible width: {band} of {front_area}");
        assert!(band < front_area * 0.2, "the highlight is a rim band, not a filled face: {band} of {front_area}");
    }

    #[test]
    fn negative_elevation_exposes_the_underside_caps() {
        let plot = Rect::new(0.0, 0.0, 400.0, 300.0);
        let view = View3D { rot_x: -30, height_percent: None, rot_y: 0, depth_percent: 100, right_angle_axes: true, perspective: None };
        let shading = Shading::new(None, None);
        let spans = vec![vec![(0.0, 1.0)]];
        let top = shading.color(colored_series()[0], FaceKind::Top);
        for shape in [BarShape::Box, BarShape::Cylinder] {
            let mesh = bar_faces(&Bars { plot, view: &view, shading, spans: &spans, colors: &colored_series(), horizontal: false, shape });
            let cap = mesh.faces.iter().find(|f| matches!(f, Face::Polygon { fill, .. } if *fill == top)).unwrap();
            let Face::Polygon { points, .. } = cap else { panic!() };
            let top_edge = points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
            assert!(top_edge >= plot.y + plot.h - 1e-6, "{shape:?}: the cap is the exposed underside, below the front face: {top_edge}");
        }
    }

    #[test]
    fn pie_ignores_non_finite_slices() {
        let plot = Rect::new(0.0, 0.0, 300.0, 240.0);
        let view = View3D::default();
        let finite = pie_faces(plot, &view, &[1.0], &colored_series(), 0.0);
        let with_inf = pie_faces(plot, &view, &[1.0, f64::INFINITY, f64::NAN], &colored_series(), 0.0);
        assert_eq!(finite, with_inf);
    }

    #[test]
    fn pie_scales_extreme_slices_and_angles() {
        let plot = Rect::new(0.0, 0.0, 300.0, 240.0);
        let view = View3D::default();
        let colors = colored_series();
        // Two huge equal slices sum past the float range; scaled by the largest they are two
        // semicircles, the same as [1, 1].
        assert_eq!(pie_faces(plot, &view, &[1e308, 1e308], &colors, 0.0), pie_faces(plot, &view, &[1.0, 1.0], &colors, 0.0));
        // A huge starting angle is reduced to one turn instead of overflowing the period bounds.
        assert_eq!(pie_faces(plot, &view, &[1.0, 1.0], &colors, 1e24), pie_faces(plot, &view, &[1.0, 1.0], &colors, 1e24_f64.rem_euclid(360.0)));
    }

    #[test]
    fn overhead_pie_shows_the_full_disc_without_a_wall() {
        let plot = Rect::new(0.0, 0.0, 300.0, 240.0);
        let view = View3D { rot_x: 90, height_percent: None, rot_y: 0, depth_percent: 100, right_angle_axes: true, perspective: None };
        let colors = colored_series();
        let mesh = pie_faces(plot, &view, &[1.0, 1.0, 1.0, 1.0], &colors, 0.0);
        let wall = |c: Rgba| shade(c, 0.62);
        assert!(
            !mesh.faces.iter().any(|f| matches!(f, Face::Polygon { fill, .. } if *fill == wall(colors[0]) || *fill == wall(colors[1]))),
            "an overhead view has no exposed side wall"
        );
        let (mut x0, mut x1, mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
        for face in &mesh.faces {
            let Face::Polygon { points, .. } = face else { panic!() };
            for p in points {
                x0 = x0.min(p[0]);
                x1 = x1.max(p[0]);
                y0 = y0.min(p[1]);
                y1 = y1.max(p[1]);
            }
        }
        let (w, h) = (x1 - x0, y1 - y0);
        assert!((w - h).abs() < 1.0, "overhead shows the full disc, got {w} x {h}");
    }

    fn inside_polygon(p: Point, polygon: &[Point]) -> bool {
        let n = polygon.len();
        let mut inside = false;
        let mut j = n - 1;
        for i in 0..n {
            let (a, b) = (polygon[i], polygon[j]);
            if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
                inside = !inside;
            }
            j = i;
        }
        inside
    }

    #[test]
    fn pie_stays_inside_a_small_plot_and_distinguishes_depth() {
        let colors = colored_series();
        let overhead = View3D { rot_x: 90, height_percent: None, rot_y: 0, depth_percent: 100, right_angle_axes: true, perspective: None };
        let small = Rect::new(0.0, 0.0, 10.0, 10.0);
        let mesh = pie_faces(small, &overhead, &[1.0], &colors, 0.0);
        assert!(!mesh.faces.is_empty());
        for face in &mesh.faces {
            let Face::Polygon { points, .. } = face else { panic!() };
            for p in points {
                assert!(p[0] >= -1e-6 && p[0] <= 10.0 + 1e-6 && p[1] >= -1e-6 && p[1] <= 10.0 + 1e-6, "pie point {p:?} leaves a 10x10 plot");
            }
        }
        assert!(pie_faces(Rect::default(), &overhead, &[1.0], &colors, 0.0).faces.is_empty(), "no disc fits a zero plot");

        // The wall thickness follows depth_percent across the whole 20…2000 range.
        let plot = Rect::new(0.0, 0.0, 300.0, 240.0);
        let flat = View3D { rot_x: 0, height_percent: None, rot_y: 0, depth_percent: 100, right_angle_axes: true, perspective: None };
        let with = |depth_percent: u16| pie_faces(plot, &View3D { depth_percent, ..flat }, &[1.0], &colors, 0.0);
        let two_hundred = with(200);
        assert_ne!(two_hundred, with(100));
        assert_ne!(two_hundred, with(1000));
        assert_ne!(with(20), with(2000));
    }

    #[test]
    fn pie_walls_follow_the_elevation_sign() {
        let plot = Rect::new(0.0, 0.0, 300.0, 240.0);
        let colors = colored_series();
        let wall = |c: Rgba| shade(c, 0.62);
        let is_wall = |fill: Rgba| fill == wall(colors[0]) || fill == wall(colors[1]);
        for rot_x in [-30i16, 30] {
            let view = View3D { rot_x, height_percent: None, rot_y: 0, depth_percent: 100, right_angle_axes: true, perspective: None };
            for values in [vec![1.0], vec![1.0, 1.0]] {
                let mesh = pie_faces(plot, &view, &values, &colors, 0.0);
                let tops: Vec<&[Point]> = mesh
                    .faces
                    .iter()
                    .filter_map(|f| match f {
                        Face::Polygon { points, fill, .. } if !is_wall(*fill) => Some(points.as_slice()),
                        _ => None,
                    })
                    .collect();
                let walls: Vec<&[Point]> = mesh
                    .faces
                    .iter()
                    .filter_map(|f| match f {
                        Face::Polygon { points, fill, .. } if is_wall(*fill) => Some(points.as_slice()),
                        _ => None,
                    })
                    .collect();
                assert!(!walls.is_empty(), "rot_x={rot_x} values={values:?}: the near rim shows a wall");
                for w in &walls {
                    let half = w.len() / 2;
                    for p in &w[half..] {
                        assert!(!tops.iter().any(|t| inside_polygon(*p, t)), "rot_x={rot_x} values={values:?}: wall point {p:?} is inside the disc");
                    }
                }
            }
        }
    }

    #[test]
    fn area_categories_line_up_across_unequal_series() {
        let plot = Rect::new(0.0, 0.0, 500.0, 300.0);
        let view = View3D::default();
        let spans = vec![vec![(0.0, 0.5); 5], vec![(0.0, 0.4); 3]];
        let colors = colored_series();
        let shading = Shading::new(None, None);
        let mesh = area_faces(plot, &view, &spans, &colors, shading);
        let [dx, _] = Projection::new(&view, plot).offset();
        for (si, len) in [(0usize, 5usize), (1, 3)] {
            let fill = mix(shading.color(colors[si], FaceKind::Front), [255, 255, 255, 255], 0.05);
            let face = mesh.faces.iter().find(|f| matches!(f, Face::Polygon { fill: f, .. } if *f == fill)).unwrap();
            let Face::Polygon { points, depth, .. } = face else { panic!() };
            for (j, p) in points[..len].iter().enumerate() {
                let u = (p[0] - plot.x - depth * dx) / plot.w;
                assert!((u - (j as f64 + 0.5) / 5.0).abs() < 1e-9, "series {si} category {j} at u={u}");
            }
        }
    }

    #[test]
    fn bevel_highlight_stays_inside_a_narrow_outline() {
        let outline = [[0.0, 0.0], [1.0, 0.0], [1.0, 40.0], [0.0, 40.0]];
        let shape = Shape3D { bevel_top: Some(Bevel::circle()), ..Shape3D::default() };
        let mesh = extrude_outline(&outline, 4.0, Some(&shape), None, [200, 200, 200, 255]);
        let rim: Vec<&Face> = mesh.faces.iter().filter(|f| f.depth() < 0.0).collect();
        assert_eq!(rim.len(), outline.len());
        let mut band = 0.0;
        for face in rim {
            let Face::Polygon { points, .. } = face else { panic!() };
            band += polygon_area(points);
            for p in points {
                assert!(p[0] >= -1e-6 && p[0] <= 1.0 + 1e-6, "highlight vertex {p:?} leaves the 1 pt wide outline");
                assert!(p[1] >= -1e-6 && p[1] <= 40.0 + 1e-6, "highlight vertex {p:?} leaves the outline");
            }
        }
        assert!(band > 4.0, "the thin outline keeps a visible band, got {band}");
    }

    fn polygon_area(points: &[Point]) -> f64 {
        let mut twice = 0.0;
        for i in 0..points.len() {
            let j = (i + 1) % points.len();
            twice += points[i][0] * points[j][1] - points[j][0] * points[i][1];
        }
        twice.abs() / 2.0
    }

    #[test]
    fn bevel_highlight_handles_curves_chamfers_and_closing_points() {
        let shape = Shape3D { bevel_top: Some(Bevel::circle()), ..Shape3D::default() };
        let fill = [200, 200, 200, 255];
        // A flattened circle: dense vertices along the curve are not a narrow neck, so the band
        // keeps its width and stays inside the disc.
        let disc: Vec<Point> = (0..720)
            .map(|i| {
                let t = i as f64 / 720.0 * std::f64::consts::TAU;
                [50.0 + 50.0 * t.cos(), 50.0 * t.sin()]
            })
            .collect();
        let mesh = extrude_outline(&disc, 4.0, Some(&shape), None, fill);
        let rim: Vec<&Face> = mesh.faces.iter().filter(|f| f.depth() < 0.0).collect();
        assert_eq!(rim.len(), disc.len());
        let mut band = 0.0;
        for face in &rim {
            let Face::Polygon { points, .. } = face else { panic!() };
            band += polygon_area(points);
            for p in &points[2..] {
                assert!(point_in_polygon(*p, &disc), "the rim leaves the disc at {p:?}");
            }
        }
        let disc_area = std::f64::consts::PI * 50.0 * 50.0;
        assert!(band > disc_area * 0.03, "the dense curve keeps a visible band: {band} of {disc_area}");

        // A short chamfer keeps its band and stays inside.
        let chamfer = [[0.0, 0.0], [40.0, 0.0], [40.0, 29.0], [39.0, 30.0], [0.0, 30.0]];
        let mesh = extrude_outline(&chamfer, 4.0, Some(&shape), None, fill);
        let rim: Vec<&Face> = mesh.faces.iter().filter(|f| f.depth() < 0.0).collect();
        assert_eq!(rim.len(), chamfer.len());
        let front = mesh.faces.iter().find(|f| f.depth() == 0.0).unwrap();
        let Face::Polygon { points: front_points, .. } = front else { panic!() };
        let band: f64 = rim
            .iter()
            .map(|f| {
                let Face::Polygon { points, .. } = f else { panic!() };
                polygon_area(points)
            })
            .sum();
        assert!(band > polygon_area(front_points) * 0.02, "the chamfered shape keeps a visible band: {band}");

        // A repeated closing point produces the same solid as the closed outline.
        let closed = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0], [0.0, 0.0]];
        let open = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]];
        assert_eq!(extrude_outline(&closed, 4.0, Some(&shape), None, fill), extrude_outline(&open, 4.0, Some(&shape), None, fill));
    }

    #[test]
    fn bevel_highlight_stays_inside_a_concave_outline() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 10.0], [10.0, 10.0], [10.0, 40.0], [0.0, 40.0]];
        let shape = Shape3D { bevel_top: Some(Bevel { width: 2.0, height: 2.0, preset: "circle".into() }), ..Shape3D::default() };
        let mesh = extrude_outline(&outline, 4.0, Some(&shape), None, [200, 200, 200, 255]);
        let rim: Vec<&Face> = mesh.faces.iter().filter(|f| f.depth() < 0.0).collect();
        assert_eq!(rim.len(), outline.len());
        // The L-shaped outline is [0,40]x[0,10] together with [0,10]x[0,40].
        let inside = |p: Point| -> bool {
            let e = 1e-6;
            (p[0] >= -e && p[0] <= 40.0 + e && p[1] >= -e && p[1] <= 10.0 + e) || (p[0] >= -e && p[0] <= 10.0 + e && p[1] >= -e && p[1] <= 40.0 + e)
        };
        let mut band = 0.0;
        for face in &rim {
            let Face::Polygon { points, .. } = face else { panic!() };
            band += polygon_area(points);
            for p in points {
                assert!(inside(*p), "highlight vertex {p:?} leaves the outline");
            }
        }
        let front = mesh.faces.iter().find(|f| f.depth() == 0.0).unwrap();
        let Face::Polygon { points: front_points, .. } = front else { panic!() };
        assert!(band > polygon_area(front_points) * 0.02, "the concave outline keeps a visible band: {band}");
    }

    #[test]
    fn bevel_highlight_edges_stay_inside_a_spiky_outline() {
        let outline = [[1.0, 0.0], [2.0, 4.0], [-2.0, 14.0], [-3.0, -12.0], [1.0, -1.0], [6.0, -5.0], [13.0, -5.0]];
        let shape = Shape3D { bevel_top: Some(Bevel::circle()), ..Shape3D::default() };
        let mesh = extrude_outline(&outline, 4.0, Some(&shape), None, [200, 200, 200, 255]);
        let rim: Vec<&Face> = mesh.faces.iter().filter(|f| f.depth() < 0.0).collect();
        assert_eq!(rim.len(), outline.len());
        let mut band = 0.0;
        for (i, face) in rim.iter().enumerate() {
            let Face::Polygon { points, .. } = face else { panic!() };
            let j = (i + 1) % outline.len();
            band += polygon_area(points);
            // No edge of the band quad may cross outside the outline: not the rim edge, and not
            // the two connectors from the outline's corners.
            assert!(!segment_leaves(&outline, points[2], points[3]), "rim edge {i} leaves the outline");
            assert!(!segment_leaves(&outline, outline[i], points[3]), "connector {i} leaves the outline");
            assert!(!segment_leaves(&outline, outline[j], points[2]), "connector {j} leaves the outline");
            let centre = [
                (points[0][0] + points[1][0] + points[2][0] + points[3][0]) / 4.0,
                (points[0][1] + points[1][1] + points[2][1] + points[3][1]) / 4.0,
            ];
            assert!(point_in_polygon(centre, &outline), "bevel quad {i} centre leaves the outline");
        }
        let front = mesh.faces.iter().find(|f| f.depth() == 0.0).unwrap();
        let Face::Polygon { points: front_points, .. } = front else { panic!() };
        assert!(band > polygon_area(front_points) * 0.02, "the spiky outline keeps a visible band: {band}");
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
