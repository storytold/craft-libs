//! `ColorPopover`: a colour well that opens a Compact colour picker in a popover.

use craft_behavior::EditEvents;
use craft_behavior::overlay::{Align, MinWidth, Side};
use craft_theme::Srgba;
use craft_ui::choice::Swatch;
use craft_ui::contract::overlay::{Anchor, Dismiss, DragBounds, Place};
use craft_ui::contract::{Bind, Outcome, Pattern, Props, Remember as _, SaveKey, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Stack;
use craft_ui::popover::Popover;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::sections::{HeaderAction, HeaderStrength, TitleRow};
use egui::{Response, Ui};
use std::sync::Arc;

use super::{ColorPicker, ColorPickerLayout, ColorPickerOutput, PickedColor, ScreenPickGesture, ShownSpace};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The setup closure of the picker in the popover.
type Setup<'a> = Box<dyn for<'b> Fn(ColorPicker<'b>) -> ColorPicker<'b> + 'a>;

/// The popover's own state while its well is shown.
#[derive(Clone, Default)]
struct Session {
    open: bool,
}

/// A [`ColorPicker`] (Compact) in a popover under a colour well, as PhotoCraft's colour button.
///
/// - The well is a `Swatch` named `label`; a click, Enter or Space opens the popover and the hex field takes the
///   focus with its text selected.
/// - The popover hangs below the well, or above it when there is no room, and keeps that side while it is open. It is
///   as wide as the picker.
/// - It closes on a press outside, a click on the well and Escape while no gesture runs (an Escape that cancels a
///   gesture is the picker's). The colour stays as edited, and the focus returns to the well unless it moved to
///   another control.
/// - Edits are the picker's: one step per gesture, so the popover edits live.
/// - A caller that draws its own opener (a gradient stop) hands it over with [`anchor`](ColorPopover::anchor); the
///   caller closes the popover by writing `false` to the binding it gave. That binding, else the well's own state, is
///   the one open state of either kind.
/// - [`ColorPopoverKind::Window`]: a window beside the panel the well stands in (beside the well when no panel holds
///   it), moved by its title, resized at its edges to a size kept under [`remember`](ColorPopover::remember), and
///   closed by its Close button.
#[must_use = "show the popover with `show`"]
#[derive(Pattern, Props)]
pub struct ColorPopover<'a> {
    label: Label,
    value: Bind<'a, PickedColor>,
    /// A stable script name for the well.
    #[prop(into)]
    automation_key: Option<Arc<str>>,
    setup: Option<Setup<'a>>,
    anchor: Option<(Response, Bind<'a, bool>)>,
    wide: bool,
    kind: ColorPopoverKind,
    dismiss: Option<Dismiss>,
    remember: Option<SaveKey>,
    below: Option<BelowBody<'a>>,
}

/// The body the popover shows below the picker.
type BelowBody<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

/// What [`ColorPopover::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the edit"]
pub struct ColorPopoverOutput {
    /// The well's response, or the anchor's.
    pub response: Response,
    /// The edits of the picker in the popover, in order; empty while the popover is closed.
    pub events: EditEvents<PickedColor>,
    /// The picker's screen-pick button was pressed; the app drives its `ScreenPick`.
    pub screen_pick: Option<ScreenPickGesture>,
    /// Whether the popover is open after this pass.
    pub open: bool,
    /// How the popover closed in this pass, `None` while it stays open: `Escape` for Escape, `Requested` for a
    /// [`ColorPopoverKind::Window`]'s Close button, `Outside` for a press outside. A caller that keeps a pick waiting
    /// across Escape still closes on Close. A click on the well, or the caller writing `false`, reports none.
    pub closed: Option<CloseReason>,
    /// A press outside the popover was seen this pass.
    pub pressed_outside: bool,
    /// The picker's compare block restored the current colour this pass.
    pub restored: bool,
    /// The space the user switched the picker to this pass.
    pub space: Option<ShownSpace>,
    /// The model the user switched the picker to this pass.
    pub model: Option<&'static str>,
}

/// Where a [`ColorPopover`]'s picker opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ColorPopoverKind {
    /// Hanging from the well, as a popover.
    #[default]
    Hanging,
    /// A titled, movable, resizable window beside the well's panel, with a Close header.
    Window,
}

impl Outcome for ColorPopoverOutput {
    type Value = PickedColor;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.response.story_facts()
    }
}

