//! What opens a free-standing layer: triggers, openers, and the anchor and least width an opener gives.

use super::place::{Anchor, Place};
use super::placement::stored_opening;
use super::popups::with_popups;
use super::props::Overlay;
use crate::runtime::egui::areas::{self};
use crate::runtime::egui::response;
use crate::runtime::{keys, overlay, pointer};
use craft_behavior::PointerButton;
use egui::{Context, Id, Pos2, Rect, Response};

/// How a free-standing popup's trigger fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Trigger {
    /// A click on the opener toggles. A root opener (`Overlay::opened_by`) toggles on the primary press inside it, as
    /// pop-up buttons and dropdowns do, so a press held past the click time still opens it; the release that
    /// completes the click is part of that opening.
    Click,
    /// A primary press on the opener toggles, and a secondary click where it shows toggles too, hanging the layer from the
    /// opener as a press does (a pop-up menu button). Keyboard and accessibility activation toggle it too.
    Press,
    /// A context request (right click, the Menu key, AccessKit `ShowContextMenu`) opens.
    Context,
    /// The pointer resting on the opener opens, after the tooltip delay.
    Hover,
    /// A press held for `HOLD` seconds opens.
    Hold,
    /// Only `PopupHandle::open` and the binding open it.
    Manual,
}

/// Declares that a context request on the component `id` opens a menu in this pass, so its access node offers the
/// context menu action, as a `Trigger::Context` opener's does. For a host that answers its controls' requests itself
/// (a ribbon or a toolbar hangs one menu for every control it records) rather than through an opener on each control.
/// Call it in each pass that shows the component, after it or before it.
pub fn offer_context_menu(ctx: &Context, id: Id) {
    crate::runtime::egui::access::offer_context_menu(ctx, id);
}

/// A component that opens a free-standing popup, and how. A layer with several openers keeps the first as its
/// `Overlay.opener`, which keys the layer's open state, and the others in `others`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Opener {
    /// The opener's id.
    pub id: Id,
    /// The opener's rect in its layer space.
    pub rect: Rect,
    /// The opener's egui layer: its rect maps to the screen through this layer's transform.
    pub layer: areas::Layer,
    /// The trigger.
    pub trigger: Trigger,
    /// Whether the opener was enabled in the pass that recorded it; a disabled opener closes the layer.
    pub enabled: bool,
    /// Whether any of the opener's rect lay inside its clip in the pass that recorded it. An opener a scroll moved out
    /// of its view (a submenu row scrolled past its menu's strips) is no longer shown, and closes a layer that hangs
    /// from its rect as a disabled one does, unless the layer's dismissal leaves that out
    /// ([`Dismiss::opener_out_of_view`](crate::contract::overlay::Dismiss::opener_out_of_view)). An opener with no area (no pass laid it
    /// out yet) counts as shown.
    pub(crate) shown: bool,
    /// The part of `rect` the opener's clip shows; past a scrolled view's edge another component shows. Not positive for
    /// an opener with no area or out of its view.
    pub(crate) visible: Rect,
    /// Where the layer hangs when this opener opened it. `None` hangs it at the opener's rect, or, for a
    /// `Trigger::Context` opener, at the pointer a release opened it at or the rect its key request named.
    pub anchor: Option<Anchor>,
    /// `anchor` is the rect of the panel the opener is in (`Anchor::Panel`, found by the container step): the layer
    /// stands beside the panel, so the opener stays the one part of the panel whose presses are not outside the layer,
    /// and a scroll that hides the opener leaves the layer open while the panel shows.
    pub(crate) on_panel: bool,
    /// Whether any of that panel lay inside its clip when it was placed.
    pub(crate) panel_shown: bool,
    /// The other openers of the same layer.
    pub others: Vec<Opener>,
    /// Whether the opener's response fired `trigger` in the pass that recorded it. A container with no `open`
    /// binding applies it to the layer's open slot.
    pub(crate) fired: bool,
    /// How the opener fired, for where the layer hangs.
    pub(crate) opening: Opening,
    /// The opener is pressed with the primary button: `Trigger::Hold` counts from it, and a focus the press took is no
    /// reason to close the layer.
    pub(crate) pressed: bool,
    /// A `Trigger::Click` opener's primary click completed in this pass: the release of the press that opened the
    /// layer, whose activation is that opening and no pick.
    pub(crate) clicked: bool,
    /// An auto-repeat of a key held on the opener activated it in this pass, which toggles nothing and is no pick.
    pub(crate) repeated: bool,
}

