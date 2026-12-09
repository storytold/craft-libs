//! The mixer channel strip and the row of strips.

use craft_ui::buttons::ControlPlace;
use craft_ui::contract::{BodyCx, Gap, Lazy, LeastHeight, LeastWidth, Pattern, Props, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Divider, Elide, Text};
use craft_ui::layout::{RowAlign, SectionGroup};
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
    /// The order of the regions: the console's or the desk's.
    #[prop]
    #[allow(dead_code)] // P3(rack-mixer-w2): rm.R6
    layout: StripLayout,
    #[allow(dead_code)] // P3(rack-mixer-w2): rm.R7
    head: Option<Region<'a>>,
    /// Whether the strip is the selected one: the framework selection fill stands behind the head section.
    #[prop]
    #[allow(dead_code)] // P3(rack-mixer-w2): rm.R8
    selected: bool,
    /// The strip's width role.
    #[prop]
    #[allow(dead_code)] // P3(rack-mixer-w2): rm.R9
    width: StripWidth,
    /// How the desk head shows the strip's name.
    #[prop]
    #[allow(dead_code)] // P3(rack-mixer-w2): rm.R29
    name_turn: NameTurn,
    #[allow(dead_code)] // P3(rack-mixer-w2): rm.R31
    key: Option<std::sync::Arc<str>>,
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
            layout: StripLayout::default(),
            head: None,
            selected: false,
            width: StripWidth::default(),
            name_turn: NameTurn::default(),
            key: None,
        }
    }

    /// Sets the head region: in the desk layout the first section, run inside the head's select target before the
    /// strip's name. A region runs as often as the layout pass runs the body, hence `FnMut`.
    pub fn head(mut self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.head = Some(Box::new(region));
        self
    }

    /// Names the strip for automation: the desk head's select target is `<key>.select`.
    pub fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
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
    pub fn show(mut self, ui: &mut Ui) -> ChannelStripOutput {
        let name = self.name.clone();
        let label = self.label.clone();
        // P3(rack-mixer-w2): rm.R31
        let response = Row::new()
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
            .output;
        ChannelStripOutput { response, head: None, head_clicks: 0 }
    }
}

/// What a channel strip reports.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ChannelStripOutput {
    /// The strip's response.
    pub response: Response,
    /// The desk head's response, for the host to hang its context menu from; `None` in the console layout.
    pub head: Option<Response>,
    /// The press count of the head's activation this pass: 0 when not activated, 1 for a click or a key.
    pub head_clicks: u32,
}

/// The order of a strip's regions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StripLayout {
    /// Production's console order: inserts, routing, pan, mode, switches, fader and meter, value, name.
    #[default]
    Console,
    /// Production's desk order: head, switches, pan, value, fader and meter, then routing as the foot.
    Desk,
}

/// A track strip's width role.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StripWidth {
    /// `size.length.strip`.
    #[default]
    Narrow,
    /// `size.length.strip_wide`.
    Wide,
    /// `size.length.strip_large`.
    Large,
}

/// How the desk head shows a strip's name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum NameTurn {
    /// One line across the strip.
    #[default]
    Level,
    /// A quarter turn, reading bottom to top.
    Upward,
}

/// Which signal a route carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RouteKind {
    /// An aux send.
    Send,
    /// A sidechain.
    Sidechain,
}

/// A cable from the strip with id `from` to the strip with id `to`, drawn behind the row's strips.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripRoute {
    /// The source strip's id.
    pub from: u64,
    /// The destination strip's id.
    pub to: u64,
    /// The kind of the route.
    pub kind: RouteKind,
    /// The route's level; the cable's opacity follows it.
    pub level: f32,
}

/// What a strip row reports.
#[non_exhaustive]
pub struct StripRowOutput {
    /// The row's response.
    pub response: Response,
    /// The horizontal offset of the row's own scroll container; 0 without fixed strips.
    pub scroll: f32,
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
    /// How many leading strips stand fixed, before the scrolling rest.
    #[prop]
    #[allow(dead_code)] // P3(rack-mixer-w2): rm.R10
    fixed: usize,
    #[allow(dead_code)] // P3(rack-mixer-w2): rm.R10
    key: Option<std::sync::Arc<str>>,
    /// The id of the strip to scroll into view.
    #[prop]
    #[allow(dead_code)] // P3(rack-mixer-w2): rm.R11
    reveal: Option<u64>,
    /// The routes painted over the strips.
    #[prop]
    #[allow(dead_code)] // P3(rack-mixer-w2): rm.R12
    routes: Vec<StripRoute>,
}

impl StripRow {
    /// A row named `label`.
    pub fn new(label: impl Into<Label>) -> Self {
        Self { label: label.into(), share: false, fixed: 0, key: None, reveal: None, routes: Vec::new() }
    }

    /// Names the row for automation: with fixed strips its scroll container is `<key>.scroll`.
    pub fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Shows one strip per id in `ids`, each drawn by `strips` with its index; strip `i` is kept by `ids[i]`.
    pub fn show(self, ui: &mut Ui, ids: &[u64], mut strips: impl FnMut(&mut Ui, usize)) -> StripRowOutput {
        // An unseen strip is a column of fields, so estimate its width by the field-width token until it runs.
        let estimate = Env::of(ui).tokens.size.length.field.md;
        // The strips are as tall as the row's room: in a body scrolling along y, the view's height or the strips' need,
        // whichever is taller.
        let row = Row::new().label(self.label).gap(Gap::Tight).sizing(if self.share { Sizing::Fill } else { Sizing::FillHeight });
        // P3(rack-mixer-w2): rm.R13
        let shown = row.show(ui, |ui, _| {
            // The strips share each section's height, so their faders start level whatever sections a strip lacks.
            SectionGroup::scope(ui, "sections", |ui| {
                for (index, id) in ids.iter().enumerate() {
                    Lazy::new(id, estimate).show(ui, |ui| strips(ui, index));
                }
            });
        });
        StripRowOutput { response: shown.output, scroll: 0.0 }
    }
}
