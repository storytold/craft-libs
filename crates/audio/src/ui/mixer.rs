//! The mixer channel strip and the row of strips.

use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

use craft_behavior::{Axis, Metrics, PressPhase, Proposal, Sense};
use craft_ui::buttons::ControlPlace;
use craft_ui::contract::{
    BodyCx, Common, Component, Container, ContainerProps, Cx, Gap, Input, Lazy, LeastHeight, LeastWidth, MeasureCx, NoValue, Outcome, PaintUi,
    Pattern, Pointer as _, Props, Role, Scroll, Show as _, ShowContainer as _, Sizing, scroll_position, scroll_revealing,
};
use craft_ui::display::{Divider, Elide, Shade, Text};
use craft_ui::layout::{RowAlign, RowUnitCount, SectionGroup};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::primitives::{PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::access::part_key;
use craft_ui::runtime::env::{Env, Label, with_env};
use craft_ui::style::{ComponentStyle, FocusLook, StyleColor, StyleCx, SurfaceKind, grown};
use egui::{Rect, Response, Ui, Vec2, pos2};

use super::built_apart;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// One strip region: it draws into the strip's column and gets the body context.
pub type Region<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

/// One mixer channel. Its regions stand in the order of its [`StripLayout`]: the console's inserts, routing, pan, mode,
/// switches, fader and meter over a footer of value and name; or the desk's head (the host's region, then the name),
/// switches, pan, value, fader and meter over a footer of routing. In both, the region under the pan (`under_pan`)
/// follows the pan. The fader-and-meter region takes the remaining height; an absent region takes no room, and a strip
/// too short for its fader's least length leaves out the region under the pan first.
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
    under_pan: Option<Region<'a>>,
    /// In a desk of wide or large tracks, place two control-sized dials side by side when both fit.
    /// Opt in only when each of the pan and under-pan regions holds one such dial.
    #[prop]
    pair_pan_dials: bool,
    mode: Option<Region<'a>>,
    switches: Option<Region<'a>>,
    fader_meter: Option<Region<'a>>,
    value: Option<Region<'a>>,
    /// The order of the regions: the console's or the desk's.
    #[prop]
    layout: StripLayout,
    head: Option<Region<'a>>,
    /// Whether the desk strip is selected. Its surface changes from head to footer.
    #[prop]
    selected: bool,
    /// Whether this channel can be heard, accounting for mute and solo. An inaudible channel keeps its
    /// controls active and shows its name in the theme's muted ink. Defaults to true.
    #[prop]
    audible: bool,
    /// The strip's width role.
    #[prop]
    width: StripWidth,
    /// How the desk head shows the strip's name.
    #[prop]
    name_turn: NameTurn,
    key: Option<Arc<str>>,
    head_hint: Option<Label>,
}