impl Opener {
    /// The device-independent screen position of this pass's secondary release that would open
    /// a context menu on `anchor`. Uses the same layer and visible anchor bounds as the context trigger,
    /// including while the press lifecycle still holds capture. Keyboard requests return none.
    pub fn context_release_at(anchor: &Response) -> Option<Pos2> {
        if !anchor.enabled() {
            return None;
        }
        // Every release advances Press, even when another button comes up later in the pass.
        // A move alone can leave a memoized bank of context targets at rest.
        crate::runtime::replay::note_input(&anchor.ctx, crate::runtime::inputs::Input::Press);
        let pos = pointer::with_frame(&anchor.ctx, |frame, _| frame.and_then(last_secondary))?;
        let hit = context_release_at(anchor, pos)?;
        // The next pass must clear the hit even if no more input arrives.
        crate::runtime::replay::note_unsettled(&anchor.ctx);
        Some(hit)
    }

    /// The rectangle a keyboard or accessibility context request names, in the opener's layer.
    /// Hosts with their own pointer hit testing can register the action with offer_context_menu.
    pub fn context_key_at(anchor: &Response) -> Option<Rect> {
        keys::context_key_request(&anchor.ctx, anchor.id).filter(|_| anchor.enabled())
    }

    pub(super) fn new(anchor: &Response, trigger: Trigger) -> Opener {
        // The opener's `Response` carries the press path's verdict, for a root with its own egui widget and for an
        // arena member alike: whether the open press is on it and whether a click released on it.
        let pressed_on = response::is_pressed(anchor);
        if trigger == Trigger::Context && anchor.enabled() {
            crate::runtime::egui::access::offer_context_menu(&anchor.ctx, anchor.id);
        }
        let request = keys::context_request(&anchor.ctx, anchor.id);
        let (fired, opening, pressed, clicked) = pointer::with_pass_raw(&anchor.ctx, |pass| {
            let Some(frame) = pass.frame.as_ref() else { return (false, Opening::Plain, false, false) };
            let inside = frame.pos.is_some_and(|pos| over_visible(anchor, pos));
            let released_at = if trigger == Trigger::Context { last_secondary(frame) } else { press_release(frame) };
            let pointer = released_at.and_then(|pos| context_release_at(anchor, pos));
            let by_pointer = pointer.is_some();
            // A root opener opens on the primary press inside it, as a pop-up button does, however long the press is
            // then held; a `Click` opener's release completes the click that press began.
            let primary = pressed_on && frame.press.is_some_and(|press| press.button == PointerButton::Primary);
            let fired = match trigger {
                Trigger::Click => primary,
                Trigger::Press => primary || by_pointer,
                Trigger::Context => by_pointer || request.is_some(),
                Trigger::Hover | Trigger::Hold | Trigger::Manual => false,
            };
            let opening = match (trigger, request) {
                (Trigger::Context, _) if by_pointer => pointer.map_or(Opening::Pointer, |at| {
                    Opening::PointerAt(areas::layer_map(&anchor.ctx, anchor.layer_id).map_or(at, |map| map.to_layer(at)))
                }),
                (Trigger::Context, Some(rect)) if fired => Opening::At(rect),
                // Opened through its open binding a pass after the press: it still hangs at the pointer over the opener.
                (Trigger::Context, None) if inside => Opening::Pointer,
                _ => Opening::Plain,
            };
            let clicked = trigger == Trigger::Click && frame.release == Some(PointerButton::Primary) && response::pointer_clicked(anchor);
            (fired, opening, pressed_on && pass.primary_down, clicked)
        });
        // Keyboard and accessibility clicks have no pointer press; their activation must still open the layer. The
        // auto-repeats of a held key toggle nothing.
        let activated =
            matches!(trigger, Trigger::Click | Trigger::Press) && anchor.enabled() && response::clicked(anchor) && !response::pointer_clicked(anchor);
        let repeated = activated && overlay::activated_by_repeat(&anchor.ctx, anchor.id);
        let fired = fired || (activated && !repeated);
        Opener {
            id: anchor.id,
            rect: anchor.rect,
            layer: anchor.layer_id,
            trigger,
            enabled: anchor.enabled(),
            shown: !anchor.rect.is_positive() || anchor.interact_rect.is_positive(),
            visible: anchor.rect.intersect(anchor.interact_rect),
            anchor: None,
            on_panel: false,
            panel_shown: true,
            others: Vec::new(),
            fired,
            opening,
            pressed,
            clicked,
            repeated,
        }
    }

