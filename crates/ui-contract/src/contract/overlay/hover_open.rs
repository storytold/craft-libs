//! Popups that open as soon as the pointer is over their opener and close once it has left both: a tool rail's flyouts.

use super::popups::with_popups;
use super::props::{Outside, Overlay};
use crate::runtime::egui::{areas, pass, repaint};
use crate::runtime::focus::{self, Initial};
use crate::runtime::overlay::{self, CloseReason};
use crate::runtime::{drag, frame, keys, pointer, windows};
use craft_behavior::{OwnerClass, PointerKind};
use craft_keymap::{Chord, Key};
use egui::{Context, Id};

/// Seconds the pointer may be on neither the opener nor the popup before the popup closes, so a hand that slips off the
/// edge and comes back keeps it.
const AWAY: f64 = 0.1;

/// The state of one opener whose popup opens under the pointer, which the opener keeps between passes. Such openers take
/// turns: opening one popup closes the one another of them showed, in any window and however that one was opened.
///
/// A popup the pointer opened leaves the focus where it was, so the keys keep going where they went; Up and Down move
/// into it and Escape closes it, unless text is being typed: those keys are the text's then. A popup opened any other way ignores the pointer leaving.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HoverOpen {
    /// The pointer opened the popup that is open now, and nothing else has taken it over.
    by_pointer: bool,
    /// The popup was open after the last pass.
    was_open: bool,
    /// A press on the opener or a close under the pointer keeps the popup closed until the pointer has left the opener.
    stays_closed: bool,
    /// Since when the pointer has been on neither the opener nor the popup.
    away: Option<f64>,
}

/// What an opener reads in one pass for [`HoverOpen::follow`].
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct HoverOpener {
    /// The opener.
    pub id: Id,
    /// The popup's layer; `None` for a layer the opener has not shown yet.
    pub popup: Option<Id>,
    /// The pointer is over the opener, and the opener is enabled.
    pub over: bool,
    /// A press on the opener is under way.
    pub pressed: bool,
    /// The popup is open in this pass.
    pub open: bool,
}

impl HoverOpener {
    /// The opener `id` of the layer `popup`, with the pointer elsewhere and the popup closed.
    pub fn new(id: Id, popup: Option<Id>) -> Self {
        Self { id, popup, over: false, pressed: false, open: false }
    }

    /// Whether the pointer is over the enabled opener, and whether a press on it is under way.
    #[must_use]
    pub fn pointer(mut self, over: bool, pressed: bool) -> Self {
        (self.over, self.pressed) = (over, pressed);
        self
    }

    /// Whether the popup is open in this pass.
    #[must_use]
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
}

/// What the opener does with its popup in this pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HoverStep {
    /// Opens it.
    Open,
    /// Closes it.
    Close,
    /// Moves the focus into it: Up or Down was pressed.
    Enter,
}

impl HoverOpen {
    /// Advances the state by one pass and returns what the opener does. Call it once in every pass that shows the opener,
    /// after the opener's other triggers.
    pub fn follow(&mut self, ctx: &Context, opener: &HoverOpener) -> Option<HoverStep> {
        if crate::runtime::measure::active(ctx) {
            return None;
        }
        let HoverOpener { id, popup, over, pressed, open } = *opener;
        let viewport = pass::current_viewport(ctx);
        // Closed under the pointer by something other than this rule: Escape, or the press that began in this pass.
        self.stays_closed = over && (self.stays_closed || (self.was_open && !open)) || pressed;
        self.by_pointer &= open;
        let step = if !open {
            (over && !self.stays_closed && may_open(ctx, popup)).then_some(HoverStep::Open)
        } else if self.by_pointer {
            self.stay(ctx, id, popup, over, pressed)
        } else {
            None
        };
        // An explicit trigger runs before follow. It takes the turn once, without opting into hover dismissal.
        let opened_explicitly = open && !self.was_open;
        match (step, opened_explicitly) {
            (Some(HoverStep::Open), _) | (None, true) => {
                let shown = with_popups(ctx, |popups| std::mem::take(&mut popups.hover_shown));
                for (shown_in, other) in shown.into_iter().filter(|(_, other)| Some(*other) != popup) {
                    if shown_in != viewport {
                        overlay::request_close_in(ctx, shown_in, other, CloseReason::Requested);
                    } else if overlay::is_open(ctx, other) {
                        overlay::request_close(ctx, other, CloseReason::Requested);
                    }
                }
                (self.by_pointer, self.was_open, self.away) = (step == Some(HoverStep::Open), true, None);
            }
            (Some(HoverStep::Close), _) => (self.by_pointer, self.was_open, self.away) = (false, false, None),
            // The keyboard has it from here on: it no longer follows the pointer.
            (Some(HoverStep::Enter), _) => (self.by_pointer, self.away) = (false, None),
            (None, false) => self.was_open = open,
        }
        // One whose close is queued, by the opener that takes its place, no longer has the turn.
        if let Some(popup) = popup.filter(|popup| self.was_open && overlay::peek_close(ctx, *popup).is_none()) {
            with_popups(ctx, |popups| popups.hover_shown.insert(viewport, popup));
        }
        step
    }

