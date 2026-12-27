//! The Star tool's independent fixed-size gear. It never supplies drag constraints.

use std::sync::Arc;

use super::ShapeWords;
use super::panel::NumberCell;
use crate::ui::pen::{PathOptionsSettings, PathOptionsWords};
use crate::ui::shape_drag::BoxConstraints;
use craft_behavior::{EditEvent, IconId, Mixed};
use craft_theme::Srgba;
use craft_ui::buttons::IconButton;
use craft_ui::choice::{Radio, RadioGroup, Swatch};
use craft_ui::contract::{Bind, LabelScheme, PopupKind, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::Text;
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Stack;
use craft_ui::popover::Popover;
use craft_ui::runtime::env::{Env, UnitKind};
use craft_ui::runtime::requests::ColorRequest;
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
    /// Preview styling, only when the host also applies it to its live shape preview.
    /// None retains the read-only unavailable section for hosts without that hookup.
    pub path_options: Option<PathOptionsSettings>,
}

/// The key of the Star preview colour request. Hosts return accepted colours to `PathOptionsSettings::color`.
pub const STAR_PATH_OPTIONS_COLOR_KEY: &str = "starPathOptions.color";

/// The Star gear's button and popup, with opt-in preview styling for hosts that render it.
#[must_use = "show the popover with show"]
#[derive(craft_ui::contract::Pattern)]
pub struct StarGearPopover<'a> {
    value: Bind<'a, StarGearOptions>,
    open: Bind<'a, bool>,
    pixels_per_inch: f64,
    default_color: Option<Srgba>,
}

/// Edits of the independent Star gear, with any clamped length reported to the host.
#[derive(Debug)]
#[non_exhaustive]
pub struct StarGearOutput {
    /// The gear's response.
    pub response: Response,
    /// One whole-value preference edit when a preview, radio or radius control changed.
    pub edit: Option<EditEvent<StarGearOptions>>,
    /// The range alert of a radius or preview thickness typed outside its range.
    pub out_of_range: Option<RangeAlert>,
    /// Opens the host's color picker keyed by [`STAR_PATH_OPTIONS_COLOR_KEY`]; the accepted color is a preview preference.
    pub pick_color: Option<ColorRequest>,
}

impl<'a> StarGearPopover<'a> {
    /// The Star's choices and open flag in a document of `pixels_per_inch`.
    pub fn new(value: Bind<'a, StarGearOptions>, open: Bind<'a, bool>, pixels_per_inch: f64) -> Self {
        Self { value, open, pixels_per_inch, default_color: None }
    }

    /// The live outline's themed colour while the preference is Default. Without a host colour the well is empty.
    pub fn default_color(mut self, color: Srgba) -> Self {
        self.default_color = Some(color);
        self
    }

    /// Shows Path Options defaults and only Unconstrained / Fixed Size with its two radii.
    pub fn show(self, ui: &mut Ui) -> StarGearOutput {
        let Self { mut value, mut open, pixels_per_inch, default_color } = self;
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
        let (mut now, mut alert, mut pick_color, mut changed) = (before, None, None, false);
        let _ = Popover::new(words.shape_options.clone(), open.reborrowed()).opened_by(&gear).show(ui, |ui, _| {
            Text::new(paths.title.clone()).show(ui);
            (pick_color, changed, alert) = preview_fields(ui, &paths, &words, &mut now.path_options, default_color, STAR_PATH_OPTIONS_COLOR_KEY);
            FieldGroup::new(words.shape_options.clone()).labels(LabelScheme::Inspector).show(ui, |ui, _| {
                let group = RadioGroup::new(words.shape_options.clone(), Bind::given(before.fixed_size)).show(ui, |ui, _| {
                    Stack::new().show(ui, |ui, _| {
                        Radio::new(false).label(words.unconstrained.clone()).show(ui);
                        Radio::new(true).label(words.fixed_size.clone()).show(ui);
                    });
                });
                if let Some(fixed) = group.output.events.value().copied() {
                    now.fixed_size = fixed;
                    changed = true;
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
                        changed = true;
                    }
                    if out_of_range.is_some() {
                        alert = out_of_range;
                    }
                }
            });
        });
        // Stored NaN values compare unequal to themselves; only control events are preference edits.
        let edit = changed.then(|| EditEvent::set(Mixed::Same(before), now, Arc::from(words.shape_options.as_str()), None));
        if let Some(event) = &edit {
            let _ = value.reborrow().apply(event);
        }
        StarGearOutput { response: gear, edit, out_of_range: alert, pick_color }
    }
}

/// Reuses the Pen's preview model and native field/swatch pattern without exposing Pen-only options. The swatch files its
/// colour request under `picker`.
pub(super) fn preview_fields(
    ui: &mut Ui,
    paths: &PathOptionsWords,
    words: &ShapeWords,
    value: &mut Option<PathOptionsSettings>,
    default_color: Option<Srgba>,
    picker: &'static str,
) -> (Option<ColorRequest>, bool, Option<RangeAlert>) {
    let (mut pick_color, mut changed, mut alert) = (None, false, None);
    // The Pen gear's rows: an inspector group would stretch the fields to the whole window.
    FieldGroup::new(paths.title.clone()).show(ui, |ui, _| {
        let enabled = value.is_some();
        let mut options = value.unwrap_or_default();
        Field::new(paths.thickness.clone()).enabled(enabled).show(ui, |ui, _| {
            let width = if enabled { options.thickness } else { None };
            let range = f64::from(*PathOptionsSettings::THICKNESS_RANGE.start())..=f64::from(*PathOptionsSettings::THICKNESS_RANGE.end());
            let field = NumberField::new(paths.thickness.clone(), Bind::given(width.map(f64::from)))
                .range(range)
                .step(0.5)
                .automatic(true)
                .unit_kind(UnitKind::Pixels)
                .show(ui);
            alert = field.out_of_range.clone();
            if let Some(width) = field.edit.events.landed().copied() {
                options.thickness = width.map(|value| value as f32);
                changed = true;
            }
        });
        Field::new(paths.color.clone()).enabled(enabled).show(ui, |ui, _| {
            if enabled {
                let color = options.color.map(|[r, g, b]| Srgba::from(craft_theme::Rgba::rgb(r, g, b))).or(default_color);
                pick_color = Swatch::optional(paths.color.clone(), Mixed::Same(color)).picker(picker).show(ui).pick_color;
                let clear = IconButton::new(IconId::new("undo")).label(paths.default_color.clone()).enabled(options.color.is_some()).show(ui);
                if clicked(&clear) {
                    options.color = None;
                    changed = true;
                }
            } else {
                Text::new(paths.default_color.clone()).show(ui);
            }
        });
        if enabled {
            *value = Some(options);
        } else {
            Text::new(words.star_path_options_unavailable.clone()).show(ui);
        }
    });
    (pick_color, changed, alert)
}