impl<'a> ColorPopover<'a> {
    /// A well named `label` (its accessible name, translated: "Fill colour") over `value`, opening a picker.
    pub fn new(label: impl Into<Label>, value: Bind<'a, PickedColor>) -> Self {
        ColorPopover {
            label: label.into(),
            value,
            automation_key: None,
            setup: None,
            anchor: None,
            wide: false,
            kind: ColorPopoverKind::Hanging,
            dismiss: None,
            remember: None,
            below: None,
        }
    }

    /// Sets up the picker in the popover (alpha, eyedropper, constraint, models): `setup` gets the Compact picker the
    /// popover made, in each run of the popover's body, so the measuring run and the real run show the same picker.
    pub fn picker(mut self, setup: impl for<'b> Fn(ColorPicker<'b>) -> ColorPicker<'b> + 'a) -> Self {
        self.setup = Some(Box::new(setup));
        self
    }

    /// The well fills the width of its row, as a property row's colour value does, instead of standing square.
    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    /// Hangs the popover from `opener`, which the caller drew, and opens it while `open` is true. The caller opens it
    /// on the opener's click and closes it by writing `false`.
    pub fn anchor(mut self, opener: &Response, open: Bind<'a, bool>) -> Self {
        self.anchor = Some((opener.clone(), open));
        self
    }

    /// Chooses how the picker opens: hanging from the well (the default) or as a titled, movable, resizable window.
    pub fn kind(mut self, kind: ColorPopoverKind) -> Self {
        self.kind = kind;
        self
    }

    /// Sets what dismisses the popover; with `Outside::Ask` a press outside leaves it open and is reported on
    /// [`ColorPopoverOutput::pressed_outside`], so the caller can keep a window open on an Alt-press, and a canvas tool
    /// does not take that press.
    pub fn dismiss(mut self, dismiss: Dismiss) -> Self {
        self.dismiss = Some(dismiss);
        self
    }

    /// Remembers the window's size under `key`; one key shared by several wells shares one size.
    pub fn remember(mut self, key: SaveKey) -> Self {
        self.remember = Some(key);
        self
    }

    /// Runs `below` after the picker, in the same popover or window. It runs in every run of the body, the measuring
    /// one included, so the popover is sized with its rows.
    pub fn below(mut self, below: impl FnMut(&mut Ui) + 'a) -> Self {
        self.below = Some(Box::new(below));
        self
    }

    /// Shows the well and, while open, the popover.
    pub fn show(self, ui: &mut Ui) -> ColorPopoverOutput {
        let ColorPopover { label, mut value, automation_key, setup, anchor, wide, kind, dismiss, remember, mut below } = self;
        if let Some((opener, mut open)) = anchor {
            let opens = Opens { kind, dismiss, remember, below: below.as_deref_mut() };
            return popover(ui, &label, &mut value, setup.as_ref(), &opener, open.reborrowed(), opens);
        }
        let stack = if wide { Stack::new().fill_width() } else { Stack::new() };
        let shown = stack.show(ui, |ui, cx| {
            let color = value.reborrow().read(cx).and_then(|held| held.same().map(|picked| picked.color)).unwrap_or(Srgba::rgb(0.0, 0.0, 0.0));
            let mut well = Swatch::new(label.clone(), color);
            if let Some(key) = &automation_key {
                well = well.automation_key(key.clone());
            }
            if wide {
                well = well.sizing(Sizing::FillWidth);
            }
            let well = well.show(ui);
            let state = cx.memory::<Session>();
            if well.clicked {
                state.open = !state.open;
            }
            let opens = Opens { kind, dismiss, remember: remember.clone(), below: below.as_deref_mut() };
            popover(ui, &label, &mut value, setup.as_ref(), &well.response, Bind::bound(&mut state.open), opens)
        });
        match shown.inner {
            Some(output) => output,
            None => ColorPopoverOutput {
                response: shown.output,
                events: EditEvents::new(),
                screen_pick: None,
                open: false,
                closed: None,
                pressed_outside: false,
                restored: false,
                space: None,
                model: None,
            },
        }
    }
}

