//! The mixer channel strip and the row of strips.

use craft_ui::contract::{BodyCx, Pattern, Props};
use craft_ui::runtime::env::Label;
use egui::{Response, Ui};

use super::controls::Fader;
use super::meter::MeterBridge;

/// One strip region: it draws into the strip's column and gets the body context.
pub type Region<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

/// One mixer channel. Its regions stand in production's order; the fader-and-meter region takes the remaining height; an
/// absent region takes no room.
#[must_use = "show the strip with `show`"]
#[allow(dead_code)] // P3(audio-w3): au.C18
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
    // Chosen in stage 1 (the contract gives no `new` or builder signatures); writers confirm.
    pub fn new(label: impl Into<Label>, name: impl Into<Label>) -> Self {
        let _ = (label.into(), name.into());
        todo!("au.C18")
    }

    /// Sets the inserts region.
    pub fn slots(self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        let _ = region;
        todo!("au.C18")
    }

    /// Sets the routing region.
    pub fn routing(self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        let _ = region;
        todo!("au.C18")
    }

    /// Sets the pan region.
    pub fn pan(self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        let _ = region;
        todo!("au.C18")
    }

    /// Sets the mode region.
    pub fn mode(self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        let _ = region;
        todo!("au.C18")
    }

    /// Sets the switches region.
    pub fn switches(self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        let _ = region;
        todo!("au.C18")
    }

    /// Sets the fader-and-meter region, which takes the remaining height.
    pub fn fader_meter(self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        let _ = region;
        todo!("au.C18")
    }

    /// Sets the value region.
    pub fn value(self, region: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        let _ = region;
        todo!("au.C18")
    }

    /// Draws the strip.
    pub fn show(self, ui: &mut Ui) -> Response {
        let _ = ui;
        todo!("au.C18")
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
pub fn fader_meter(fader: Fader<'_>, bridge: MeterBridge<'_>) -> impl FnMut(&mut Ui, &mut BodyCx<'_>) {
    move |_ui: &mut Ui, _cx: &mut BodyCx<'_>| {
        let _ = (&fader, &bridge);
        todo!("au.C19")
    }
}

/// Strips side by side in the caller's scroll body, each `Lazy` by index. With `share`, surplus width is shared and a
/// short row narrows strips before scrolling. The widths `share` works from are the strips' content width and least
/// width, and for strips out of view `Lazy`'s kept extent; the row keeps no state of its own between passes.
#[must_use = "show the row with `show`"]
#[allow(dead_code)] // P3(audio-w3): au.C20
#[derive(Pattern, Props)]
pub struct StripRow {
    label: Label,
    /// Whether surplus width is shared among the strips.
    #[prop]
    share: bool,
}

impl StripRow {
    /// A row named `label`.
    // Chosen in stage 1 (the contract gives no `new`); writers confirm.
    pub fn new(label: impl Into<Label>) -> Self {
        let _ = label.into();
        todo!("au.C20")
    }

    /// Shows one strip per id in `ids`, each drawn by `strips` with its index; strip `i` is kept by `ids[i]`.
    pub fn show(self, ui: &mut Ui, ids: &[u64], strips: impl FnMut(&mut Ui, usize)) {
        let _ = (ui, ids, strips);
        todo!("au.C20")
    }
}
