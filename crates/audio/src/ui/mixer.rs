//! The mixer channel strip and the row of strips.

use craft_ui::contract::{BodyCx, Gap, Lazy, LeastWidth, Pattern, Props, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Divider, Elide, Text};
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::SurfaceKind;
use egui::{Response, Ui};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// One strip region: it draws into the strip's column and gets the body context.
pub type Region<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

/// One mixer channel. Its regions stand in production's order; the fader-and-meter region takes the remaining height; an
/// absent region takes no room.
#[must_use = "show the strip with `show`"]
#[derive(Pattern, Props)]
pub struct ChannelStrip<'a> {
    label: Label,
    name: Label,
    /// Whether the strip is a track's or a clip's.
    #[prop]
    kind: StripKind,
    slots: Option<Region<'a>>,
    routing: Option<Region<'a>>,
    pan: Option<Region<'a>>,
    mode: Option<Region<'a>>,
    switches: Option<Region<'a>>,
    fader_meter: Option<Region<'a>>,
    value: Option<Region<'a>>,
}

impl<'a> ChannelStrip<'a> {
    /// A strip named `label` that shows `name` at its head.
    pub fn new(label: impl Into<Label>, name: impl Into<Label>) -> Self {
        Self {
            label: label.into(),
            name: name.into(),
            kind: StripKind::default(),
            slots: None,
            routing: None,
            pan: None,
            mode: None,
            switches: None,
            fader_meter: None,
            value: None,
        }
    }

    /// Sets the inserts region.
    pub fn slots(mut self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.slots = Some(Box::new(region));
        self
    }

    /// Sets the routing region.
    pub fn routing(mut self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.routing = Some(Box::new(region));
        self
    }

    /// Sets the pan region.
    pub fn pan(mut self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.pan = Some(Box::new(region));
        self
    }

    /// Sets the mode region.
    pub fn mode(mut self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.mode = Some(Box::new(region));
        self
    }

    /// Sets the switches region.
    pub fn switches(mut self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.switches = Some(Box::new(region));
        self
    }

    /// Sets the fader-and-meter region, which takes the remaining height.
    pub fn fader_meter(mut self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.fader_meter = Some(Box::new(region));
        self
    }

    /// Sets the value region.
    pub fn value(mut self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.value = Some(Box::new(region));
        self
    }

    /// Draws the strip.
    pub fn show(mut self, ui: &mut Ui) -> Response {
        let name = self.name.clone();
        let label = self.label.clone();
        Row::new()
            .sizing(Sizing::FillHeight)
            .gap(Gap::None)
            .show(ui, |ui, _| {
                let footer = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
                    if let Some(value) = self.value.as_mut() {
                        value(ui, cx);
                    }
                    Divider::horizontal().show(ui);
                    Row::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
                        Text::new(label.clone()).show(ui);
                        Text::new(name.clone()).elide(Elide::End).tooltip(name.clone()).show(ui);
                    });
                };
                let column = Stack::new().label(self.label.clone()).sizing(Sizing::FillHeight);
                // A track's strip is a strip wide; a clip's narrows to share the row.
                let column = if self.kind == StripKind::Track { column.least_width(LeastWidth::Strip) } else { column };
                column.surface(SurfaceKind::Raised).gap(Gap::Tight).footer(footer).show(
                    ui,
                    |ui, cx| {
                        if self.kind == StripKind::Track {
                            if let Some(region) = self.slots.as_mut() {
                                region(ui, cx);
                            }
                            if let Some(region) = self.routing.as_mut() {
                                region(ui, cx);
                            }
                        }
                        if let Some(region) = self.pan.as_mut() {
                            region(ui, cx);
                        }
                        if let Some(region) = self.mode.as_mut() {
                            region(ui, cx);
                        }
                        if let Some(region) = self.switches.as_mut() {
                            Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, cx| region(ui, cx));
                        }
                        if let Some(region) = self.fader_meter.as_mut() {
                            Stack::new().fill().show(ui, |ui, cx| {
                                // PLAN: Fader exposes no least-length measurement; use the control size until audio-w2 exposes it.
                                eprintln!(
                                    "DIAG surround_panner_puck_and_six_channel_meters: strip {:?} fader room {:?} measuring {}",
                                    self.label,
                                    ui.available_rect_before_wrap(),
                                    craft_ui::runtime::measure::active(ui.ctx())
                                );
                                if ui.available_height() >= Env::of(ui).tokens.size.control.md {
                                    region(ui, cx);
                                }
                            });
                        }
                    },
                );
                Divider::vertical().show(ui);
            })
            .output
    }
}

/// What kind of channel a strip is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StripKind {
    /// A track's strip.
    #[default]
    Track,
    /// A clip's strip.
    Clip,
}

/// A fader beside a meter bridge, both filling the region's height.
// PLAN: Fader::show and MeterBridge::show consume their values; reusable layout passes require drawing closures instead.
pub fn fader_meter<'a>(mut fader: impl FnMut(&mut Ui) + 'a, mut bridge: impl FnMut(&mut Ui) + 'a) -> impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a {
    move |ui: &mut Ui, _cx: &mut BodyCx<'_>| {
        Row::new().sizing(Sizing::FillHeight).gap(Gap::Tight).show(ui, |ui, _| {
            fader(ui);
            bridge(ui);
        });
    }
}

/// Strips side by side in the caller's scroll body, each `Lazy` by stable id. With `share`, surplus width is shared and a
/// short row narrows strips before scrolling. The widths `share` works from are the strips' content width and least
/// width, and for strips out of view `Lazy`'s kept extent; the row keeps no state of its own between passes.
#[must_use = "show the row with `show`"]
#[derive(Pattern, Props)]
pub struct StripRow {
    label: Label,
    /// Whether surplus width is shared among the strips.
    #[prop]
    share: bool,
}

impl StripRow {
    /// A row named `label`.
    pub fn new(label: impl Into<Label>) -> Self {
        Self { label: label.into(), share: false }
    }

    /// Shows one strip per id in `ids`, each drawn by `strips` with its index; strip `i` is kept by `ids[i]`.
    pub fn show(self, ui: &mut Ui, ids: &[u64], mut strips: impl FnMut(&mut Ui, usize)) {
        // An unseen strip is estimated at a strip's width until it runs.
        let estimate = Env::of(ui).tokens.size.length.strip;
        // The strips are as tall as the row's room: in a body scrolling along y, the view's height or the strips' need,
        // whichever is taller.
        let row = Row::new().label(self.label).gap(Gap::Tight).sizing(if self.share { Sizing::Fill } else { Sizing::FillHeight });
        row.show(ui, |ui, _| {
            eprintln!(
                "DIAG surround_panner_puck_and_six_channel_meters: row room {:?} measuring {}",
                ui.available_rect_before_wrap(),
                craft_ui::runtime::measure::active(ui.ctx())
            );
            for (index, id) in ids.iter().enumerate() {
                Lazy::new(id, estimate).show(ui, |ui| strips(ui, index));
            }
        });
    }
}
