//! `BarHome` and `BarTool`: the parts an options bar starts with, before the tool's options.

use crate::buttons::{IconButton, PopupMark, ToggleButton};
use crate::contract::{Bind, EditResponse, NoValue, Outcome, PopupKind, Props as _, Show as _};
use crate::controls::disclosure::DisclosureGlyph;
use crate::display::{Divider, Icon};
use crate::primitives::IconSpec;
use crate::runtime::env::Label;
use craft_behavior::IconId;
use egui::{Response, Ui};

/// The Home button at the start of an options bar: a toggle with the home icon at the standard control size, as tall
/// as a bar's tool icons, then a rule. The host decides what
/// it shows and when it can toggle.
#[must_use = "show the button with `show`"]
#[derive(crate::contract::Pattern)]
pub struct BarHome<'a> {
    label: Label,
    on: Bind<'a, bool>,
    enabled: bool,
}

impl<'a> BarHome<'a> {
    /// A Home button named `label` over `on`.
    pub fn new(label: impl Into<Label>, on: Bind<'a, bool>) -> Self {
        BarHome { label: label.into(), on, enabled: true }
    }

    /// Whether the button takes input; it is enabled by default.
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// Shows the button and the rule after it.
    pub fn show(self, ui: &mut Ui) -> EditResponse<bool> {
        let shown = ToggleButton::new(self.label, self.on).icon(IconSpec::svg(IconId::new("home"))).icon_only().enabled(self.enabled).show(ui);
        Divider::vertical().show(ui);
        shown.edit
    }
}

/// What a [`BarTool`] reports: the tool button's response. The host can open a picker on activation and attach a
/// context menu (Reset Tool, Reset All Tools) with `Menu::context`.
#[derive(Debug)]
#[non_exhaustive]
pub struct BarToolOutput {
    /// The tool button's response.
    pub response: Response,
}

impl Outcome for BarToolOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The active tool's icon at the start of an options bar, after Home: the icon, the dropdown arrow that tells it has
/// a menu, then a rule. The host attaches the tool's context menu to the response. With [`Self::preset_picker`],
/// the icon and arrow activate one named button for the host's picker.
#[must_use = "show the icon with `show`"]
#[derive(crate::contract::Pattern)]
pub struct BarTool {
    icon: IconId,
    label: Label,
    enabled: bool,
    picker_open: Option<bool>,
}

impl BarTool {
    /// The icon `icon` of the tool named `label`.
    pub fn new(icon: IconId, label: impl Into<Label>) -> Self {
        BarTool { icon, label: label.into(), enabled: true, picker_open: None }
    }

    /// Whether the icon takes input; it is enabled by default. The arrow draws in the disabled look with it.
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// Puts the arrow in the picker button's hit area and reports whether the picker's dialog is open.
    /// The accessible name stays available without showing it as a hover tooltip.
    pub fn preset_picker(mut self, open: bool) -> Self {
        self.picker_open = Some(open);
        self
    }

    /// Shows the icon, its arrow and the rule after them.
    pub fn show(self, ui: &mut Ui) -> BarToolOutput {
        let button = IconButton::new(self.icon).label(self.label).enabled(self.enabled);
        let shown = if let Some(open) = self.picker_open {
            // An explicit empty tooltip suppresses the icon button's implicit label tooltip.
            button.popup(PopupKind::Dialog).popup_mark(PopupMark::Beside).expanded(open).tooltip("").show(ui)
        } else {
            let shown = button.show(ui);
            Icon::new(DisclosureGlyph::dropdown_of(crate::runtime::env::Env::of(ui).get())).enabled(self.enabled).show(ui);
            shown
        };
        Divider::vertical().show(ui);
        BarToolOutput { response: shown.response }
    }
}
