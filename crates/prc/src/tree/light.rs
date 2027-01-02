//! A model's own lights: the lights (731-734) a product occurrence's or a view's scene display
//! parameters (741) carry [WD 7.5.15-7.5.19], placed in model space.

use std::sync::Arc;

use super::style::Globals;
use super::{Matrix, Rgba};

const WHITE: Rgba = Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
const BLACK: Rgba = Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
/// The direction a directional or spot light is given when its stored vector has no length.
const DOWN: [f64; 3] = [0.0, 0.0, -1.0];

/// A light the model carries, in model space (the space [`crate::Placement::matrix`] maps a
/// tessellation into). Colours are opaque RGB.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ModelLight {
    /// What kind of light, and where.
    pub kind: LightKind,
    /// The colour it lights a surface facing it with: its diffuse colour, or an ambient
    /// light's ambient colour (its diffuse one when it names none). White when the file names
    /// neither.
    pub colour: Rgba,
    /// What it adds everywhere, whatever the facing: its ambient colour, black when the file
    /// names none. Equal to [`Self::colour`] for [`LightKind::Ambient`].
    pub ambient: Rgba,
    /// A scale on [`Self::colour`]: a directional light's stored intensity (authoring version
    /// 8030 on), 1 for every other light.
    pub intensity: f64,
    /// The colour of the highlights it makes, when the file names one apart from
    /// [`Self::colour`]; `None` for the same colour. A specular index equal to the ambient
    /// index is read as unused.
    pub specular: Option<Rgba>,
    /// The light's name, if the file gives one; lights that reuse one name share it.
    pub name: Option<Arc<str>>,
    /// The assembly-tree node that carries it: an index into
    /// [`PrcFile::model_tree`](crate::PrcFile::model_tree), the occurrence holding its scene
    /// or view, or whose part holds the view. The node may be hidden or suppressed
    /// ([`crate::ModelNode::drawn`] false); its lights are listed all the same.
    pub node: usize,
}

/// A [`ModelLight`]'s kind and placement. Attenuation is `[constant, linear, quadratic]`: at
/// distance `d` the light is scaled by `1 / (constant + linear d + quadratic d^2)` [WD 7.5.16].
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum LightKind {
    /// Light from every direction equally.
    Ambient,
    /// A lamp radiating from `position`.
    #[non_exhaustive]
    Point {
        /// Where it is.
        position: [f64; 3],
        /// How it fades with distance.
        attenuation: [f64; 3],
    },
    /// Parallel light, like the sun.
    #[non_exhaustive]
    Directional {
        /// The way the light travels, unit length. PRC does not say which sense the stored
        /// vector has; it is read as the way the light travels.
        direction: [f64; 3],
    },
    /// A lamp at `position` shining along `direction` in a cone.
    #[non_exhaustive]
    Spot {
        /// Where it is.
        position: [f64; 3],
        /// The cone's axis, the way the light travels, unit length. Under a projective
        /// location it is the image of the ray along it at `position`.
        direction: [f64; 3],
        /// How it fades with distance.
        attenuation: [f64; 3],
        /// The cone's half-angle in radians (PRC stores degrees): nothing outside it is lit.
        angle: f64,
        /// How fast it fades away from the axis inside the cone: `cos(theta)^exponent` at
        /// `theta` from the axis.
        exponent: f64,
    },
}

impl LightKind {
    /// The kind's name: `ambient`, `point`, `directional` or `spot`.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            LightKind::Ambient => "ambient",
            LightKind::Point { .. } => "point",
            LightKind::Directional { .. } => "directional",
            LightKind::Spot { .. } => "spot",
        }
    }

    /// This kind moved by `m`: its position mapped, its direction turned (a spot's by its ray's image
    /// under a projective move) and renormalised.
    fn transformed(self, m: &Matrix) -> LightKind {
        // For a directional light, and a spot light under an affine move, only the 3x3 block
        // turns a direction: the difference of two mapped points loses it
        // to rounding under a far move. A negative homogeneous scale reverses it.
        let sign = if m.at(3, 3) < 0.0 { -1.0 } else { 1.0 };
        let turn = |d: [f64; 3]| {
            let [x, y, z] = d;
            let row = |i: usize| sign * (m.at(i, 0) * x + m.at(i, 1) * y + m.at(i, 2) * z);
            unit([row(0), row(1), row(2)]).unwrap_or(d)
        };
        match self {
            LightKind::Ambient => self,
            LightKind::Point { position, attenuation } => LightKind::Point { position: m.transform_point(position), attenuation },
            LightKind::Directional { direction } => LightKind::Directional { direction: turn(direction) },
            LightKind::Spot { position, direction, attenuation, angle, exponent } => {
                let affine = (0..3).all(|j| m.at(3, j) == 0.0);
                let direction = if affine { turn(direction) } else { ray_direction(m, position, direction).unwrap_or_else(|| turn(direction)) };
                LightKind::Spot { position: m.transform_point(position), direction, attenuation, angle, exponent }
            }
        }
    }
}