/// How the picker opens, as the builder set it.
struct Opens<'p, 'a> {
    kind: ColorPopoverKind,
    dismiss: Option<Dismiss>,
    remember: Option<SaveKey>,
    below: Option<&'p mut (dyn FnMut(&mut Ui) + 'a)>,
}

/// The popover from `opener` while `open` is true, hanging from it or, as a [`ColorPopoverKind::Window`], beside the
/// opener's panel: what its picker reported, and whether it stays open.
fn popover(
    ui: &mut Ui,
    label: &Label,
    value: &mut Bind<'_, PickedColor>,
    setup: Option<&Setup<'_>>,
    opener: &Response,
    open: Bind<'_, bool>,
    opens: Opens<'_, '_>,
) -> ColorPopoverOutput {
    let Opens { kind, dismiss, remember, mut below } = opens;
    let mut shell = Popover::new(label.clone(), open).opened_by(opener);
    if kind == ColorPopoverKind::Window {
        let title = label.clone();
        // The picker's area does not shrink with the room, so a window with less room than it takes beside the panel
        // hangs from the well.
        let tokens = &Env::of(ui).tokens;
        let least = tokens.size.plot.width + tokens.size.control.md + 2.0 * tokens.space.pad.regular;
        shell = shell
            .header(move |ui, cx| {
                let shown = TitleRow::new(title.clone()).strength(HeaderStrength::Bar).actions([HeaderAction::Close]).show(ui);
                if shown.action == Some(HeaderAction::Close) {
                    cx.request_close();
                }
            })
            // The hex field takes the first Escape (its draft); the next one closes the window.
            .escape(true)
            .overlay(|overlay| {
                let place = Place::anchored(Anchor::Panel, Side::Start, Align::Start);
                overlay.place(place).min_width(MinWidth::Points(least)).drag_bounds(DragBounds::TitleVisible)
            })
            .resizable(true);
    }
    if let Some(dismiss) = dismiss {
        shell = shell.dismiss(dismiss);
    }
    if let Some(key) = remember {
        shell = shell.remember(key);
    }
    let shown = shell.show(ui, |ui, _| {
        let mut picker = compact_picker(label.clone(), value.reborrowed(), None);
        if let Some(setup) = setup {
            picker = setup(picker);
        }
        let shown = picker.show(ui);
        if let Some(below) = below.as_deref_mut() {
            below(ui);
        }
        shown
    });
    let (open, closed, pressed_outside) = (shown.output.open, shown.output.closed, shown.output.pressed_outside);
    match shown.inner {
        Some(ColorPickerOutput { events, screen_pick, restored, space, model, .. }) => {
            ColorPopoverOutput { response: opener.clone(), events, screen_pick, open, closed, pressed_outside, restored, space, model }
        }
        None => ColorPopoverOutput {
            response: opener.clone(),
            events: EditEvents::new(),
            screen_pick: None,
            open,
            closed,
            pressed_outside,
            restored: false,
            space: None,
            model: None,
        },
    }
}

/// The Compact picker every colour popover of the crate shows: [`ColorPopover`] and the overlays of the swatch pair
/// and the paint chip build their picker here. `sampled` answers a pending screen pick.
pub(super) fn compact_picker<'a>(label: Label, value: Bind<'a, PickedColor>, sampled: Option<Srgba>) -> ColorPicker<'a> {
    let picker = ColorPicker::new(label, value).layout(ColorPickerLayout::Compact);
    match sampled {
        Some(color) => picker.sampled(color),
        None => picker,
    }
}
