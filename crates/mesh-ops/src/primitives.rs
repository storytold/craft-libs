//! Built-in meshes with clean, non-overlapping UVs: material ball, sphere, (rounded) cube,
//! cylinder, torus and plane. Y is up; triangles are counter-clockwise seen from outside.

use std::f32::consts::{PI, TAU};

use glam::{DVec2, Vec2, Vec3};

use crate::mesh::{Mesh, SubMesh};
use crate::{GeomError, Result};

/// A UV-space rectangle: origin and size.
#[derive(Clone, Copy, Debug)]
struct UvRect {
    o: Vec2,
    s: Vec2,
}

impl UvRect {
    const FULL: UvRect = UvRect { o: Vec2::ZERO, s: Vec2::ONE };
    fn map(&self, u: f32, v: f32) -> Vec2 {
        self.o + self.s * Vec2::new(u, v)
    }
    fn inset(&self, m: f32) -> UvRect {
        UvRect { o: self.o + Vec2::splat(m), s: self.s - Vec2::splat(2.0 * m) }
    }
}

#[derive(Default)]
struct Builder {
    p: Vec<Vec3>,
    n: Vec<Vec3>,
    uv: Vec<Vec2>,
    idx: Vec<u32>,
    /// Per triangle: its [`Mesh::diagonals`] bits.
    diag: Vec<u8>,
}

impl Builder {
    fn vert(&mut self, p: Vec3, n: Vec3, uv: Vec2) -> u32 {
        self.p.push(p);
        self.n.push(n.try_normalize().unwrap_or(Vec3::Y));
        self.uv.push(uv);
        (self.p.len() - 1) as u32
    }

    /// A grid of (rows+1)×(cols+1) vertices from `f(row, col)`, rows going "down" the texture.
    fn grid(&mut self, rows: usize, cols: usize, mut f: impl FnMut(usize, usize) -> (Vec3, Vec3, Vec2)) {
        let base = self.p.len() as u32;
        for i in 0..=rows {
            for j in 0..=cols {
                let (p, n, uv) = f(i, j);
                self.vert(p, n, uv);
            }
        }
        let w = (cols + 1) as u32;
        for i in 0..rows as u32 {
            for j in 0..cols as u32 {
                let a = base + i * w + j;
                let (b, c, d) = (a + 1, a + w, a + w + 1);
                self.idx.extend_from_slice(&[a, c, d, a, d, b]);
                // Edge d-a of the first triangle and a-d of the second split the quad.
                self.diag.extend_from_slice(&[0b100, 0b001]);
            }
        }
    }

    /// The mesh of one material, with tangents.
    fn finish(self, material: &str) -> Mesh {
        let mut m = self.into_mesh(material);
        m.compute_tangents();
        m
    }

    /// The mesh of one material, without tangents.
    fn into_mesh(self, material: &str) -> Mesh {
        let count = self.idx.len() as u32;
        Mesh {
            positions: self.p,
            normals: self.n,
            uvs: self.uv,
            indices: self.idx,
            submeshes: vec![SubMesh { name: material.into(), material: 0, start: 0, count }],
            materials: vec![material.into()],
            diagonals: self.diag,
            ..Mesh::default()
        }
    }
}

/// A UV sphere of `radius` centered at the origin. The seam endpoints have identical positions
/// at each ring. Vertices at each pole share one position. Each vertex's tangent points along its
/// column's direction of increasing U around the vertical axis.
pub fn sphere(radius: f32, segments: usize, rings: usize) -> Mesh {
    let (segs, rings) = (segments.max(3), rings.max(2));
    let mut b = Builder::default();
    sphere_into(&mut b, Vec3::ZERO, radius, segs, rings, UvRect::FULL);
    let mut m = b.into_mesh("Sphere");
    // The pole rows' collapsed triangles make the general tangent pass scan every corner
    m.tangents = (0..m.positions.len())
        .map(|index| {
            let phi = sphere_column_angle(index % (segs + 1), segs);
            Vec3::new(-phi.sin(), 0.0, -phi.cos()).extend(1.0)
        })
        .collect();
    m
}

/// The longitude of grid column `j` of a sphere with `segs` segments; the last column repeats the
/// first column's angle.
fn sphere_column_angle(j: usize, segs: usize) -> f32 {
    if j == segs { PI * 1.5 } else { j as f32 / segs as f32 * TAU + PI * 1.5 }
}

fn sphere_into(b: &mut Builder, center: Vec3, radius: f32, segs: usize, rings: usize, r: UvRect) {
    b.grid(rings, segs, |i, j| {
        let (u, v) = (j as f32 / segs as f32, i as f32 / rings as f32);
        let (theta, phi) = (v * PI, sphere_column_angle(j, segs));
        let n = if i == 0 {
            Vec3::Y
        } else if i == rings {
            -Vec3::Y
        } else {
            Vec3::new(theta.sin() * phi.cos(), theta.cos(), -theta.sin() * phi.sin())
        };
        (center + n * radius, n, r.map(u, v))
    });
}

/// A box with rounded edges (`bevel` = edge radius; 0 gives a plain cube). Faces are laid out
/// in a 3×2 UV atlas.
/// Each half extent must be finite and positive, and its doubled value must be finite.
/// `bevel` must be finite and between zero and 95% of the smallest half extent.
pub fn rounded_box(half: Vec3, bevel: f32) -> Result<Mesh> {
    if !half.is_finite() || !half.cmpgt(Vec3::ZERO).all() || !(half * 2.0).is_finite() {
        return Err(GeomError::Invalid("box half extents must be positive and finite, with finite doubled extents".into()));
    }
    if !bevel.is_finite() || bevel < 0.0 || bevel > half.min_element() * 0.95 {
        return Err(GeomError::Invalid("box bevel must be finite and between zero and 95% of the smallest half extent".into()));
    }
    let mut b = Builder::default();
    rounded_box_into(&mut b, Vec3::ZERO, half, bevel, UvRect::FULL);
    Ok(b.finish("Box"))
}

/// The cube primitive (sharp edges). `size` must be finite and have a finite positive half extent.
pub fn cube(size: f32) -> Result<Mesh> {
    let mut m = rounded_box(Vec3::splat(size * 0.5), 0.0)?;
    m.materials = vec!["Cube".into()];
    if let Some(s) = m.submeshes.first_mut() {
        s.name = "Cube".into();
    }
    Ok(m)
}

fn rounded_box_into(b: &mut Builder, center: Vec3, half: Vec3, bevel: f32, r: UvRect) {
    let bevel = bevel.clamp(0.0, half.min_element() * 0.95);
    // (normal, U = right, V = down) per face, seen from outside.
    let faces = [
        (Vec3::Z, Vec3::X, -Vec3::Y),
        (Vec3::X, -Vec3::Z, -Vec3::Y),
        (-Vec3::Z, -Vec3::X, -Vec3::Y),
        (-Vec3::X, Vec3::Z, -Vec3::Y),
        (Vec3::Y, Vec3::X, Vec3::Z),
        (-Vec3::Y, Vec3::X, -Vec3::Z),
    ];
    let (kb, kc) = if bevel > 0.0 { (6usize, 10usize) } else { (0, 12) };
    // Coordinates along one face axis from -h to h, dense in the bevels.
    let coords = |h: f32| -> Vec<f32> {
        let inner = h - bevel;
        let mut v = Vec::new();
        for i in 0..kb {
            v.push(-h + bevel * (i as f32 / kb as f32));
        }
        for i in 0..=kc {
            v.push(inner * (2.0 * (i as f32 / kc as f32) - 1.0));
        }
        for i in 1..=kb {
            v.push(if i == kb { h } else { inner + bevel * (i as f32 / kb as f32) });
        }
        for i in 0..v.len() / 2 {
            v[i] = -v[v.len() - 1 - i];
        }
        v
    };
    let inner = half - Vec3::splat(bevel);
    for (f, (n, u, v)) in faces.iter().enumerate() {
        let cell = UvRect { o: r.map((f % 3) as f32 / 3.0, (f / 3) as f32 / 2.0), s: r.s * Vec2::new(1.0 / 3.0, 0.5) }.inset(0.01 * r.s.x);
        let (hu, hv, hn) = ((*u * half).abs().max_element(), (*v * half).abs().max_element(), (*n * half).abs().max_element());
        let (cu, cv) = (coords(hu), coords(hv));
        let (cols, rows) = (cu.len() - 1, cv.len() - 1);
        b.grid(rows, cols, |i, j| {
            let (a, c) = (cu[j], cv[i]);
            let q = *n * hn + *u * a + *v * c;
            let clamped = q.clamp(-inner, inner);
            let dir = (q - clamped).as_dvec3().try_normalize().map(|v| v.as_vec3()).unwrap_or(*n);
            let p = if bevel > 0.0 { clamped + dir * bevel } else { q };
            let nn = if bevel > 0.0 { dir } else { *n };
            (center + p, nn, cell.map((a + hu) / (2.0 * hu), (c + hv) / (2.0 * hv)))
        });
    }
}

/// Surface of revolution of a profile `(radius, y)` listed top → bottom, mapped into `r`
/// (u around, v down the profile by arc length).
fn lathe_into(b: &mut Builder, center: Vec3, profile: &[(f32, f32)], segs: usize, r: UvRect) {
    if profile.len() < 2 {
        return;
    }
    let mut len = vec![0.0f64];
    for w in profile.windows(2) {
        let d = DVec2::new(f64::from(w[1].0) - f64::from(w[0].0), f64::from(w[1].1) - f64::from(w[0].1)).length();
        len.push(len.last().copied().unwrap_or(0.0) + d);
    }
    let total = len.last().copied().filter(|total| *total > 0.0).unwrap_or(1.0);
    let rows = profile.len() - 1;
    b.grid(rows, segs, |i, j| {
        let (rad, y) = profile[i];
        // Profile tangent (downwards) → outward normal in the (r, y) plane.
        let prev = profile[i.saturating_sub(1)];
        let next = profile[(i + 1).min(rows)];
        let t = DVec2::new(f64::from(next.0) - f64::from(prev.0), f64::from(next.1) - f64::from(prev.1))
            .try_normalize()
            .map(|t| t.as_vec2())
            .unwrap_or(Vec2::NEG_Y);
        let n2 = Vec2::new(-t.y, t.x);
        let u = j as f32 / segs as f32;
        let dir = circle_sample(j, segs);
        let p = center + dir * rad + Vec3::Y * y;
        let n = dir * n2.x + Vec3::Y * n2.y;
        (p, n, r.map(u, (len[i] / total) as f32))
    });
}