/// A view's (`MKP_View`, 501) own lights, placed in model space. A viewer applies them when
/// the view is shown, in place of the occurrences' lights.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ViewLights {
    /// The view's name, if the file gives one.
    pub view: Option<Arc<str>>,
    /// `is_default_view`: the view the model opens on (authoring version 8137 on; false
    /// before).
    pub default: bool,
    /// `is_active` of the view's scene display parameters.
    pub active: bool,
    /// The assembly-tree node the view belongs to, as [`ModelLight::node`]; each of
    /// [`Self::lights`] names the same node.
    pub node: usize,
    /// Its lights.
    pub lights: Vec<ModelLight>,
}

/// `v` scaled to length 1; `None` for a zero or non-finite vector. Each component is first
/// divided by the largest, so squaring neither underflows nor overflows.
fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    if !v.iter().all(|c| c.is_finite()) {
        return None;
    }
    let big = v.iter().fold(0.0_f64, |a, c| a.max(c.abs()));
    if big == 0.0 {
        return None;
    }
    let s = v.map(|c| c / big);
    let n = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
    Some(s.map(|c| c / n))
}

/// The unit direction, at the image of `p`, of the ray `p + t d` mapped through `m`:
/// `(A d) / w - (A p + t) (v d) / w^2` for the blocks `A`, `t`, `v` and `s` of `m` and
/// `w = v p + s`. `None` where `w` is 0 or the result has no direction.
fn ray_direction(m: &Matrix, p: [f64; 3], d: [f64; 3]) -> Option<[f64; 3]> {
    let dot = |i: usize, q: [f64; 3]| m.at(i, 0) * q[0] + m.at(i, 1) * q[1] + m.at(i, 2) * q[2];
    let w = dot(3, p) + m.at(3, 3);
    if w == 0.0 || !w.is_finite() {
        return None;
    }
    let vd = dot(3, d);
    unit([0, 1, 2].map(|i| dot(i, d) / w - (dot(i, p) + m.at(i, 3)) * vd / (w * w)))
}

/// A direction as stored, made unit length, or [`DOWN`] when it has none.
pub(super) fn direction(v: [f64; 3]) -> [f64; 3] {
    unit(v).unwrap_or(DOWN)
}

/// A light as stored, before its colours are looked up: the three biased colour indices
/// (ambient, diffuse, specular).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct StoredLight {
    pub(super) kind: LightKind,
    pub(super) colours: [u32; 3],
    pub(super) intensity: f64,
    pub(super) name: Option<Arc<str>>,
}

/// One scene display parameters entity's lights.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct SceneLights {
    /// `is_active`: an inactive entity's lights are not used.
    pub(super) active: bool,
    /// `is_absolute`: the lights are in model space, not the occurrence's.
    pub(super) absolute: bool,
    pub(super) lights: Vec<StoredLight>,
}

impl SceneLights {
    /// Where the lights sit: `m`, or model space when absolute.
    fn at<'m>(&self, m: &'m Matrix) -> &'m Matrix {
        if self.absolute { &Matrix::IDENTITY } else { m }
    }
}

/// A view that carries scene display parameters: its name, default flag and scene.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct StoredView {
    pub(super) name: Option<Arc<str>>,
    pub(super) default: bool,
    pub(super) scene: SceneLights,
}

impl StoredLight {
    /// The light of `node` with its colours looked up in `globals` and placed by `m`.
    pub(super) fn resolve(&self, globals: &Globals, m: &Matrix, node: usize) -> ModelLight {
        let [a, d, s] = self.colours.map(|c| globals.colour(c));
        let ambient_only = matches!(self.kind, LightKind::Ambient);
        let colour = if ambient_only { a.or(d) } else { d }.unwrap_or(WHITE);
        let [ambient_index, _, specular_index] = self.colours;
        ModelLight {
            kind: self.kind.transformed(m),
            colour,
            ambient: if ambient_only { colour } else { a.unwrap_or(BLACK) },
            intensity: self.intensity,
            specular: s.filter(|&s| specular_index != ambient_index && s != colour),
            name: self.name.clone(),
            node,
        }
    }
}

impl SceneLights {
    /// Each light of `node`'s scene, resolved as [`StoredLight::resolve`].
    pub(super) fn resolve(&self, globals: &Globals, m: &Matrix, node: usize) -> impl Iterator<Item = ModelLight> {
        let at = *self.at(m);
        self.lights.iter().map(move |l| l.resolve(globals, &at, node))
    }
}

impl StoredView {
    /// The view's lights, of `node`, colours looked up in `globals`, placed by `m` unless
    /// absolute.
    pub(super) fn resolve(&self, globals: &Globals, m: &Matrix, node: usize) -> ViewLights {
        ViewLights {
            view: self.name.clone(),
            default: self.default,
            active: self.scene.active,
            node,
            lights: self.scene.resolve(globals, m, node).collect(),
        }
    }
}