    /// This opener and the others, first first.
    pub(super) fn all(&self) -> impl Iterator<Item = &Opener> {
        std::iter::once(self).chain(&self.others)
    }

    /// Whether a right-click on a context opener among these came in this pass: it hangs the layer at the new pointer,
    /// also while the layer is open.
    pub(super) fn repoints(&self) -> bool {
        self.all()
            .any(|opener| opener.fired && opener.trigger == Trigger::Context && matches!(opener.opening, Opening::Pointer | Opening::PointerAt(_)))
    }

    /// The opener the layer's open slot says opened it, else the first.
    /// A layer decides its opening in the pass it opens and keeps it (`stored`, from its `LayerMemory`) while it stays open.
    pub(crate) fn active(&self, ctx: &Context, layer: Id, stored: Option<Opening>) -> (&Opener, Opening) {
        let by = with_popups(ctx, |popups| popups.opened_by.get(&layer).filter(|(first, _)| *first == self.id).map(|&(_, by)| by));
        let found = by.and_then(|(id, trigger, opening)| {
            self.all().find(|opener| opener.id == id && opener.trigger == trigger).map(|opener| (opener, opening))
        });
        let (opener, opening) = found.unwrap_or((self, self.opening));
        (opener, stored.unwrap_or(opening))
    }
}

fn last_secondary(frame: &pointer::PointerFrame) -> Option<Pos2> {
    frame.releases.iter().rev().find(|release| release.button == PointerButton::Secondary).map(|release| release.pos)
}

/// Where the secondary release that toggles a press menu came up. A pointer that left in the same pass toggles nothing: a
/// press cancelled under it (a palette window that closes) ends in a release and a leave.
fn press_release(frame: &pointer::PointerFrame) -> Option<Pos2> {
    last_secondary(frame).filter(|_| frame.release == Some(PointerButton::Secondary) && frame.pos.is_some())
}

/// Whether the screen position `pos` lies on the part of `anchor`'s rect that its clip shows. A scroll view cuts an opener
/// taller than it, and what is shown past the view's edge is another component's. The interaction rect alone is too wide: a
/// labelled control's covers its label, and a right-click there is a context request that hangs the menu from the control.
fn over_visible(anchor: &Response, pos: Pos2) -> bool {
    let pos = areas::layer_map(&anchor.ctx, anchor.layer_id).map_or(pos, |map| map.to_layer(pos));
    anchor.rect.contains(pos) && anchor.interact_rect.contains(pos)
}

// The pointer branch of a context opener, shared with hosts that handle a distant release themselves.
fn context_release_at(anchor: &Response, pos: Pos2) -> Option<Pos2> {
    (over_visible(anchor, pos) && areas::layer_at(&anchor.ctx, pos).is_some_and(|at| areas::within_layer(&anchor.ctx, at, anchor.layer_id)))
        .then_some(pos)
}

