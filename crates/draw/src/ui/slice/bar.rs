//! [`SliceBar`]: the members the Slice tools add to the app's options `Bar`.

use super::tool::fixed_size_pixels;
use super::{SliceCommand, SliceMode, SliceToolSettings, SliceToolWords, SliceWords};
use craft_behavior::PixelSize;
use craft_behavior::geometry::Constraint;
use craft_ui::bars::{BarItem, BarItems, ConstraintFields, ItemDisplay};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Entry, NoValue, Outcome, Props as _, Show as _};
use craft_ui::display::{Divider, Elide, Shade, Text};
use craft_ui::runtime::env::{Env, UnitKind};
use craft_ui::style::TypeRole;
use egui::{Response, Ui};

/// The Fixed Size unit, the units menu's list, the document's resolution and its size.
#[derive(Clone, Copy)]
struct SizeUnits<'a> {
    unit: UnitKind,
    units: &'a [Entry<UnitKind>],
    pixels_per_inch: f64,
    document: PixelSize,
}

/// What [`SliceBar`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct SliceBarOutput {
    /// The members' response.
    pub response: Response,
    /// The Style, Width, Height or Hide Auto Slices changed: tool settings, no undo step. The settings the bar was
    /// given hold the new values.
    pub settings_changed: bool,
    /// A unit picked from a Fixed Size field's menu; reported only with [`SliceBar::size_units`].
    pub unit_picked: Option<UnitKind>,
}

impl Outcome for SliceBarOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The members a Slice tool adds to the options bar.
///
/// - Slice: the Style, Width, swap and Height cells ([`ConstraintFields`]) over [`SliceToolSettings::style`], a rule,
///   Slices From Guides. Fixed Size shows in the units of [`size_units`](Self::size_units). In pixels it holds whole
///   pixels: a fraction of a pixel is dropped (a typed 2.5 px is 2 px), also from the settings the bar was given. In
///   another unit it holds the exact length, and [`SliceTool`](super::SliceTool) drops the fraction when it draws.
/// - Select: Promote, Divide…, Delete, a rule, the Hide Auto Slices check box, a rule, Slice Options….
/// - The buttons are the commands of [`SliceCommand`]: the app gates them with [`SliceCommand::enabled`] as command
///   state, and takes them when they run.
/// - [`locked`](Self::locked): a muted notice after the members in both modes, with no rule before it.
/// - Keyboard: each member is a Tab stop in the bar's order.
#[must_use = "show the members with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct SliceBar<'a> {
    mode: SliceMode,
    settings: &'a mut SliceToolSettings,
    size_units: Option<SizeUnits<'a>>,
    locked: bool,
}

impl<'a> SliceBar<'a> {
    /// The members of `mode` over `settings`, which the Style, Width, Height and Hide Auto Slices write through.
    pub fn new(mode: SliceMode, settings: &'a mut SliceToolSettings) -> Self {
        SliceBar { mode, settings, size_units: None, locked: false }
    }

    /// Shows the muted "slices are locked" notice after the members in both modes.
    pub fn locked(mut self, on: bool) -> Self {
        self.locked = on;
        self
    }

    /// Shows Fixed Size in `unit`, with `units` in the units menu (the app's ruler units), converting through the
    /// document's resolution `pixels_per_inch` and its size `document`. Without it Fixed Size is in pixels with no menu.
    pub fn size_units(mut self, unit: UnitKind, units: &'a [Entry<UnitKind>], pixels_per_inch: f64, document: PixelSize) -> Self {
        self.size_units = Some(SizeUnits { unit, units, pixels_per_inch, document });
        self
    }

    /// Adds the members to the bar's row.
    pub fn show(self, ui: &mut Ui) -> SliceBarOutput {
        let SliceBar { mode, settings, size_units, locked } = self;
        let words = Env::of(ui).words::<SliceWords>();
        let text = |commands: &[SliceCommand]| {
            BarItems::new(commands.iter().map(|&command| BarItem::new(command).display(ItemDisplay::Text)).collect()).label(words.commands.clone())
        };
        let settings_changed;
        let mut unit_picked = None;
        let response = match mode {
            SliceMode::Slice => {
                // A slice is whole pixels, so Fixed Size in pixels holds what the tool draws and the fields show it: a
                // typed 2.5 is 2. A value that only loses its fraction is no change, so the settings the bar was given
                // lose theirs before the fields read them. In another unit the settings keep the exact length, so
                // the field is given back the value it proposed while it is typed in or scrubbed; the tool drops
                // the fraction when it draws. An edit that also switches to another unit ("0.1 in" typed in a pixel
                // field) is a length in that unit, so it keeps its fraction too.
                let pixels = size_units.is_none_or(|units| units.unit == UnitKind::Pixels);
                let whole = |style: Constraint, pixels: bool| match style {
                    Constraint::Size(w, h) if pixels => Constraint::Size(fixed_size_pixels(w), fixed_size_pixels(h)),
                    other => other,
                };
                let before = whole(settings.style, pixels);
                let mut style = before;
                let mut fields = ConstraintFields::new(Bind::bound(&mut style));
                if let Some(SizeUnits { unit, units, pixels_per_inch, document }) = size_units {
                    fields = fields.size_units(unit, units, pixels_per_inch, document);
                }
                let shown = fields.show(ui);
                unit_picked = shown.unit_picked;
                let style = whole(style, pixels && unit_picked.is_none_or(|unit| unit == UnitKind::Pixels));
                settings_changed = style != before;
                settings.style = style;
                Divider::vertical().show(ui);
                text(&[SliceCommand::FromGuides]).show(ui).response
            }
            SliceMode::Select => {
                text(&[SliceCommand::Promote, SliceCommand::Divide, SliceCommand::Delete]).show(ui);
                Divider::vertical().show(ui);
                let hide = Checkbox::new(Bind::bound(&mut settings.hide_auto)).label(words.hide_auto.clone()).show(ui);
                settings_changed = hide.value().is_some();
                Divider::vertical().show(ui);
                text(&[SliceCommand::Options]).show(ui).response
            }
        };
        if locked {
            let notice = Env::of(ui).words::<SliceToolWords>().locked.clone();
            Text::new(notice).shade(Shade::Muted).role(TypeRole::Caption).elide(Elide::End).show(ui);
        }
        SliceBarOutput { response, settings_changed, unit_picked }
    }
}
