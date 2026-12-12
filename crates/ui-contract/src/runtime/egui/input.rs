//! Raw input in the input hook, key events converted to craft-keymap's key types, `InputOptions`.

use super::control_click::ControlClick;
use crate::runtime::commands::ClipContent;
use crate::runtime::frame::PerViewport;
use crate::runtime::pen::PenPass;
use craft_behavior::one_press::split_after_first_press;
use craft_behavior::{Buttons, PointerButton, PointerEvent, PointerKind, PointerSample, WheelPhase, WheelSource, WheelUnit};
use craft_host::target::Os;
use craft_keymap::{KeyInput, Mods};
use egui::{Context, Event, Id, ImeEvent, Key, MouseWheelSource, MouseWheelUnit, Pos2, TouchPhase, Vec2, ViewportId};
use std::sync::Arc;

pub use egui::RawInput;

/// An input event with the input time it arrived at: `None` for an event of the running frame's own input, which
/// arrived at the frame's time (the begin hook reads it, `HeldInput::stamp`); an event an earlier frame held keeps the
/// time of the frame it arrived in. The input hook's stages from the one-press rule (H0) to the key stage (H3) keep,
/// remove and hold these records, and egui's event list is built from the records they leave (`into_input`).
#[derive(Clone)]
pub(crate) struct Arrived {
    pub(crate) event: Event,
    pub(crate) at: Option<f64>,
    pub(crate) reported: Option<Arc<crate::runtime::access::text::Report>>,
}

impl Arrived {
    /// Takes the events out of `input`: they arrived in the running frame.
    pub(crate) fn take(ctx: &Context, input: &mut RawInput) -> Vec<Arrived> {
        input
            .events
            .drain(..)
            .map(|event| {
                let reported = match &event {
                    Event::AccessKitActionRequest(request)
                        if matches!(
                            request.action,
                            egui::accesskit::Action::SetTextSelection
                                | egui::accesskit::Action::ReplaceSelectedText
                                | egui::accesskit::Action::SetValue
                        ) =>
                    {
                        crate::runtime::access::text::reported(ctx, request.target_node.0)
                    }
                    _ => None,
                };
                Arrived { event, at: None, reported }
            })
            .collect()
    }

    /// Makes `events` egui's input events.
    pub(crate) fn into_input(events: Vec<Arrived>, input: &mut RawInput) {
        input.events = events.into_iter().map(|arrived| arrived.event).collect();
    }
}

/// The events that wait for the next frame, for one viewport: the one-press rule's and those the key stage cuts at a
/// focus move (`keys::input_hook`), each with the time it arrived at.
#[derive(Default)]
pub(crate) struct HeldInput {
    events: Vec<Arrived>,
    frame: Option<u64>,
}

impl HeldInput {
    /// Holds `events`, which a later step of this pass's input hook cut, for the next frame, ahead of the events held
    /// already: they arrived before them.
    pub(crate) fn hold_ahead(&mut self, mut events: Vec<Arrived>) {
        events.append(&mut self.events);
        self.events = events;
    }

    /// Gives the events this frame's input hook held the frame's input time `now`, which the begin hook reads.
    pub(crate) fn stamp(&mut self, now: f64) {
        for arrived in &mut self.events {
            if arrived.at.is_none() {
                arrived.at = Some(now);
            }
        }
    }

    /// Whether events wait for the next frame.
    #[cfg(feature = "testing")]
    pub(crate) fn holds(&self) -> bool {
        !self.events.is_empty()
    }

    /// The key events and focus losses that wait for a later frame, in arrival order.
    pub(crate) fn key_events_and_focus_loss(&self) -> Vec<Event> {
        self.events
            .iter()
            .filter(|arrived| matches!(arrived.event, Event::Key { .. } | Event::WindowFocused(false)))
            .map(|arrived| arrived.event.clone())
            .collect()
    }

    /// The held events the frame `frame`'s input gets: none once that frame took them.
    pub(crate) fn delivered_in(&self, frame: u64) -> Vec<Event> {
        if self.frame == Some(frame) { Vec::new() } else { self.events.iter().map(|arrived| arrived.event.clone()).collect() }
    }

    /// Drops the held text-editing AccessKit requests without a report (a masked field's) whose target node `is_owner`
    /// accepts: they were issued for an edit target the owner no longer has.
    pub(crate) fn discard_reportless_text_edits(&mut self, mut is_owner: impl FnMut(u64) -> bool) {
        self.events.retain(|arrived| match &arrived.event {
            Event::AccessKitActionRequest(request) if arrived.reported.is_none() => {
                let edits = matches!(
                    (request.action, &request.data),
                    (egui::accesskit::Action::SetValue | egui::accesskit::Action::ReplaceSelectedText, Some(egui::accesskit::ActionData::Value(_)))
                );
                !(edits && is_owner(request.target_node.0))
            }
            _ => true,
        });
    }

    pub(crate) fn reset_answers(&self) -> Vec<egui::ImeResetId> {
        self.events
            .iter()
            .filter_map(|arrived| match arrived.event {
                Event::ImeResetCompleted { request_id } | Event::ImeResetRetired { request_id } => Some(request_id),
                _ => None,
            })
            .collect()
    }
}

/// H0: this pass carries at most one pointer press, as its last pointer event. Events after the first press
/// wait in `held` and lead the next frame's events. A repeated pass of the same frame, a discard pass,
/// receives no input events, so it gets none of the held ones. Returns whether events were held, so the hook
/// asks for a repaint.
pub(crate) fn hold_back_presses(events: &mut Vec<Arrived>, frame: u64, held: &mut HeldInput) -> bool {
    if held.frame == Some(frame) {
        return false;
    }
    held.frame = Some(frame);
    let mut all = std::mem::take(&mut held.events);
    all.append(events);
    let (now, later) = split_after_first_press(all, |arrived| matches!(arrived.event, Event::PointerButton { pressed: true, .. }));
    *events = now;
    held.events = later;
    !held.events.is_empty()
}

/// Takes key presses and texts out of the running pass's input. `places` and `texts` are the places the key stage
/// recorded as it left them in the input (`in_egui`): a press's among the input's key presses, a text's among its text
/// events. Each press goes with its release when that is in the input too; otherwise its key is no longer down.
/// Returns, for each press place, whether the release is still to come.
pub(crate) fn withdraw(ctx: &Context, places: &[usize], texts: &[usize]) -> Vec<bool> {
    ctx.input_mut(|input| {
        // The index in the input of the event at each recorded place of its kind.
        let at_places = |kind: fn(&Event) -> bool, wanted: &[usize]| -> Vec<usize> {
            let of_kind: Vec<usize> = input.events.iter().enumerate().filter(|(_, event)| kind(event)).map(|(at, _)| at).collect();
            wanted.iter().filter_map(|place| of_kind.get(*place).copied()).collect()
        };
        let presses = at_places(|event| matches!(event, Event::Key { pressed: true, .. }), places);
        let texts = at_places(|event| matches!(event, Event::Text(_)), texts);
        let mut gone = vec![false; input.events.len()];
        for at in texts {
            gone[at] = true;
        }
        let mut open = Vec::with_capacity(presses.len());
        for at in presses {
            let Event::Key { key, .. } = input.events[at] else { continue };
            gone[at] = true;
            let release = input.events[at + 1..]
                .iter()
                .position(|event| matches!(event, Event::Key { key: up, pressed: false, .. } if *up == key))
                .map(|after| at + 1 + after);
            match release {
                Some(release) => gone[release] = true,
                None => _ = input.keys_down.remove(&key),
            }
            open.push(release.is_none());
        }
        let mut gone = gone.into_iter();
        input.events.retain(|_| !gone.next().unwrap_or(false));
        open
    })
}

/// Asks for an immediate repaint of `viewport`, from the input hook where the viewport is not yet current.
pub(crate) fn request_repaint_of(ctx: &Context, viewport: ViewportId) {
    ctx.request_repaint_of(viewport);
}

/// The options the runtime owns at install: the interface scale is the app's `RootEnv::scale` and quit is a command
/// (`QuitCommand`), so egui's own keyboard zoom and quit shortcuts go.
pub(crate) fn clear_shortcuts(ctx: &Context) {
    ctx.options_mut(|options| {
        options.zoom_with_keyboard = false;
        options.quit_shortcuts.clear();
    });
}

/// The modifiers the app's wheel zooms and scrolls sideways with, as egui's input options.
pub(crate) fn set_wheel_modifiers(ctx: &Context, zoom: egui::Modifiers, sideways: egui::Modifiers) {
    ctx.options_mut(|options| {
        options.input_options.zoom_modifier = zoom;
        options.input_options.horizontal_scroll_modifier = sideways;
    });
}

/// Stops the pass's egui drag, so hover reaches other widgets again.
pub(crate) fn stop_dragging(ctx: &Context) {
    ctx.stop_dragging();
}