craft_ui::words! {
    /// The words of a [`ChannelStrip`].
    pub struct ChannelStripWords {
        /// The tooltip of the desk head's select target, what a press on it does: `{name}` is the strip's name.
        head_hint: template "channelStrip.headHint" = "Click to select {name}";
    }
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
            under_pan: None,
            pair_pan_dials: false,
            mode: None,
            switches: None,
            fader_meter: None,
            value: None,
            layout: StripLayout::default(),
            head: None,
            selected: false,
            audible: true,
            width: StripWidth::default(),
            name_turn: NameTurn::default(),
            key: None,
            head_hint: None,
        }
    }

    /// Sets the tooltip of the desk head's select target: what a press on it does in the host (for example that a
    /// double click renames). Include the full name when it may be elided. Without a hint the head says that a
    /// click selects the named strip.
    pub fn head_hint(mut self, hint: impl Into<Label>) -> Self {
        self.head_hint = Some(hint.into());
        self
    }

    /// Sets the head region: in the desk layout the first section, run inside the head's select target before the
    /// strip's name. A region runs as often as the layout pass runs the body, hence `FnMut`.
    pub fn head(mut self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.head = Some(Box::new(region));
        self
    }

    /// Names the strip for automation: the desk head's select target is `<key>.select` and its name `<key>.name`.
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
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

    /// Sets the region under the pan, in both layouts: a second dial beside the pan's purpose (a stereo width). It is
    /// the first region a strip too short for the rest leaves out (`ContainerProps::fit_rank` in its stack), so the
    /// fader keeps its least length and the value and routing stay. With `pair_pan_dials`, it can share the pan's row.
    pub fn under_pan(mut self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.under_pan = Some(Box::new(region));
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

    /// Sets the value region: on a desk its buttons stand in a rack (`ControlPlace::Rack`), and one that shows a level
    /// is `Button::tight`, so its number fits a narrow strip.
    pub fn value(mut self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.value = Some(Box::new(region));
        self
    }

    /// Draws the strip, and reports the desk head's response and its activation this pass.
    pub fn show(mut self, ui: &mut Ui) -> ChannelStripOutput {
        // A track's strip is as wide as its width role; a clip's is at most that wide and narrows to share a short row.
        let role = self.width.role();
        let sizing = if self.kind == StripKind::Track { Sizing::RoleWidth(role) } else { Sizing::RoleWidthAtMost(role) };
        let mut head = None;
        let strip = built_apart(|| Row::new().sizing(Sizing::FillHeight).gap(Gap::None));
        let response = strip
            .show(ui, |ui, cx| {
                match self.layout {
                    StripLayout::Console => self.console(ui, sizing),
                    StripLayout::Desk => craft_ui::runtime::focus::in_spatial_column(ui, cx.id, |ui| self.desk(ui, sizing, &mut head)),
                }
                Divider::vertical().show(ui);
            })
            .output;
        let (head, head_clicks, head_mods) = match head {
            Some(HeadOutput { response, clicks, mods }) => (Some(response), clicks, mods),
            None => (None, 0, craft_keymap::Mods::NONE),
        };
        ChannelStripOutput { response, head, head_clicks, head_mods }
    }

    /// The console's column: inserts, routing, pan, mode, switches, fader and meter, over the value and the name.
    fn console(&mut self, ui: &mut Ui, sizing: Sizing) {
        let name = self.name.clone();
        let label = self.label.clone();
        let shade = if self.audible { Shade::Normal } else { Shade::Muted };
        let track = self.kind == StripKind::Track;
        let footer = |ui: &mut Ui, cx: &mut BodyCx<'_>| {
            if let Some(value) = self.value.as_mut() {
                value(ui, cx);
            }
            Divider::horizontal().show(ui);
            // The track's tag and its name are two words apart, as a bar's neighbouring items.
            built_apart(|| Row::new().fill_width().gap(Gap::Item)).show(ui, |ui, _| {
                Text::new(label.clone()).show(ui);
                Text::new(name.clone()).shade(shade).elide(Elide::End).tooltip(name.clone()).show(ui);
            });
        };
        let column_label = self.label.clone();
        let column = built_apart(|| Stack::new().label(column_label).sizing(sizing).surface(SurfaceKind::Raised).gap(Gap::Tight).footer(footer));
        column.show(ui, |ui, _| {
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
            // The second dial under the pan is the first region a short strip leaves out.
            ranked_section(ui, "under_pan", self.under_pan.as_deref_mut(), Some(1));
            if track {
                section(ui, "mode", self.mode.as_deref_mut());
            }
            // A track's switches stand centred under its mode; a clip's sit at the start, under its pan.
            if let Some(region) = self.switches.as_mut() {
                let align = if track { RowAlign::Center } else { RowAlign::Start };
                let mut switches = |ui: &mut Ui, _: &mut BodyCx<'_>| {
                    built_apart(|| Row::new().fill_width().align(align)).show(ui, |ui, cx| region(ui, cx));
                };
                section(ui, "switches", Some(&mut switches));
            }
            fader_section(ui, self.fader_meter.as_deref_mut(), track);
        });
    }

    /// The desk's column: the head (the host's region and the name, one select target), switches, pan, value, fader
    /// and meter, over the routing. It has no inserts or mode region: a desk host keeps inserts in a panel of its own.
    /// `head` takes the head's output of the column's last run, the real one.
    fn desk(&mut self, ui: &mut Ui, sizing: Sizing, head: &mut Option<HeadOutput>) {
        let audible = self.audible;
        let (name, selected, turn, key) = (self.name.clone(), self.selected, self.name_turn, self.key.clone());
        // The head keeps one hint across hover, press and release, including over the name. A separate
        // name tip would switch to the head's hint on press and back on release, rerunning an earlier reader.
        let head_hint = match self.head_hint.clone() {
            Some(hint) => hint,
            None => {
                let env = Env::of(ui);
                let resolved = env.view().resolve(&name);
                Label::from(env.words::<ChannelStripWords>().head_hint.fill(&[("name", resolved.as_str())]))
            }
        };
        let track = self.kind == StripKind::Track;
        let column_label = self.label.clone();
        let routing = self.routing.as_mut();
        let column = built_apart(|| {
            // A bank of strips has a shared backdrop. The gutters separate the flat columns,
            // and selection follows the whole signal path down to the sends.
            let env = Env::of(ui);
            let face = if selected {
                SurfaceKind::Chrome
            } else if env.view().contrast() == craft_theme::Contrast::High {
                SurfaceKind::Canvas
            } else if env.view().mode() == craft_theme::Mode::Dark {
                SurfaceKind::Background
            } else {
                SurfaceKind::Panel
            };
            let column = Stack::new().label(column_label).sizing(sizing).surface(face).gap(Gap::Tight);
            match routing {
                // A source strip has no send to itself. Keep the routing line under it so selecting
                // a different source cannot change the fader travel or the scale of its meters.
                Some(routing) => column.footer(move |ui, _| {
                    let line = Env::of(ui).tokens.size.control.md;
                    built_apart(|| Row::new().fill_width().align(RowAlign::Center).least_height(LeastHeight::Points(line)).gap(Gap::None))
                        .show(ui, |ui, cx| routing(ui, cx));
                }),
                None => column,
            }
        });
        column.show(ui, |ui, _| {
            let mut head_section = |ui: &mut Ui, _: &mut BodyCx<'_>| {
                let shown = StripHead::new(name.clone(), selected, key.as_deref()).tooltip(head_hint.clone()).show(ui, |ui, cx| {
                    if let Some(region) = self.head.as_mut() {
                        region(ui, cx);
                    }
                    strip_name(ui, &name, turn, audible, key.as_deref());
                });
                *head = Some(shown.output);
            };
            section(ui, "head", Some(&mut head_section));
            desk_control(ui, "switches", self.switches.as_mut(), None);
            if self.pair_pan_dials
                && self.kind == StripKind::Track
                && self.width.fits_pan_pair(ui)
                && let (Some(pan), Some(second)) = (self.pan.as_mut(), self.under_pan.as_mut())
            {
                let mut pair = |ui: &mut Ui, _: &mut BodyCx<'_>| {
                    built_apart(|| Row::new().fill_width().align(RowAlign::Center).gap(Gap::Stack)).show(ui, |ui, cx| {
                        pan(ui, cx);
                        second(ui, cx);
                    });
                };
                section(ui, "pan", Some(&mut pair));
            } else {
                desk_control(ui, "pan", self.pan.as_mut(), None);
                // The second dial under the pan is the first region a short strip leaves out.
                desk_control(ui, "under_pan", self.under_pan.as_mut(), Some(1));
            }
            // The value is a caption line over the fader: a button there (a peak that a press resets) stands as dense as a
            // rack's, so its number fits the narrowest strip.
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(ControlPlace::Rack);
                },
                |ui| desk_control(ui, "value", self.value.as_mut(), None),
            );
            fader_section(ui, self.fader_meter.as_deref_mut(), track);
        });
    }
}