/// Whether a secondary-button release lands inside `response`'s rect, where its clip shows it, in this pass: the secondary click a
/// `Trigger::Press` opener opens on.
pub(super) fn secondary_release_in(response: &Response) -> bool {
    pointer::with_pass_raw(&response.ctx, |pass| {
        pass.frame.as_ref().is_some_and(|frame| {
            press_release(frame).is_some_and(|pos| {
                areas::layer_at(&response.ctx, pos) == Some(response.layer_id)
                    && response.interact_rect.contains(areas::layer_map(&response.ctx, response.layer_id).map_or(pos, |map| map.to_layer(pos)))
            })
        })
    })
}

/// How an opener opened its layer: what decides where a `Trigger::Context` layer hangs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Opening {
    /// A press, click, hold or the binding: the layer hangs from the opener.
    #[default]
    Plain,
    /// A secondary-button release: the layer hangs at the pointer.
    Pointer,
    /// The release position in the opener layer, even if a later event moved the pointer.
    PointerAt(Pos2),
    /// A context request by key or AccessKit at this rect in the opener's layer space: a collection's lead row.
    At(Rect),
}

/// The least width the layer `id` of `overlay` asks of its content: its `min_width` rule applied to the width on screen
/// of the anchor of the opener that opened it, which the host places it from, else of the rect its place hangs it from.
/// An anchor that is not a rect, such as the pointer a context request opened it at, has no width: only a rule in points
/// asks for any there. A layer that fills its bounds asks for their width from any anchor. `exiting`: the layer fades out.
pub(crate) fn anchor_floor(ctx: &Context, id: Id, overlay: &Overlay, exiting: bool) -> f32 {
    if let Some(width) = overlay.fill_width {
        return width;
    }
    let width = match &overlay.opener {
        Some(first) => {
            let (opener, opening) = first.active(ctx, id, stored_opening(ctx, id, overlay, exiting));
            let width = match (&opener.anchor, &opening) {
                (Some(Anchor::Rect(rect)), _) | (None, Opening::At(rect)) => rect.width(),
                (Some(Anchor::Response), _) | (None, Opening::Plain) => opener.rect.width(),
                (Some(_), _) | (None, Opening::Pointer | Opening::PointerAt(_)) => 0.0,
            };
            areas::layer_to_screen(ctx, opener.layer).scaling * width
        }
        None => match &overlay.place {
            Place::Anchored { anchor: Anchor::Rect(rect), .. } => rect.width(),
            _ => 0.0,
        },
    };
    overlay.least_width(width)
}

/// The least width of the layer the content runs in ([`anchor_floor`]), which a layer's container gives its regions:
/// a content-sized collection in the layer is at least this wide, so its rows fill the layer. 0 outside a layer, and
/// inside a row or grid, whose children share the layer's width.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::contract::MemoProps)]
pub(crate) struct LayerFloor(pub(crate) f32);

impl crate::runtime::env::EnvValue for LayerFloor {
    fn root() -> Self {
        LayerFloor(0.0)
    }
}

/// The anchor a layer opened by `opener` hangs from: the opener's own, else the layer's `Pointer`, `Corner`, `Parent`
/// or `Panel` place, else the pointer for a context request a secondary release made, else the rect a key's context
/// request named, else the opener's rect. A `Panel` still here had no enclosing panel (the container step turns one
/// it finds into a rect), and the placement hangs it from the opener's rect.
pub(super) fn opener_anchor(opener: &Opener, opening: Opening, place: &Place) -> Anchor {
    if let Some(anchor) = &opener.anchor {
        return anchor.clone();
    }
    match (place, opening) {
        (Place::Anchored { anchor: anchor @ (Anchor::Corner(..) | Anchor::Parent | Anchor::Panel), .. }, _) => anchor.clone(),
        (_, Opening::PointerAt(at)) => Anchor::Point(at),
        (Place::Anchored { anchor: Anchor::Pointer, .. }, _) => Anchor::Pointer,
        (_, Opening::Pointer) => Anchor::Pointer,
        (_, Opening::At(rect)) => Anchor::Rect(rect),
        (_, Opening::Plain) => Anchor::Response,
    }
}