/// [`preview_orb`]: half-size of the cube that cuts the unit sphere flat (each face rim is the
/// circle where they meet).
const ORB_CUT: f32 = 0.8;
/// [`preview_orb`] domed panels: where the valley sits, as a fraction of the face rim radius.
const ORB_PANEL_VALLEY: f32 = 0.88;

/// The preview orb of the smart mask and smart material previews: a sphere cut flat by a cube on six sides, on a thin round base
/// Each feature gives one kind of mask something to show: sharp face rims (edges), a softly
/// blended left face (soft edges), domed panels inside the front, left and top faces whose valleys
/// hold dirt (cavities), a slot around the middle (cavity), the base (thin part, the seam where it
/// meets the body) and plain rounded corners (gradients). Faces +Z (front), -X (left) and +Y (top)
/// carry the panels, so the shape is made to be seen from the front left, slightly from above.
/// The body takes the top 79 % of the UV square, the base the bottom 19 %.
/// The body's seam endpoints have identical positions and normals at each row, and the vertices at
/// each pole share one position and normal.
pub fn preview_orb() -> Mesh {
    // Grid rows (columns: twice as many); fewer blur the panel walls, more cost bake time
    const ROWS: usize = 300;
    const BODY_UV_HEIGHT: f32 = 0.79;
    const BASE_UV: UvRect = UvRect { o: Vec2::new(0.0, 0.81), s: Vec2::new(1.0, 0.19) };
    const BASE_RADIUS: f32 = 0.95;
    const BASE_HALF_HEIGHT: f32 = 0.025;
    const BASE_Y: f32 = -0.6;
    const BASE_RIM_STEPS: usize = 12;
    const BASE_SEGMENTS: usize = 256;

    let mut b = Builder::default();
    b.grid(ROWS, ROWS * 2, |i, j| {
        let (u, v) = (j as f32 / (ROWS * 2) as f32, i as f32 / ROWS as f32);
        let (theta, phi) = (v * PI, if j == ROWS * 2 { PI * 1.5 } else { u * TAU + PI * 1.5 });
        let dir = if i == 0 {
            Vec3::Y
        } else if i == ROWS {
            -Vec3::Y
        } else {
            Vec3::new(theta.sin() * phi.cos(), theta.cos(), -theta.sin() * phi.sin())
        };
        (dir * preview_orb_radius(dir), dir, Vec2::new(u, v * BODY_UV_HEIGHT))
    });
    let body_width = ROWS * 2 + 1;

    // Base: a thin disc with a rounded rim (a half circle from its top face to its bottom face)
    let mut profile = vec![(0.0, BASE_HALF_HEIGHT)];
    for k in 0..=BASE_RIM_STEPS {
        let a = k as f32 / BASE_RIM_STEPS as f32 * PI;
        profile.push((BASE_RADIUS - BASE_HALF_HEIGHT + BASE_HALF_HEIGHT * a.sin(), BASE_HALF_HEIGHT * a.cos()));
    }
    profile.push((0.0, -BASE_HALF_HEIGHT));
    lathe_into(&mut b, Vec3::Y * BASE_Y, &profile, BASE_SEGMENTS, BASE_UV);

    let mut m = b.into_mesh("Preview");
    // Normals from the triangles: the panel walls are too steep for the sphere's directions
    m.compute_normals();
    // Each seam row's two vertices, and each pole's vertices, take the sum of their one-sided normals
    for row in 0..=ROWS {
        let columns = if row == 0 || row == ROWS { (0..body_width).collect::<Vec<_>>() } else { vec![0, body_width - 1] };
        let indices: Vec<usize> = columns.into_iter().map(|column| row * body_width + column).collect();
        let joined = indices.iter().filter_map(|&index| m.normals.get(index)).copied().sum::<Vec3>().try_normalize().unwrap_or(Vec3::Y);
        for index in indices {
            if let Some(normal) = m.normals.get_mut(index) {
                *normal = joined;
            }
        }
    }
    // Body and base both run U around the vertical axis, at a constant rate per grid column. The
    // base is a surface of revolution, so its tangent is the direction around the axis (a fraction
    // of the cost of the general tangent pass on this many triangles). The body's radius changes
    // with longitude, so its tangent is the central difference of its positions along a grid row;
    // both seam columns use the columns on either side of the seam. The pole rows, where the row
    // has no length, use the direction around the axis. A vertex on the axis (a pole, a base
    // centre) has none of its own and takes that of its column's vertex on the ring beside it.
    let cols = ROWS * 2;
    let body_vertices = (ROWS + 1) * (cols + 1);
    let ring = |k: usize| m.positions.get(k).and_then(|p| Vec3::new(p.z, 0.0, -p.x).try_normalize());
    let around = |k: usize| {
        let (first, width) = if k < body_vertices { (0, cols + 1) } else { (body_vertices, BASE_SEGMENTS + 1) };
        let beside = if k < first + width { k + width } else { k - width };
        ring(k).or_else(|| ring(beside)).unwrap_or(Vec3::X)
    };
    m.tangents = m
        .normals
        .iter()
        .enumerate()
        .map(|(k, n)| {
            let (i, j) = (k / (cols + 1), k % (cols + 1));
            let along_u = if k < body_vertices && i > 0 && i < ROWS {
                let (prev, next) = if j == 0 || j == cols { (cols - 1, 1) } else { (j - 1, j + 1) };
                let row = i * (cols + 1);
                m.positions[row + next] - m.positions[row + prev]
            } else {
                around(k)
            };
            (along_u - *n * n.dot(along_u))
                .try_normalize()
                .or_else(|| (around(k) - *n * n.dot(around(k))).try_normalize())
                .unwrap_or_else(|| n.any_orthonormal_vector())
                .extend(1.0)
        })
        .collect();
    m
}

/// Distance from the centre of the [`preview_orb`] body along unit direction `d`.
fn preview_orb_radius(d: Vec3) -> f32 {
    // Rim blends: the sharp faces, and the softly blended left face
    const SHARP_BLEND: f32 = 0.035;
    const SOFT_BLEND: f32 = 0.18;
    // Domed panels: valley depth below the face, dome rise past it; the left panel is smaller
    const PANEL_DEPTH: f32 = 0.11;
    const PANEL_BULGE: f32 = 0.04;
    const LEFT_PANEL_SCALE: f32 = 0.9;
    // Slot around the middle: centre height, half-width, edge rounding, depth; it fades out over
    // this fraction of the left panel's rim
    const SLOT_Y: f32 = -0.03;
    const SLOT_HALF_WIDTH: f32 = 0.05;
    const SLOT_ROUNDING: f32 = 0.015;
    const SLOT_DEPTH: f32 = 0.12;
    const SLOT_FADE: f32 = 0.04;

    let rim = (1.0 - ORB_CUT * ORB_CUT).sqrt() / ORB_CUT;
    let smooth = |a: f32, b: f32, x: f32| {
        let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    // Polynomial smooth minimum with blend radius k
    let smin = |a: f32, b: f32, k: f32| {
        let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
        b + (a - b) * h - k * h * (1.0 - h)
    };
    // Domed panel at `rho` (radius in face units) inside a face of rim `rim`: a steep wall from
    // the rim into a valley, then a dome rising slightly past the face over the middle
    let panel = |rho: f32, rim: f32| {
        let valley = rim * ORB_PANEL_VALLEY;
        if rho < valley {
            PANEL_BULGE - (PANEL_BULGE + PANEL_DEPTH) * (rho / valley).powi(3)
        } else {
            -PANEL_DEPTH * (1.0 - ((rho - valley) / (rim - valley)).min(1.0))
        }
    };
    let face_rho = |along: f32, u: f32, v: f32| (u * u + v * v).sqrt() / along.max(1e-3);

    // The cut: sharp rims except the softly blended left face
    let mut radius = 1.0f32;
    for (along, blend) in [(d.x, SHARP_BLEND), (-d.x, SOFT_BLEND), (d.y, SHARP_BLEND), (-d.y, SHARP_BLEND), (d.z, SHARP_BLEND), (-d.z, SHARP_BLEND)] {
        // Directions facing away from a face stay on the sphere (9 = far past it)
        let to_face = if along > 1e-3 { ORB_CUT / along } else { 9.0 };
        radius = smin(radius, to_face, blend);
    }

    let a = d.abs();
    let left_rim = rim * LEFT_PANEL_SCALE;
    let mut relief = 0.0;
    if d.z > 0.0 && a.z >= a.x && a.z >= a.y {
        relief += panel(face_rho(d.z, d.x, d.y), rim);
    }
    if d.x < 0.0 && a.x >= a.y && a.x >= a.z {
        relief += panel(face_rho(-d.x, d.y, d.z), left_rim);
    }
    if d.y > 0.0 && a.y >= a.x && a.y >= a.z {
        relief += panel(face_rho(d.y, d.x, d.z), rim);
    }

    // Slot around the middle, stopping at the left panel
    let in_left_panel =
        if d.x < 0.0 { 1.0 - smooth(left_rim * (1.0 - SLOT_FADE), left_rim * (1.0 + SLOT_FADE), face_rho(-d.x, d.y, d.z)) } else { 0.0 };
    let slot_band = 1.0 - smooth(SLOT_HALF_WIDTH - SLOT_ROUNDING, SLOT_HALF_WIDTH + SLOT_ROUNDING, (d.y - SLOT_Y).abs());
    relief -= SLOT_DEPTH * slot_band * (1.0 - in_left_panel);

    radius + relief
}

fn circle_sample(column: usize, segments: usize) -> Vec3 {
    let angle = if column == segments { PI * 1.5 } else { column as f32 / segments as f32 * TAU + PI * 1.5 };
    Vec3::new(angle.cos(), 0.0, -angle.sin())
}

/// A flat disk facing up (+Y) or down, with planar UVs inside `r`.
fn disk_into(b: &mut Builder, center: Vec3, radius: f32, up: bool, segs: usize, r: UvRect) {
    let n = if up { Vec3::Y } else { Vec3::NEG_Y };
    let c = b.vert(center, n, r.map(0.5, 0.5));
    let first = b.p.len() as u32;
    for j in 0..segs {
        let sample = circle_sample(j, segs);
        let (x, z) = (sample.x, sample.z);
        // Top view: +X right, +Z down the texture; bottom view mirrors X.
        let uv = if up { r.map(0.5 + x * 0.5, 0.5 + z * 0.5) } else { r.map(0.5 + x * 0.5, 0.5 - z * 0.5) };
        b.vert(center + Vec3::new(x, 0.0, z) * radius, n, uv);
    }
    for j in 0..segs as u32 {
        let (a, bb) = (first + j, first + (j + 1) % segs as u32);
        if up {
            b.idx.extend_from_slice(&[c, a, bb]);
        } else {
            b.idx.extend_from_slice(&[c, bb, a]);
        }
        b.diag.push(0);
    }
}

/// A capped cylinder along Y.
pub fn cylinder(radius: f32, height: f32, segs: usize) -> Mesh {
    let mut b = Builder::default();
    let h = height * 0.5;
    lathe_into(&mut b, Vec3::ZERO, &[(radius, h), (radius, -h)], segs.max(3), UvRect { o: Vec2::ZERO, s: Vec2::new(1.0, 0.5) }.inset(0.01));
    disk_into(&mut b, Vec3::Y * h, radius, true, segs.max(3), UvRect { o: Vec2::new(0.0, 0.5), s: Vec2::splat(0.5) }.inset(0.01));
    disk_into(&mut b, -Vec3::Y * h, radius, false, segs.max(3), UvRect { o: Vec2::new(0.5, 0.5), s: Vec2::splat(0.5) }.inset(0.01));
    b.finish("Cylinder")
}

/// A torus around Y.
pub fn torus(major: f32, minor: f32, segs: usize, sides: usize) -> Mesh {
    let mut b = Builder::default();
    let (segs, sides) = (segs.max(3), sides.max(3));
    b.grid(sides, segs, |i, j| {
        let (u, v) = (j as f32 / segs as f32, i as f32 / sides as f32);
        let phi = if j == segs { PI * 1.5 } else { u * TAU + PI * 1.5 };
        let theta = if i == sides { 0.0 } else { v * TAU };
        let dir = Vec3::new(phi.cos(), 0.0, -phi.sin());
        let n = dir * theta.cos() - Vec3::Y * theta.sin();
        (dir * major + n * minor, n, Vec2::new(u, v))
    });
    b.finish("Torus")
}

/// A subdivided plane facing +Y.
pub fn plane(size: f32, subdivisions: usize) -> Mesh {
    let mut b = Builder::default();
    let s = subdivisions.max(1);
    b.grid(s, s, |i, j| {
        let (u, v) = (j as f32 / s as f32, i as f32 / s as f32);
        (Vec3::new((u - 0.5) * size, 0.0, (v - 0.5) * size), Vec3::Y, Vec2::new(u, v))
    });
    b.finish("Plane")
}

/// Segments or rings along one direction of a [`try_shape`] shape.
pub const MAX_SHAPE_SEGMENTS: usize = 2_048;

/// The shapes of [`try_shape`]: each face or surface maps to the whole UV square, and the
/// shapes are centered on the origin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShapeKind {
    /// A box of `size` (width along X, height along Y, depth along Z).
    #[default]
    Cuboid,
    /// A UV sphere of `radius`, `segments` around and `rings` from pole to pole.
    Sphere,
    /// A rectangle of `size[0]` × `size[1]` in the XY plane, facing +Z.
    Plane,
    /// A ring torus around Y: `radius` from the center to the middle of the tube, `tube` the
    /// tube's radius, `segments` around the ring and `rings` around the tube.
    Torus,
    /// A cone along Y with its apex up and its base capped: base `radius`, `height` and
    /// `segments` around.
    Cone,
    /// A cylinder along Y with both ends capped: `radius`, `height` and `segments` around.
    Cylinder,
}