/// What a channel strip reports.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ChannelStripOutput {
    /// The strip's response.
    pub response: Response,
    /// The desk head's response, for the host to hang its context menu from (`Menu::context`); `None` in the console
    /// layout.
    pub head: Option<Response>,
    /// The press count of the desk head's activation this pass: 0 when not activated, 1 for a click, a key or an
    /// assistive technology's click, 2 for a double click. A pass applies only its own input, so a second pass of the
    /// same frame reports 0 and a click counts once.
    pub head_clicks: u32,
    /// Modifiers of the head activation, for extending a bank selection with Shift or toggling one strip with Cmd.
    pub head_mods: craft_keymap::Mods,
}

/// The order of a strip's regions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StripLayout {
    /// The console's order: inserts, routing, pan, mode, switches, fader and meter, then the value and the name as the
    /// foot.
    #[default]
    Console,
    /// The desk's order: head (the host's region, then the name), switches, pan, value, fader and meter, then routing
    /// as the foot. It shows no inserts or mode region.
    Desk,
}

/// A track strip's width role.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StripWidth {
    /// `size.length.strip`: a console's strip.
    #[default]
    Console,
    /// `size.length.strip_narrow`: a desk's narrow strip.
    Narrow,
    /// `size.length.strip_wide`: a desk's wide strip.
    Wide,
    /// `size.length.strip_large`: a desk's large strip.
    Large,
    /// `size.length.strip_master_narrow`: the master's strip on a desk of narrow strips, a little wider than they are.
    MasterNarrow,
    /// `size.length.strip_master_wide`: the master's strip on a desk of wide strips.
    MasterWide,
    /// `size.length.strip_master_large`: the master's strip on a desk of large strips.
    MasterLarge,
}

impl StripWidth {
    /// Width of a strip in the row, including the divider drawn after the column.
    pub fn points(self, ui: &Ui) -> f32 {
        self.role().points(&Env::of(ui).tokens) + Divider::vertical().with_changes(ui).measure_in(ui, Proposal::Ideal).x
    }

    /// Use the narrower column in the bank so the master and the inserts keep their faders level.
    fn fits_pan_pair(self, ui: &Ui) -> bool {
        let tokens = &Env::of(ui).tokens;
        let lengths = &tokens.size.length;
        let room = match self {
            Self::Wide | Self::MasterWide => lengths.strip_wide.min(lengths.strip_master_wide),
            Self::Large | Self::MasterLarge => lengths.strip_large.min(lengths.strip_master_large),
            _ => return false,
        };
        room >= 2.0 * tokens.size.control.md + Gap::Stack.points(ui)
    }

    /// The width role of a strip of this width.
    fn role(self) -> LeastWidth {
        match self {
            StripWidth::Console => LeastWidth::Strip,
            StripWidth::Narrow => LeastWidth::StripNarrow,
            StripWidth::Wide => LeastWidth::StripWide,
            StripWidth::Large => LeastWidth::StripLarge,
            StripWidth::MasterNarrow => LeastWidth::StripMasterNarrow,
            StripWidth::MasterWide => LeastWidth::StripMasterWide,
            StripWidth::MasterLarge => LeastWidth::StripMasterLarge,
        }
    }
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

/// A cable from the strip with id `from` to the strip with id `to`, drawn in a band under the row's strips.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripRoute {
    /// The source strip's id.
    pub from: u64,
    /// The destination strip's id.
    pub to: u64,
    /// The kind of the route.
    pub kind: RouteKind,
    /// The route's level, 0 to 1; the cable's opacity follows it.
    pub level: f32,
}

