//! [`BlurPathsPanel`]: the selected path's rows in the Blur Gallery dialog.

use craft_behavior::EditEvents;
use craft_ui::contract::{Bind, CanvasGesture, Outcome as _, Props as _, Sampler as _, Show as _, ShowContainer as _};
use craft_ui::display::{Shade, Text};
use craft_ui::form::SliderField;
use craft_ui::layout_components::Stack;
use craft_ui::runtime::env::{Env, UnitKind};
use craft_ui::style::TypeRole;
use craft_ui::value_drag::SliderScale;
use egui::{Response, Ui};

use super::model::{BlurPaths, MAX_SPEED, MAX_TAPER};
use super::words::BlurPathsWords;

/// What [`BlurPathsPanel::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct BlurPathsPanelOutput {
    /// The panel's response.
    pub response: Response,
    /// The sliders' gestures, with the paths after each.
    pub edit: EditEvents<BlurPaths>,
}

/// The rows the Blur Gallery's filter dialog shows for its paths (in the dialog's body, above its Preview check box):
/// the selected path's Speed (0..=500 px) and Taper (0..=100 %), each a `SliderField`; "No path selected" in muted
/// text without one; then the hint in the caption role, muted, wrapped. A host whose dialog has Speed and Taper rows of
/// its own leaves the panel's out with [`values(false)`](Self::values).
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct BlurPathsPanel<'a> {
    paths: &'a mut BlurPaths,
    canvas: Option<egui::Id>,
    values: bool,
    taper_scale: SliderScale,
}

impl<'a> BlurPathsPanel<'a> {
    /// The panel over `paths`, which it edits in place.
    pub fn new(paths: &'a mut BlurPaths) -> Self {
        Self { paths, canvas: None, values: true, taper_scale: SliderScale::Linear }
    }

    /// Inside a modal body, declares the canvas gesture each pass, so the paths on the canvas keep their presses while
    /// the Blur Gallery dialog is modal. The paths take presses and drags at any time, so the pass-through is
    /// [`CanvasGesture::PRIMARY`] whenever the panel is shown.
    pub fn canvas(mut self, canvas: egui::Id) -> Self {
        self.canvas = Some(canvas);
        self
    }

    /// Whether the panel shows the selected path's Speed and Taper rows. On by default.
    pub fn values(mut self, values: bool) -> Self {
        self.values = values;
        self
    }

    /// How positions along the Taper slider's track map to values. Linear by default.
    pub fn taper_scale(mut self, scale: SliderScale) -> Self {
        self.taper_scale = scale;
        self
    }

    /// Draws the rows and returns the response and any edit.
    pub fn show(self, ui: &mut Ui) -> BlurPathsPanelOutput {
        let Self { paths, canvas, values, taper_scale } = self;
        let words = Env::of(ui).words::<BlurPathsWords>();
        let mut edit = EditEvents::new();
        let group = Stack::new().label(words.paths.clone()).show(ui, |ui, cx| {
            if let Some(canvas) = canvas {
                cx.pass_canvas_gesture(canvas, CanvasGesture::PRIMARY);
            }
            edit = EditEvents::new();
            match paths.selected.and_then(|index| paths.paths.get(index).map(|path| (index, path.speed, path.taper))) {
                Some((index, speed, taper)) if values => {
                    let row =
                        SliderField::new(words.speed.clone(), Bind::given(speed), 0.0..=MAX_SPEED).step(1.0).unit_kind(UnitKind::Pixels).show(ui);
                    for event in row.edit.events {
                        if let (Some(&value), Some(path)) = (event.value(), paths.paths.get_mut(index)) {
                            path.speed = value.clamp(0.0, MAX_SPEED);
                        }
                        edit.push(event.map(|_| paths.clone()));
                    }
                    let row = SliderField::new(words.taper.clone(), Bind::given(taper), 0.0..=MAX_TAPER)
                        .step(1.0)
                        .unit_kind(UnitKind::Percent)
                        .scale(taper_scale)
                        .show(ui);
                    for event in row.edit.events {
                        if let (Some(&value), Some(path)) = (event.value(), paths.paths.get_mut(index)) {
                            path.taper = value.clamp(0.0, MAX_TAPER);
                        }
                        edit.push(event.map(|_| paths.clone()));
                    }
                }
                Some(_) => {}
                None => {
                    Text::new(words.no_path.clone()).role(TypeRole::Label).shade(Shade::Muted).show(ui);
                }
            }
            Text::new(words.hint.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        });
        BlurPathsPanelOutput { response: group.response().clone(), edit }
    }
}