/// One key event as the key stage reads it.
pub(crate) enum KeyEvent {
    /// A key press, repeats included: the key as typed and everything the layout matcher reads.
    Press { key: craft_keymap::Key, input: KeyInput, repeat: bool },
    /// A key release.
    Release { input: KeyInput },
    /// Typed text.
    Text(String),
    /// egui's own clipboard events; a paste carries its text or image. `mods` are the modifiers held at the event.
    Clip { command: craft_behavior::EditCommand, pasted: Option<ClipContent>, mods: craft_keymap::Mods },
    /// A pointer press, which ends keyboard modality.
    PointerPress,
    /// A wheel turn or a touch, which keeps keyboard modality but makes a held Alt no lone Alt.
    PointerUse,
    /// An AccessKit action request.
    Access(Action),
    /// The held modifiers changed.
    Modifiers(craft_keymap::Mods),
    /// The right Alt key (AltGr on layouts that have it) went down or up, or the window lost focus (up).
    RightAlt(bool),
    /// Anything else.
    Other,
}

/// A raw event as a host that reads what nothing took (`keys::leftover_events`) sorts it.
pub(crate) enum Leftover {
    /// A key press (an auto-repeat when `repeat`) or release.
    Key { pressed: bool, repeat: bool },
    /// Text or a clipboard event (a pasted image too), which stands for itself.
    Plain,
    /// Any other event, which that host does not read.
    Other,
}

/// How `leftover_events` sorts `event`.
pub(crate) fn leftover(event: &Event) -> Leftover {
    match event {
        Event::Key { pressed, repeat, .. } => Leftover::Key { pressed: *pressed, repeat: *repeat },
        Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::PasteImage(_) => Leftover::Plain,
        _ => Leftover::Other,
    }
}

/// The key stage's reading of `event`. `latin` is the raw input's Latin-layout characters; `held` are the modifiers
/// held at the event, which a clipboard event carries.
pub(crate) fn key_event(event: &Event, os: Os, latin: &[(egui::Key, char)], held: Mods) -> KeyEvent {
    let read = |event: &Event| {
        let mut input = KeyInput::from_egui(event, os)?;
        if let Event::Key { physical_key: Some(physical), .. } = event {
            input.latin = latin.iter().find(|(key, _)| key == physical).map(|(_, c)| *c);
        }
        Some(input)
    };
    match event {
        Event::Key { physical_key: Some(egui::Key::AltRight), pressed, .. } => KeyEvent::RightAlt(*pressed),
        Event::WindowFocused(false) => KeyEvent::RightAlt(false),
        Event::Key { pressed: true, repeat, .. } => match read(event) {
            Some(input) => input.typed.map_or(KeyEvent::Other, |key| KeyEvent::Press { key, input, repeat: *repeat }),
            None => KeyEvent::Other,
        },
        Event::Key { pressed: false, .. } => read(event).map_or(KeyEvent::Other, |input| KeyEvent::Release { input }),
        Event::Text(text) => KeyEvent::Text(text.clone()),
        Event::ModifiersChanged(modifiers) => KeyEvent::Modifiers(Mods::from_egui(modifiers, os)),
        Event::Copy => KeyEvent::Clip { command: craft_behavior::EditCommand::Copy, pasted: None, mods: held },
        Event::Cut => KeyEvent::Clip { command: craft_behavior::EditCommand::Cut, pasted: None, mods: held },
        // A pasted image is the same Paste as pasted text: the command runs, and its reader takes the image. An empty
        // paste is the chord with neither text nor an image on the clipboard (only copied files, say): no text.
        Event::Paste(text) => KeyEvent::Clip {
            command: craft_behavior::EditCommand::Paste,
            pasted: Some(ClipContent { text: (!text.is_empty()).then(|| Arc::from(text.as_str())), ..ClipContent::default() }),
            mods: held,
        },
        Event::PasteImage(image) => KeyEvent::Clip {
            command: craft_behavior::EditCommand::Paste,
            pasted: Some(ClipContent { image: Some(Arc::clone(image)), ..ClipContent::default() }),
            mods: held,
        },
        Event::PointerButton { pressed: true, .. } => KeyEvent::PointerPress,
        Event::MouseWheel { .. } | Event::Touch { .. } => KeyEvent::PointerUse,
        Event::AccessKitActionRequest(request) => KeyEvent::Access(Action(request.clone(), None)),
        _ => KeyEvent::Other,
    }
}

/// An AccessKit action request, read without naming AccessKit.
pub(crate) struct Action(accesskit::ActionRequest, pub(crate) Option<Arc<crate::runtime::access::text::Report>>);

/// What an action request asks for.
pub(crate) enum ActionKind {
    Focus,
    Click,
    Increment,
    Decrement,
    Expand,
    Collapse,
    ShowContextMenu,
    SetValue(f64),
    Other,
}

impl Action {
    /// The node the request targets, as `node_key` numbers nodes.
    pub(crate) fn node(&self) -> u64 {
        self.0.target_node.0
    }

    pub(crate) fn kind(&self) -> ActionKind {
        match (self.0.action, &self.0.data) {
            (accesskit::Action::Focus, _) => ActionKind::Focus,
            (accesskit::Action::Click, _) => ActionKind::Click,
            (accesskit::Action::Increment, _) => ActionKind::Increment,
            (accesskit::Action::Decrement, _) => ActionKind::Decrement,
            (accesskit::Action::Expand, _) => ActionKind::Expand,
            (accesskit::Action::Collapse, _) => ActionKind::Collapse,
            (accesskit::Action::ShowContextMenu, _) => ActionKind::ShowContextMenu,
            (accesskit::Action::SetValue, Some(accesskit::ActionData::NumericValue(value))) => ActionKind::SetValue(*value),
            _ => ActionKind::Other,
        }
    }

    /// Whether the request changes a text node's text: `SetValue` or `ReplaceSelectedText` with text.
    pub(crate) fn edits_text(&self) -> bool {
        matches!(
            (self.0.action, &self.0.data),
            (accesskit::Action::SetValue | accesskit::Action::ReplaceSelectedText, Some(accesskit::ActionData::Value(_)))
        )
    }

    pub(crate) fn selects_text(&self) -> bool {
        matches!((self.0.action, &self.0.data), (accesskit::Action::SetTextSelection, Some(accesskit::ActionData::SetTextSelection(_))))
    }

    /// Whether the request asks a node to scroll or to be scrolled into view: it moves no focus.
    pub(crate) fn scrolls(&self) -> bool {
        use accesskit::Action as A;
        matches!(self.0.action, A::ScrollIntoView | A::ScrollUp | A::ScrollDown | A::ScrollLeft | A::ScrollRight | A::SetScrollOffset)
    }

    /// Whether the request acts on its node: activates, opens or closes it, shows its context menu, steps or sets its
    /// value, edits its text or runs one of its custom actions. A disabled node takes none of these.
    pub(crate) fn acts(&self) -> bool {
        use accesskit::Action as A;
        matches!(
            self.0.action,
            A::Click
                | A::Expand
                | A::Collapse
                | A::ShowContextMenu
                | A::Increment
                | A::Decrement
                | A::SetValue
                | A::ReplaceSelectedText
                | A::CustomAction
        )
    }

    /// The request as an `Intent::Access` payload for the sub-node `part`.
    pub(crate) fn request(&self, part: Option<craft_behavior::PartRef>) -> craft_behavior::AccessRequest {
        craft_behavior::AccessRequest::new(self.0.action, part, self.0.data.clone())
    }
}

/// One finger event of the pass: which finger, its phase and where it was.
pub(crate) struct Finger {
    pub id: egui::TouchId,
    pub phase: TouchPhase,
    pub pos: Pos2,
}

/// What the running pass's pointer input says, converted once.
pub(crate) struct PointerRead {
    /// The primary, middle and secondary button events in arrival order. `clicks` of each press is 1: the caller counts.
    pub events: Vec<PointerEvent>,
    /// The latest pointer position when the pass began, `None` when the pointer is not in the window.
    pub pos: Option<Pos2>,
    /// Where the pointer hovers: `None` while it is gone.
    pub hover: Option<Pos2>,
    /// The pointer movement of the pass.
    pub delta: Vec2,
    /// Whether the primary button is down.
    pub primary_down: bool,
    /// Every button held.
    pub buttons: Buttons,
    /// The button that went up last in the pass, any button.
    pub release: Option<PointerButton>,
    /// Where the pass's last button release went up, and its modifiers.
    pub released_at: Option<(Pos2, Mods)>,
    /// Every button release of the pass, in order.
    pub releases: Vec<PointerRelease>,
    /// The modifiers of the release that ended the primary press, whatever else went up in the pass after it: a
    /// primary click reads these.
    pub click_mods: Option<Mods>,
    /// The last press of a button other than the primary one: the button and where it went down.
    pub other_press: Option<(PointerButton, Pos2)>,
    /// Whether the primary button went down in this pass.
    pub primary_pressed: bool,
    /// The modifiers held.
    pub mods: Mods,
    /// Modifiers carried by this pass's press, if any.
    pub press_mods: Option<Mods>,
    /// The pass's time in seconds.
    pub time: f64,
    pub kind: PointerKind,
    pub sample: Option<PointerSample>,
    /// The window lost focus in this pass.
    pub focus_lost: bool,
    /// Whether a held modifier or key changed in this pass. The begin hook adds the pass's moves to a new position.
    pub stirred: bool,
    /// The pass's finger events, in arrival order.
    pub touches: Vec<Finger>,
    /// The zoom factor of the pass's own events: `Event::Zoom` and wheel deltas under egui's zoom modifier. The
    /// fingers' factor is `multi_touch`'s alone.
    pub zoom: f32,
    /// The pass's summed `Event::Rotate` radians.
    pub rotation: f32,
    /// The two-finger gesture: translation, zoom, rotation and centre.
    pub multi_touch: Option<(Vec2, f32, f32, Pos2)>,
}