/// What a strip row reports.
#[non_exhaustive]
pub struct StripRowOutput {
    /// The row's response.
    pub response: Response,
    /// The horizontal offset of the row's own scroll container, a pending jump included; 0 without fixed strips.
    pub scroll: f32,
    /// The row's own scroll container is still bringing the strip of a [`StripRow::reveal`] into view: the strip has
    /// not run in view yet, so its controls have no access nodes. A host that holds an automation request on a strip
    /// scrolled out of view asks for the reveal and holds the request while this holds. False without fixed strips.
    pub revealing: bool,
}

/// Shows `region`, the strip's section `name`, at least as tall as the tallest such section of the strips in the
/// `SectionGroup` around (a `StripRow`'s), so a strip whose section is shorter or empty (the Mix strip's routing and
/// pan) keeps its room and the sections under it line up across the row. An absent region takes no room.
fn section<F: FnMut(&mut Ui, &mut BodyCx<'_>) + ?Sized>(ui: &mut Ui, name: &'static str, region: Option<&mut F>) {
    ranked_section(ui, name, region, None);
}

/// The desk's lamp, dials and peak share a centre line even when the master is wider than the other strips.
fn desk_control(ui: &mut Ui, name: &'static str, region: Option<&mut Region<'_>>, rank: Option<u8>) {
    let Some(region) = region else { return };
    let mut centred = |ui: &mut Ui, _: &mut BodyCx<'_>| {
        built_apart(|| Row::new().fill_width().align(RowAlign::Center)).show(ui, |ui, cx| region(ui, cx));
    };
    ranked_section(ui, name, Some(&mut centred), rank);
}

/// Shows `region` as `section` does; with a `rank` the section leaves a strip too short for it, lowest rank first
/// (`ContainerProps::fit_rank` in the strip's stack).
fn ranked_section<F: FnMut(&mut Ui, &mut BodyCx<'_>) + ?Sized>(ui: &mut Ui, name: &'static str, region: Option<&mut F>, rank: Option<u8>) {
    let Some(region) = region else { return };
    let least = SectionGroup::height(ui, name);
    let row = built_apart(|| {
        let row = Row::new().fill_width().gap(Gap::None);
        let row = match rank {
            Some(rank) => row.fit_rank(rank),
            None => row,
        };
        match least {
            Some(least) => row.least_height(LeastHeight::Points(least)),
            None => row,
        }
    });
    row.show(ui, |ui, _| {
        let shown = built_apart(|| Stack::new().fill_width().gap(Gap::Tight)).show(ui, |ui, cx| region(ui, cx)).output;
        SectionGroup::report_shown(ui, name, &shown);
    });
}

/// Shows the fader-and-meter `region`, which takes the strip's remaining height. A track's fader keeps its least
/// length, which the strip reports, so a room too short for it scrolls the strips (in a body that scrolls along y)
/// rather than cutting them. A clip's strip fits its room's height, as the Clip Mixer's row scrolls only sideways: its
/// fader takes what is left, at least a control high.
fn fader_section<F: FnMut(&mut Ui, &mut BodyCx<'_>) + ?Sized>(ui: &mut Ui, region: Option<&mut F>, track: bool) {
    let Some(region) = region else { return };
    let env = Env::of(ui);
    let least = if track { env.tokens.size.fader.least } else { env.tokens.size.control.md };
    built_apart(|| Row::new().fill().gap(Gap::None).least_height(LeastHeight::Points(least))).show(ui, |ui, cx| region(ui, cx));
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
        built_apart(|| Row::new().sizing(Sizing::Fill).gap(Gap::Tight)).show(ui, |ui, _| {
            fader(ui);
            bridge(ui);
        });
    }
}

/// What the desk head reports: its response and the press count of its activation this pass.
struct HeadOutput {
    response: Response,
    clicks: u32,
    mods: craft_keymap::Mods,
}

impl Outcome for HeadOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The desk head shows its focus ring over the strip's own selection surface.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct StripHeadStyle {
    /// Padding around the head's content and the least size: none.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring. It is drawn over the strip's own selection surface.
    #[style(focus)]
    pub focus: FocusLook,
}

/// The desk head of a [`ChannelStrip`]: one select target over the host's head region and the strip's name, neither of
/// which takes a press, so a press anywhere in the head selects the strip. Shown only by `ChannelStrip`.
#[derive(craft_ui::contract::Component)]
#[component(container, unregistered)]
struct StripHead {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl StripHead {
    /// The head of the strip named `name`, selected or not, keyed `<key>.select` under the strip's key; without a key
    /// it takes the framework's derived one.
    fn new(name: Label, selected: bool, key: Option<&str>) -> Self {
        let head = StripHead { common: Common::new(), props: ContainerProps::new().sizing(Sizing::FillWidth).body_gap(Gap::Tight) }
            .label(name)
            .selected(selected);
        match key {
            Some(key) => head.automation_key(part_key(key, "select")),
            None => head,
        }
    }
}

impl Component for StripHead {
    // A list item reports its selected state whether or not it is selected; a button would report it as pressed.
    const ROLE: Role = Role::LIST_ITEM;
    const PARTS: bool = false;
    const OVERLAYS: bool = false;
    type Style = StripHeadStyle;
    type Output = HeadOutput;

