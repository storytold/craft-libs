//! The Star tool's independent fixed-size gear. It never supplies drag constraints.

use std::sync::Arc;

use super::ShapeWords;
use super::panel::NumberCell;
use crate::ui::pen::PathOptionsWords;
use crate::ui::shape_drag::BoxConstraints;
use craft_behavior::{EditEvent, IconId, Mixed};
use craft_ui::buttons::IconButton;
use craft_ui::choice::{Radio, RadioGroup};
use craft_ui::contract::{Bind, LabelScheme, PopupKind, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::Text;
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Stack;
use craft_ui::popover::Popover;
use craft_ui::runtime::env::{Env, UnitKind};
use craft_ui::text::{NumberField, RangeAlert};
use egui::{Response, Ui};

/// A Star gear's stored choices. Empty radii stay empty even when Fixed Size is selected.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct StarGearOptions {
    /// Fixed Size rather than Unconstrained. This is a click-dialog default, not a drag constraint.
    pub fixed_size: bool,
    /// The outer radius in document pixels, or an empty field.
    pub outer_radius: Option<f64>,
    /// The inner radius in document pixels, or an empty field.
    pub inner_radius: Option<f64>,
}

/// The Star gear's button and popup. Path preview styling has no Star host seam yet: its measured
/// defaults are read-only and explicitly identified as unavailable, rather than accepting dead settings.
#[must_use = "show the popover with show"]
#[derive(craft_ui::contract::Pattern)]
pub struct StarGearPopover<'a> {
    value: Bind<'a, StarGearOptions>,
    open: Bind<'a, bool>,
    pixels_per_inch: f64,
}

/// Edits of the independent Star gear, with any clamped length reported to the host.
#[derive(Debug)]
#[non_exhaustive]
pub struct StarGearOutput {
    /// The gear's response.
    pub response: Response,
    /// One whole-value preference edit when a radio or radius changed.
    pub edit: Option<EditEvent<StarGearOptions>>,
    /// The range alert of a radius typed outside the shared length range.
    pub out_of_range: Option<RangeAlert>,
}

impl<'a> StarGearPopover<'a> {
    /// The Star's choices and open flag in a document of `pixels_per_inch`.
    pub fn new(value: Bind<'a, StarGearOptions>, open: Bind<'a, bool>, pixels_per_inch: f64) -> Self {
        Self { value, open, pixels_per_inch }
    }

    /// Shows Path Options defaults and only Unconstrained / Fixed Size with its two radii.
    pub fn show(self, ui: &mut Ui) -> StarGearOutput {
        let Self { mut value, mut open, pixels_per_inch } = self;
        let env = Env::of(ui);
        let words = env.words::<ShapeWords>();
        let paths = env.words::<PathOptionsWords>();
        let units = env.units();
        let before = match value.reborrow().get() {
            Some(Mixed::Same(value)) => value,
            _ => StarGearOptions::default(),
        };
        let was = matches!(open.reborrow().get(), Some(Mixed::Same(true)));
        let gear = IconButton::new(IconId::new("settings"))
            .id_salt("star-gear")
            .label(words.shape_options.clone())
            .tooltip(words.shape_options.clone())
            .popup(PopupKind::Dialog)
            .expanded(was)
            .show(ui)
            .response;
        if clicked(&gear) {
            let event = EditEvent::set(Mixed::Same(was), !was, Arc::from(words.shape_options.as_str()), None);
            let _ = open.reborrow().apply(&event);
        }
        let (mut now, mut alert) = (before, None);
        let _ = Popover::new(words.shape_options.clone(), open.reborrowed()).opened_by(&gear).show(ui, |ui, _| {
            Text::new(paths.title.clone()).show(ui);
            FieldGroup::new(paths.title.clone()).labels(LabelScheme::Inspector).show(ui, |ui, _| {
                Field::new(paths.thickness.clone()).enabled(false).show(ui, |ui, _| {
                    let _ = NumberField::new(paths.thickness.clone(), Bind::given(Some(1.0))).unit_kind(UnitKind::Pixels).show(ui);
                });
                Field::new(paths.color.clone()).enabled(false).show(ui, |ui, _| {
                    Text::new(paths.default_color.clone()).show(ui);
                });
                Text::new(words.star_path_options_unavailable.clone()).show(ui);
            });
            FieldGroup::new(words.shape_options.clone()).labels(LabelScheme::Inspector).show(ui, |ui, _| {
                let group = RadioGroup::new(words.shape_options.clone(), Bind::given(before.fixed_size)).show(ui, |ui, _| {
                    Stack::new().show(ui, |ui, _| {
                        Radio::new(false).label(words.unconstrained.clone()).show(ui);
                        Radio::new(true).label(words.fixed_size.clone()).show(ui);
                    });
                });
                if let Some(fixed) = group.output.events.value().copied() {
                    now.fixed_size = fixed;
                }
                let fixed = now.fixed_size;
                for (key, caption, radius) in [
                    ("star-outer-radius", &words.star_outer_radius, &mut now.outer_radius),
                    ("star-inner-radius", &words.star_inner_radius, &mut now.inner_radius),
                ] {
                    let cell = NumberCell::whole_pixels(&units, pixels_per_inch, key, caption, *radius, BoxConstraints::FIXED);
                    let (edits, out_of_range) =
                        Field::new(caption.clone()).id_salt(key).enabled(fixed).show(ui, |ui, _| cell.show_optional(ui)).inner.unwrap_or_default();
                    if let Some(value) = edits.value().copied() {
                        *radius = value;
                    }
                    if out_of_range.is_some() {
                        alert = out_of_range;
                    }
                }
            });
        });
        let edit = (now != before).then(|| EditEvent::set(Mixed::Same(before), now, Arc::from(words.shape_options.as_str()), None));
        if let Some(event) = &edit {
            let _ = value.reborrow().apply(event);
        }
        StarGearOutput { response: gear, edit, out_of_range: alert }
    }
}