/// One button release of a pass: the button, where it went up, its modifiers and whether the input hook added it
/// because the platform sent none.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PointerRelease {
    pub button: PointerButton,
    pub pos: Pos2,
    pub mods: Mods,
    pub synthesized: bool,
}

pub(crate) const ALL_BUTTONS: [egui::PointerButton; 5] = [
    egui::PointerButton::Primary,
    egui::PointerButton::Secondary,
    egui::PointerButton::Middle,
    egui::PointerButton::Extra1,
    egui::PointerButton::Extra2,
];

pub(crate) fn button_of(button: egui::PointerButton) -> PointerButton {
    match button {
        egui::PointerButton::Primary => PointerButton::Primary,
        egui::PointerButton::Secondary => PointerButton::Secondary,
        egui::PointerButton::Middle => PointerButton::Middle,
        egui::PointerButton::Extra1 => PointerButton::Extra1,
        egui::PointerButton::Extra2 => PointerButton::Extra2,
    }
}

/// Converts the running pass's pointer input. The pen's readings since the last drain pair with the pass's pointer
/// moves (`PenPass::paired`); a touch's force pairs with its moves instead. A pen tip pressed with the barrel button
/// held is the secondary button until it lifts. A touch event without a force keeps its contact's last force
/// ([`TouchForce`]), and a hovering pen's touch event leaves the pass's force as its contacts left it.
///
/// Only a pass whose events carry pointer events drains the pen's queue: a pass without one (another window's, or a
/// rerun pass, whose events egui hands only to the frame's first pass) leaves the readings for the pass with the moves.
/// A pass whose injected step carries a pen reading (`injected::pen`) reads it in place of the tablet, which it leaves
/// alone.
pub(crate) fn pointer_read(ctx: &Context) -> PointerRead {
    let os = crate::runtime::windows::os_of(ctx);
    let synthesized = crate::runtime::windows::synthesized_releases(ctx);
    let injected_pen = super::injected::pen(ctx);
    let pen = crate::runtime::pen::source(ctx).filter(|_| injected_pen.is_none());
    let pointed = ctx.input(|input| input.raw.events.iter().any(|event| matches!(event, Event::PointerMoved(_) | Event::PointerButton { .. })));
    let (zoom_modifier, line, zoom_speed) = ctx
        .options(|options| (options.input_options.zoom_modifier, options.input_options.line_scroll_speed, options.input_options.scroll_zoom_speed));
    let page = ctx.content_rect().height();
    let tablet = match injected_pen {
        Some(sample) => Some(PenPass::injected(sample)),
        None => pen.as_ref().map(|source| if pointed { PenPass::read(source) } else { PenPass::live(source) }),
    };
    let keys_stirred = crate::runtime::keys::stirred(ctx);
    // Taken out for the pass: `ctx.input` holds the context while the events are read.
    let viewport = super::pass::current_viewport(ctx);
    let mut touch_force = PerViewport::<TouchForce>::with(ctx, viewport, std::mem::take);
    let (read, barrel_press) = ctx.input(|input| {
        let mut events = Vec::new();
        let mut moves = Vec::new();
        let mut focus_lost = false;
        let mut stirred = false;
        let mut touched = false;
        let mut touch_sample = None;
        let mut release = None;
        let mut released_at = None;
        let mut releases = Vec::new();
        let mut click_mods = None;
        let mut touches = Vec::new();
        let mut other_press = None;
        let mut rotation = 0.0;
        // The pass's own zoom: its pinch steps and its zoom-modifier wheel deltas, each applied once. egui's eased
        // `zoom_delta` would hand one notch to several passes and frames; easing is the zooming component's motion.
        let mut zoom = 1.0_f32;
        let mut barrel_press = tablet.as_ref().is_some_and(|tablet| tablet.barrel_press);
        let mut barrel_pressed = false;
        let mut press_mods = None;
        for event in &input.raw.events {
            if let Event::PointerButton { pressed: true, modifiers, .. } = event {
                press_mods = Some(Mods::from_egui(modifiers, os));
            }
            match event {
                Event::PointerButton { pos, button, pressed, modifiers } if *button != egui::PointerButton::Primary => {
                    let synthesized = synthesized.contains(button);
                    let button = button_of(*button);
                    if matches!(button, PointerButton::Middle | PointerButton::Secondary) {
                        events.push(if *pressed {
                            PointerEvent::pressed_by(button, *pos, input.time, 1)
                        } else {
                            PointerEvent::released_by(button, *pos)
                        });
                    }
                    if *pressed {
                        if button != PointerButton::Middle {
                            other_press = Some((button, *pos));
                        }
                    } else {
                        release = Some(button);
                        released_at = Some((*pos, Mods::from_egui(modifiers, os)));
                        releases.push(PointerRelease { button, pos: *pos, mods: Mods::from_egui(modifiers, os), synthesized });
                    }
                }
                Event::PointerMoved(pos) => {
                    moves.push(events.len());
                    events.push(PointerEvent::moved(*pos, None));
                }
                Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => {
                    // Only the next press sets the barrel state again, so a missed release never remaps a plain tap.
                    barrel_press = tablet.as_ref().is_some_and(|tablet| tablet.barrel);
                    if barrel_press {
                        barrel_pressed = true;
                        other_press = Some((PointerButton::Secondary, *pos));
                        events.push(PointerEvent::pressed_by(PointerButton::Secondary, *pos, input.time, 1));
                    } else {
                        events.push(PointerEvent::pressed(*pos, input.time, 1));
                    }
                }
                Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers } => {
                    released_at = Some((*pos, Mods::from_egui(modifiers, os)));
                    if barrel_press {
                        // The contact that ends here was the barrel's, whose press went down as the secondary one.
                        barrel_press = false;
                        release = Some(PointerButton::Secondary);
                        events.push(PointerEvent::released_by(PointerButton::Secondary, *pos));
                    } else {
                        // The primary press ends here, so a click of it reads this release's modifiers even when
                        // another button's release overwrites `released_at` in the same pass.
                        click_mods = Some(Mods::from_egui(modifiers, os));
                        release = Some(PointerButton::Primary);
                        events.push(PointerEvent::released(*pos));
                    }
                    if let Some(button) = release {
                        releases.push(PointerRelease {
                            button,
                            pos: *pos,
                            mods: Mods::from_egui(modifiers, os),
                            synthesized: synthesized.contains(&egui::PointerButton::Primary),
                        });
                    }
                }
                Event::PointerGone => events.push(PointerEvent::Gone),
                Event::WindowFocused(false) => focus_lost = true,
                Event::Touch { device_id, id, phase, pos, force } => {
                    touched = true;
                    touches.push(Finger { id: *id, phase: *phase, pos: *pos });
                    let key = (*device_id, *id);
                    // A pen moving with no contact down hovers, as a Windows pen does right after it lifts, often in
                    // the lift's own pass: no part of the stroke, so it leaves the pass's force alone.
                    let hovers = *phase == TouchPhase::Move && !touch_force.holds(key);
                    let force = touch_force.feed(key, *phase, *force);
                    // A contact that ends with a force keeps it for the release; one without keeps the pass's.
                    if !hovers && (*phase != TouchPhase::End || force.is_some()) {
                        // Touch force carries pressure, not a tablet rotation reading.
                        touch_sample = force.map(|pressure| PointerSample::new(pressure).with_rotation(None));
                    }
                }
                Event::ModifiersChanged(_) => stirred = true,
                Event::Rotate(radians) if radians.is_finite() => rotation += *radians,
                // A hostile factor (NaN, infinite, not positive) zooms nowhere: it is left out.
                Event::Zoom(factor) if factor.is_finite() && *factor > 0.0 => zoom *= *factor,
                Event::MouseWheel { unit, delta, modifiers, .. } if modifiers.matches_any(zoom_modifier) => {
                    zoom *= zoom_wheel_factor(*unit, *delta, line, page, zoom_speed);
                }
                _ => {}
            }
        }
        let zoom = if zoom.is_finite() && zoom > 0.0 { zoom } else { 1.0 };
        let pen_active = tablet.as_ref().is_some_and(PenPass::active);
        let (kind, sample) = match &tablet {
            _ if touched => (PointerKind::Touch, touch_sample),
            Some(tablet) if pen_active => (PointerKind::Pen, tablet.current),
            _ => (PointerKind::Mouse, None),
        };
        for (nr, &at) in moves.iter().enumerate() {
            let paired = match &tablet {
                _ if touched => touch_sample,
                Some(tablet) if pen_active => tablet.paired(nr, moves.len()),
                _ => None,
            };
            if let Some(PointerEvent::Moved { sample, .. }) = events.get_mut(at) {
                *sample = paired;
            }
        }
        let multi_touch = input.multi_touch().map(|touch| (touch.translation_delta, touch.zoom_delta, touch.rotation_delta, touch.center_pos));
        let held = ALL_BUTTONS
            .into_iter()
            .filter(|button| input.pointer.button_down(*button))
            .fold(Buttons::empty(), |held, button| held | Buttons::of(button_of(button)));
        // A barrel contact holds the secondary button where egui holds the primary one.
        let buttons = if barrel_press && held.contains(Buttons::PRIMARY) { held.difference(Buttons::PRIMARY) | Buttons::SECONDARY } else { held };
        let read = PointerRead {
            events,
            pos: input.pointer.latest_pos(),
            hover: input.pointer.hover_pos(),
            delta: input.pointer.delta(),
            primary_down: input.pointer.primary_down() && !barrel_press,
            buttons,
            release,
            released_at,
            releases,
            click_mods,
            touches,
            other_press,
            primary_pressed: input.pointer.primary_pressed() && !barrel_pressed,
            mods: Mods::from_egui(&input.modifiers, os),
            press_mods,
            time: input.time,
            kind,
            sample,
            focus_lost,
            stirred: stirred || keys_stirred,
            zoom,
            rotation,
            multi_touch,
        };
        (read, barrel_press)
    });
    PerViewport::<TouchForce>::with(ctx, viewport, |state| *state = touch_force);
    if let Some(pen) = &pen {
        pen.set_barrel_press(barrel_press);
    }
    read
}