    fn style(cx: &StyleCx<'_>, _: StripHeadStyleKey) -> StripHeadStyle {
        StripHeadStyle { metrics: Metrics::new(), focus: cx.focus_look() }
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    /// The head is a member of a roving group around its strip, as the strip's other controls are: in a mixer's
    /// spatial row the arrows walk from the head down the strip, and Tab visits the row once.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
    }

    /// The press count by the button's rule: a pointer release that activated gives its press's count, a key or an
    /// assistive technology's activation 1, no activation 0.
    fn finish(self, cx: Cx<'_, Self>) -> HeadOutput {
        let clicks = match (cx.activation(), cx.press().phase) {
            (Some(activation), PressPhase::Release { start, click: true, .. }) if !activation.by_key => start.clicks,
            (Some(_), _) => 1,
            (None, _) => 0,
        };
        HeadOutput { response: cx.response.clone(), clicks, mods: cx.activation().map_or(craft_keymap::Mods::NONE, |a| a.mods) }
    }
}

impl Container for StripHead {}

/// Shows the strip's name in the desk head, turned as `turn` says: an upward name stands centred across the strip.
fn strip_name(ui: &mut Ui, name: &Label, turn: NameTurn, audible: bool, key: Option<&str>) {
    match turn {
        NameTurn::Upward => {
            // A later, longer name can first come into view after earlier strips have been laid
            // out. Reserve the turned line's full run even for a short name.
            let length = Env::of(ui).tokens.size.length.strip_name;
            built_apart(|| Row::new().fill_width().align(RowAlign::Center).gap(Gap::None).least_height(LeastHeight::Points(length))).show(
                ui,
                |ui, _| {
                    StripName::new(name, turn, audible, key).show(ui);
                },
            );
        }
        NameTurn::Level => {
            StripName::new(name, turn, audible, key).show(ui);
        }
    }
}

/// The style of the desk head's name: the longest an upward name stands before it elides.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct StripNameStyle {
    /// Padding around the name and the least size: none.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The longest an upward name stands before it elides.
    #[style(closed = "the strip keeps an upward name's room from the same token; a `TokenAdjust` changes both")]
    most: f32,
    /// The name of a strip that is not audible: `text.muted`.
    pub muted: StyleColor,
}

/// The strip's name in the desk head, one line elided at its end with the head's shared tooltip: across the strip,
/// or turned a quarter to read upward. It takes no press, so a click on it reaches the head. Shown only by
/// `ChannelStrip`, one arrangement in every theme and density.
#[derive(craft_ui::contract::Component)]
#[component(unregistered)]
struct StripName {
    #[common]
    common: Common,
    turn: NameTurn,
    audible: bool,
}

impl StripName {
    /// The part showing `name` turned as `turn` says, keyed `<key>.name` under the strip's key.
    fn new(name: &Label, turn: NameTurn, audible: bool, key: Option<&str>) -> Self {
        // An elided name would otherwise generate its own hint and replace the head’s action on hover.
        let part = StripName { common: Common::new(), turn, audible }.label(name.clone()).tooltip("");
        match key {
            Some(key) => part.automation_key(part_key(key, "name")),
            None => part,
        }
    }
}

/// The name's run, unturned: layout and measure see it so, and an upward name only paints turned.
fn name_run(name: &str) -> TextRun<'_> {
    TextRun::new(name).elide()
}