    /// Whether the pointer opened the popup that is open now.
    pub fn by_pointer(&self) -> bool {
        self.by_pointer
    }

    /// `overlay` as the popup's layer: while the pointer has it open it takes no focus, and a press beside it closes it
    /// and goes on to what it lands on.
    pub fn layer(&self, mut overlay: Overlay) -> Overlay {
        if self.by_pointer {
            overlay.dismiss.outside = Outside::Close;
            overlay.focus = overlay.focus.initial(Initial::Keep);
        }
        overlay
    }

    /// What a popup the pointer opened does while it is open.
    fn stay(&mut self, ctx: &Context, id: Id, popup: Option<Id>, over: bool, pressed: bool) -> Option<HoverStep> {
        // The keys go where they went before the pointer came, so the ones the popup answers are taken ahead of that.
        let (escape, down, up) = (Chord::plain(Key::Escape), Chord::plain(Key::Down), Chord::plain(Key::Up));
        let typing = typing(ctx);
        if !typing {
            keys::capture(ctx, id, escape);
            if keys::take_claimed(ctx, id, escape) {
                self.stays_closed = over;
                return Some(HoverStep::Close);
            }
        }
        if pressed {
            return Some(HoverStep::Close);
        }
        let inside = popup.is_some_and(|popup| focus::focus_in_scope(ctx, popup) == Some(true));
        if !inside && !typing {
            keys::capture(ctx, id, down);
            keys::capture(ctx, id, up);
            if keys::take_first_claimed(ctx, id, &[down, up]).is_some() {
                return Some(HoverStep::Enter);
            }
        }
        if over || popup.is_some_and(|popup| pointer_in(ctx, popup)) {
            self.away = None;
            return None;
        }
        let now = frame::clock(ctx);
        let due = *self.away.get_or_insert(now) + AWAY;
        if now >= due {
            return Some(HoverStep::Close);
        }
        repaint::request_after(ctx, pass::current_viewport(ctx), due - now);
        None
    }
}

/// Whether the pointer may open a popup now: a mouse with no button down and nothing dragged, in an app that is in front,
/// with no modal open and no popup besides the ones that take turns with this one.
fn may_open(ctx: &Context, popup: Option<Id>) -> bool {
    let mouse =
        pointer::with_pass_raw(ctx, |pass| pass.frame.as_ref().is_some_and(|frame| frame.kind == PointerKind::Mouse && frame.buttons.is_empty()));
    let viewport = pass::current_viewport(ctx);
    let turn = with_popups(ctx, |popups| popups.hover_shown.get(&viewport).copied());
    mouse
        && !drag::running(ctx)
        && !windows::app_away(ctx)
        && !overlay::modal_elsewhere(ctx, viewport)
        && overlay::popup_layers(ctx).into_iter().all(|open| Some(open) == turn || Some(open) == popup)
}

/// Whether the pointer is over the shown layer `popup`.
fn pointer_in(ctx: &Context, popup: Id) -> bool {
    overlay::entry(ctx, popup).zip(areas::pointer_pos(ctx)).is_some_and(|(entry, at)| entry.rect.contains(at))
}

/// Whether the focus is where letters are typed: a text field (the app's own egui ones too), a shortcut recorder or a
/// document's text.
fn typing(ctx: &Context) -> bool {
    focus::focused_rec(ctx).is_some_and(|rec| rec.stop.text || matches!(rec.stop.keys.owner, OwnerClass::Text | OwnerClass::Recorder))
}