/// The touch contacts of one viewport and the force each last reported, kept across passes for `pointer_read`.
///
/// Windows reports a pen pressed lighter than its first pressure level with no force (winit maps pressure 0 to `None`):
/// at a light tap, and in a stroke's last moves as the pen lifts. A pen's contact then keeps the force it last reported,
/// or 0 at its press, as the pen feed keeps the pressure the pen left with (`PenSource::drain`); read as no force, those
/// moves would paint at a mouse's full pressure. A finger on a screen without force sensing reports none and stays at
/// none, also after a pen: a pen is known by its own device and touch id, which keep while it is in range. A finger on
/// another device that is given the same touch id is not that pen.
#[derive(Default)]
struct TouchForce {
    /// The contacts known as a pen's, oldest first: one moved with no contact down (a hover, which a finger never
    /// makes) or reported a force.
    pens: Vec<TouchKey>,
    /// The contacts down, oldest first, with the force each last reported.
    contacts: Vec<(TouchKey, Option<f32>)>,
}

/// A touch contact: the device that reports it and its touch id on that device.
type TouchKey = (egui::TouchDeviceId, egui::TouchId);

impl crate::runtime::frame::Stored for TouchForce {}

impl TouchForce {
    /// The most contacts and pens kept: a platform that loses ends or hands out new ids does not grow the lists without
    /// bound.
    const MOST_KEPT: usize = 16;

    /// Keeps `id` as a pen's.
    fn pen(&mut self, id: TouchKey) {
        if !self.pens.contains(&id) {
            if self.pens.len() >= Self::MOST_KEPT {
                self.pens.remove(0);
            }
            self.pens.push(id);
        }
    }

    /// Whether contact `id` is down.
    fn holds(&self, id: TouchKey) -> bool {
        self.contacts.iter().any(|(contact, _)| *contact == id)
    }

    /// The force of touch event `id` in `phase` that reported `force`, after the contact's earlier events.
    fn feed(&mut self, id: TouchKey, phase: TouchPhase, force: Option<f32>) -> Option<f32> {
        let force = force.filter(|force| force.is_finite()).map(|force| force.clamp(0.0, 1.0));
        let at = self.contacts.iter().position(|(contact, _)| *contact == id);
        match phase {
            TouchPhase::Start => {
                if force.is_some() {
                    self.pen(id);
                }
                let force = force.or(self.pens.contains(&id).then_some(0.0));
                match at {
                    Some(at) => self.contacts[at].1 = force,
                    None => {
                        if self.contacts.len() >= Self::MOST_KEPT {
                            self.contacts.remove(0);
                        }
                        self.contacts.push((id, force));
                    }
                }
                force
            }
            TouchPhase::Move => match at {
                Some(at) => {
                    if force.is_some() {
                        self.pen(id);
                    }
                    let kept = &mut self.contacts[at].1;
                    *kept = force.or(*kept);
                    *kept
                }
                None => {
                    self.pen(id);
                    force
                }
            },
            TouchPhase::End | TouchPhase::Cancel => at.and_then(|at| self.contacts.remove(at).1).or(force),
        }
    }
}

/// The ids of egui's click and drag widgets in the hit test at the latest pointer position, which is the
/// press's own hit test when the pass carries a press as its last pointer event (H0).
pub(crate) fn hit_targets(ctx: &Context) -> (Option<Id>, Option<Id>) {
    ctx.viewport(|viewport| (viewport.hits.click.map(|widget| widget.id), viewport.hits.drag.map(|widget| widget.id)))
}

/// The zoom factor of one wheel event under the zoom modifier: `exp(zoom_speed × points)` of its summed delta, with
/// `line` and `page` points per line and page; 1 for a hostile delta.
fn zoom_wheel_factor(unit: MouseWheelUnit, delta: Vec2, line: f32, page: f32, zoom_speed: f32) -> f32 {
    let points = match unit {
        MouseWheelUnit::Point => 1.0,
        MouseWheelUnit::Line => line,
        MouseWheelUnit::Page => page,
    };
    let factor = (zoom_speed * points * (delta.x + delta.y)).exp();
    if factor.is_finite() && factor > 0.0 { factor } else { 1.0 }
}

/// The wheel input of one pass, as [`wheel_read`] reads it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WheelRead {
    /// The summed scroll of the events without the zoom modifier, in points.
    pub scroll: Vec2,
    /// The factor the user's line wheel speed (`scale_wheel`) multiplied the last event's delta by; 1 when it left the
    /// delta as it came. Dividing a line scroll by it gives the device's lines.
    pub line_speed: f32,
    /// The last event's unit.
    pub unit: WheelUnit,
    /// The last event's phase.
    pub phase: WheelPhase,
    /// The last event's modifiers.
    pub mods: Mods,
    /// The device: fingers when any event of the pass came from them.
    pub source: WheelSource,
    /// The summed scroll of the events under the zoom modifier, in the same points. They zoom (`PointerFrame.zoom`)
    /// unless a sideways zone takes them back as scroll (the wheel service, `runtime::wheel::begin`).
    pub held: Vec2,
    /// The factor those events add to `PointerFrame.zoom`.
    pub held_zoom: f32,
}

/// The events of a pass that `pass_held_mods` reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeldSpan {
    /// Every event, and the modifiers held at the pass's end.
    Pass,
    /// The events from the first wheel, zoom, rotation or touch onward, and the modifiers held at the pass's end.
    FromWheel,
    /// The events up to and including the first primary press, with the modifiers of a Ctrl+wheel folded into a pinch
    /// step before it; no modifiers when the pass has no such press.
    ToPress,
}

/// The position of the pass's first primary press in `events`.
fn first_primary_press(events: &[Event]) -> Option<usize> {
    events.iter().position(|event| matches!(event, Event::PointerButton { button: egui::PointerButton::Primary, pressed: true, .. }))
}

/// Whether a wheel or zoom event of the pass arrived before its first primary press; `false` when the pass has no
/// such press.
pub(crate) fn wheel_before_press(ctx: &Context) -> bool {
    ctx.input(|input| {
        let all = input.raw.events.as_slice();
        first_primary_press(all).is_some_and(|press| all[..press].iter().any(|event| matches!(event, Event::MouseWheel { .. } | Event::Zoom(_))))
    })
}

/// The modifiers held at any point of the pass: those held at its end and those each key, button, wheel and
/// modifier event of the pass carries, so a key pressed and released within the pass counts, and an Alt key's press.
/// `span` narrows the events that count.
pub(crate) fn pass_held_mods(ctx: &Context, span: HeldSpan) -> Mods {
    let os = crate::runtime::windows::os_of(ctx);
    let folded = PerViewport::<RawState>::with(ctx, super::pass::current_viewport(ctx), |state| {
        state.folded.iter().fold(egui::Modifiers::NONE, |held, folded| held | folded.modifiers)
    });
    ctx.input(|input| {
        let all = input.raw.events.as_slice();
        let (events, mut held) = match span {
            HeldSpan::Pass => (all, Mods::from_egui(&(input.modifiers | folded), os)),
            HeldSpan::FromWheel => {
                // Every event form that moves a wheel share begins a gesture.
                let from = all
                    .iter()
                    .position(|event| matches!(event, Event::MouseWheel { .. } | Event::Zoom(_) | Event::Rotate(_) | Event::Touch { .. }))
                    .unwrap_or(all.len());
                (&all[from..], Mods::from_egui(&(input.modifiers | folded), os))
            }
            HeldSpan::ToPress => {
                let Some(press) = first_primary_press(all) else {
                    return Mods::NONE;
                };
                // A folded Ctrl+wheel is an `Event::Zoom` now, which carries no modifiers. An input with a native zoom
                // folds none, so a zoom of a pass with folded modifiers is a folded step.
                let folded_before = all[..press].iter().any(|event| matches!(event, Event::Zoom(_)));
                (&all[..=press], if folded_before { Mods::from_egui(&folded, os) } else { Mods::NONE })
            }
        };
        // The first Alt event from the span's start onward tells whether Alt was down there.
        let rest = if span == HeldSpan::ToPress { all } else { events };
        held.alt |= rest
            .iter()
            .find_map(|event| match event {
                Event::Key { key: Key::AltLeft | Key::AltRight, pressed, repeat, .. } => Some(!*pressed || *repeat),
                _ => None,
            })
            .unwrap_or_else(|| input.key_down(Key::AltLeft) || input.key_down(Key::AltRight));
        for event in events {
            // On Windows an Alt key's own events can arrive while the modifier flags miss it, as in `wheel_read`.
            if let Event::Key { key: Key::AltLeft | Key::AltRight, pressed: true, .. } = event {
                held.alt = true;
            }
            let modifiers = match event {
                Event::Key { modifiers, .. }
                | Event::PointerButton { modifiers, .. }
                | Event::MouseWheel { modifiers, .. }
                | Event::ModifiersChanged(modifiers) => modifiers,
                _ => continue,
            };
            let mods = Mods::from_egui(modifiers, os);
            held = Mods { cmd: held.cmd || mods.cmd, ctrl: held.ctrl || mods.ctrl, alt: held.alt || mods.alt, shift: held.shift || mods.shift };
        }
        held
    })
}