impl Component for StripName {
    const ROLE: Role = Role::LABEL;
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = StripNameStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: StripNameStyleKey) -> StripNameStyle {
        StripNameStyle { metrics: Metrics::new(), most: cx.tokens.size.length.strip_name, muted: cx.color(cx.tokens.color.text.muted) }
    }

    /// A level name is a cut line across its room; an upward one is a line high across and its run's length, at most
    /// `most`, along the strip.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let run = name_run(cx.resolved.label);
        match self.turn {
            NameTurn::Upward => {
                let layout = cx.layout_at(&run, cx.style.most);
                let length = if layout.elided { cx.style.most } else { layout.size().x };
                Vec2::new(layout.size().y, length)
            }
            NameTurn::Level => {
                if cx.proposal == Proposal::Min {
                    return cx.least(&run).size();
                }
                let layout = cx.layout(&run);
                match cx.room {
                    Some(room) if layout.elided => Vec2::new(room, layout.size().y),
                    _ => layout.size(),
                }
            }
        }
    }

    fn cut_first(&self) -> bool {
        self.turn == NameTurn::Level
    }

    /// The head owns hover, press and focus over the entire name.
    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let draw = ui.draw();
        let rect = cx.content_rect;
        let run = name_run(cx.resolved.label);
        let run = if self.audible { run } else { run.color(cx.style.muted) };
        match self.turn {
            NameTurn::Upward => {
                let layout = draw.layout(&run.rotated(-FRAC_PI_2), rect.height());
                // The run turns about its layout's top-left corner, so that corner stands at the rect's bottom start
                // and the turned run rises inside the rect. The rect is one line wide, so its bottom left is its
                // bottom start in either direction.
                draw.galley(rect.left_bottom(), &layout);
            }
            NameTurn::Level => {
                draw.text(rect, &run);
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Strips side by side, each `Lazy` by stable id. Without fixed strips the row stands in the caller's scroll body;
/// with `fixed`, the leading strips stand still and the rest scroll in the row's own horizontal scroll container, and
/// the row stands in a body that scrolls only along y. With `share`, surplus width is shared and a short row narrows
/// strips before scrolling. The widths `share` works from are the strips' content width and least width, and for
/// strips out of view `Lazy`'s kept extent. The row keeps no state of its own between passes: the routes are drawn
/// from the rects of this pass's strips and the order of `ids`, and the scroll offset is the container's own.
#[must_use = "show the row with `show`"]
#[derive(Pattern, Props)]
pub struct StripRow {
    label: Label,
    /// Whether surplus width is shared among the strips.
    #[prop]
    share: bool,
    /// How many leading strips stand fixed, before the scrolling rest.
    #[prop]
    fixed: usize,
    /// Width of the scrolling strips in a uniform desk. A reveal leaves a strip already in
    /// view where it stands, so choosing it does not scroll its neighbours away.
    #[prop]
    strip_width: Option<StripWidth>,
    key: Option<Arc<str>>,
    /// The id of the strip to scroll into view: a request, sent in the pass that asks for it.
    #[prop]
    reveal: Option<u64>,
    /// The routes, drawn in a band the row keeps under its strips while it has any.
    #[prop]
    routes: Vec<StripRoute>,
}

impl StripRow {
    /// A row named `label`.
    pub fn new(label: impl Into<Label>) -> Self {
        Self { label: label.into(), share: false, fixed: 0, strip_width: None, key: None, reveal: None, routes: Vec::new() }
    }

    /// Names the row for automation: with fixed strips its scroll container is `<key>.scroll`.
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Shows one strip per id in `ids`, each drawn by `strips` with its index; strip `i` is kept by `ids[i]`. The fixed
    /// strips are `ids[..fixed]`.
    pub fn show(self, ui: &mut Ui, ids: &[u64], strips: impl FnMut(&mut Ui, usize)) -> StripRowOutput {
        if !self.share {
            return self.lay_out(ui, ids, strips);
        }
        // Strips that share the row count at the width they ask for. Counted in what is left of the line, the strip at
        // the view's end would count at its least and keep it while the others shared out the room it gave up.
        with_env(
            ui,
            |overrides| {
                overrides.values.set(RowUnitCount::Asked);
            },
            |ui| self.lay_out(ui, ids, strips),
        )
    }

    fn lay_out(self, ui: &mut Ui, ids: &[u64], mut strips: impl FnMut(&mut Ui, usize)) -> StripRowOutput {
        let StripRow { label, share, fixed, strip_width, key, reveal, routes } = self;
        let fixed = fixed.min(ids.len());
        let env = Env::of(ui);
        // Free-width strips use the old column-of-fields estimate until they have run.
        let estimate = strip_width.map_or(env.tokens.size.length.field.md, |width| width.points(ui));
        let rtl = env.view().direction().is_rtl();
        // The strips are as tall as the row's room: in a body scrolling along y, the view's height or the strips' need,
        // whichever is taller. With fixed strips the row also fills the width, which its scroll container takes.
        let sizing = if share || fixed > 0 { Sizing::Fill } else { Sizing::FillHeight };
        // A console without a fixed bank or a cable rail scrolls in its caller. Place the row
        // directly in that scroll body so its full height contributes to the scroll extent. A
        // filling stack here would instead report the visible height and cut off the names.
        if fixed == 0 && routes.is_empty() {
            let row = built_apart(|| Row::new().label(label).gap(Gap::Tight).sizing(sizing));
            let shown = row.show(ui, |ui, _| {
                SectionGroup::scope(ui, "sections", |ui| {
                    for (index, id) in ids.iter().enumerate() {
                        Lazy::new(id, estimate).reveal(reveal == Some(*id)).show(ui, |ui| strips(ui, index));
                    }
                });
            });
            return StripRowOutput { response: shown.output, scroll: 0.0, revealing: false };
        }
        // Where each strip that ran in the row's last run stands, the scroll container's view, and its id.
        let mut placed: Vec<Option<Rect>> = vec![None; ids.len()];
        let mut view = None;
        let mut owner = None;
        // The strips stand over the band of the routes' rails, which the column has only when the row has routes.
        let column = built_apart(|| Stack::new().gap(Gap::None).sizing(sizing));
        let shown = column.show(ui, |ui, cx| {
            placed.iter_mut().for_each(|rect| *rect = None);
            view = None;
            let scroll_owner = cx.id.with("strips");
            let row = built_apart(|| Row::new().label(label.clone()).gap(Gap::Tight).sizing(sizing));
            let strips_row = row.show(ui, |ui, _| {
                // The strips share each section's height, so their faders start level whatever sections a strip lacks.
                SectionGroup::scope(ui, "sections", |ui| {
                    let mut run = |ui: &mut Ui, index: usize, lazy: Lazy| {
                        lazy.show(ui, |ui| {
                            strips(ui, index);
                            ui.min_rect()
                        })
                    };
                    if fixed == 0 {
                        for (index, id) in ids.iter().enumerate() {
                            placed[index] = run(ui, index, Lazy::new(id, estimate).reveal(reveal == Some(*id)));
                        }
                        return;
                    }
                    for (index, id) in ids[..fixed].iter().enumerate() {
                        placed[index] = run(ui, index, Lazy::new(id, estimate));
                    }
                    let scroller = built_apart(|| {
                        let scroller = Stack::new().fill().gap(Gap::None).scroll(Scroll::horizontal()).id(scroll_owner);
                        match &key {
                            Some(key) => scroller.automation_key(part_key(key, "scroll")),
                            None => scroller,
                        }
                    });
                    let scrolled = scroller.show(ui, |ui, _| {
                        let inner = built_apart(|| Row::new().gap(Gap::Tight).sizing(if share { Sizing::Fill } else { Sizing::FillHeight }));
                        inner.show(ui, |ui, _| {
                            let anchor = reveal.and_then(|id| {
                                let target = ids[fixed..].iter().position(|item| *item == id)?;
                                let start = if strip_width.is_some() { visible_anchor(ui, target, estimate, rtl)? } else { target };
                                Some(fixed + start)
                            });
                            for (index, id) in ids.iter().enumerate().skip(fixed) {
                                placed[index] = run(ui, index, Lazy::new(id, estimate).reveal(anchor == Some(index)));
                            }
                        });
                    });
                    view = Some(scrolled.output.rect);
                });
            });
            if fixed > 0 {
                owner = Some(scroll_owner);
            }
            if !routes.is_empty() {
                // Without fixed strips the view is the part of the strips the caller's scroll body shows.
                let view = view.unwrap_or_else(|| strips_row.output.rect.intersect(ui.clip_rect()));
                let ends = RouteEnds::new(&placed, fixed, view, rtl);
                let cables = routes.iter().filter_map(|route| ends.cable(ids, route)).collect();
                RouteCables { common: Common::new(), cables }.show(ui);
            }
        });
        let scroll = owner.map_or(0.0, |owner| scroll_position(ui.ctx(), owner).x as f32);
        let revealing = owner.is_some_and(|owner| scroll_revealing(ui.ctx(), owner));
        StripRowOutput { response: shown.output, scroll, revealing }
    }
}

/// Lazy reveals align the requested item to the leading edge. In a uniform bank, align the nearest
/// possible strip there instead, keeping the selected strip and as many of its neighbours in sight
/// as possible. A selection already in view should leave even a manually scrolled offset alone.
fn visible_anchor(ui: &Ui, target: usize, width: f32, rtl: bool) -> Option<usize> {
    let clip = ui.clip_rect();
    let origin = ui.next_widget_position().x;
    let offset = if rtl { origin - clip.right() } else { clip.left() - origin };
    let pitch = (width + Gap::Tight.points(ui)).max(1.0);
    let start = target as f32 * pitch - offset;
    if start < -0.5 {
        Some(target)
    } else if start + width > clip.width() + 0.5 {
        let before = ((clip.width() + 0.5 - width) / pitch).floor().max(0.0) as usize;
        Some(target.saturating_sub(before))
    } else {
        None
    }
}

/// Where routes meet the strips of one pass: the rects of the strips that ran, the scroll view and which strips are
/// in it.
struct RouteEnds<'p> {
    placed: &'p [Option<Rect>],
    fixed: usize,
    view: Rect,
    rtl: bool,
    /// The first scrolling strip whose rect meets the view; past the last strip when none does.
    first_in_view: usize,
}

impl<'p> RouteEnds<'p> {
    fn new(placed: &'p [Option<Rect>], fixed: usize, view: Rect, rtl: bool) -> Self {
        let meets = |rect: &Option<Rect>| rect.is_some_and(|rect| rect.x_range().intersects(view.x_range()));
        let first_in_view = (fixed..placed.len()).find(|&index| meets(&placed[index])).unwrap_or(placed.len());
        RouteEnds { placed, fixed, view, rtl, first_in_view }
    }

    /// Where a cable meets the strip at `index`, and whether that strip is in view. A fixed strip and a strip that ran
    /// this pass with its rect meeting the view are met at their middle, kept inside the view. Any other strip (not
    /// built, or built out of view because it holds focus) is met at the view's edge on its side: the leading edge
    /// when it comes before the first strip in view in `ids`, else the trailing one.
    fn end(&self, index: usize) -> (f32, bool) {
        if let Some(rect) = self.placed[index] {
            if index < self.fixed {
                return (rect.center().x, true);
            }
            if rect.x_range().intersects(self.view.x_range()) {
                return (rect.center().x.clamp(self.view.left(), self.view.right()), true);
            }
        }
        let leading = index < self.first_in_view;
        (if leading != self.rtl { self.view.left() } else { self.view.right() }, false)
    }

    /// The cable of `route` over the strips `ids`; none for a route whose ends are not both in the row, or the same.
    fn cable(&self, ids: &[u64], route: &StripRoute) -> Option<Cable> {
        let from = ids.iter().position(|id| *id == route.from)?;
        let to = ids.iter().position(|id| *id == route.to)?;
        if from == to {
            return None;
        }
        let (from, from_shown) = self.end(from);
        let (to, to_shown) = self.end(to);
        Some(Cable { from, from_shown, to, to_shown, kind: route.kind, level: route.level })
    }
}

/// One route as drawn: the x where it leaves its source and where it reaches its destination, and whether each is in
/// view.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cable {
    from: f32,
    from_shown: bool,
    to: f32,
    to_shown: bool,
    kind: RouteKind,
    level: f32,
}