impl ShapeKind {
    pub const ALL: [ShapeKind; 6] = [ShapeKind::Cuboid, ShapeKind::Sphere, ShapeKind::Plane, ShapeKind::Torus, ShapeKind::Cone, ShapeKind::Cylinder];

    /// The name of the shape's material.
    fn name(self) -> &'static str {
        match self {
            ShapeKind::Cuboid => "Cuboid",
            ShapeKind::Sphere => "Sphere",
            ShapeKind::Plane => "Plane",
            ShapeKind::Torus => "Torus",
            ShapeKind::Cone => "Cone",
            ShapeKind::Cylinder => "Cylinder",
        }
    }
}

/// Dimensions and tessellation of a [`ShapeKind`]. Each shape reads only the fields its variant
/// names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeParams {
    /// Width, height and depth of a cuboid; width and height of a plane.
    pub size: [f32; 3],
    /// Radius of a sphere, cone or cylinder; ring radius of a torus.
    pub radius: f32,
    /// Tube radius of a torus.
    pub tube: f32,
    /// Height of a cone or cylinder.
    pub height: f32,
    /// Segments around: 3 or more.
    pub segments: usize,
    /// Rings of a sphere (2 or more) or sides of a torus's tube (3 or more).
    pub rings: usize,
}

impl Default for ShapeParams {
    fn default() -> Self {
        ShapeParams { size: [300.0; 3], radius: 150.0, tube: 50.0, height: 300.0, segments: 48, rings: 24 }
    }
}

/// A [`ShapeKind`] built from `p`, with normals, UVs and tangents. Y is up and triangles are
/// counterclockwise seen from outside.
///
/// Errors: `Invalid` for a size, radius, tube or height the shape reads that is not finite and
/// positive, a size or height whose half is 0 in `f32`, a torus tube that is not smaller than
/// its radius, a torus tube so thin next to its radius that its cross-section rounds flat in
/// `f32`, coordinates that overflow `f32`, a segment or ring count the shape reads that is under
/// its minimum or over [`MAX_SHAPE_SEGMENTS`], and a shape so small that a triangle rounds to no
/// area, or turns against its vertex normals, in `f32`.
pub fn try_shape(kind: ShapeKind, p: &ShapeParams) -> Result<Mesh> {
    try_shape_with(kind, p, ShapeOptions::default())
}

/// What [`try_shape_with`] builds and accepts. The default is what [`try_shape`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeOptions {
    no_tangents: bool,
    degenerate: bool,
}

impl ShapeOptions {
    /// Leaves [`Mesh::tangents`] empty. Computing them takes most of the time a shape takes.
    /// [`Mesh::validate`] rejects a mesh without tangents.
    #[must_use]
    pub fn without_tangents(self) -> ShapeOptions {
        ShapeOptions { no_tangents: true, ..self }
    }

    /// Accepts sizes, radii, tubes and heights of 0, a torus tube of any size, and shapes with
    /// triangles that round to no area or turn over in `f32`. The surface of a torus whose tube is
    /// larger than its radius passes through itself, and its triangles inside the overlap face
    /// against their normals.
    #[must_use]
    pub fn allow_degenerate(self) -> ShapeOptions {
        ShapeOptions { degenerate: true, ..self }
    }

    /// `value` when it is finite and greater than 0, or 0 where that is accepted.
    fn size(self, what: &str, value: f32) -> Result<f32> {
        if self.degenerate && value == 0.0 { Ok(0.0) } else { positive(what, value) }
    }

    /// Half of a size, which may be 0 where that is accepted.
    fn half(self, what: &str, value: f32) -> Result<f32> {
        if self.degenerate { Ok(self.size(what, value)? * 0.5) } else { half(what, value) }
    }
}

/// [`try_shape`] with `options` that leave out tangents or accept degenerate shapes. Positions,
/// normals, UVs and triangles do not depend on the options.
///
/// Errors: those of [`try_shape`], except for the shapes [`ShapeOptions::allow_degenerate`]
/// accepts.
pub fn try_shape_with(kind: ShapeKind, p: &ShapeParams, options: ShapeOptions) -> Result<Mesh> {
    let mut b = Builder::default();
    let segs = || shape_segments("shape segments", p.segments, 3);
    let rings = |min| shape_segments("shape rings", p.rings, min);
    let (size, half) = (|what, value| options.size(what, value), |what, value| options.half(what, value));
    match kind {
        ShapeKind::Cuboid => {
            let half = Vec3::new(half("cuboid width", p.size[0])?, half("cuboid height", p.size[1])?, half("cuboid depth", p.size[2])?);
            cuboid_into(&mut b, half);
        }
        ShapeKind::Plane => plane_into(&mut b, half("plane width", p.size[0])?, half("plane height", p.size[1])?),
        ShapeKind::Sphere => uv_sphere_into(&mut b, size("sphere radius", p.radius)?, segs()?, rings(2)?),
        ShapeKind::Torus => {
            let (radius, tube) = (size("torus radius", p.radius)?, size("torus tube", p.tube)?);
            if tube >= radius && !options.degenerate {
                return Err(GeomError::Invalid(format!("torus tube {tube} is not smaller than its radius {radius}")));
            }
            let (segs, rings) = (segs()?, rings(3)?);
            ring_torus_into(&mut b, radius, tube, segs, rings);
            if !options.degenerate {
                b.check_tube(0, segs, rings)?;
            }
        }
        ShapeKind::Cone | ShapeKind::Cylinder => {
            let (radius, half_height) = (size("shape radius", p.radius)?, half("shape height", p.height)?);
            capped_into(&mut b, kind == ShapeKind::Cone, radius, half_height, segs()?);
        }
    }
    // A finite size near f32::MAX can overflow where the builders add or scale coordinates.
    if !(b.p.iter().all(|p| p.is_finite()) && b.n.iter().all(|n| n.is_finite()) && b.uv.iter().all(|uv| uv.is_finite())) {
        return Err(GeomError::Invalid(format!("{} coordinates overflow f32", kind.name())));
    }
    // Every triangle the builders emit has area and faces the way its vertex normals point, so a
    // stored triangle without area (repeated or collinear corners) or facing against its normals
    // means the size rounded the shape together or turned it over in f32.
    if !options.degenerate && b.has_degenerate_triangle() {
        return Err(GeomError::Invalid(format!("{} too small: a triangle rounds to no area or turns over in f32", kind.name())));
    }
    Ok(if options.no_tangents { b.into_mesh(kind.name()) } else { b.finish(kind.name()) })
}

/// `value` when it is finite and greater than zero.
fn positive(what: &str, value: f32) -> Result<f32> {
    if value.is_finite() && value > 0.0 { Ok(value) } else { Err(GeomError::Invalid(format!("{what} {value} is not a finite positive number"))) }
}

