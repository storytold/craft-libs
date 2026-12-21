use super::RADIUS_RANGE;
use super::ShapeChange;
use super::panel::{Cells, NumberCell};
use crate::ui::shape_drag::BoxConstraints;
use craft_behavior::{EditEvent, EditEvents, GestureId, Mixed};
use craft_ui::contract::{Bind, Props as _, Remember as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::Field;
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
        if let Some(inner) = star.inner_corner {
            self.star_corner_row(ui, outer_corner, CornerSide::Outer, inner, linked);
            let cell = NumberCell::pixels(units, ppi, "star-inner-corner", &words.star_inner_corner, inner, RADIUS_RANGE);
            self.star_corner_row(ui, cell, CornerSide::Inner, star.outer_corner, linked);
        } else {
            self.number_row(ui, outer_corner, ShapeChange::CornerRadius);
        }
        let outer = NumberCell::pixels(units, ppi, "star-outer-radius", &words.star_outer_radius, star.outer, BoxConstraints::FIXED);
        self.number_row(ui, outer, ShapeChange::StarOuterRadius);
        let inner = NumberCell::pixels(units, ppi, "star-inner-radius", &words.star_inner_radius, star.inner, BoxConstraints::FIXED);
        self.number_row(ui, inner, ShapeChange::StarInnerRadius);
        const POINTS: std::ops::RangeInclusive<f64> = 3.0..=20.0;
        let points = NumberCell::count(units, "star-points", &words.star_points, f64::from(star.points), POINTS);
        self.number_row(ui, points, |points| ShapeChange::StarPoints(points.round().clamp(*POINTS.start(), *POINTS.end()) as u32));
    }

    fn star_corner_row(&mut self, ui: &mut Ui, cell: NumberCell, side: CornerSide, other: f64, linked: bool) {
        let (events, alert) = Field::new(cell.caption.clone())
            .id_salt(cell.key)
            .side(SideLabel::new().scrub(true))
            .show(ui, |ui, row| {
                let (events, alert) = cell.show(ui);
                let start = row.memory::<Option<CornerGesture>>();
                let mut mapped = EditEvents::new();
                for event in events {
                    let id = event.id();
                    if let Some(id) = id
                        && matches!(event, EditEvent::Begin { .. })
                    {
                        // Later link changes apply to the next edit. Keep this gesture's mode and any linked opening pair.
                        *start = Some(CornerGesture { id, other, linked });
                    }
                    let editing = start.filter(|gesture| Some(gesture.id) == id);
                    let restored_other = editing.filter(|gesture| gesture.linked).map_or(other, |gesture| gesture.other);
                    let edit_linked = editing.map_or(linked, |gesture| gesture.linked);
                    let mut change = event.map(|value| side.change(value, if edit_linked { value } else { other }));
                    match &mut change {
                        EditEvent::Begin { before, .. }
                        | EditEvent::Commit { before, .. }
                        | EditEvent::Set { before, .. }
                        | EditEvent::Cancel { before: Some(before), .. } => side.restore_other(before, restored_other),
                        _ => {}
                    }
                    if matches!(change, EditEvent::Commit { .. } | EditEvent::Cancel { .. }) && editing.is_some() {
                        *start = None;
                    }
                    mapped.push(change);
                }
                (mapped, alert)
            })
            .inner
            .unwrap_or_default();
        self.events.extend(events);
        self.alert(alert);
    }
}

#[derive(Clone, Copy)]
struct CornerGesture {
    id: GestureId,
    other: f64,
    linked: bool,
}

#[derive(Clone, Copy)]
enum CornerSide {
    Outer,
    Inner,
}

impl CornerSide {
    fn change(self, value: f64, other: f64) -> ShapeChange {
        match self {
            Self::Outer => ShapeChange::StarCornerRadii { outer: value, inner: other },
            Self::Inner => ShapeChange::StarCornerRadii { outer: other, inner: value },
        }
    }

    fn restore_other(self, before: &mut Mixed<ShapeChange>, other: f64) {
        if let Mixed::Same(ShapeChange::StarCornerRadii { outer, inner }) = before {
            match self {
                Self::Outer => *inner = other,
                Self::Inner => *outer = other,
            }
        }
    }
}