/// The opacity of a route at level 0: a low send stays visible, and the cable grows opaque with its level.
const ROUTE_FLOOR: f32 = 0.45;

/// The style of a row's routes: the rails' colours, the band's height, where in the band the cables leave their sources
/// and run along their rails, the arrowhead's half-width and the source's dot. Offsets are from the band's top.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct RouteCablesStyle {
    /// The least size. The band is drawn across the whole rect: padding only makes it larger, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The rail of a send, and every source's dot: `status.good.solid`.
    pub send: StyleColor,
    /// The rail of a sidechain: `accent.indicator`.
    pub sidechain: StyleColor,
    /// The band's least height: the source's dot, both rails and the room under the lower one. A lower rail makes it higher.
    pub band: f32,
    /// Where a cable leaves its source, at the centre of the source's dot: no nearer the band's top than the dot's radius.
    pub source: f32,
    /// The upper rail, the sidechains'.
    pub sidechain_rail: f32,
    /// The lower rail, the sends'.
    pub send_rail: f32,
    /// Half the width of an arrowhead's base.
    pub arrow: f32,
    /// The radius of the source's dot.
    pub dot: f32,
}

/// The routes of a [`StripRow`], drawn in a band under its strips: each cable leaves its source's foot, drops to its
/// rail (a sidechain on the upper rail in the accent, a send on the lower in the good status colour), runs to its
/// destination and ends there in an arrow when the destination is in view; a dot marks a source in view. Shown only
/// by `StripRow`.
#[derive(craft_ui::contract::Component)]
#[component(unregistered)]
struct RouteCables {
    #[common]
    common: Common,
    cables: Vec<Cable>,
}