/// Half of a finite positive size, when the half is still greater than 0.
fn half(what: &str, value: f32) -> Result<f32> {
    let h = positive(what, value)? * 0.5;
    if h > 0.0 { Ok(h) } else { Err(GeomError::Invalid(format!("{what} {value} has no half greater than 0 in f32"))) }
}

/// `count`, when it is from `min` to [`MAX_SHAPE_SEGMENTS`].
fn shape_segments(what: &str, count: usize, min: usize) -> Result<usize> {
    if (min..=MAX_SHAPE_SEGMENTS).contains(&count) {
        Ok(count)
    } else {
        Err(GeomError::Invalid(format!("{what} {count} is outside {min}..={MAX_SHAPE_SEGMENTS}")))
    }
}

impl Builder {
    /// An `Invalid` error when the cross-section of a torus is no longer a convex polygon once
    /// its points are rounded to `f32`, as when the tube is so thin next to the radius that the
    /// tube's points round onto one line and the surface folds flat: two consecutive points that
    /// round together, a turn the other way, a straight run that doubles back, or a cross-section
    /// with no area. Points that round onto a straight run going one way are accepted. The cross-section is the
    /// first column of the vertex grid at `base`, whose rows hold `columns + 1` vertices: `count`
    /// vertices that lie in the YZ plane with Z the signed distance from the axis.
    fn check_tube(&self, base: usize, columns: usize, count: usize) -> Result<()> {
        if count < 3 {
            return Ok(());
        }
        let stride = columns.saturating_add(1);
        let q = |k: usize| self.p.get(base + (k % count) * stride).map(|v| DVec2::new(f64::from(v.z), f64::from(v.y)));
        // (turn, whether the step keeps going forward) at each point.
        let step = |k: usize| match (q(k), q(k + 1), q(k + 2)) {
            (Some(a), Some(b), Some(c)) if a != b && b != c => {
                let turn = (b - a).perp_dot(c - b);
                (turn, turn != 0.0 || (b - a).dot(c - b) > 0.0)
            }
            _ => (0.0, false),
        };
        let from_first = |k: usize| Some(q(k)? - q(0)?);
        let area: f64 = (0..count).filter_map(|k| Some(from_first(k)?.perp_dot(from_first(k + 1)?))).sum();
        let convex = |sign: f64| (0..count).all(|k| step(k).1 && step(k).0 * sign >= 0.0);
        if area != 0.0 && convex(area.signum()) {
            Ok(())
        } else {
            Err(GeomError::Invalid("torus tube too thin for its radius: its cross-section rounds flat in f32".into()))
        }
    }

    /// Whether a triangle has no area or faces against the sum of its corner normals.
    fn has_degenerate_triangle(&self) -> bool {
        self.idx.as_chunks::<3>().0.iter().any(|t| {
            let corner = |k: usize| self.p.get(t[k] as usize).copied().zip(self.n.get(t[k] as usize).copied());
            match [corner(0), corner(1), corner(2)] {
                [Some((a, na)), Some((c, nc)), Some((d, nd))] => crate::mesh::face_cross(a, c, d).dot((na + nc + nd).as_dvec3()) <= 0.0,
                _ => true,
            }
        })
    }

    fn tri(&mut self, a: u32, b: u32, c: u32) {
        self.idx.extend_from_slice(&[a, b, c]);
        self.diag.push(0);
    }

    /// Two triangles `a`-`b`-`c` and `a`-`c`-`d`, with the diagonal `a`-`c` hidden.
    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.idx.extend_from_slice(&[a, b, c, a, c, d]);
        self.diag.extend_from_slice(&[0b100, 0b001]);
    }
}

fn cuboid_into(b: &mut Builder, half: Vec3) {
    // (normal, u axis, v axis) per face, v running down the texture.
    let faces = [
        (Vec3::Z, Vec3::X, -Vec3::Y),
        (-Vec3::Z, -Vec3::X, -Vec3::Y),
        (Vec3::X, -Vec3::Z, -Vec3::Y),
        (-Vec3::X, Vec3::Z, -Vec3::Y),
        (Vec3::Y, Vec3::X, Vec3::Z),
        (-Vec3::Y, Vec3::X, -Vec3::Z),
    ];
    for (n, u, v) in faces {
        let c = |su: f32, sv: f32| (n + u * su + v * sv) * half;
        let i0 = b.vert(c(-1.0, -1.0), n, Vec2::new(0.0, 0.0));
        let i1 = b.vert(c(1.0, -1.0), n, Vec2::new(1.0, 0.0));
        let i2 = b.vert(c(1.0, 1.0), n, Vec2::new(1.0, 1.0));
        let i3 = b.vert(c(-1.0, 1.0), n, Vec2::new(0.0, 1.0));
        b.quad(i0, i3, i2, i1);
    }
}

fn plane_into(b: &mut Builder, w: f32, h: f32) {
    let i0 = b.vert(Vec3::new(-w, h, 0.0), Vec3::Z, Vec2::new(0.0, 0.0));
    let i1 = b.vert(Vec3::new(w, h, 0.0), Vec3::Z, Vec2::new(1.0, 0.0));
    let i2 = b.vert(Vec3::new(w, -h, 0.0), Vec3::Z, Vec2::new(1.0, 1.0));
    let i3 = b.vert(Vec3::new(-w, -h, 0.0), Vec3::Z, Vec2::new(0.0, 1.0));
    b.quad(i0, i3, i2, i1);
}

/// A sphere whose poles are exact, with one triangle per segment in the rows at the poles.
fn uv_sphere_into(b: &mut Builder, r: f32, seg: usize, rings: usize) {
    let base = b.p.len() as u32;
    for j in 0..=rings {
        let th = PI * j as f32 / rings as f32;
        let (st, ct) = if j == 0 {
            (0.0, 1.0)
        } else if j == rings {
            (0.0, -1.0)
        } else {
            th.sin_cos()
        };
        for i in 0..=seg {
            let ph = TAU * (i % seg) as f32 / seg as f32;
            let n = Vec3::new(st * ph.sin(), ct, st * ph.cos());
            b.vert(n * r, n, Vec2::new(i as f32 / seg as f32, j as f32 / rings as f32));
        }
    }
    let (row, seg, rings) = (seg as u32 + 1, seg as u32, rings as u32);
    for j in 0..rings {
        for i in 0..seg {
            let a = base + j * row + i;
            let (b0, c, d) = (a + row, a + row + 1, a + 1);
            if j == 0 {
                b.tri(d, b0, c);
            } else if j == rings - 1 {
                b.tri(a, b0, d);
            } else {
                // Edge b0-d of the first triangle and d-b0 of the second split the cell.
                b.idx.extend_from_slice(&[a, b0, d, d, b0, c]);
                b.diag.extend_from_slice(&[0b010, 0b001]);
            }
        }
    }
}

fn ring_torus_into(b: &mut Builder, rr: f32, tr: f32, seg: usize, rings: usize) {
    let base = b.p.len() as u32;
    for j in 0..=rings {
        let v = TAU * (j % rings) as f32 / rings as f32;
        for i in 0..=seg {
            let u = TAU * (i % seg) as f32 / seg as f32;
            // Ring in the XZ plane.
            let (cu, su, cv, sv) = (u.cos(), u.sin(), v.cos(), v.sin());
            let n = Vec3::new(cv * su, sv, cv * cu);
            let p = Vec3::new((rr + tr * cv) * su, tr * sv, (rr + tr * cv) * cu);
            b.vert(p, n, Vec2::new(i as f32 / seg as f32, j as f32 / rings as f32));
        }
    }
    let (row, seg, rings) = (seg as u32 + 1, seg as u32, rings as u32);
    for j in 0..rings {
        for i in 0..seg {
            let a = base + j * row + i;
            b.quad(a, a + 1, a + row + 1, a + row);
        }
    }
}

/// A cylinder, or a cone (`cone`) with its apex at the top, of half height `h`. The side's
/// normal follows the slope, worked out in `f64` so that a very flat cone keeps it. The side of a
/// cone without height faces up, and that of a cylinder or a point faces outward.
fn capped_into(b: &mut Builder, cone: bool, r: f32, h: f32, seg: usize) {
    let top_r = if cone { 0.0 } else { r };
    let (ny, nk) = if h > 0.0 {
        let s = f64::from(r - top_r) / (2.0 * f64::from(h));
        let l = 1f64.hypot(s);
        ((s / l) as f32, (1.0 / l) as f32)
    } else if r > top_r {
        (1.0, 0.0)
    } else {
        (0.0, 1.0)
    };
    let base = b.p.len() as u32;
    for i in 0..=seg {
        let a = TAU * (i % seg) as f32 / seg as f32;
        let (sn, cs) = a.sin_cos();
        let n = Vec3::new(sn * nk, ny, cs * nk);
        let u = i as f32 / seg as f32;
        b.vert(Vec3::new(sn * top_r, h, cs * top_r), n, Vec2::new(u, 0.0));
        b.vert(Vec3::new(sn * r, -h, cs * r), n, Vec2::new(u, 1.0));
    }
    for i in 0..seg as u32 {
        let t0 = base + 2 * i;
        let (b0, t1, b1) = (t0 + 1, t0 + 2, t0 + 3);
        if cone {
            b.tri(t0, b0, b1);
        } else {
            b.quad(t0, b0, b1, t1);
        }
    }
    for side in if cone { &[-1.0f32][..] } else { &[1.0f32, -1.0][..] } {
        let n = Vec3::new(0.0, *side, 0.0);
        let c = b.vert(Vec3::new(0.0, h * side, 0.0), n, Vec2::splat(0.5));
        let first = b.p.len() as u32;
        for i in 0..=seg {
            let a = TAU * (i % seg) as f32 / seg as f32;
            let (sn, co) = a.sin_cos();
            b.vert(Vec3::new(sn * r, h * side, co * r), n, Vec2::new(0.5 + 0.5 * sn, 0.5 - 0.5 * co * side));
        }
        for i in 0..seg as u32 {
            let (p0, p1) = (first + i, first + i + 1);
            if *side > 0.0 { b.tri(c, p0, p1) } else { b.tri(c, p1, p0) }
        }
    }
}

/// Two planes side by side on UV tiles 1001 and 1002 (UDIM): one material, 4 × 2 units.
/// Fails only when memory for the second plane cannot be reserved.
pub fn udim_plane() -> Result<Mesh> {
    let mut m = plane(2.0, 16);
    let mut right = m.clone();
    for p in &mut m.positions {
        p.x -= 1.0;
    }
    for p in &mut right.positions {
        p.x += 1.0;
    }
    for uv in &mut right.uvs {
        uv.x += 1.0;
    }
    right.materials.clear();
    right.submeshes.clear();
    m.append(&right)?;
    let count = m.indices.len() as u32;
    if let Some(s) = m.submeshes.first_mut() {
        s.count = count;
    }
    Ok(m)
}