/// The wheel input of the pass: the summed scroll in points (`line` and `page` points per line and page), the
/// last event's unit, phase and modifiers, the device (fingers when any event of the pass came from them), and the
/// scroll and zoom of the events under the zoom modifier. `None` when no wheel event arrived.
///
/// A wheel event's modifiers are the windowing layer's modifier state, which on Windows can miss a held Alt while the
/// Alt key's own press and release still arrive: Alt counts as held from its key's press to its release, starting from
/// whether it was down before the pass's first Alt key event (egui's held keys when the pass has none).
pub(crate) fn wheel_read(ctx: &Context, line: f32, page: f32) -> Option<WheelRead> {
    let os = crate::runtime::windows::os_of(ctx);
    let (zoom_modifier, zoom_line, zoom_speed) = ctx
        .options(|options| (options.input_options.zoom_modifier, options.input_options.line_scroll_speed, options.input_options.scroll_zoom_speed));
    let zoom_page = ctx.content_rect().height();
    let speed = crate::runtime::frame::root_input(ctx).wheel;
    let is_alt = |key: &Key| matches!(key, Key::AltLeft | Key::AltRight);
    let folded: Vec<(Event, f32)> = PerViewport::<RawState>::with(ctx, super::pass::current_viewport(ctx), |state| {
        state
            .folded
            .iter()
            .map(|fold| {
                let Folded { unit, delta, factor, modifiers, phase, source } = *fold;
                (Event::MouseWheel { unit, delta, phase, modifiers, source }, factor)
            })
            .collect()
    });
    ctx.input(|input| {
        let mut read: Option<WheelRead> = None;
        // A repeat means the key was already down; a release means it was down until then.
        let mut alt_key = input
            .raw
            .events
            .iter()
            .find_map(|event| match event {
                Event::Key { key, pressed, repeat, .. } if is_alt(key) => Some(!*pressed || *repeat),
                _ => None,
            })
            .unwrap_or_else(|| input.key_down(Key::AltLeft) || input.key_down(Key::AltRight));
        // A Ctrl+wheel the input hook folded into a pinch step (`fold_legacy_pinch`) still reads as the wheel turn it
        // was, under the zoom modifier, while its pinch step reaches this pass.
        let pinch_steps = input.raw.events.iter().any(|event| matches!(event, Event::Zoom(_)));
        let folded = folded.iter().filter(|_| pinch_steps).map(|(event, factor)| (event, Some(*factor)));
        for (event, folded_factor) in input.raw.events.iter().map(|event| (event, None)).chain(folded) {
            if let Event::Key { key, pressed, .. } = event
                && is_alt(key)
            {
                alt_key = *pressed;
            }
            if let Event::MouseWheel { unit: egui_unit, delta, modifiers, phase, source } = event {
                let (unit, points) = match egui_unit {
                    MouseWheelUnit::Point => (WheelUnit::Point, 1.0),
                    MouseWheelUnit::Line => (WheelUnit::Line, line),
                    MouseWheelUnit::Page => (WheelUnit::Page, page),
                };
                let phase = match phase {
                    TouchPhase::Start => WheelPhase::Start,
                    TouchPhase::Move => WheelPhase::Move,
                    TouchPhase::End => WheelPhase::End,
                    TouchPhase::Cancel => WheelPhase::Cancel,
                };
                let (mut scroll, mut held_scroll, mut held_zoom) =
                    read.map_or((Vec2::ZERO, Vec2::ZERO, 1.0), |read| (read.scroll, read.held, read.held_zoom));
                // Wheel events under the zoom modifier zoom (`PointerFrame.zoom`) and scroll nothing by themselves; a
                // folded one zoomed by the pinch step it became.
                if let Some(factor) = folded_factor {
                    held_scroll += *delta * points;
                    held_zoom *= factor;
                } else if modifiers.matches_any(zoom_modifier) {
                    held_scroll += *delta * points;
                    held_zoom *= zoom_wheel_factor(*egui_unit, *delta, zoom_line, zoom_page, zoom_speed);
                } else {
                    scroll += *delta * points;
                }
                let held = egui::Modifiers { alt: modifiers.alt || alt_key, ..*modifiers };
                let source = match source {
                    MouseWheelSource::Unknown => WheelSource::Unknown,
                    MouseWheelSource::Wheel => WheelSource::Wheel,
                    MouseWheelSource::Trackpad => WheelSource::Trackpad,
                    MouseWheelSource::Momentum => WheelSource::Momentum,
                };
                let source = match read {
                    Some(before) if before.source.fingers() && !source.fingers() => before.source,
                    _ => source,
                };
                let line_speed = scaled_by(MouseWheelUnit::Line, modifiers, speed);
                read = Some(WheelRead { scroll, line_speed, unit, phase, mods: Mods::from_egui(&held, os), source, held: held_scroll, held_zoom });
            }
        }
        read
    })
}

/// The wheel motion of the pass that zooms instead of scrolling, in wheel lines (`Wheel::zoom_lines`): its wheel events
/// under egui's zoom modifier, which `pointer_read` turns into the pass's zoom factor and `wheel_read` leaves out of the
/// scroll, and the Ctrl+wheel steps `fold_legacy_pinch` turned into pinch steps in the same input. A line event counts
/// its lines, a point event its points over egui's line scroll speed and a page event its page's points over it. Zero
/// when there were none; a delta that is not finite is left out. Also returns whether any event was finer than a
/// whole line before summing, or was folded into a pinch.
pub(crate) fn zoom_wheel_lines(ctx: &Context) -> (Vec2, bool) {
    let (zoom_modifier, line) = ctx.options(|options| (options.input_options.zoom_modifier, options.input_options.line_scroll_speed));
    let page = ctx.content_rect().height();
    let speed = crate::runtime::frame::root_input(ctx).wheel;
    // A Ctrl+wheel step folded into a pinch counts as fine.
    let folded = PerViewport::<RawState>::with(ctx, super::pass::current_viewport(ctx), |state| {
        let lines = state.folded.iter().fold(Vec2::ZERO, |sum, fold| sum + wheel_lines(fold.unit, fold.delta, line, 0.0));
        (lines, !state.folded.is_empty())
    });
    ctx.input(|input| {
        input.raw.events.iter().fold(folded, |(sum, fine), event| match event {
            Event::MouseWheel { unit, delta, modifiers, .. } if modifiers.matches_any(zoom_modifier) => {
                let lines = wheel_lines(*unit, unscaled(*unit, *delta, modifiers, speed), line, page);
                (sum + lines, fine || lines.x.fract() != 0.0 || lines.y.fract() != 0.0)
            }
            _ => (sum, fine),
        })
    })
}

/// `delta` of a wheel event in `unit` with `modifiers` as the device sent it, before `scale_wheel` multiplied it by the
/// user's `speed`.
fn unscaled(unit: MouseWheelUnit, delta: Vec2, modifiers: &egui::Modifiers, speed: crate::runtime::env::WheelSpeed) -> Vec2 {
    delta / scaled_by(unit, modifiers, speed)
}

/// The factor `scale_wheel` multiplied the delta of a wheel event in `unit` with `modifiers` by: 1 when it left the
/// delta as it came.
fn scaled_by(unit: MouseWheelUnit, modifiers: &egui::Modifiers, speed: crate::runtime::env::WheelSpeed) -> f32 {
    if modifiers.ctrl || modifiers.command || modifiers.mac_cmd {
        return 1.0;
    }
    let factor = match unit {
        MouseWheelUnit::Line => speed.line,
        MouseWheelUnit::Point => speed.point,
        MouseWheelUnit::Page => return 1.0,
    };
    if factor.is_finite() && factor > 0.0 { factor } else { 1.0 }
}

/// `delta` of a wheel event in `unit` as wheel lines of `line` points, pages being `page` points; zero when it is not
/// finite.
fn wheel_lines(unit: MouseWheelUnit, delta: Vec2, line: f32, page: f32) -> Vec2 {
    let lines = match unit {
        MouseWheelUnit::Line => delta,
        MouseWheelUnit::Point => delta / line,
        MouseWheelUnit::Page => delta * page / line,
    };
    if lines.is_finite() { lines } else { Vec2::ZERO }
}

