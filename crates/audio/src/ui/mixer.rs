//! The mixer channel strip and the row of strips.

use craft_ui::buttons::ControlPlace;
use craft_ui::contract::{BodyCx, Gap, Lazy, LeastHeight, LeastWidth, Pattern, Props, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Divider, Elide, Text};
use craft_ui::layout::{RowAlign, RowUnitCount, SectionGroup};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::{Env, Label, with_env};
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

    /// Sets the inserts region: its buttons stand in a rack (`ControlPlace::Rack`).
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

    /// Sets the fader-and-meter region, which takes the remaining height: a track's at least `size.fader.least`, a
    /// clip's at least a control high.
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
                    // The track's tag and its name are two words apart, as a bar's neighbouring items.
                    Row::new().fill_width().gap(Gap::Item).show(ui, |ui, _| {
                        Text::new(label.clone()).show(ui);
                        Text::new(name.clone()).elide(Elide::End).tooltip(name.clone()).show(ui);
                    });
                };
                // A track's strip is a strip wide; a clip's is at most a strip wide and narrows to share a short row.
                let sizing =
                    if self.kind == StripKind::Track { Sizing::RoleWidth(LeastWidth::Strip) } else { Sizing::RoleWidthAtMost(LeastWidth::Strip) };
                let column = Stack::new().label(self.label.clone()).sizing(sizing);
                column.surface(SurfaceKind::Raised).gap(Gap::Tight).footer(footer).show(ui, |ui, _| {
                    let track = self.kind == StripKind::Track;
                    if track {
                        // The inserts and sends are a rack of dense rows: their buttons stand a caption line high.
                        with_env(
                            ui,
                            |overrides| {
                                overrides.values.set(ControlPlace::Rack);
                            },
                            |ui| section(ui, "slots", self.slots.as_deref_mut()),
                        );
                        section(ui, "routing", self.routing.as_deref_mut());
                    }
                    // A clip's strip heads with its automation mode, over the pan; a track's mode sits under its pan.
                    if !track {
                        section(ui, "mode", self.mode.as_deref_mut());
                    }
                    section(ui, "pan", self.pan.as_deref_mut());
                    if track {
                        section(ui, "mode", self.mode.as_deref_mut());
                    }
                    // A track's switches stand centred under its mode; a clip's sit at the start, under its pan.
                    if let Some(region) = self.switches.as_mut() {
                        let align = if track { RowAlign::Center } else { RowAlign::Start };
                        let mut switches = |ui: &mut Ui, _: &mut BodyCx<'_>| {
                            Row::new().fill_width().align(align).show(ui, |ui, cx| region(ui, cx));
                        };
                        section(ui, "switches", Some(&mut switches));
                    }
                    // A track's fader keeps its least length, which the strip reports, so a room too short for it
                    // scrolls the strips (in a body that scrolls along y) rather than cutting them. A clip's strip fits
                    // its room's height, as the Clip Mixer's row scrolls only sideways: its fader takes what is left,
                    // at least a control high.
                    if let Some(region) = self.fader_meter.as_mut() {
                        let env = Env::of(ui);
                        let least = if track { env.tokens.size.fader.least } else { env.tokens.size.control.md };
                        Row::new().fill().gap(Gap::None).least_height(LeastHeight::Points(least)).show(ui, |ui, cx| region(ui, cx));
                    }
                });
                Divider::vertical().show(ui);
            })
            .output
    }
}

/// Shows `region`, the strip's section `name`, at least as tall as the tallest such section of the strips in the
/// `SectionGroup` around (a `StripRow`'s), so a strip whose section is shorter or empty (the Mix strip's routing and
/// pan) keeps its room and the sections under it line up across the row. An absent region takes no room.
fn section<F: FnMut(&mut Ui, &mut BodyCx<'_>) + ?Sized>(ui: &mut Ui, name: &'static str, region: Option<&mut F>) {
    let Some(region) = region else { return };
    let row = Row::new().fill_width().gap(Gap::None);
    let row = match SectionGroup::height(ui, name) {
        Some(least) => row.least_height(LeastHeight::Points(least)),
        None => row,
    };
    row.show(ui, |ui, _| {
        let shown = Stack::new().fill_width().gap(Gap::Tight).show(ui, |ui, cx| region(ui, cx)).output;
        SectionGroup::report_shown(ui, name, &shown);
    });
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
// It takes drawing closures, not the widgets: `Fader::show` and `MeterBridge::show` consume their values, and a layout
// pass can run the body more than once.
//
// The row fills the region's width as well: the bridge fills the height, so it is no unit a row narrows, and measures
// in the room it is offered instead (`MeterBridge::measure`). A row sized from its content would be a unit of the row
// around it, counted in no room, where the bridge takes its full width and runs past a surround strip's edge.
pub fn fader_meter<'a>(mut fader: impl FnMut(&mut Ui) + 'a, mut bridge: impl FnMut(&mut Ui) + 'a) -> impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a {
    move |ui: &mut Ui, _cx: &mut BodyCx<'_>| {
        Row::new().sizing(Sizing::Fill).gap(Gap::Tight).show(ui, |ui, _| {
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
        // An unseen strip is a column of fields, so estimate its width by the field-width token until it runs.
        let estimate = Env::of(ui).tokens.size.length.field.md;
        // The strips are as tall as the row's room: in a body scrolling along y, the view's height or the strips' need,
        // whichever is taller.
        let share = self.share;
        let row = Row::new().label(self.label).gap(Gap::Tight).sizing(if share { Sizing::Fill } else { Sizing::FillHeight });
        // Strips that share the row count at the width they ask for. Counted in what is left of the line, the strip at
        // the view's end would count at its least and keep it while the others shared out the room it gave up.
        with_env(
            ui,
            |overrides| {
                if share {
                    overrides.values.set(RowUnitCount::Asked);
                }
            },
            |ui| {
                row.show(ui, |ui, _| {
                    // The strips share each section's height, so their faders start level whatever sections a strip
                    // lacks.
                    SectionGroup::scope(ui, "sections", |ui| {
                        for (index, id) in ids.iter().enumerate() {
                            Lazy::new(id, estimate).show(ui, |ui| strips(ui, index));
                        }
                    });
                });
            },
        );
    }
}