/// The default project mesh: a ball on a beveled pedestal, two materials ("Ball", "Base").
/// Fails only when memory for the pedestal cannot be reserved.
pub fn material_ball() -> Result<Mesh> {
    let mut ball = Builder::default();
    sphere_into(&mut ball, Vec3::new(0.0, 1.32, 0.0), 1.0, 128, 64, UvRect::FULL);
    let mut ball = ball.finish("Ball");

    let mut base = Builder::default();
    let (r, top, bot, bev) = (1.05f32, 0.32f32, 0.0f32, 0.07f32);
    let mut profile = vec![(0.42, top + 0.06), (0.62, top + 0.06)];
    // Collar bevel and the ring the ball sits on, then the beveled drum.
    for k in 1..=6 {
        let a = k as f32 / 6.0 * PI * 0.5;
        profile.push((0.62 + 0.06 * a.sin(), top + 0.06 * a.cos()));
    }
    profile.push((r - bev, top));
    for k in 1..=6 {
        let a = k as f32 / 6.0 * PI * 0.5;
        profile.push((r - bev + bev * a.sin(), top - bev + bev * a.cos()));
    }
    profile.push((r, bot + bev));
    for k in 1..=6 {
        let a = k as f32 / 6.0 * PI * 0.5;
        profile.push((r - bev + bev * a.cos(), bot + bev - bev * a.sin()));
    }
    lathe_into(&mut base, Vec3::ZERO, &profile, 128, UvRect { o: Vec2::ZERO, s: Vec2::new(1.0, 0.5) }.inset(0.01));
    disk_into(&mut base, Vec3::new(0.0, top + 0.06, 0.0), 0.42, true, 128, UvRect { o: Vec2::new(0.0, 0.5), s: Vec2::splat(0.5) }.inset(0.01));
    disk_into(&mut base, Vec3::new(0.0, bot, 0.0), r - bev, false, 128, UvRect { o: Vec2::new(0.5, 0.5), s: Vec2::splat(0.5) }.inset(0.01));
    let base = base.finish("Base");
    ball.append(&base)?;
    Ok(ball)
}

/// A small showcase scene: a beveled crate with a rounded lid and a cylinder handle, in three
/// materials (used for demo projects and tests of multiple texture sets). Fails only when memory
/// for the lid or the handle cannot be reserved.
pub fn crate_scene() -> Result<Mesh> {
    let mut body = Builder::default();
    rounded_box_into(&mut body, Vec3::new(0.0, 0.8, 0.0), Vec3::new(1.2, 0.8, 0.8), 0.12, UvRect::FULL);
    let mut m = body.finish("Crate");
    let mut lid = Builder::default();
    rounded_box_into(&mut lid, Vec3::new(0.0, 1.72, 0.0), Vec3::new(1.28, 0.12, 0.88), 0.08, UvRect::FULL);
    m.append(&lid.finish("Lid"))?;
    let mut handle = torus(0.32, 0.07, 64, 24);
    for p in &mut handle.positions {
        *p = Vec3::new(p.x, p.z, -p.y) + Vec3::new(0.0, 1.84, 0.0);
    }
    for n in &mut handle.normals {
        *n = Vec3::new(n.x, n.z, -n.y);
    }
    handle.materials = vec!["Handle".into()];
    if let Some(s) = handle.submeshes.first_mut() {
        s.name = "Handle".into();
    }
    handle.try_compute_tangents()?;
    m.append(&handle)?;
    Ok(m)
}

/// Built-in mesh by id (`builtin:<id>` in project files).
pub fn builtin(id: &str) -> Option<Mesh> {
    Some(match id {
        "material_ball" | "materialball" | "ball" => material_ball().ok()?,
        "sphere" => sphere(1.0, 128, 64),
        "cube" => cube(2.0).ok()?,
        "rounded_cube" | "roundedcube" | "box" => rounded_box(Vec3::ONE, 0.15).ok()?,
        "cylinder" => cylinder(1.0, 2.0, 96),
        "torus" => torus(1.0, 0.35, 128, 48),
        "plane" => plane(2.0, 16),
        "crate" => crate_scene().ok()?,
        "udim_plane" | "udimplane" => udim_plane().ok()?,
        // Not offered for new projects (not in BUILTINS): the smart mask preview session's mesh
        "preview_orb" => preview_orb(),
        _ => return None,
    })
}