/// Removes the events a modal layer in another viewport blocks: button and key presses, wheel, text, clipboard and
/// touch. Pointer moves and releases stay, so the pointer position stays right and no press or key sticks down. The
/// events `keep` admits stay too (the canvas the modal leaves open, `runtime::sampler`); `pointer` is where the pointer
/// stood before `events`. Returns whether anything went, whether a pointer press did or was kept, and whether a wheel
/// event went.
pub(crate) fn drop_under_modal(events: &mut Vec<Arrived>, keep: Option<&crate::runtime::sampler::Hole>, pointer: Option<Pos2>) -> (bool, bool, bool) {
    let before = events.len();
    let mut press = false;
    let mut wheel = false;
    let mut at = pointer;
    events.retain(|Arrived { event, .. }| {
        match event {
            Event::PointerMoved(pos) | Event::PointerButton { pos, .. } => at = Some(*pos),
            _ => {}
        }
        let blocked = matches!(
            event,
            Event::PointerButton { pressed: true, .. }
                | Event::MouseWheel { .. }
                | Event::Key { pressed: true, .. }
                | Event::Text(_)
                | Event::Copy
                | Event::Cut
                | Event::Paste(_)
                | Event::Touch { .. }
        );
        press |= matches!(event, Event::PointerButton { pressed: true, .. });
        let admitted = !blocked || keep.is_some_and(|hole| hole.admits(event, at));
        wheel |= !admitted && matches!(event, Event::MouseWheel { .. });
        admitted
    });
    (events.len() != before, press, wheel)
}

/// Adds a release of `button` at `pos` after the events of `input`; it carries no modifiers.
pub(crate) fn push_release(input: &mut RawInput, button: egui::PointerButton, pos: Pos2) {
    input.events.push(Event::PointerButton { pos, button, pressed: false, modifiers: egui::Modifiers::NONE });
}

/// The release of the held key `physical` (its physical key, or its typed key without one), whose press typed `typed`,
/// with `modifiers` held: a release the window did not receive.
pub(crate) fn key_release_of(physical: Key, typed: Option<Key>, modifiers: egui::Modifiers) -> Event {
    Event::Key { key: typed.unwrap_or(physical), physical_key: Some(physical), pressed: false, repeat: false, modifiers }
}

/// Where in `held` the held key that the key event `event` belongs to is, each held key as its physical key (or typed
/// key without one) and its typed key, matched as the key stage matches a release to its press: by the event's
/// physical key when craft-keymap has it, else by its typed key against every typed key first and then against every
/// physical key. `None` for any other event, or a key event of no held key.
pub(crate) fn held_key_of(event: &Event, held: &[(Key, Option<Key>)]) -> Option<usize> {
    let Event::Key { key, physical_key, .. } = *event else { return None };
    let key = craft_keymap::Key::from_egui(key).map(craft_keymap::Key::to_egui);
    match physical_key.and_then(craft_keymap::Key::from_egui).map(craft_keymap::Key::to_egui) {
        Some(physical) => held.iter().position(|(held, _)| *held == physical),
        None => {
            let key = key?;
            held.iter().position(|(_, typed)| *typed == Some(key)).or_else(|| held.iter().position(|(held, _)| *held == key))
        }
    }
}

/// Whether `event` is a key release.
pub(crate) fn is_key_release(event: &Event) -> bool {
    matches!(event, Event::Key { pressed: false, .. })
}

/// How recovery handles an original event. Promotion clears a key press's repeat flag.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyEventAction {
    Keep,
    Drop,
    Promote,
}

/// A release plan uses the same admission rules for delivered events, buffered events and hypothetical taps.
/// `delivered` is the prefix reaching the key stage now; only that prefix changes the saved released records.
/// Hypothetical scans share a linear event-visit budget. Exhausting it replans the whole batch using only
/// down-read and injected-hold admission, so complex tap-only batches can be rejected without stalling input.
/// Each entry keeps, drops or promotes the original event without copying its payload. `blocks_press` names presses
/// a later stage discards; they cannot consume released records or own releases during lookahead.
pub(crate) fn plan_key_events(
    events: &[&Event],
    delivered: usize,
    live: &[(Key, Option<Key>)],
    released: &mut Vec<(Key, Option<Key>)>,
    admits: impl Fn((Key, Option<Key>)) -> bool,
    blocks_press: impl Fn(usize) -> bool,
) -> Vec<KeyEventAction> {
    #[derive(Clone)]
    struct Scan {
        live: Vec<(Key, Option<Key>)>,
        released: Vec<(Key, Option<Key>)>,
        next: usize,
        target: Option<Key>,
        prior_hold: Option<(Key, Option<Key>)>,
        end: usize,
    }
    let initial_released = released.clone();
    let mut allow_taps = true;
    'planning: loop {
        let mut scan = Scan { live: live.to_vec(), released: initial_released.clone(), next: 0, target: None, prior_hold: None, end: events.len() };
        // A hypothetical tap may need to examine another tap. Keep those continuations on the heap rather than
        // recursing through an arbitrarily long input batch.
        let mut parents = Vec::new();
        // Charge every hypothetical event visit across all branches. If that work exceeds a linear budget,
        // restart the entire plan without tap admission. Keeping a partial plan could admit an earlier tap
        // using a release owner that the remaining, budget-limited plan no longer admits.
        let mut work_left = events.len().saturating_mul(8);
        let mut delivered_released = initial_released.clone();
        let mut answer = None;
        let mut plan = Vec::with_capacity(events.len());
        loop {
            if scan.target.is_some() {
                if work_left == 0 {
                    allow_taps = false;
                    continue 'planning;
                }
                work_left -= 1;
            }
            let event = (scan.next < scan.end).then(|| events.get(scan.next).copied()).flatten();
            let focused_out = event.is_some_and(|event| matches!(event, Event::WindowFocused(false)));
            // Resolve ownership once for both tap lookahead and event consumption: a released record's typed
            // match takes precedence over a hypothetical hold's physical fallback too.
            let keys: Vec<_> = if event.is_some_and(is_key_event) { scan.live.iter().chain(&scan.released).copied().collect() } else { Vec::new() };
            let owner = event.and_then(|event| held_key_of(event, &keys));
            let mut steals_release = false;
            // A remapped hypothetical tap cannot take a release already owed to another hold. Check
            // that ownership using the tap's previous physical and typed identities. A conflict rejects the tap even if
            // another release follows; admission must preserve ownership throughout the delivered batch.
            if event.is_some_and(is_key_release)
                && let Some(target) = scan.target
                && let Some(at) = scan.live.iter().position(|hold| hold.0 == target)
                && Some(scan.live[at]) != scan.prior_hold
            {
                let mut prior = keys.clone();
                if let Some(hold) = scan.prior_hold {
                    prior[at] = hold;
                }
                if let Some(other) = event.and_then(|event| held_key_of(event, &prior))
                    && other != at
                {
                    steals_release = owner == Some(at);
                }
            }
            let ends_target =
                event.is_some_and(is_key_release) && owner.is_some_and(|at| at < scan.live.len() && scan.target == Some(scan.live[at].0));
            if scan.target.is_some() && (event.is_none() || focused_out || ends_target || steals_release) {
                let Some(parent) = parents.pop() else { break };
                scan = parent;
                answer = Some(ends_target && !focused_out && !steals_release);
                continue;
            }
            let Some(event) = event else { break };
            let mut action = KeyEventAction::Keep;
            if focused_out {
                scan.live.clear();
                scan.released.clear();
            } else if is_key_event(event) && !(matches!(event, Event::Key { pressed: true, .. }) && blocks_press(scan.next)) {
                let release = is_key_release(event);
                if let Some(at) = owner {
                    if at < scan.live.len() {
                        if release {
                            scan.live.remove(at);
                        }
                    } else {
                        let at = at - scan.live.len();
                        let strong = admits(scan.released[at]);
                        let new_hold = if release || strong {
                            strong
                        } else if !allow_taps {
                            false
                        } else if let Some(answer) = answer.take() {
                            answer
                        } else if let Some(key) = first_press_key(event, &scan.live) {
                            let mut child = scan.clone();
                            let prior_hold = child.released.remove(at);
                            // Admission must model the exact hold the incoming press creates. Other released
                            // records still participate in ownership before any physical fallback.
                            let typed = match event {
                                Event::Key { key, .. } => craft_keymap::Key::from_egui(*key).map(craft_keymap::Key::to_egui),
                                _ => None,
                            };
                            child.live.push((key, typed));
                            child.next += 1;
                            child.target = Some(key);
                            child.prior_hold = Some(prior_hold);
                            // A buffered suffix is replanned on delivery, so it cannot promise this prefix a release.
                            if scan.next < delivered {
                                child.end = delivered;
                            }
                            parents.push(scan);
                            scan = child;
                            continue;
                        } else {
                            false
                        };
                        if release || new_hold {
                            scan.released.remove(at);
                        }
                        if release || !new_hold {
                            action = KeyEventAction::Drop;
                        } else {
                            action = KeyEventAction::Promote;
                        }
                    }
                }
                if action != KeyEventAction::Drop {
                    let mut promoted;
                    let event = if action == KeyEventAction::Promote {
                        promoted = event.clone();
                        start_key_hold(&mut promoted);
                        &promoted
                    } else {
                        event
                    };
                    if let Some(hold) = first_press_hold(event, &scan.live) {
                        scan.live.push(hold);
                    }
                }
            }
            scan.next += 1;
            if scan.target.is_none() {
                plan.push(action);
                if scan.next == delivered {
                    delivered_released = scan.released.clone();
                }
            }
        }
        *released = delivered_released;
        return plan;
    }
}