impl Component for RouteCables {
    const ROLE: Role = Role::None;
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    const SHOWS_LABEL: bool = false;
    type Style = RouteCablesStyle;
    type Output = Response;

    /// The rails stand one tight gap apart under the source's dot, with a tight gap under the lower one.
    fn style(cx: &StyleCx<'_>, _: RouteCablesStyleKey) -> RouteCablesStyle {
        let (gap, dot) = (cx.tokens.space.gap.tight, cx.tokens.stroke.thick);
        let sidechain_rail = dot + gap;
        let send_rail = sidechain_rail + gap;
        RouteCablesStyle {
            metrics: Metrics::new(),
            send: cx.color(cx.tokens.color.status.good.solid),
            sidechain: cx.color(cx.tokens.color.accent.indicator),
            band: send_rail + gap,
            source: dot,
            sidechain_rail,
            send_rail,
            arrow: gap,
            dot,
        }
    }

    /// As wide as its column: the band spans the strips over it.
    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    /// The band is as high as its rails need and asks for no width of its own.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        let rails = style.send_rail.max(style.sidechain_rail) + cx.tokens.space.gap.tight;
        let dot = style.source.max(style.dot) + style.dot;
        Vec2::new(0.0, style.band.max(rails).max(grown(dot, cx.tokens.stroke.thick + cx.tokens.stroke.thick)))
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let draw = ui.draw();
        let top = cx.rect.top() + style.source.max(style.dot);
        for cable in &self.cables {
            let (color, rail) = match cable.kind {
                RouteKind::Sidechain => (style.sidechain, cx.rect.top() + style.sidechain_rail),
                RouteKind::Send => (style.send, cx.rect.top() + style.send_rail),
            };
            let share = ROUTE_FLOOR + (1.0 - ROUTE_FLOOR) * cable.level.clamp(0.0, 1.0);
            draw.faded(share, |draw| {
                let path = vec![pos2(cable.from, top), pos2(cable.from, rail), pos2(cable.to, rail)];
                draw.stroke(&PaintShape::Path(path), StrokeWidth::Medium, color);
                if cable.to_shown {
                    let arrow = vec![pos2(cable.to - style.arrow, rail), pos2(cable.to + style.arrow, rail), pos2(cable.to, top)];
                    draw.fill(&PaintShape::Polygon(arrow), color);
                }
            });
        }
        for cable in self.cables.iter().filter(|cable| cable.from_shown) {
            draw.fill(&PaintShape::Circle(pos2(cable.from, top), style.dot), style.send);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