/// Ids accepted by [`builtin`], in menu order.
pub const BUILTINS: [(&str, &str); 9] = [
    ("material_ball", "Material ball"),
    ("sphere", "Sphere"),
    ("cube", "Cube"),
    ("rounded_cube", "Rounded cube"),
    ("cylinder", "Cylinder"),
    ("torus", "Torus"),
    ("plane", "Plane"),
    ("crate", "Crate"),
    ("udim_plane", "UDIM plane"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn lathe_profile_uvs_are_independent_of_height() {
        let side_range = |mesh: &Mesh| {
            mesh.uvs
                .iter()
                .zip(&mesh.normals)
                .filter(|(_, normal)| normal.y.abs() < 0.5)
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), (uv, _)| (lo.min(uv.y), hi.max(uv.y)))
        };
        let expected = side_range(&cylinder(1.0, 1.0, 16));
        let actual = side_range(&cylinder(1.0, 1e-20, 16));
        assert!((actual.0 - expected.0).abs() < 1e-6 && (actual.1 - expected.1).abs() < 1e-6, "{actual:?} {expected:?}");
    }

    #[test]
    fn tall_cylinders_keep_finite_profile_uvs_and_unit_normals() {
        let mesh = cylinder(1.0, 1e20, 16);
        mesh.validate().unwrap();
        assert!(mesh.uvs.iter().all(|uv| uv.is_finite() && uv.min_element() >= 0.0 && uv.max_element() <= 1.0));
        assert!(mesh.normals.iter().all(|normal| normal.is_finite() && (normal.length_squared() - 1.0).abs() < 1e-5));
    }

    #[test]
    fn accepted_small_box_dimensions_are_preserved() {
        let cube = cube(1e-7).unwrap();
        let (lo, hi) = cube.bounds();
        assert_eq!(hi - lo, Vec3::splat(1e-7));
        let half = Vec3::new(5e-8, 2e-7, 3e-7);
        let mesh = rounded_box(half, 0.0).unwrap();
        let (lo, hi) = mesh.bounds();
        assert_eq!((lo, hi), (-half, half));
    }

    #[test]
    fn rounded_box_face_boundaries_share_exact_positions() {
        for (half, bevel) in [(1.038, 0.037), (1e21, 1e20)] {
            let mut builder = Builder::default();
            rounded_box_into(&mut builder, Vec3::ZERO, Vec3::splat(half), bevel, UvRect::FULL);
            assert!(builder.n[0].abs().min_element() > 0.5, "rounded corner normal {:?}, half={half}", builder.n[0]);
            let key = |p: Vec3| p.to_array().map(|v| if v == 0.0 { 0 } else { v.to_bits() });
            let mut counts = std::collections::HashMap::new();
            for &position in &builder.p {
                *counts.entry(key(position)).or_insert(0usize) += 1;
            }
            let side = 23;
            for face in 0..6 {
                for row in 0..side {
                    for column in 0..side {
                        if row == 0 || column == 0 || row == side - 1 || column == side - 1 {
                            let position = builder.p[face * side * side + row * side + column];
                            assert!(counts[&key(position)] >= 2, "unmatched boundary {position:?}, half={half}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn cylinder_caps_match_the_wall_at_every_segment_count() {
        for segments in [3, 6, 7, 32] {
            let mesh = cylinder(1.0, 2.0, segments);
            for row in 0..=1 {
                let (first, last) = (row * (segments + 1), row * (segments + 1) + segments);
                assert_eq!(mesh.positions[first], mesh.positions[last]);
                assert_eq!(mesh.normals[first], mesh.normals[last]);
                assert!(mesh.uvs[first].x < mesh.uvs[last].x);
            }
            for y in [-1.0, 1.0] {
                let wall: Vec<_> = mesh
                    .positions
                    .iter()
                    .zip(&mesh.normals)
                    .filter_map(|(position, normal)| (position.y == y && normal.y == 0.0).then_some(*position))
                    .collect();
                let rim: Vec<_> = mesh
                    .positions
                    .iter()
                    .zip(&mesh.normals)
                    .filter_map(|(position, normal)| {
                        (position.y == y && normal.y != 0.0 && position.x * position.x + position.z * position.z > 0.5).then_some(*position)
                    })
                    .collect();
                assert_eq!(rim.len(), segments);
                assert!(rim.iter().all(|position| wall.contains(position)), "{segments} segments at height {y}: {rim:?} vs {wall:?}");
            }
        }
    }

    #[test]
    fn sphere_poles_use_identical_endpoint_positions() {
        for segments in [3, 7, 32] {
            let rings = 8;
            let mesh = sphere(1.0, segments, rings);
            for (row, expected) in [(0, Vec3::Y), (rings, -Vec3::Y)] {
                for column in 0..=segments {
                    let index = row * (segments + 1) + column;
                    assert_eq!(mesh.positions[index], expected);
                    assert_eq!(mesh.normals[index], expected);
                }
            }
        }
    }

    #[test]
    fn sphere_geometry_closes_its_longitudinal_uv_seam_exactly() {
        for segments in [3, 7, 32] {
            let rings = 8;
            let mesh = sphere(1.0, segments, rings);
            let width = segments + 1;
            for row in 0..=rings {
                let (a, b) = (row * width, row * width + segments);
                assert_eq!(mesh.positions[a], mesh.positions[b], "seam row {row}");
                assert_eq!(mesh.normals[a], mesh.normals[b], "seam normal row {row}");
                assert_eq!((mesh.uvs[a].x, mesh.uvs[b].x), (0.0, 1.0));
            }
        }
    }

    #[test]
    fn sphere_tangents_follow_each_column_around_the_vertical_axis() {
        for (segments, rings) in [(3, 2), (7, 5), (32, 16)] {
            let mesh = sphere(1.0, segments, rings);
            let width = segments + 1;
            assert_eq!(mesh.tangents.len(), mesh.positions.len());
            for row in 0..=rings {
                let (a, b) = (row * width, row * width + segments);
                assert_eq!(mesh.tangents[a], mesh.tangents[b], "seam tangent row {row}");
            }
            for (row, pole) in [(0, Vec3::Y), (rings, -Vec3::Y)] {
                for column in 0..width {
                    let tangent = mesh.tangents[row * width + column];
                    let phi = column as f32 / segments as f32 * TAU + PI * 1.5;
                    let along = Vec3::new(-phi.sin(), 0.0, -phi.cos());
                    assert!(tangent.truncate().dot(along) > 0.9999, "pole row {row} column {column}: {tangent:?}");
                    assert_eq!(tangent.truncate().dot(pole), 0.0, "pole row {row} column {column}: {tangent:?}");
                    assert_eq!(tangent.w, 1.0);
                }
            }
            // Away from the poles of a finely divided sphere, the frames agree with the general
            // tangent pass (on coarse ones it follows the flat faces)
            if segments < 32 {
                continue;
            }
            let mut general = mesh.clone();
            general.compute_tangents();
            for row in 1..rings {
                for column in 0..width {
                    let index = row * width + column;
                    let (ours, theirs) = (mesh.tangents[index], general.tangents[index]);
                    assert_eq!(ours.w, theirs.w, "vertex {index}");
                    assert!(ours.truncate().dot(theirs.truncate()) > 0.99, "vertex {index}: {ours:?} vs {theirs:?}");
                }
            }
        }
    }

    #[test]
    fn torus_geometry_closes_both_uv_seams_exactly() {
        for (segs, sides) in [(3, 3), (7, 5), (32, 12)] {
            let mesh = torus(1.0, 0.35, segs, sides);
            let width = segs + 1;
            for row in 0..=sides {
                let (a, b) = (row * width, row * width + segs);
                assert_eq!(mesh.positions[a], mesh.positions[b], "u seam row {row}");
                assert_eq!(mesh.normals[a], mesh.normals[b], "u seam normal row {row}");
                assert_eq!((mesh.uvs[a].x, mesh.uvs[b].x), (0.0, 1.0));
            }
            for col in 0..=segs {
                let (a, b) = (col, sides * width + col);
                assert_eq!(mesh.positions[a], mesh.positions[b], "v seam column {col}");
                assert_eq!(mesh.normals[a], mesh.normals[b], "v seam normal column {col}");
                assert_eq!((mesh.uvs[a].y, mesh.uvs[b].y), (0.0, 1.0));
            }
        }
    }

    use super::*;

    #[test]
    fn invalid_cube_dimensions_do_not_panic() {
        for size in [-1.0, 0.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let result = std::panic::catch_unwind(|| cube(size));
            assert!(result.is_ok(), "cube({size}) panicked");
            assert!(result.unwrap().is_err(), "cube({size}) must reject invalid dimensions");
        }
    }

    #[test]
    fn invalid_rounded_box_dimensions_do_not_panic() {
        for axis in 0..3 {
            for value in [-1.0, 0.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX] {
                let mut half = Vec3::ONE;
                half[axis] = value;
                let result = std::panic::catch_unwind(|| rounded_box(half, 0.0));
                assert!(result.is_ok(), "rounded_box({half:?}) panicked");
                assert!(result.unwrap().is_err(), "rounded_box({half:?}) must reject invalid dimensions");
            }
        }
    }

    #[test]
    fn invalid_box_bevels_are_rejected_instead_of_clamped() {
        for bevel in [-1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.950001] {
            assert!(rounded_box(Vec3::ONE, bevel).is_err(), "{bevel}");
        }
        for bevel in [0.0, 0.95] {
            assert!(rounded_box(Vec3::ONE, bevel).is_ok(), "{bevel}");
        }
        assert!(cube(2.0).is_ok());
    }

    #[test]
    fn large_finite_box_extents_keep_generated_positions_finite() {
        let mesh = rounded_box(Vec3::new(1e38, 1.0, 1.0), 0.0).unwrap();
        assert!(mesh.positions.iter().all(|p| p.is_finite()));
    }

    /// Every triangle's winding agrees with its vertex normals, UVs stay in 0..1 (u in 0..max_u),
    /// tangent frames are unit length and perpendicular to their normals, and the UV mapping is
    /// not mirrored (tangent handedness +1).
    fn check(m: &Mesh, max_u: f32) {
        m.validate().unwrap();
        let mut bad = 0;
        for t in 0..m.triangle_count() {
            let [a, b, c] = m.tri(t).unwrap();
            let face = (m.positions[b] - m.positions[a]).cross(m.positions[c] - m.positions[a]);
            if face.length() < 1e-9 {
                continue;
            }
            let n = m.normals[a] + m.normals[b] + m.normals[c];
            if face.dot(n) <= 0.0 {
                bad += 1;
            }
        }
        assert_eq!(bad, 0, "{} triangles wound against their normals", bad);
        for uv in &m.uvs {
            assert!((0.0..=max_u).contains(&uv.x) && (0.0..=1.0).contains(&uv.y), "{uv:?}");
        }
        for (index, tangent) in m.tangents.iter().enumerate() {
            let normal = m.normals[index];
            assert!(tangent.truncate().is_finite(), "{tangent:?}");
            assert!((tangent.truncate().length() - 1.0).abs() < 1e-3, "{tangent:?}");
            assert!(tangent.truncate().dot(normal).abs() < 1e-3, "{tangent:?}, {normal:?}");
            assert!(tangent.w == 1.0 || tangent.w == -1.0, "{tangent:?}");
        }
        let mirrored = m.tangents.iter().filter(|t| t.w < 0.0).count();
        assert!(mirrored * 50 < m.tangents.len().max(1), "{mirrored} mirrored tangents");
        // glTF UVs run v down the image, and the bitangent `cross(N, T) * w` points up it.
        let (mut opposed, mut tested) = (0, 0);
        for &[a, b, c] in m.indices.as_chunks::<3>().0 {
            let (a, b, c) = (a as usize, b as usize, c as usize);
            let (d1, d2) = (m.uvs[b].as_dvec2() - m.uvs[a].as_dvec2(), m.uvs[c].as_dvec2() - m.uvs[a].as_dvec2());
            let determinant = d1.perp_dot(d2);
            if determinant == 0.0 {
                continue;
            }
            let (e1, e2) = (m.positions[b].as_dvec3() - m.positions[a].as_dvec3(), m.positions[c].as_dvec3() - m.positions[a].as_dvec3());
            let Some(increasing_v) = ((e2 * d1.x - e1 * d2.x) / determinant).try_normalize() else { continue };
            for vertex in [a, b, c] {
                let tangent = m.tangents[vertex];
                let reconstructed = m.normals[vertex].as_dvec3().cross(tangent.truncate().as_dvec3()) * tangent.w as f64;
                tested += 1;
                let alignment = reconstructed.dot(-increasing_v);
                assert!(alignment.is_finite(), "vertex {vertex}: {alignment}");
                opposed += usize::from(alignment < 0.0);
            }
        }
        assert!(tested > 0);
        assert!(opposed * 50 < tested, "{opposed} bitangents point down the image");
    }

    #[test]
    fn check_rejects_invalid_tangent_frames() {
        let mesh = cube(2.0).unwrap();
        for tangent in [
            Vec3::ZERO.extend(1.0),
            (mesh.tangents[0].truncate() * 0.5).extend(mesh.tangents[0].w),
            mesh.normals[0].extend(mesh.tangents[0].w),
            Vec3::splat(f32::NAN).extend(1.0),
            Vec3::splat(f32::INFINITY).extend(1.0),
            mesh.tangents[0].truncate().extend(0.0),
            mesh.tangents[0].truncate().extend(f32::NAN),
        ] {
            let mut invalid = mesh.clone();
            invalid.tangents[0] = tangent;
            assert!(std::panic::catch_unwind(|| check(&invalid, 1.0)).is_err(), "{tangent:?}");
        }
    }

    #[test]
    fn primitives_are_well_formed() {
        for (id, _) in BUILTINS {
            let m = builtin(id).unwrap();
            assert!(m.triangle_count() > 0, "{id}");
            check(&m, if id == "udim_plane" { 2.0 } else { 1.0 });
        }
        assert!(builtin("nope").is_none());
        assert_eq!(udim_plane().unwrap().uv_tiles(0).into_iter().collect::<Vec<_>>(), vec![(0, 0), (1, 0)]);
    }

    #[test]
    fn preview_orb_is_well_formed_with_domed_panels() {
        let m = preview_orb();
        check(&m, 1.0);

        // Above the middle slot, the front panel's dome rises past the cut face and its valley
        // sits below it
        let front_depth = |rho: f32| {
            let d = Vec3::new(0.0, rho, 1.0).normalize();
            preview_orb_radius(d) * d.z
        };
        let rim = (1.0 - ORB_CUT * ORB_CUT).sqrt() / ORB_CUT;
        let (dome, valley) = (front_depth(0.2), front_depth(rim * ORB_PANEL_VALLEY));
        assert!(dome > ORB_CUT && valley < ORB_CUT - 0.05, "dome {dome}, valley {valley}");
    }

    #[test]
    fn preview_orb_body_closes_its_seam_and_poles_exactly() {
        let mesh = preview_orb();
        // The body grid's first row is the only one at v = 0; the base starts lower in the UV square
        let width = mesh.uvs.iter().filter(|uv| uv.y == 0.0).count();
        let (cols, rows) = (width - 1, (width - 1) / 2);
        for row in 0..=rows {
            let (a, b) = (row * width, row * width + cols);
            assert_eq!(mesh.positions[a], mesh.positions[b], "seam row {row}");
            assert_eq!(mesh.normals[a], mesh.normals[b], "seam normal row {row}");
            assert_eq!(mesh.tangents[a], mesh.tangents[b], "seam tangent row {row}");
            assert_eq!((mesh.uvs[a].x, mesh.uvs[b].x), (0.0, 1.0));
        }
        for row in [0, rows] {
            let first = row * width;
            assert!(mesh.positions[first].x == 0.0 && mesh.positions[first].z == 0.0, "pole row {row}: {:?}", mesh.positions[first]);
            for column in 1..=cols {
                assert_eq!(mesh.positions[first + column], mesh.positions[first], "pole row {row} column {column}");
                assert_eq!(mesh.normals[first + column], mesh.normals[first], "pole normal row {row} column {column}");
            }
        }

        let seams = mesh.uv_seam_edges();
        let is_seam = |a: usize, b: usize| {
            seams[0].iter().any(|&(from, to)| {
                let (from, to) = (from as usize, to as usize);
                (from.min(to), from.max(to)) == (a.min(b), a.max(b))
            })
        };
        for row in 0..rows {
            let (top, bottom) = (row * width, (row + 1) * width);
            assert!(is_seam(top, bottom), "u = 0 meridian edge below row {row} is not a seam");
            assert!(is_seam(top + cols, bottom + cols), "u = 1 meridian edge below row {row} is not a seam");
        }
    }

    #[test]
    fn preview_orb_tangents_on_the_axis_follow_their_column() {
        let m = preview_orb();
        // The rows of the body's poles and of the base's centres, each with the row beside it.
        let body = m.uvs.iter().filter(|uv| uv.y == 0.0).count();
        let base_start = body * ((body - 1) / 2 + 1);
        let last = m.positions.len();
        let base = m.uvs[base_start..].iter().filter(|uv| uv.y == m.uvs[base_start].y).count();
        let rows = [
            (0, body, body),
            (base_start - body, base_start - 2 * body, body),
            (base_start, base_start + base, base),
            (last - base, last - 2 * base, base),
        ];
        for (row, beside, width) in rows {
            for column in 0..width {
                let (at, ring) = (row + column, beside + column);
                assert!(m.positions[at].x == 0.0 && m.positions[at].z == 0.0, "vertex {at} at {:?} is not on the axis", m.positions[at]);
                let (t, r) = (m.tangents[at].truncate(), m.tangents[ring].truncate());
                assert!(t.dot(r) > 0.9, "vertex {at}: tangent {t:?}, beside it {r:?}");
            }
        }
    }

    #[test]
    fn preview_orb_tangents_follow_u_on_the_flat_back_face() {
        let m = preview_orb();
        let mut reference = m.clone();
        reference.compute_tangents();
        // Inside the flat back face, away from its rim blend and the slot, the general tangent
        // pass follows the direction in which U grows on the deformed surface
        let mut checked = 0;
        for (k, (p, n)) in m.positions.iter().zip(&m.normals).enumerate() {
            if n.dot(-Vec3::Z) < 0.99999 || p.z > -ORB_CUT + 1e-4 || Vec2::new(p.x, p.y).length() > 0.4 || (p.y + 0.03).abs() < 0.12 {
                continue;
            }
            let (t, r) = (m.tangents[k], reference.tangents[k]);
            assert!(t.truncate().dot(r.truncate()) > 0.9999, "vertex {k} at {p:?}: tangent {t:?}, surface tangent {r:?}");
            assert_eq!(t.w, r.w, "vertex {k} at {p:?}: handedness");
            checked += 1;
        }
        assert!(checked > 1000, "only {checked} back face vertices checked");
    }

    #[test]
    fn cylinder_caps_share_the_side_rim_samples() {
        let bits = |p: Vec3| p.to_array().map(f32::to_bits);
        for segs in [3, 5, 6, 7, 8, 11, 13, 17, 31, 64, 100, 257] {
            let m = cylinder(1.0, 2.0, segs);
            let side: Vec<Vec3> = (0..m.positions.len()).filter(|&i| m.normals[i].y.abs() < 1e-4).map(|i| m.positions[i]).collect();
            let rim = (0..m.positions.len()).filter(|&i| m.normals[i].y.abs() > 0.99 && Vec2::new(m.positions[i].x, m.positions[i].z).length() > 0.5);
            for i in rim {
                let p = m.positions[i];
                assert!(side.iter().any(|&s| bits(s) == bits(p)), "segs {segs}: cap rim vertex {p:?} is not bit-identical to a side rim sample");
            }
            // Every side edge along a rim has a cap edge with the same end positions.
            let edges = |cap: bool| {
                let mut out = std::collections::HashSet::new();
                for t in m.indices.as_chunks::<3>().0 {
                    let is_cap = m.normals[t[0] as usize].y.abs() > 0.99;
                    if is_cap != cap {
                        continue;
                    }
                    for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                        let (pa, pb) = (m.positions[a as usize], m.positions[b as usize]);
                        let on_rim = |p: Vec3| p.y.abs() == 1.0 && Vec2::new(p.x, p.z).length() > 0.5;
                        if on_rim(pa) && on_rim(pb) && pa.y == pb.y {
                            let (ka, kb) = (bits(pa), bits(pb));
                            out.insert(if ka < kb { (ka, kb) } else { (kb, ka) });
                        }
                    }
                }
                out
            };
            let (side_edges, cap_edges) = (edges(false), edges(true));
            assert_eq!(side_edges.len(), 2 * segs, "segs {segs}: side rim edges");
            assert!(side_edges.is_subset(&cap_edges), "segs {segs}: a side rim edge has no cap edge with the same end positions");
        }
    }

    #[test]
    fn material_ball_has_two_materials() {
        let m = material_ball().unwrap();
        assert_eq!(m.materials, vec!["Ball".to_string(), "Base".to_string()]);
        assert!(m.triangles_of(0).count() > 0 && m.triangles_of(1).count() > 0);
    }
}

#[cfg(test)]
mod shape_tests {
    use super::*;

    /// Signed volume (positive when faces wind outward).
    fn volume(m: &Mesh) -> f64 {
        (0..m.triangle_count())
            .map(|t| {
                let [a, b, c] = m.tri(t).unwrap().map(|i| m.positions[i].as_dvec3());
                a.dot(b.cross(c)) / 6.0
            })
            .sum()
    }

    /// Every edge, welded by position, is used once in each direction.
    fn assert_watertight(m: &Mesh) {
        let mut ids = std::collections::HashMap::new();
        let id: Vec<usize> = m
            .positions
            .iter()
            .map(|p| {
                let n = ids.len();
                *ids.entry((p + Vec3::ZERO).to_array().map(f32::to_bits)).or_insert(n)
            })
            .collect();
        let mut edges = std::collections::HashMap::new();
        for t in 0..m.triangle_count() {
            let v = m.tri(t).unwrap().map(|i| id[i]);
            if v[0] == v[1] || v[1] == v[2] || v[0] == v[2] {
                continue;
            }
            for k in 0..3 {
                *edges.entry((v[k], v[(k + 1) % 3])).or_insert(0) += 1;
            }
        }
        for (&(a, b), &n) in &edges {
            assert_eq!(n, 1, "directed edge {a}-{b} used {n} times");
            assert_eq!(edges.get(&(b, a)), Some(&1), "edge {a}-{b} has no twin");
        }
    }

    /// Unit normals on the side each triangle faces.
    fn assert_normals_outward(m: &Mesh) {
        for t in 0..m.triangle_count() {
            let [a, b, c] = m.tri(t).unwrap();
            let f = (m.positions[b] - m.positions[a]).cross(m.positions[c] - m.positions[a]);
            if f.length_squared() < 1e-10 {
                continue;
            }
            for i in [a, b, c] {
                let n = m.normals[i];
                assert!((n.length() - 1.0).abs() < 1e-3, "normal not unit");
                assert!(f.dot(n) > 0.0, "normal {n:?} faces away from triangle {f:?}");
            }
        }
    }

    #[test]
    fn shape_counts_normals_and_volumes() {
        let pr = ShapeParams { segments: 16, rings: 8, ..Default::default() };
        for k in ShapeKind::ALL {
            let m = try_shape(k, &pr).unwrap();
            let v = m.positions.len();
            assert_eq!((m.normals.len(), m.uvs.len(), m.tangents.len()), (v, v, v), "{k:?}");
            assert_eq!(m.materials, [k.name()]);
            m.validate().unwrap();
            assert!(m.uvs.iter().all(|uv| (0.0..=1.0).contains(&uv.x) && (0.0..=1.0).contains(&uv.y)), "{k:?}");
            assert_normals_outward(&m);
            if k != ShapeKind::Plane {
                assert!(volume(&m) > 0.0, "{k:?} winds inward");
                assert_watertight(&m);
            }
        }
        let tris = |k| try_shape(k, &pr).unwrap().triangle_count();
        assert_eq!(
            ShapeKind::ALL.map(tris),
            [12, 2 * 16 * 7, 2, 2 * 16 * 8, 16 + 16, 2 * 16 + 2 * 16],
            "cuboid, sphere, plane, torus, cone, cylinder"
        );
        // Volumes approach the analytic ones.
        let cube = try_shape(ShapeKind::Cuboid, &ShapeParams { size: [2.0, 3.0, 4.0], ..Default::default() }).unwrap();
        assert!((volume(&cube) - 24.0).abs() < 1e-4);
        let s = try_shape(ShapeKind::Sphere, &ShapeParams { radius: 1.0, segments: 128, rings: 64, ..Default::default() }).unwrap();
        assert!((volume(&s) - 4.0 / 3.0 * std::f64::consts::PI).abs() < 0.01);
    }

    #[test]
    fn a_shape_without_tangents_is_the_same_otherwise() {
        let p = ShapeParams { segments: 16, rings: 8, ..Default::default() };
        let bare = try_shape_with(ShapeKind::Torus, &p, ShapeOptions::default().without_tangents()).unwrap();
        assert!(bare.tangents.is_empty());
        let mut with = bare.clone();
        with.compute_tangents();
        assert_eq!(with.tangents.len(), with.positions.len());
        let full = try_shape(ShapeKind::Torus, &p).unwrap();
        assert_eq!((&with.positions, &with.normals, &with.uvs), (&full.positions, &full.normals, &full.uvs));
        assert_eq!((&with.indices, &with.diagonals, &with.tangents), (&full.indices, &full.diagonals, &full.tangents));
        // The strict checks still apply.
        assert!(try_shape_with(ShapeKind::Torus, &ShapeParams { tube: 200.0, ..p }, ShapeOptions::default().without_tangents()).is_err());
    }

    #[test]
    fn degenerate_shapes_are_built_when_allowed() {
        let allow = ShapeOptions::default().allow_degenerate();
        let p = ShapeParams { segments: 16, rings: 8, ..Default::default() };
        // A torus whose tube is as wide as its radius, or wider, reaches past the axis.
        for tube in [p.radius, p.radius * 2.0] {
            let m = try_shape_with(ShapeKind::Torus, &ShapeParams { tube, ..p }, allow).unwrap();
            m.validate().unwrap();
            let far = m.positions.iter().map(|q| q.x.hypot(q.z)).fold(0.0f32, f32::max);
            assert!((far - (p.radius + tube)).abs() < 1e-2, "{far}");
        }
        let empty = ShapeParams { size: [0.0; 3], radius: 0.0, tube: 0.0, height: 0.0, ..p };
        for k in ShapeKind::ALL {
            assert!(try_shape(k, &empty).is_err(), "{k:?}");
            for p in [empty, ShapeParams { radius: 10.0, ..empty }] {
                let m = try_shape_with(k, &p, allow).unwrap();
                m.validate().unwrap();
                assert!(m.normals.iter().all(|n| (n.length() - 1.0).abs() < 1e-3), "{k:?} {p:?}");
            }
            // Sizes that are not numbers from 0 up are still errors.
            for bad in [-1.0, f32::NAN, f32::INFINITY] {
                let p = ShapeParams { size: [bad; 3], radius: bad, ..p };
                assert!(matches!(try_shape_with(k, &p, allow), Err(GeomError::Invalid(_))), "{k:?} {bad}");
            }
        }
        for (k, bad) in [
            (ShapeKind::Torus, ShapeParams { tube: -1.0, ..p }),
            (ShapeKind::Cone, ShapeParams { height: -1.0, ..p }),
            (ShapeKind::Cylinder, ShapeParams { height: f32::NAN, ..p }),
            // The radius and the tube are finite and their sum is not.
            (ShapeKind::Torus, ShapeParams { radius: f32::MAX, tube: f32::MAX, ..p }),
        ] {
            assert!(matches!(try_shape_with(k, &bad, allow), Err(GeomError::Invalid(_))), "{k:?} {bad:?}");
        }
        // The side of a cone without height faces up, like the limit of ever flatter cones.
        let disk = try_shape_with(ShapeKind::Cone, &ShapeParams { height: 0.0, ..p }, allow).unwrap();
        assert_eq!(disk.normals[0], Vec3::Y);
    }

    #[test]
    fn shapes_reject_invalid_parameters() {
        let ok = ShapeParams::default();
        for bad in [f32::NAN, f32::INFINITY, -1.0, 0.0] {
            let cases = [
                (ShapeKind::Cuboid, ShapeParams { size: [1.0, bad, 1.0], ..ok }),
                (ShapeKind::Cuboid, ShapeParams { size: [1.0, 1.0, bad], ..ok }),
                (ShapeKind::Plane, ShapeParams { size: [bad, 1.0, 1.0], ..ok }),
                (ShapeKind::Sphere, ShapeParams { radius: bad, ..ok }),
                (ShapeKind::Torus, ShapeParams { radius: bad, ..ok }),
                (ShapeKind::Torus, ShapeParams { tube: bad, ..ok }),
                (ShapeKind::Cone, ShapeParams { height: bad, ..ok }),
                (ShapeKind::Cylinder, ShapeParams { radius: bad, ..ok }),
            ];
            for (k, p) in cases {
                assert!(matches!(try_shape(k, &p), Err(GeomError::Invalid(_))), "{k:?} {p:?}");
            }
        }
        // A plane reads no depth.
        assert!(try_shape(ShapeKind::Plane, &ShapeParams { size: [1.0, 1.0, f32::NAN], ..ok }).is_ok());
        // Sizes whose half rounds to 0 would put both sides at one position.
        let least = f32::from_bits(1);
        for (k, p) in [
            (ShapeKind::Cuboid, ShapeParams { size: [1.0, least, 1.0], ..ok }),
            (ShapeKind::Plane, ShapeParams { size: [least, 1.0, 1.0], ..ok }),
            (ShapeKind::Cone, ShapeParams { height: least, ..ok }),
            (ShapeKind::Cylinder, ShapeParams { height: least, ..ok }),
            // Radii so small that corners of one triangle round to one position.
            (ShapeKind::Sphere, ShapeParams { radius: least, ..ok }),
            (ShapeKind::Torus, ShapeParams { radius: least * 4.0, tube: least, ..ok }),
            (ShapeKind::Cylinder, ShapeParams { radius: least, ..ok }),
        ] {
            assert!(matches!(try_shape(k, &p), Err(GeomError::Invalid(_))), "{k:?}");
        }
        assert!(try_shape(ShapeKind::Sphere, &ShapeParams { radius: 1e-30, ..ok }).is_ok());
        // A torus whose tube reaches its axis would cross itself.
        assert!(matches!(try_shape(ShapeKind::Torus, &ShapeParams { radius: 1.0, tube: 2.0, ..ok }), Err(GeomError::Invalid(_))));
        assert!(matches!(try_shape(ShapeKind::Torus, &ShapeParams { radius: 1.0, tube: 1.0, ..ok }), Err(GeomError::Invalid(_))));
        assert!(try_shape(ShapeKind::Torus, &ShapeParams { radius: 1.0, tube: 0.999, ..ok }).is_ok());
        // Coordinates past the f32 range.
        assert!(matches!(try_shape(ShapeKind::Torus, &ShapeParams { radius: f32::MAX, tube: f32::MAX / 2.0, ..ok }), Err(GeomError::Invalid(_))));
        let cube = try_shape(ShapeKind::Cuboid, &ShapeParams { size: [2e38; 3], ..ok }).unwrap();
        assert!(cube.positions.iter().all(|p| p.is_finite()));
    }

    #[test]
    fn shapes_check_their_counts() {
        let ok = ShapeParams::default();
        for k in [ShapeKind::Sphere, ShapeKind::Torus, ShapeKind::Cone, ShapeKind::Cylinder] {
            assert!(try_shape(k, &ShapeParams { segments: MAX_SHAPE_SEGMENTS, ..ok }).is_ok(), "{k:?}");
            for segments in [MAX_SHAPE_SEGMENTS + 1, usize::MAX] {
                assert!(matches!(try_shape(k, &ShapeParams { segments, ..ok }), Err(GeomError::Invalid(_))), "{k:?} {segments}");
            }
        }
        for k in [ShapeKind::Sphere, ShapeKind::Torus] {
            assert!(matches!(try_shape(k, &ShapeParams { rings: usize::MAX, ..ok }), Err(GeomError::Invalid(_))), "{k:?}");
        }
        // Counts under the minimum are errors; the smallest counts build.
        for (k, segments, rings) in [(ShapeKind::Sphere, 2, 2), (ShapeKind::Sphere, 3, 1), (ShapeKind::Torus, 3, 2), (ShapeKind::Cone, 2, 0)] {
            let r = try_shape(k, &ShapeParams { segments, rings, ..ok });
            assert!(matches!(r, Err(GeomError::Invalid(_))), "{k:?} {segments} {rings}: {r:?}");
        }
        let m = try_shape(ShapeKind::Sphere, &ShapeParams { segments: 3, rings: 2, ..ok }).unwrap();
        assert_eq!(m.triangle_count(), 2 * 3);
        // A torus tube needs three sides to enclose any volume.
        let m = try_shape(ShapeKind::Torus, &ShapeParams { segments: 3, rings: 3, ..ok }).unwrap();
        assert_eq!(m.triangle_count(), 3 * 3 * 2);
        // Shapes that do not read the rings take any ring count.
        assert!(try_shape(ShapeKind::Cylinder, &ShapeParams { segments: 3, rings: 0, ..ok }).is_ok());
    }

    #[test]
    fn a_flat_cone_keeps_its_side_normals() {
        // The side rises 1e-9 over a radius of 1e-6: nearly flat, facing up.
        let p = ShapeParams { radius: 1e-6, height: 1e-9, segments: 16, ..Default::default() };
        let m = try_shape(ShapeKind::Cone, &p).unwrap();
        for t in 0..16 {
            let [a, b, c] = m.tri(t).unwrap();
            let f = (m.positions[b].as_dvec3() - m.positions[a].as_dvec3()).cross(m.positions[c].as_dvec3() - m.positions[a].as_dvec3()).normalize();
            for i in [a, b, c] {
                assert!(f.dot(m.normals[i].as_dvec3()) > 0.999, "side normal {:?} against face {f:?}", m.normals[i]);
            }
        }
    }

    #[test]
    fn a_shape_with_a_flat_triangle_is_invalid() {
        // At this radius the corners of a polar triangle are distinct but lie on one line.
        let p = ShapeParams { radius: f32::from_bits(2), segments: 3, rings: 8, ..ShapeParams::default() };
        let r = try_shape(ShapeKind::Sphere, &p);
        assert!(matches!(r, Err(GeomError::Invalid(ref e)) if e.contains("no area")), "{r:?}");
        // Here the first cross-section of the tube stays round, and a later triangle faces
        // against its vertex normals once rounded.
        let p = ShapeParams { radius: 1.5, tube: 5e-7, segments: 3, rings: 24, ..ShapeParams::default() };
        let r = try_shape(ShapeKind::Torus, &p);
        assert!(matches!(r, Err(GeomError::Invalid(ref e)) if e.contains("turns over")), "{r:?}");
    }

    #[test]
    fn a_torus_tube_that_rounds_flat_is_invalid() {
        let p = ShapeParams { radius: 1.0, tube: 1e-10, segments: 8, rings: 3, ..ShapeParams::default() };
        let r = try_shape(ShapeKind::Torus, &p);
        assert!(matches!(r, Err(GeomError::Invalid(ref e)) if e.contains("tube")), "{r:?}");
    }

    #[test]
    fn a_tube_cross_section_may_have_a_straight_run() {
        // Points (z, y) of a cross-section, one vertex per row.
        let check = |points: &[[f32; 2]]| {
            let p = points.iter().map(|&[z, y]| Vec3::new(0.0, y, z)).collect();
            let b = Builder { p, ..Builder::default() };
            b.check_tube(0, 0, points.len())
        };
        // A rectangle with a point in the middle of its first side.
        check(&[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]).unwrap();
        check(&[[0.0, 2.0], [2.0, 2.0], [2.0, 0.0], [1.0, 0.0], [0.0, 0.0]]).unwrap();
        // A run that doubles back, a turn the other way, repeated points and no area are not.
        assert!(check(&[[0.0, 0.0], [2.0, 0.0], [1.0, 0.0], [2.0, 2.0], [0.0, 2.0]]).is_err());
        assert!(check(&[[0.0, 0.0], [2.0, 0.0], [1.0, 1.0], [2.0, 2.0], [0.0, 2.0]]).is_err());
        assert!(check(&[[0.0, 0.0], [2.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]).is_err());
        assert!(check(&[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]]).is_err());
    }
}
