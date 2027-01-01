//! [`ObjectView`]: the canvas view as the canvas controls see it when their values are in an object's own coordinates.

use craft_behavior::kurbo::{Affine, BezPath, Point, Vec2};

use craft_behavior::CanvasView;
use craft_behavior::geometry::SnapKinds;
use craft_keymap::Mods;
use craft_ui::canvas::Snap;
use craft_ui::canvas_controls::path_runs;
use egui::{Pos2, Vec2 as ScreenVec};

/// The canvas view seen through an object's transform: a control's values are in the object's coordinates, which
/// `object` maps to the document, and the canvas view maps the document to the screen. Snapping stays the canvas's:
/// a point snaps in the document and comes back in the object's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ObjectView {
    pub(crate) view: CanvasView,
    object: Affine,
    inverse: Affine,
}

impl ObjectView {
    /// `view` through `object`. A transform that collapses the plane has no inverse; a press under it maps through the
    /// identity, so it never yields a non-finite value.
    pub(crate) fn new(view: CanvasView, object: Affine) -> Self {
        let det = object.determinant();
        let inverse = if det.is_finite() && det.abs() > f64::EPSILON { object.inverse() } else { Affine::IDENTITY };
        Self { view, object, inverse }
    }

    /// `view` for values in document coordinates.
    pub(crate) fn plain(view: CanvasView) -> Self {
        Self { view, object: Affine::IDENTITY, inverse: Affine::IDENTITY }
    }

    /// Object coordinates to screen points.
    pub(crate) fn affine(&self) -> Affine {
        self.view.affine() * self.object
    }

    /// Where the view draws the object point `p`.
    pub(crate) fn to_screen(self, p: Point) -> Pos2 {
        self.view.to_screen(self.object * p)
    }

    /// The object point under the screen position `p`.
    pub(crate) fn to_object(self, p: Pos2) -> Point {
        self.inverse * self.view.to_doc(p)
    }

    /// The object point drawn at the document point `p`.
    pub(crate) fn document_to_object(&self, p: Point) -> Point {
        self.inverse * p
    }

    /// The document point of the object point `p`.
    pub(crate) fn to_document(self, p: Point) -> Point {
        self.object * p
    }

    /// The object vector a screen vector shows.
    pub(crate) fn unmap_vec(&self, v: ScreenVec) -> Vec2 {
        linear(self.inverse, self.view.unmap_vec(v))
    }

    /// Screen points per object unit: the view's zoom times the object's mean scale.
    pub(crate) fn zoom(&self) -> f64 {
        self.view.zoom * self.object.determinant().abs().sqrt()
    }

    /// The screen runs of `path`, in object coordinates, as [`path_runs`] flattens it.
    pub(crate) fn runs(&self, path: &BezPath) -> Vec<(Vec<Pos2>, bool)> {
        path_runs(&self.view, &(self.object * path.clone()))
    }

    /// The object point `p` snapped to `kinds` as the canvas snaps the document point it shows.
    pub(crate) fn snapped(&self, snap: Option<&Snap>, p: Point, mods: Mods, kinds: SnapKinds) -> Point {
        let Some(snap) = snap else { return p };
        let doc = self.object * p;
        self.inverse * snap.apply_point(doc, mods, kinds)
    }
}

/// The linear part of `affine` applied to `v`.
fn linear(affine: Affine, v: Vec2) -> Vec2 {
    let [a, b, c, d, _, _] = affine.as_coeffs();
    Vec2::new(a * v.x + c * v.y, b * v.x + d * v.y)
}