/// The craft-keymap physical key (or typed key without one) of a press in `event` that matches no live hold.
/// The repeat flag does not identify a new hold: native auto-repeats can arrive before egui sets that flag.
pub(crate) fn first_press_key(event: &Event, live: &[(Key, Option<Key>)]) -> Option<Key> {
    let Event::Key { key, physical_key, pressed: true, .. } = *event else { return None };
    let key = physical_key.and_then(craft_keymap::Key::from_egui).or_else(|| craft_keymap::Key::from_egui(key))?.to_egui();
    (!live.iter().any(|(held, _)| *held == key)).then_some(key)
}

/// The held identity of a press that matches no hold in `live`: its [`first_press_key`] and its typed key as
/// craft-keymap has it. Explicit repeats add no hold, as in the key stage; a matching live hold also makes the
/// press a repeat, whatever its repeat flag. Released records
/// need an injected hold, a current platform down read or a later release in the same input before this identity
/// starts a new hold.
pub(crate) fn first_press_hold(event: &Event, live: &[(Key, Option<Key>)]) -> Option<(Key, Option<Key>)> {
    let held = first_press_key(event, live)?;
    let Event::Key { key, repeat: false, .. } = *event else { return None };
    Some((held, craft_keymap::Key::from_egui(key).map(craft_keymap::Key::to_egui)))
}

/// Marks a press admitted by an injected hold, a current platform down read or a later release in the same input as
/// a new hold, so the key stage records it even if the platform sets its repeat flag. Returns whether the flag changes.
pub(crate) fn start_key_hold(event: &mut Event) -> bool {
    if let Event::Key { pressed: true, repeat, .. } = event {
        return std::mem::replace(repeat, false);
    }
    false
}

/// Whether `event` is a key press or release.
pub(crate) fn is_key_event(event: &Event) -> bool {
    matches!(event, Event::Key { .. })
}

/// Follows the buttons and the pointer through `events`: `down` ends as the buttons held and `last` as the last
/// position any pointer event named.
pub(crate) fn follow_buttons(events: &[Event], down: &mut Vec<egui::PointerButton>, last: &mut Option<Pos2>) {
    for event in events {
        match event {
            Event::PointerButton { pos, button, pressed, .. } => {
                down.retain(|held| held != button);
                if *pressed {
                    down.push(*button);
                }
                *last = Some(*pos);
            }
            Event::PointerMoved(pos) => *last = Some(*pos),
            _ => {}
        }
    }
}

/// Removes the first commit-on character typed this pass from the input events, keeping the text typed before it in
/// the same event; returns whether there was one. Pasted text arrives as a paste event and is left alone.
pub(crate) fn take_separator(ctx: &Context, commit_on: &[char]) -> bool {
    if commit_on.is_empty() {
        return false;
    }
    ctx.input_mut(|input| {
        let Some(at) = input.events.iter().position(|event| matches!(event, egui::Event::Text(text) if text.contains(commit_on))) else {
            return false;
        };
        if let egui::Event::Text(text) = &mut input.events[at] {
            let end = text.find(commit_on).unwrap_or(text.len());
            text.truncate(end);
            if text.is_empty() {
                input.events.remove(at);
            }
        }
        true
    })
}

/// Takes the characters `keeps` refuses out of the text typed this pass, dropping a typed text left empty; returns
/// whether it took any. Pasted text arrives as a paste event and is left alone.
pub(crate) fn take_refused(ctx: &Context, keeps: &dyn Fn(char) -> bool) -> bool {
    ctx.input_mut(|input| {
        let mut took = false;
        input.events.retain_mut(|event| {
            let egui::Event::Text(text) = event else { return true };
            if text.chars().all(keeps) {
                return true;
            }
            took = true;
            text.retain(keeps);
            !text.is_empty()
        });
        took
    })
}

/// The most characters one text, paste or IME event carries into a component.
pub const INPUT_TEXT_LIMIT: usize = 1 << 20;

/// Cuts every `Event::Text`, `Event::Paste`, IME commit and preedit at `INPUT_TEXT_LIMIT` characters, at a character
/// boundary, before any component sees it; a preedit range past the cut is dropped.
pub(crate) fn cap_text(events: &mut [Event]) {
    for event in events {
        match event {
            Event::Text(text) | Event::Paste(text) | Event::Ime(ImeEvent::Commit(text)) => {
                cut_text(text);
            }
            Event::Ime(ImeEvent::Preedit { text, active_range_chars }) => {
                if cut_text(text) && active_range_chars.as_ref().is_some_and(|range| range.end > INPUT_TEXT_LIMIT) {
                    *active_range_chars = None;
                }
            }
            _ => {}
        }
    }
}

/// Truncates `text` after `INPUT_TEXT_LIMIT` characters; returns whether it was longer.
fn cut_text(text: &mut String) -> bool {
    match text.char_indices().nth(INPUT_TEXT_LIMIT) {
        Some((at, _)) => {
            text.truncate(at);
            true
        }
        None => false,
    }
}

/// How long after a pinch step a whole Ctrl+wheel notch still belongs to the pinch, in seconds: touchpad drivers
/// that send a pinch as Ctrl+wheel round some of its steps to whole notches.
const PINCH_CONTINUES: f64 = 0.25;

/// Windows and Linux: turns a fractional Ctrl+wheel (or a Wayland point-unit one) into `Event::Zoom` at egui's Ctrl-scroll
/// speed; a whole notch stays a wheel event unless within 0.25 s of a pinch step. An input that carries `Event::Zoom`
/// already is left alone and ends the run of pinch steps. Runs while `RootEnv::ctrl_wheel_pinch` is on.
pub(crate) fn fold_legacy_pinch(ctx: &Context, input: &mut RawInput) {
    let os = crate::runtime::windows::os_of(ctx);
    if os == Os::Mac {
        return;
    }
    let (line, speed) = ctx.options(|options| (options.input_options.line_scroll_speed, options.input_options.scroll_zoom_speed));
    let now = input.time;
    let events = &mut input.events;
    PerViewport::<RawState>::with(ctx, input.viewport_id, |state| {
        // A device that reports its own pinch sends `Event::Zoom`: nothing here is a legacy pinch.
        if events.iter().any(|event| matches!(event, Event::Zoom(_))) {
            state.last_pinch = None;
            return;
        }
        for event in events.iter_mut() {
            let Event::MouseWheel { unit, delta, modifiers, phase, source } = event else { continue };
            let (unit, delta, modifiers, phase, source) = (*unit, *delta, *modifiers, *phase, *source);
            if !modifiers.ctrl || modifiers.alt || modifiers.shift {
                continue;
            }
            let whole = unit == MouseWheelUnit::Line && delta.x.fract() == 0.0 && delta.y.fract() == 0.0;
            let smooth = match unit {
                MouseWheelUnit::Line => !whole,
                MouseWheelUnit::Point => os == Os::Linux,
                MouseWheelUnit::Page => false,
            };
            let continues = whole && now.zip(state.last_pinch).is_some_and(|(now, last)| now - last <= PINCH_CONTINUES);
            if !(smooth || continues) {
                continue;
            }
            let points = if unit == MouseWheelUnit::Line { delta * line } else { delta };
            let factor = (speed * (points.x + points.y)).exp();
            *event = Event::Zoom(factor);
            state.folded.push(Folded { unit, delta, factor, modifiers, phase, source });
            state.last_pinch = now.or(state.last_pinch);
        }
    });
}

/// A Ctrl+wheel event `fold_legacy_pinch` turned into `Event::Zoom(factor)`, as it arrived.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Folded {
    unit: MouseWheelUnit,
    delta: Vec2,
    factor: f32,
    modifiers: egui::Modifiers,
    phase: TouchPhase,
    source: MouseWheelSource,
}

/// The raw-input state of one viewport that `prepare` keeps: the legacy pinch's run and the Control-click remap.
#[derive(Default)]
pub(crate) struct RawState {
    /// The input time of the last Ctrl+wheel folded into a pinch step.
    last_pinch: Option<f64>,
    /// The wheel events the running pass's hook folded into pinch steps: [`wheel_read`] reports them as wheel turns
    /// under the zoom modifier, so a sideways zone takes them back as scroll as it does a Cmd+wheel,
    /// [`zoom_wheel_lines`] counts their lines and [`pass_held_mods`] their modifiers.
    folded: Vec<Folded>,
    control_click: ControlClick,
    /// The Alt+numpad entry in progress.
    alt_code: super::alt_code::AltCodeEntry,
    /// An Alt release in this hook's input ended an Alt code: the key stage takes it (`take_alt_code_ended`) in the
    /// same hook call, so it never carries to another pass.
    alt_code_ended: bool,
    /// The host took digits typed in the Alt hold under way out of the input (`alt_code_digits_taken`).
    host_alt_code: bool,
}

