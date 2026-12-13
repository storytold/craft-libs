use super::RADIUS_RANGE;
use super::ShapeChange;
use super::panel::{Cells, NumberCell};
use crate::ui::shape_drag::BoxConstraints;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::text::link_toggle;
use egui::Ui;

/// The geometric radii and point count of a live star, in document pixels.
/// The host supplies model values and applies the panel's edits through its own commands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StarProperties {
    outer: f64,
    inner: f64,
    points: u32,
    outer_corner: f64,
    inner_corner: Option<f64>,
    linked: bool,
}

impl StarProperties {
    /// A star with one editable outer corner radius. Hosts with an inner corner radius can
    /// enable both corner fields and the link toggle with [`Self::corner_radii`].
    pub fn new(outer: f64, inner: f64, points: u32, outer_corner: f64) -> Self {
        Self { outer, inner, points, outer_corner, inner_corner: None, linked: false }
    }

    /// Both corner radii, with the link toggle initialized to `linked`. Toggling the link only
    /// changes the link state. The next corner edit applies to both values while linked.
    pub fn corner_radii(mut self, inner: f64, linked: bool) -> Self {
        self.inner_corner = Some(inner);
        self.linked = linked;
        self
    }
}

impl Cells<'_, '_> {
    pub(super) fn star_rows(&mut self, ui: &mut Ui, star: StarProperties) {
        let (units, ppi, words) = (self.units, self.pixels_per_inch, self.words);
        let mut linked = star.linked;
        if star.inner_corner.is_some() {
            let toggle = link_toggle(words.star_link_corners.clone(), Bind::given(linked)).id_salt("star-link-corners").show(ui);
            if let Some(value) = toggle.events.value() {
                linked = *value;
            }
            self.events.extend(toggle.edit.events.map(ShapeChange::StarCornersLinked));
        }

        let outer_corner = NumberCell::pixels(units, ppi, "star-outer-corner", &words.star_outer_corner, star.outer_corner, RADIUS_RANGE);
        let outer_edit = |outer| match star.inner_corner {
            Some(inner) => ShapeChange::StarCornerRadii { outer, inner: if linked { outer } else { inner } },
            None => ShapeChange::CornerRadius(outer),
        };
        self.number_row(ui, outer_corner, outer_edit);
        if let Some(inner) = star.inner_corner {
            let cell = NumberCell::pixels(units, ppi, "star-inner-corner", &words.star_inner_corner, inner, RADIUS_RANGE);
            self.number_row(ui, cell, |inner| ShapeChange::StarCornerRadii { outer: if linked { inner } else { star.outer_corner }, inner });
        }
        let outer = NumberCell::pixels(units, ppi, "star-outer-radius", &words.star_outer_radius, star.outer, BoxConstraints::FIXED);
        self.number_row(ui, outer, ShapeChange::StarOuterRadius);
        let inner = NumberCell::pixels(units, ppi, "star-inner-radius", &words.star_inner_radius, star.inner, BoxConstraints::FIXED);
        self.number_row(ui, inner, ShapeChange::StarInnerRadius);
        const POINTS: std::ops::RangeInclusive<f64> = 3.0..=20.0;
        let points = NumberCell::count(units, "star-points", &words.star_points, f64::from(star.points), POINTS);
        self.number_row(ui, points, |points| ShapeChange::StarPoints(points.round().clamp(*POINTS.start(), *POINTS.end()) as u32));
    }
}