/// The input hook's raw-input step for every viewport, after the injected step joined the input and before the key
/// stage and the one-press rule: folds a legacy pinch, scales the wheel by the user's speed, folds Alt+numpad codes
/// into text, caps the text events, then turns a macOS Control-click into a secondary click. Injected input passes it
/// as real input does.
///
/// A frame's raw events reach only its first pass; a second pass's input holds none, so each wheel delta is scaled
/// once and each digit folded once, with nothing to replay or remember between passes.
pub(crate) fn prepare(ctx: &Context, input: &mut RawInput) {
    // This frame's `RootEnv`, which `set_input` stored before egui ran the input hook.
    let root = crate::runtime::frame::root_input(ctx);
    // Each pass's input folds its own steps: a later pass of the frame, whose input holds no events, reads none.
    PerViewport::<RawState>::with(ctx, input.viewport_id, |state| state.folded.clear());
    if root.ctrl_wheel_pinch {
        fold_legacy_pinch(ctx, input);
    }
    let (pages, keys) = (root.alt_codes, root.alt_code_keys);
    scale_wheel(&mut input.events, root.wheel);
    let os = crate::runtime::windows::os_of(ctx);
    let macos = os == Os::Mac;
    // A chord the key target claims or a capture holds goes to its owner before Alt-code entry, except a keypad digit
    // under `AltCodeKeys::Keypad`.
    let claimed = crate::runtime::keys::claims_press(ctx, input);
    let events = &mut input.events;
    PerViewport::<RawState>::with(ctx, input.viewport_id, |state| {
        // On macOS Option+digit types its own characters (¡ ™ £…): there is no Alt code there.
        // A hold whose digits the host took out ends a code the host composed, on every platform.
        let folded = !macos && super::alt_code::fold(&mut state.alt_code, events, pages, keys, os, &claimed);
        state.alt_code_ended = super::alt_code::host_hold_ended(&mut state.host_alt_code, events) || folded;
    });
    cap_text(&mut input.events);
    let events = &mut input.events;
    PerViewport::<RawState>::with(ctx, input.viewport_id, |state| state.control_click.normalize(events, macos));
}

/// For a host that composes Alt codes itself and takes the digits typed with Alt held out of `viewport`'s input
/// before egui reads it: tells the raw-input step that the Alt hold under way had digits typed in it. The key stage
/// then does not read that hold's Alt release as a lone Alt, which would alert in a text field that holds drafts or
/// focus the menu bar. Call it while Alt is held, before egui reads the input the digits were taken out of; a focus
/// loss before the release clears it.
pub fn alt_code_digits_taken(ctx: &Context, viewport: ViewportId) {
    PerViewport::<RawState>::with(ctx, viewport, |state| state.host_alt_code = true);
}

/// Takes whether an Alt release in this hook's input of `viewport` ended an Alt code (`prepare`), so the key stage
/// does not read the release as a lone Alt.
pub(crate) fn take_alt_code_ended(ctx: &Context, viewport: ViewportId) -> bool {
    PerViewport::<RawState>::with(ctx, viewport, |state| std::mem::take(&mut state.alt_code_ended))
}

/// Multiplies each wheel delta by the user's `speed`: `line` for notches, `point` for touchpad deltas. A wheel with
/// Ctrl or Cmd held zooms by notches (`fold_legacy_pinch` already made a pinch `Event::Zoom`), so its distance stays
/// the device's.
fn scale_wheel(events: &mut [Event], speed: crate::runtime::env::WheelSpeed) {
    for event in events {
        let Event::MouseWheel { unit, delta, modifiers, .. } = event else { continue };
        if modifiers.ctrl || modifiers.command || modifiers.mac_cmd {
            continue;
        }
        let factor = match unit {
            MouseWheelUnit::Line => speed.line,
            MouseWheelUnit::Point => speed.point,
            MouseWheelUnit::Page => continue,
        };
        // A hostile speed (NaN, infinite, negative) would send the view nowhere: such a delta stays as it came.
        if factor.is_finite() && factor > 0.0 {
            *delta *= factor;
        }
    }
}

/// The widget egui holds a drag on.
pub(crate) fn dragged(ctx: &Context) -> Option<Id> {
    ctx.dragged_id()
}

/// Whether a pointer button is down.
pub(crate) fn button_down(ctx: &Context) -> bool {
    ctx.input(|input| input.pointer.any_down())
}

/// Whether a pointer button went down in this pass and where the press held down began, while a button is down.
pub(crate) fn held_press_read(ctx: &Context) -> (bool, Option<Pos2>) {
    ctx.input(|input| (input.pointer.any_pressed(), if input.pointer.any_down() { input.pointer.press_origin() } else { None }))
}

/// A plain Left or Right arrow press reached egui this pass, with no modifier held.
pub(crate) fn plain_horizontal_arrow_pressed(ctx: &Context) -> bool {
    ctx.input(|input| input.modifiers.is_none() && (input.key_pressed(Key::ArrowLeft) || input.key_pressed(Key::ArrowRight)))
}

/// An Up, Down, Page Up or Page Down press reached egui this pass.
pub(crate) fn step_key_pressed(ctx: &Context) -> bool {
    ctx.input(|input| [Key::ArrowUp, Key::ArrowDown, Key::PageUp, Key::PageDown].into_iter().any(|key| input.key_pressed(key)))
}

/// Removes this pass's presses of `key` with no Ctrl, Cmd or Alt held from the input events; returns whether there
/// was one. A chord with those modifiers is a shortcut, not a line edit, and stays.
pub(crate) fn take_line_key(ctx: &Context, key: Key) -> bool {
    ctx.input_mut(|input| {
        let before = input.events.len();
        input.events.retain(|event| {
            !matches!(event, Event::Key { key: pressed, pressed: true, modifiers, .. }
                if *pressed == key && !modifiers.ctrl && !modifiers.command && !modifiers.mac_cmd && !modifiers.alt)
        });
        input.events.len() != before
    })
}

/// Removes this pass's Tab and Shift+Tab presses from the input events; returns the direction of one if there was
/// one: `Some(true)` for Tab, `Some(false)` for Shift+Tab. A Tab with Ctrl, Cmd or Alt is the window's, not the
/// field's, and stays.
pub(crate) fn take_tab(ctx: &Context) -> Option<bool> {
    ctx.input_mut(|input| {
        // The first press taken gives the direction: one pass rarely holds two, and the field moves once.
        let mut forward = None;
        input.events.retain(|event| match event {
            Event::Key { key: Key::Tab, pressed: true, modifiers, .. }
                if !modifiers.ctrl && !modifiers.command && !modifiers.mac_cmd && !modifiers.alt =>
            {
                forward.get_or_insert(!modifiers.shift);
                false
            }
            _ => true,
        });
        forward
    })
}

#[cfg(feature = "suite")]
pub(crate) mod key_plan_trials {
    use super::{KeyEventAction, plan_key_events};
    use egui::{Event, Key};
    use std::cell::Cell;

    #[crate::testing::trial]
    fn recovery_lookahead_bounds_work_and_restarts_consistently() {
        let keys = [Key::A, Key::B, Key::C, Key::D, Key::E, Key::F, Key::G, Key::H, Key::I, Key::J, Key::K, Key::L];
        let key_event = |key, pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        for with_tap in [false, true] {
            let mut events = Vec::new();
            let mut records: Vec<_> = keys.iter().map(|&key| (key, Some(key))).collect();
            if with_tap {
                records.push((Key::Y, Some(Key::Y)));
                events.extend([key_event(Key::Y, true), key_event(Key::Y, false)]);
            }
            events.extend(keys.iter().map(|&key| key_event(key, true)));
            records.push((Key::Z, Some(Key::Z)));
            events.extend([key_event(Key::Z, true), key_event(Key::Z, false)]);
            for delivered in [events.len(), usize::from(with_tap) * 2] {
                let calls = Cell::new(0);
                let mut released = records.clone();
                let borrowed: Vec<_> = events.iter().collect();
                let plan = plan_key_events(
                    &borrowed,
                    delivered,
                    &[],
                    &mut released,
                    |(key, _)| {
                        calls.set(calls.get() + 1);
                        key == Key::Z
                    },
                    |_| false,
                );
                assert!(calls.get() < events.len() * 32, "speculative work must grow with batch size, not key combinations: {}", calls.get());
                assert!(
                    plan[..events.len() - 2].iter().all(|action| *action == KeyEventAction::Drop),
                    "exhaustion must discard every speculative admission, including an earlier completed tap"
                );
                assert!(
                    plan[events.len() - 2] != KeyEventAction::Drop && plan[events.len() - 1] != KeyEventAction::Drop,
                    "direct admission and its release survive exhaustion"
                );
                assert!(released.contains(&(Key::A, Some(Key::A))), "unconfirmed presses keep their released records");
                assert_eq!(released.contains(&(Key::Z, Some(Key::Z))), delivered < events.len(), "buffered input must not consume saved records");
            }
        }
    }
}
