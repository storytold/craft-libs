//! Raw input in the input hook, key events converted to craft-keymap's key types, `InputOptions`.

use super::control_click::ControlClick;
use crate::runtime::commands::ClipContent;
use crate::runtime::frame::PerViewport;
use crate::runtime::ime::LeftComposition;
use crate::runtime::keys::InputReply;
use crate::runtime::pen::PenPass;
use craft_behavior::keys::KeyRole;
use craft_behavior::one_press::split_after_first_press;
use craft_behavior::{
    Buttons, EditCommand, Granularity, Intent, NavMove, PointerButton, PointerEvent, PointerKind, PointerSample, WheelMods, WheelPhase, WheelSource,
    WheelUnit,
};
use craft_host::target::Os;
use craft_keymap::{KeyInput, Mods};
use egui::{Context, Event, Id, ImeEvent, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, TouchPhase, Vec2, ViewportId};
use smallvec::SmallVec;
use std::borrow::Cow;
use std::ops::Range;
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
    /// A physical pointer event, retained through the held-event and key stages.
    physical_pointer: bool,
    /// Certified queued-step ownership; absent on independent or legacy bare-copy records.
    injected_step: Option<super::injected::StepId>,
    pub(crate) reported: Option<Arc<crate::runtime::access::text::Report>>,
    /// The IME step of an earlier frame saw the event, and the key stage held it. A key stays, whatever has composed or
    /// been committed since (`ime::take_events`), as does one after a new Undo in the frame it arrives in
    /// (`Engine::part_keys`). An IME event guards the keys that arrive after its own frame (`Engine::held_guards`).
    pub(crate) past_ime: bool,
    /// The key stage held the IME event again in the frame after its own, whose keys were the last ones a commit guards.
    pub(crate) guarded: bool,
    /// The Ctrl+wheel event that `fold_legacy_pinch` turned into this pinch step.
    folded: Option<Folded>,
}

impl Arrived {
    /// Takes the events out of `input`: they arrived in the running frame.
    pub(crate) fn take(
        ctx: &Context,
        input: &mut RawInput,
        physical_pointers: &[bool],
        appended: Option<super::injected::AppendedStep>,
    ) -> Vec<Arrived> {
        let mut physical_pointers = physical_pointers.iter();
        let mut ordinal = 0usize;
        // An input with a native zoom folds none, so its zooms are its folded steps in order.
        let mut folding = PerViewport::<RawState>::with(ctx, input.viewport_id, |state| std::mem::take(&mut state.folding)).into_iter();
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
                let physical_pointer =
                    matches!(event, Event::PointerMoved(_) | Event::PointerButton { .. }) && physical_pointers.next().copied().unwrap_or(false);
                let injected_step = if super::injected::owned_record(&event) {
                    let owner = appended.as_ref().and_then(|step| step.at(ordinal));
                    ordinal = ordinal.saturating_add(1);
                    owner
                } else {
                    None
                };
                let folded = if matches!(event, Event::Zoom(_)) { folding.next() } else { None };
                Arrived { event, at: None, reported, physical_pointer, injected_step, past_ime: false, guarded: false, folded }
            })
            .collect()
    }

    /// The original pointer record was injected; equality with a physical event is irrelevant.
    fn injected_pointer(&self) -> bool {
        matches!(self.event, Event::PointerMoved(_) | Event::PointerButton { .. }) && !self.physical_pointer
    }

    /// Whether the window system delivered this pointer press.
    pub(crate) fn physical_press(&self) -> bool {
        self.physical_pointer && matches!(self.event, Event::PointerButton { pressed: true, .. })
    }

    /// Makes `events` egui's input events.
    pub(crate) fn into_input(ctx: &Context, events: Vec<Arrived>, input: &mut RawInput) {
        let injected_pointed = events.iter().any(Arrived::injected_pointer);
        let mods_before = ctx.input_for(input.viewport_id, |state| state.modifiers);
        PerViewport::<RawState>::with(ctx, input.viewport_id, |state| {
            state.physical_pointed = events.iter().any(|arrived| arrived.physical_pointer);
            state.injected_pointed = injected_pointed;
            state.folded = events.iter().filter(|arrived| matches!(arrived.event, Event::Zoom(_))).map(|arrived| arrived.folded).collect();
            state.mods_before = mods_before;
        });
        super::injected::pointer_delivered(ctx, input.viewport_id, injected_pointed);
        input.events = events.into_iter().map(|arrived| arrived.event).collect();
    }
}

/// Native caption replay reaches egui after the other input events.
pub(crate) fn note_physical_pointer(ctx: &Context, viewport: ViewportId) {
    PerViewport::<RawState>::with(ctx, viewport, |state| state.physical_pointed = true);
}

/// The events that wait for the next frame, for one viewport: the one-press rule's and those the key stage cuts at a
/// focus move (`keys::input_hook`), each with the time it arrived at.
#[derive(Default)]
pub(crate) struct HeldInput {
    events: Vec<Arrived>,
    frame: Option<u64>,
    /// Marked text of a new composition went to the open system modal after the clear that ended the app's, so the next
    /// commit is not for the cleared one.
    modal_composes: bool,
}

impl HeldInput {
    /// Holds `events`, which a later step of this pass's input hook cut, for the next frame, ahead of the events held
    /// already: they arrived before them.
    pub(crate) fn hold_ahead(&mut self, mut events: Vec<Arrived>) {
        events.append(&mut self.events);
        self.events = events;
    }

    /// Drops the input a system modal consumes (`kept_under_external_modal`) from the events a preceding frame held and
    /// from `events`, the running frame's own, which arrived after them. `left` is the composition before both.
    pub(crate) fn keep_under_external_modal(&mut self, events: &mut Vec<Arrived>, left: LeftComposition) {
        let all = self.events.iter().chain(events.iter()).map(|arrived| &arrived.event);
        let kept = kept_under_external_modal(all, left, &mut self.modal_composes);
        let mut kept = kept.into_iter();
        self.events.retain(|_| kept.next().unwrap_or(false));
        events.retain(|_| kept.next().unwrap_or(false));
    }

    /// No system modal is open: the input method composes for the app again.
    pub(crate) fn no_external_modal(&mut self) {
        self.modal_composes = false;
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
    pub(crate) fn holds(&self) -> bool {
        !self.events.is_empty()
    }

    /// The held events the frame `frame`'s input gets: none once that frame took them.
    pub(crate) fn delivered_in(&self, frame: u64) -> Vec<Event> {
        if self.frame == Some(frame) { Vec::new() } else { self.events.iter().map(|arrived| arrived.event.clone()).collect() }
    }

    /// Pending ownership survives later passes of the same frame, even though only its first
    /// pass may take the records. Settlement must not discard their flight on a discard rerun.
    pub(crate) fn has_injected_pointer(&self) -> bool {
        self.events.iter().any(Arrived::injected_pointer)
    }

    /// Discards all certified records of this step, including its modifier announcement.
    /// Legacy bare-event replay retains its earlier pointer-only policy: it has no step identity.
    pub(crate) fn discard_injected_step(&mut self, step: super::injected::StepId) {
        self.events.retain(|arrived| match arrived.injected_step {
            Some(owner) => owner != step,
            None => !arrived.injected_pointer(),
        });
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

/// Which of `events`, in arrival order, the app gets under a system modal, one answer per event. The modal consumes
/// interactions. Position updates, releases and the end of an input method's composition keep the old input state from
/// getting stuck.
///
/// `left` is the composition before the first event. Its end is the empty preedit that clears its marked text and the
/// commit for it, with the deletion around the caret that comes before a commit with text. A deletion before an empty
/// commit goes to the modal: Wayland reports one that way where the input method takes text of the field back into marked
/// text, which the modal gets. Every other commit and deletion is input to the modal, as is a composition that starts
/// after the clear or the commit. No event says that a composition starts, so marked text with neither before it is an
/// update of the open one.
///
/// `modal_composes` is `HeldInput::modal_composes`, kept from one frame to the next.
fn kept_under_external_modal<'a>(events: impl Iterator<Item = &'a Event>, left: LeftComposition, modal_composes: &mut bool) -> Vec<bool> {
    let mut cleared = left == LeftComposition::Cleared;
    *modal_composes &= cleared;
    let mut open = left != LeftComposition::None && !*modal_composes;
    let mut deletions = Vec::new();
    let mut kept = Vec::with_capacity(events.size_hint().0);
    for event in events {
        let keep = match event {
            Event::Ime(ImeEvent::Preedit { text, .. }) if text.is_empty() => {
                cleared = true;
                true
            }
            Event::Ime(ImeEvent::Preedit { .. }) => {
                // Marked text after a clear is a new composition's.
                open &= !cleared;
                *modal_composes |= !open;
                deletions.clear();
                false
            }
            Event::Ime(ImeEvent::DeleteSurrounding { .. } | ImeEvent::DeleteSurroundingBytes { .. }) => {
                deletions.push(kept.len());
                false
            }
            Event::Ime(ImeEvent::Commit(text)) => {
                let ends = std::mem::take(&mut open);
                for at in deletions.drain(..) {
                    kept[at] = ends && !text.is_empty();
                }
                ends
            }
            Event::PointerMoved(_)
            | Event::PointerGone
            | Event::PointerButton { pressed: false, .. }
            | Event::Touch { phase: TouchPhase::End | TouchPhase::Cancel, .. }
            | Event::Key { pressed: false, .. }
            | Event::ModifiersChanged(_)
            | Event::WindowFocused(_)
            | Event::ImeResetCompleted { .. }
            | Event::ImeResetRetired { .. } => true,
            _ => false,
        };
        kept.push(keep);
    }
    kept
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

/// `event`, reported by a window that shows a layer of another one, as that one's: at the same place, `by` away in its
/// points after dividing positions by `ratio`. The keys go only with `keys`, while the reporting window has the focus.
/// Its loss of the focus goes always, so the owner lets go of what it holds by the keys (`KeyEvent::RightAlt`) when the
/// focus leaves both windows; the owner's input drops it while the focus stays in one of them. What else is about the
/// reporting window itself gives `None`.
pub(crate) fn for_owner(event: Event, by: egui::Vec2, ratio: f32, keys: bool) -> Option<Event> {
    Some(match event {
        Event::PointerMoved(pos) => Event::PointerMoved(pos / ratio + by),
        Event::MiddleClickPaste { pos, text } => Event::MiddleClickPaste { pos: pos / ratio + by, text },
        Event::PointerButton { pos, button, pressed, modifiers } => Event::PointerButton { pos: pos / ratio + by, button, pressed, modifiers },
        Event::Touch { device_id, id, phase, pos, force } => Event::Touch { device_id, id, phase, pos: pos / ratio + by, force },
        Event::MouseWheel { unit: MouseWheelUnit::Point, delta, modifiers, phase, source } => {
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta: delta / ratio, modifiers, phase, source }
        }
        Event::PointerGone | Event::MouseMoved(_) | Event::MouseWheel { .. } | Event::Zoom(_) | Event::Rotate(_) | Event::WindowFocused(false) => {
            event
        }
        Event::Key { .. } | Event::Text(_) | Event::Ime(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::ModifiersChanged(_) if keys => event,
        _ => return None,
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

/// The farthest a press may move and still be a click by egui's options (`InputOptions::max_click_dist`): egui's text
/// widgets start selecting by drag past it.
pub(crate) fn max_click_dist(ctx: &Context) -> f32 {
    ctx.options(|options| options.input_options.max_click_dist)
}

/// Whether text widgets extend the existing selection on press, including word and line selection presses.
pub(crate) fn extends_selection_on_press(ctx: &Context) -> bool {
    ctx.input(|input| input.modifiers.shift)
}

/// Stops the pass's egui drag, so hover reaches other widgets again.
pub(crate) fn stop_dragging(ctx: &Context) {
    ctx.stop_dragging();
}

/// One key event as the key stage reads it.
pub(crate) enum KeyEvent {
    /// A key press, repeats included: the key as typed and everything the layout matcher reads.
    Press { key: craft_keymap::Key, input: KeyInput, repeat: bool, keypad_enter: bool },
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

/// The key press `event` with Ctrl and Alt held, `None` for a press that reports either already and for any other event.
pub(crate) fn with_ctrl_alt(event: &Event) -> Option<Event> {
    let mut chord = event.clone();
    let Event::Key { pressed: true, modifiers, .. } = &mut chord else { return None };
    if modifiers.alt || modifiers.ctrl || modifiers.command {
        return None;
    }
    *modifiers = Modifiers { alt: true, ctrl: true, command: true, ..*modifiers };
    Some(chord)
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
        Event::Key { key: logical, physical_key, pressed: true, repeat, .. } => match read(event) {
            Some(input) => input.typed.map_or(KeyEvent::Other, |key| KeyEvent::Press {
                key,
                input,
                repeat: *repeat,
                // Backends that alias both positions to Enter do not distinguish the keypad.
                keypad_enter: *logical == egui::Key::Enter && physical_key.is_some_and(|p| p.name() == "NumpadEnter"),
            }),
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
    pub verified_kind: Option<PointerKind>,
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
    /// The multi-finger gesture: translation, zoom, rotation, centre and the number of fingers down.
    pub multi_touch: Option<(Vec2, f32, f32, Pos2, u8)>,
}

/// One button release of a pass: the button, where it went up, its modifiers and whether the input hook added it
/// because the platform sent none. A release the hook added has the modifiers held as the pass ends.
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

/// The verified origin of the pass, independently of the legacy fallback pointer kind.
/// Touch-channel contacts can be pens too (`TouchForce`), so that channel supplies no verified device kind.
/// Preserve the host's explicit evidence; injected input still cannot inherit it.
fn verified_pointer_kind(tablet: Option<&PenPass>, injected_step: bool, injected_pen: Option<PointerSample>) -> Option<PointerKind> {
    match tablet {
        _ if injected_step => injected_pen.map(|_| PointerKind::Pen),
        Some(tablet) => tablet.verified_kind,
        None => None,
    }
}

/// Converts the running pass's pointer input. The pen's readings since the last drain pair with the pass's pointer
/// moves (`PenPass::paired`); a touch's force pairs with its moves instead, unless the pen pressed the tablet in the
/// pass: then the touch is the pen's own contact and its moves take the pen's readings. A pen tip pressed with the barrel button
/// held is the secondary button until it lifts. A touch event without a force keeps its contact's last force
/// ([`TouchForce`]), and a hovering pen's touch event leaves the pass's force as its contacts left it. A press with no
/// contact down is no contact's and clears the pass's touch force.
///
/// Only a pass whose events carry pointer events drains the pen's queue: a pass without one (another window's, or a
/// rerun pass, whose events egui hands only to the frame's first pass) leaves the readings for the pass with the moves.
/// A pass whose injected step carries a pen reading (`injected::pen`) reads it in place of the tablet, which it leaves
/// alone. Legacy injected pointer steps keep their numeric tablet snapshot without consuming the physical readings
/// or verified origin. A mixed pass without an injected pen sample consumes the batch when its physical
/// pointer events are delivered, rather than leaving that contact for a later mouse move.
pub(crate) fn pointer_read(ctx: &Context) -> PointerRead {
    let os = crate::runtime::windows::os_of(ctx);
    let synthesized = crate::runtime::windows::synthesized_releases(ctx);
    let numeric_cleanup = !synthesized.is_empty() || crate::runtime::windows::caption_numeric_cleanup(ctx);
    let injected_pen = super::injected::pen(ctx);
    let pen = crate::runtime::pen::source(ctx).filter(|_| injected_pen.is_none());
    let pointed = ctx.input(|input| input.raw.events.iter().any(|event| matches!(event, Event::PointerMoved(_) | Event::PointerButton { .. })));
    let (zoom_modifier, line, zoom_speed) = ctx
        .options(|options| (options.input_options.zoom_modifier, options.input_options.line_scroll_speed, options.input_options.scroll_zoom_speed));
    let page = ctx.content_rect().height();
    let viewport = super::pass::current_viewport(ctx);
    let (physical_pointed, injected_pointed) = PerViewport::<RawState>::with(ctx, viewport, |state| (state.physical_pointed, state.injected_pointed));
    // Buffered events retain their origin even after cancellation removes the flight.
    let injected_input = injected_pointed;
    let tablet = match injected_pen {
        Some(sample) => Some(PenPass::injected(sample)),
        None => pen.as_ref().map(|source| match (pointed, physical_pointed) {
            (true, true) => PenPass::read(source),
            // H4 repairs and synthetic caption cancellation retire their numeric contact,
            // but leave an origin-only update for the next real move.
            (true, false) if !injected_input && numeric_cleanup => PenPass::repair(source),
            (true, false) => PenPass::peek(source),
            (false, _) => PenPass::live(source),
        }),
    };
    let keys_stirred = crate::runtime::keys::stirred(ctx);
    // Taken out for the pass: `ctx.input` holds the context while the events are read.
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
        // A release the input hook added carries no modifiers of its own: it ends the press with the held ones.
        let mods_at_release =
            |carried: &egui::Modifiers, synthesized: bool| Mods::from_egui(if synthesized { &input.modifiers } else { carried }, os);
        for event in &input.raw.events {
            if let Event::PointerButton { pressed: true, modifiers, .. } = event {
                press_mods = Some(Mods::from_egui(modifiers, os));
                // A contact's press follows its touch start, so a press with no contact down is no contact's: the
                // force a contact that ended earlier in the pass left does not reach it.
                if !touch_force.any_down() {
                    touch_sample = None;
                }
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
                        let mods = mods_at_release(modifiers, synthesized);
                        released_at = Some((*pos, mods));
                        releases.push(PointerRelease { button, pos: *pos, mods, synthesized });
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
                    let synthesized = synthesized.contains(&egui::PointerButton::Primary);
                    let mods = mods_at_release(modifiers, synthesized);
                    released_at = Some((*pos, mods));
                    if barrel_press {
                        // The contact that ends here was the barrel's, whose press went down as the secondary one.
                        barrel_press = false;
                        release = Some(PointerButton::Secondary);
                        events.push(PointerEvent::released_by(PointerButton::Secondary, *pos));
                    } else {
                        // The primary press ends here, so a click of it reads this release's modifiers even when
                        // another button's release overwrites `released_at` in the same pass.
                        click_mods = Some(mods);
                        release = Some(PointerButton::Primary);
                        events.push(PointerEvent::released(*pos));
                    }
                    if let Some(button) = release {
                        releases.push(PointerRelease { button, pos: *pos, mods, synthesized });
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
        // Mouse is the legacy fallback kind, including when a tablet hook is unavailable.
        // Only an explicit platform fact establishes a mouse for device-specific behavior.
        let verified_kind = verified_pointer_kind(tablet.as_ref(), injected_input, injected_pen);
        for (nr, &at) in moves.iter().enumerate() {
            let paired = match &tablet {
                // A pen that reports as touch (Windows) gives every coalesced frame of a pass its newest force; the
                // tablet's own readings in the pass are per frame, so they pair with the moves (photocraft#13590).
                Some(tablet) if touched && tablet.pressed() => tablet.paired(nr, moves.len()),
                _ if touched => touch_sample,
                Some(tablet) if pen_active => tablet.paired(nr, moves.len()),
                _ => None,
            };
            if let Some(PointerEvent::Moved { sample, .. }) = events.get_mut(at) {
                *sample = paired;
            }
        }
        let multi_touch = input.multi_touch().map(|touch| {
            let fingers = u8::try_from(touch.num_touches).unwrap_or(u8::MAX);
            (touch.translation_delta, touch.zoom_delta, touch.rotation_delta, touch.center_pos, fingers)
        });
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
            verified_kind,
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

    /// Whether any contact is down.
    fn any_down(&self) -> bool {
        !self.contacts.is_empty()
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

/// Ordered turns for a value field that already took a scroll share. Keep each
/// event's Shift state, including on hosts that send Shift-wheel horizontally.
pub(crate) fn field_turns(ctx: &Context, page_lines: f32) -> Vec<(f64, bool)> {
    let (zoom, line) = ctx.options(|o| (o.input_options.zoom_modifier, o.input_options.line_scroll_speed.max(1.0)));
    ctx.input(|input| {
        input
            .raw
            .events
            .iter()
            .filter_map(|event| {
                let Event::MouseWheel { unit, delta, modifiers, .. } = event else { return None };
                if modifiers.matches_any(zoom) {
                    return None;
                }
                let d = if modifiers.shift && delta.y == 0.0 { delta.x } else { delta.y };
                let turns = match unit {
                    MouseWheelUnit::Line => d,
                    MouseWheelUnit::Point => d / line,
                    MouseWheelUnit::Page => d * page_lines,
                };
                (turns.is_finite() && turns != 0.0).then_some((f64::from(turns), modifiers.shift))
            })
            .collect()
    })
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
    /// Every event on the side, and the modifiers held at its end: at the release for the side before it, at the
    /// device's end for a turn it closes, and otherwise at the pass's end.
    Pass(WheelSide),
    /// `Pass` from the side's first wheel, zoom, rotation or touch onward.
    FromWheel(WheelSide),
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

/// The wheel, zoom and rotation events of a pass on one side of its first primary release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WheelSide {
    /// Every event of the pass.
    Whole,
    /// The events before the release; every event when the pass has none.
    BeforeRelease,
    /// The events after the release; none when the pass has none.
    AfterRelease,
    /// The events from the first position up to the second, the last of them a device's end (`turn_spans`).
    ToEnd(usize, usize),
    /// The events after a device's end from this position up to the release; to the pass's end when the pass has none.
    ToRelease(usize),
    /// The events after a device's end from this position up to the pass's end.
    From(usize),
}

impl WheelSide {
    /// The positions in `events` this side holds.
    fn range(self, events: &[Event]) -> Range<usize> {
        let release = || {
            let up = |event: &Event| matches!(event, Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. });
            events.iter().position(up).unwrap_or(events.len())
        };
        match self {
            WheelSide::Whole => 0..events.len(),
            WheelSide::BeforeRelease => 0..release(),
            WheelSide::AfterRelease => release()..events.len(),
            WheelSide::ToEnd(from, to) => from..to,
            WheelSide::ToRelease(from) => from..release(),
            WheelSide::From(from) => from..events.len(),
        }
    }
}

/// Whether `event` moves a wheel turn: a wheel event, a pinch step or a rotation.
fn turns_wheel(event: &Event) -> bool {
    matches!(event, Event::MouseWheel { .. } | Event::Zoom(_) | Event::Rotate(_))
}

/// The Ctrl+wheel event behind each of the running pass's zoom events, in order; `None` for a native pinch step
/// (`RawState::folded`).
struct Folds(Vec<Option<Folded>>);

impl Folds {
    /// Those of the running pass.
    fn of(ctx: &Context) -> Self {
        PerViewport::<RawState>::with(ctx, super::pass::current_viewport(ctx), |state| Folds(state.folded.clone()))
    }

    /// The place in `events` of each folded step the pass delivers, with the step.
    fn places(&self, events: &[Event]) -> Vec<(usize, Folded)> {
        let zooms = events.iter().enumerate().filter(|(_, event)| matches!(event, Event::Zoom(_)));
        zooms.zip(&self.0).filter_map(|((at, _), fold)| fold.map(|fold| (at, fold))).collect()
    }

    /// Those among the events at `range` of the pass.
    fn within(&self, range: &Range<usize>, events: &[Event]) -> Vec<Folded> {
        self.places(events).into_iter().filter(|(at, _)| range.contains(at)).map(|(_, fold)| fold).collect()
    }
}

/// Whether the pass releases the primary button, and whether wheel, zoom or rotation events of it came before and after
/// its first release: `None` without a release.
pub(crate) fn wheel_around_release(ctx: &Context) -> Option<(bool, bool)> {
    ctx.input(|input| {
        let all = input.raw.events.as_slice();
        let after = WheelSide::AfterRelease.range(all);
        let turns = |events: &[Event]| events.iter().any(turns_wheel);
        (!after.is_empty()).then(|| (turns(&all[..after.start]), turns(&all[after])))
    })
}

/// The turns that the events on `side` of the pass make, in order. A device's end or cancel closes its turn when more
/// wheel, zoom or rotation events follow it on the side, and those begin the next one. A second end that moves nothing
/// belongs to the turn of the first. An end that only key events follow closes the last turn, so that it counts none of
/// them. `side` is `Whole`, `BeforeRelease` or `AfterRelease`, and is the only turn when no end divides it.
pub(crate) fn turn_spans(ctx: &Context, side: WheelSide) -> SmallVec<[WheelSide; 2]> {
    let folds = Folds::of(ctx);
    ctx.input(|input| {
        let all = input.raw.events.as_slice();
        let (range, places) = (side.range(all), folds.places(all));
        let (mut from, mut ended) = (range.start, None);
        let mut spans = SmallVec::new();
        for (at, event) in all.iter().enumerate().take(range.end).skip(range.start).filter(|(_, event)| turns_wheel(event)) {
            // A folded Ctrl+wheel ends its turn as the wheel event it was.
            let wheel = match event {
                Event::MouseWheel { phase, delta, .. } => Some((*phase, *delta)),
                _ => places.iter().find(|(place, _)| *place == at).map(|(_, fold)| (fold.phase, fold.delta)),
            };
            let end = wheel.filter(|(phase, _)| matches!(phase, TouchPhase::End | TouchPhase::Cancel)).map(|(_, delta)| delta);
            if let Some(to) = ended
                && end != Some(Vec2::ZERO)
            {
                spans.push(WheelSide::ToEnd(from, to));
                from = to;
            }
            ended = end.map(|_| at + 1);
        }
        let keys_from = |to: usize| all[to..range.end].iter().any(|event| matches!(event, Event::Key { .. } | Event::ModifiersChanged(_)));
        spans.push(match (side, ended) {
            (_, Some(to)) if keys_from(to) => WheelSide::ToEnd(from, to),
            (side, _) if spans.is_empty() => side,
            (WheelSide::BeforeRelease, _) => WheelSide::ToRelease(from),
            _ => WheelSide::From(from),
        });
        spans
    })
}

/// The device a wheel event came from.
const fn wheel_source(source: MouseWheelSource) -> WheelSource {
    match source {
        MouseWheelSource::Unknown => WheelSource::Unknown,
        MouseWheelSource::Wheel => WheelSource::Wheel,
        MouseWheelSource::Trackpad => WheelSource::Trackpad,
        MouseWheelSource::Momentum => WheelSource::Momentum,
    }
}

/// The zoom factor and the rotation of the events on `side` of the pass, as [`pointer_read`] reads the whole pass's.
pub(crate) fn zoom_and_rotation(ctx: &Context, side: WheelSide) -> (f32, f32) {
    let (zoom_modifier, line, zoom_speed) = ctx
        .options(|options| (options.input_options.zoom_modifier, options.input_options.line_scroll_speed, options.input_options.scroll_zoom_speed));
    let page = ctx.content_rect().height();
    let (zoom, rotation) = ctx.input(|input| {
        let all = input.raw.events.as_slice();
        all[side.range(all)].iter().fold((1.0_f32, 0.0_f32), |(zoom, rotation), event| match event {
            Event::Rotate(radians) if radians.is_finite() => (zoom, rotation + *radians),
            Event::Zoom(factor) if factor.is_finite() && *factor > 0.0 => (zoom * *factor, rotation),
            Event::MouseWheel { unit, delta, modifiers, .. } if modifiers.matches_any(zoom_modifier) => {
                (zoom * zoom_wheel_factor(*unit, *delta, line, page, zoom_speed), rotation)
            }
            _ => (zoom, rotation),
        })
    });
    (if zoom.is_finite() && zoom > 0.0 { zoom } else { 1.0 }, rotation)
}

/// Whether the events on `side` of the pass hold a pinch step, and whether its pinch steps zoom: their factor is not 1.
pub(crate) fn pinch_steps(ctx: &Context, side: WheelSide) -> (bool, bool) {
    ctx.input(|input| {
        let all = input.raw.events.as_slice();
        let mut pinched = false;
        let mut factor = 1.0_f32;
        for event in &all[side.range(all)] {
            if let Event::Zoom(zoom) = event {
                pinched = true;
                if zoom.is_finite() && *zoom > 0.0 {
                    factor *= *zoom;
                }
            }
        }
        (pinched, factor.is_finite() && factor > 0.0 && factor != 1.0)
    })
}

/// The modifiers held as the last pinch step or rotation on `side` of the pass came, when they changed between it and the
/// side's end; `None` when they did not, or the side has no such event.
pub(crate) fn mods_at_last_step(ctx: &Context, side: WheelSide) -> Option<Mods> {
    let os = crate::runtime::windows::os_of(ctx);
    let before = PerViewport::<RawState>::with(ctx, super::pass::current_viewport(ctx), |state| state.mods_before);
    ctx.input(|input| {
        let all = input.raw.events.as_slice();
        let range = side.range(all);
        let last = range.start + all[range.clone()].iter().rposition(turns_wheel)?;
        // These events are the ones egui reads its held modifiers from.
        let changed = |event: &Event| match event {
            Event::ModifiersChanged(modifiers) => Some(*modifiers),
            Event::WindowFocused(false) => Some(egui::Modifiers::NONE),
            _ => None,
        };
        all[last + 1..range.end].iter().find_map(changed)?;
        let held = all[..last].iter().rev().find_map(changed).unwrap_or(before);
        Some(Mods::from_egui(&held, os))
    })
}

/// The modifiers held at any point of the pass: those held at its end and those each key, button, wheel and
/// modifier event of the pass carries, so a key pressed and released within the pass counts, and an Alt key's press.
/// `span` narrows the events that count.
pub(crate) fn pass_held_mods(ctx: &Context, span: HeldSpan) -> Mods {
    let os = crate::runtime::windows::os_of(ctx);
    let folds = Folds::of(ctx);
    ctx.input(|input| {
        let all = input.raw.events.as_slice();
        // A folded Ctrl+wheel is an `Event::Zoom` now, which carries no modifiers.
        let folded = |range: &Range<usize>| folds.within(range, all).iter().fold(egui::Modifiers::NONE, |held, fold| held | fold.modifiers);
        // The release's own modifiers are those held as the side before it ends.
        let on_side = |side: WheelSide| {
            let range = side.range(all);
            let folded = folded(&range);
            match side {
                WheelSide::BeforeRelease | WheelSide::ToRelease(_) => (range.start..(range.end + 1).min(all.len()), folded),
                // A device's end carries the modifiers its scroll counts with (`keep_gesture_modifiers`).
                WheelSide::ToEnd(..) => (range, folded),
                WheelSide::Whole | WheelSide::AfterRelease | WheelSide::From(_) => (range, input.modifiers | folded),
            }
        };
        let (events, mut held) = match span {
            HeldSpan::Pass(side) => {
                let (range, held) = on_side(side);
                (range, Mods::from_egui(&held, os))
            }
            HeldSpan::FromWheel(side) => {
                let (range, held) = on_side(side);
                // Every event form that moves a wheel share begins a gesture.
                let from = all[range.clone()]
                    .iter()
                    .position(|event| matches!(event, Event::MouseWheel { .. } | Event::Zoom(_) | Event::Rotate(_) | Event::Touch { .. }))
                    .map_or(range.end, |at| range.start + at);
                (from..range.end, Mods::from_egui(&held, os))
            }
            HeldSpan::ToPress => {
                let Some(press) = first_primary_press(all) else {
                    return Mods::NONE;
                };
                (0..press + 1, Mods::from_egui(&folded(&(0..press)), os))
            }
        };
        // The first Alt event from the span's start onward tells whether Alt was down there.
        held.alt |= all[events.start..]
            .iter()
            .find_map(|event| match event {
                Event::Key { key: Key::AltLeft | Key::AltRight, pressed, repeat, .. } => Some(!*pressed || *repeat),
                _ => None,
            })
            .unwrap_or_else(|| input.key_down(Key::AltLeft) || input.key_down(Key::AltRight));
        for event in &all[events] {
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
/// A wheel event's modifiers are the ones the raw-input step gave it (`keep_gesture_modifiers`). On Windows the
/// windowing layer's modifier state can miss a held Alt while the Alt key's own press and release still arrive, and
/// Windows reports no wheel phases: there Alt counts as held from its key's press to its release, starting from
/// whether it was down before the pass's first Alt key event (egui's held keys when the pass has none). Elsewhere the
/// event's own modifiers hold, so Alt pressed while a finger scroll runs does not join it.
pub(crate) fn wheel_read(ctx: &Context, line: f32, page: f32) -> Option<WheelRead> {
    wheel_read_on(ctx, WheelSide::Whole, line, page)
}

/// [`wheel_read`] of the events on `side` of the pass.
pub(crate) fn wheel_read_on(ctx: &Context, side: WheelSide, line: f32, page: f32) -> Option<WheelRead> {
    let os = crate::runtime::windows::os_of(ctx);
    let windows = os == Os::Windows;
    let (zoom_modifier, zoom_line, zoom_speed) = ctx
        .options(|options| (options.input_options.zoom_modifier, options.input_options.line_scroll_speed, options.input_options.scroll_zoom_speed));
    let zoom_page = ctx.content_rect().height();
    let speed = crate::runtime::frame::root_input(ctx).wheel;
    let is_alt = |key: &Key| matches!(key, Key::AltLeft | Key::AltRight);
    let folds = Folds::of(ctx);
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
        // was, under the zoom modifier and in its place, while its pinch step reaches this pass.
        let all = input.raw.events.as_slice();
        let (turns, places) = (side.range(all), folds.places(all));
        let wheel = |fold: &Folded| {
            let Folded { unit, delta, factor, modifiers, phase, source } = *fold;
            (Cow::Owned(Event::MouseWheel { unit, delta, phase, modifiers, source }), Some(factor))
        };
        let events = all.iter().enumerate().map(|(at, event)| {
            let placed = places.iter().find(|(place, _)| *place == at);
            (turns.contains(&at), placed.map_or((Cow::Borrowed(event), None), |(_, fold)| wheel(fold)))
        });
        for (turns, (event, folded_factor)) in events {
            let event = event.as_ref();
            if let Event::Key { key, pressed, .. } = event
                && is_alt(key)
            {
                alt_key = *pressed;
            }
            if let Event::MouseWheel { unit: egui_unit, delta, modifiers, phase, source } = event
                && turns
            {
                let (unit, points) = match egui_unit {
                    MouseWheelUnit::Point => (WheelUnit::Point, 1.0),
                    MouseWheelUnit::Line => (WheelUnit::Line, line),
                    MouseWheelUnit::Page => (WheelUnit::Page, page),
                };
                let phase = wheel_phase(*phase);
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
                let held = egui::Modifiers { alt: modifiers.alt || (windows && alt_key), ..*modifiers };
                let source = wheel_source(*source);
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

/// egui's wheel phase as craft-behavior's.
fn wheel_phase(phase: TouchPhase) -> WheelPhase {
    match phase {
        TouchPhase::Start => WheelPhase::Start,
        TouchPhase::Move => WheelPhase::Move,
        TouchPhase::End => WheelPhase::End,
        TouchPhase::Cancel => WheelPhase::Cancel,
    }
}

/// egui's wheel unit as craft-behavior's.
fn wheel_unit(unit: MouseWheelUnit) -> WheelUnit {
    match unit {
        MouseWheelUnit::Point => WheelUnit::Point,
        MouseWheelUnit::Line => WheelUnit::Line,
        MouseWheelUnit::Page => WheelUnit::Page,
    }
}

/// Gives each wheel event the modifiers it counts with ([`WheelMods`]): a finger scroll keeps those of its first event
/// to its end and through its momentum run, and a wheel's notch keeps its own. Every reader after this step (the
/// legacy pinch, the wheel speed, egui's zoom modifier, the wheel service's shares) then reads one finger scroll as one
/// zoom or one scroll, whatever key goes down or up while it runs. The time is the one egui gives the pass: the input's
/// own, else the window's last time and the predicted step (a host that sets none, such as a test harness).
fn keep_gesture_modifiers(ctx: &Context, input: &mut RawInput) {
    let now = input.time.unwrap_or_else(|| ctx.input_for(input.viewport_id, |i| i.time) + f64::from(input.predicted_dt));
    let events = &mut input.events;
    PerViewport::<RawState>::with(ctx, input.viewport_id, |state| {
        for event in events.iter_mut() {
            if let Event::MouseWheel { unit, phase, source, modifiers, .. } = event {
                *modifiers = state.wheel_mods.read(wheel_phase(*phase), wheel_source(*source), wheel_unit(*unit), *modifiers, now);
            }
        }
    });
}

/// The wheel motion on `side` of the pass that zooms instead of scrolling, in wheel lines (`Wheel::zoom_lines`): its
/// wheel events under egui's zoom modifier, which `pointer_read` turns into the pass's zoom factor and `wheel_read`
/// leaves out of the scroll, and the Ctrl+wheel steps `fold_legacy_pinch` turned into the pinch steps there. A
/// line event counts its lines, a point event its points over egui's line scroll speed and a page event its page's
/// points over it. Zero when there were none; a delta that is not finite is left out. Also returns the same motion in
/// points, each line at egui's line scroll speed (`Wheel::zoom_points`), whether any event was finer than a whole line
/// before summing, or was folded into a pinch, and whether raw scroll events were fine.
pub(crate) fn zoom_wheel_lines(ctx: &Context, side: WheelSide) -> (Vec2, Vec2, bool, bool) {
    let (zoom_modifier, line) = ctx.options(|options| (options.input_options.zoom_modifier, options.input_options.line_scroll_speed));
    let page = ctx.content_rect().height();
    let speed = crate::runtime::frame::root_input(ctx).wheel;
    // A Ctrl+wheel step folded into a pinch counts as fine.
    let folds = Folds::of(ctx);
    let (lines, zoom_fine, scroll_fine) = ctx.input(|input| {
        let all = input.raw.events.as_slice();
        let folds = folds.within(&side.range(all), all);
        let folded = folds.iter().fold(Vec2::ZERO, |sum, fold| sum + wheel_lines(fold.unit, fold.delta, line, 0.0));
        let folded = (folded, !folds.is_empty(), false);
        all[side.range(all)].iter().fold(folded, |(sum, zoom_fine, scroll_fine), event| match event {
            Event::MouseWheel { unit, delta, modifiers, .. } => {
                let lines = wheel_lines(*unit, unscaled(*unit, *delta, modifiers, speed), line, page);
                // Preserve each event's resolution before fractional raw scroll events can sum to a whole notch.
                let fine = lines.x.fract() != 0.0 || lines.y.fract() != 0.0;
                if modifiers.matches_any(zoom_modifier) {
                    (sum + lines, zoom_fine || fine, scroll_fine)
                } else {
                    (sum, zoom_fine, scroll_fine || fine)
                }
            }
            _ => (sum, zoom_fine, scroll_fine),
        })
    });
    let points = lines * line;
    (lines, if points.is_finite() { points } else { Vec2::ZERO }, zoom_fine, scroll_fine)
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
/// stood before `events`.
pub(crate) fn drop_under_modal(events: &mut Vec<Arrived>, keep: Option<&crate::runtime::sampler::Hole>, pointer: Option<Pos2>) -> DroppedUnderModal {
    let before = events.len();
    let mut dropped = DroppedUnderModal::default();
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
        let admitted = !blocked || keep.is_some_and(|hole| hole.admits(event, at));
        if let Event::PointerButton { button, pressed: true, .. } = event {
            dropped.press = true;
            dropped.buttons.extend((!admitted).then_some(*button));
        }
        dropped.wheel |= !admitted && matches!(event, Event::MouseWheel { .. });
        admitted
    });
    dropped.any = events.len() != before;
    dropped
}

/// What [`drop_under_modal`] found in the events.
#[derive(Default)]
pub(crate) struct DroppedUnderModal {
    /// Whether anything went.
    pub(crate) any: bool,
    /// Whether the events had a pointer press, dropped or kept.
    pub(crate) press: bool,
    /// The buttons of the presses that went.
    pub(crate) buttons: Vec<egui::PointerButton>,
    /// Whether a wheel event went.
    pub(crate) wheel: bool,
}

/// Adds a release of `button` at `pos` after the events of `input`; it carries no modifiers.
pub(crate) fn push_release(input: &mut RawInput, button: egui::PointerButton, pos: Pos2) {
    input.events.push(Event::PointerButton { pos, button, pressed: false, modifiers: egui::Modifiers::NONE });
}

/// Whether `event` changes which keys the window holds: a key event or a focus change.
pub(crate) fn moves_keys(event: &Event) -> bool {
    matches!(event, Event::Key { .. } | Event::WindowFocused(_))
}

/// The release of the key held as `physical` that types `typed`, with the modifiers held in `viewport`.
pub(crate) fn key_release(ctx: &Context, viewport: ViewportId, physical: Key, typed: Option<Key>) -> Arrived {
    let modifiers = ctx.input_for(viewport, |state| state.modifiers);
    let event = Event::Key { key: typed.unwrap_or(physical), physical_key: Some(physical), pressed: false, repeat: false, modifiers };
    Arrived { event, at: None, reported: None, physical_pointer: false, injected_step: None, past_ime: false, guarded: false, folded: None }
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

/// The most characters one text input or accessibility replacement carries into a component.
pub const INPUT_TEXT_LIMIT: usize = 1 << 20;

/// Cuts text, paste, IME text and accessibility replacements at a character boundary before components see them.
/// A preedit range past the cut is dropped.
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
            Event::AccessKitActionRequest(request) if request.action == egui::accesskit::Action::ReplaceSelectedText => {
                if let Some(egui::accesskit::ActionData::Value(text)) = &mut request.data
                    && let Some(at) = text_cap_boundary(text)
                {
                    *text = text[..at].into();
                }
            }
            _ => {}
        }
    }
}

/// Truncates `text` after `INPUT_TEXT_LIMIT` characters; returns whether it was longer.
fn cut_text(text: &mut String) -> bool {
    match text_cap_boundary(text) {
        Some(at) => {
            text.truncate(at);
            true
        }
        None => false,
    }
}

fn text_cap_boundary(text: &str) -> Option<usize> {
    text.char_indices().nth(INPUT_TEXT_LIMIT).map(|(at, _)| at)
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
            state.folding.push(Folded { unit, delta, factor, modifiers, phase, source });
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

/// The raw-input state of one viewport that `prepare` keeps: the modifiers of the running finger scroll, the legacy
/// pinch's run and the Control-click remap.
#[derive(Default)]
pub(crate) struct RawState {
    /// The modifiers the running finger scroll keeps (`keep_gesture_modifiers`).
    wheel_mods: WheelMods<egui::Modifiers>,
    /// Whether the delivered pointer events include physical input, even in an injected pass.
    physical_pointed: bool,
    /// Whether the delivered pointer events include injected input, even after its flight is cancelled.
    injected_pointed: bool,
    /// The input time of the last Ctrl+wheel folded into a pinch step.
    last_pinch: Option<f64>,
    /// The wheel events the running hook folded into pinch steps, until [`Arrived::take`] gives each to its step.
    folding: Vec<Folded>,
    /// The wheel event behind each zoom event of the pass, in order, also for a step an earlier frame held back; `None`
    /// for a native one. [`wheel_read`] reports them as wheel turns under the zoom modifier, so a sideways zone takes
    /// them back as scroll as it does a Cmd+wheel, [`zoom_wheel_lines`] counts their lines and [`pass_held_mods`] their
    /// modifiers.
    folded: Vec<Option<Folded>>,
    /// The modifiers egui held before the pass's events ([`mods_at_last_step`]).
    mods_before: egui::Modifiers,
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
/// stage and the one-press rule: gives each wheel event the modifiers its finger scroll began with, folds a legacy
/// pinch, scales the wheel by the user's speed, folds Alt+numpad codes into text, caps the text events, then turns a
/// macOS Control-click into a secondary click. Injected input passes it as real input does.
///
/// A frame's raw events reach only its first pass; a second pass's input holds none, so each wheel event is read
/// once, each wheel delta scaled once and each digit folded once, with nothing to replay between passes.
pub(crate) fn prepare(ctx: &Context, input: &mut RawInput) {
    keep_gesture_modifiers(ctx, input);
    // This frame's `RootEnv`, which `set_input` stored before egui ran the input hook.
    let root = crate::runtime::frame::root_input(ctx);
    let external_modal = crate::runtime::frame::external_modal_open(ctx);
    // Each pass's input folds its own steps: a later pass of the frame, whose input holds no events, reads none.
    PerViewport::<RawState>::with(ctx, input.viewport_id, |state| {
        state.folding.clear();
        if external_modal {
            state.last_pinch = None;
        }
    });
    if root.ctrl_wheel_pinch && !external_modal {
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

/// The primary pointer as a pointer hold settles it: where the press began and the latest position, and whether the
/// primary button is down and when its press began.
pub(crate) type HoldPointerRead = ((Option<Pos2>, Option<Pos2>), (bool, Option<f64>));

/// Reads the primary pointer for a pointer hold ([`HoldPointerRead`]).
pub(crate) fn hold_pointer_read(ctx: &Context) -> HoldPointerRead {
    ctx.input(|input| ((input.pointer.press_origin(), input.pointer.latest_pos()), (input.pointer.primary_down(), input.pointer.press_start_time())))
}

/// A point far enough from the held native press to end it without a click.
pub(crate) fn cancelled_click_position(ctx: &Context, viewport: ViewportId) -> Option<Pos2> {
    let distance = ctx.options(|options| options.input_options.max_click_dist) + 1.0;
    ctx.input_for(viewport, |input| input.pointer.press_origin()).map(|origin| origin + egui::vec2(distance, 0.0))
}

/// A plain Left or Right arrow press reached egui this pass, with no modifier held.
pub(crate) fn plain_horizontal_arrow_pressed(ctx: &Context) -> bool {
    ctx.input(|input| input.modifiers.is_none() && (input.key_pressed(Key::ArrowLeft) || input.key_pressed(Key::ArrowRight)))
}

/// Rewrites this pass's plain Page Up and Page Down presses as Command+Up and Command+Down. egui's text widget moves
/// the caret to the text's start or end for those chords on every platform (Ctrl+Home/End is not handled on macOS),
/// so a Page keeps its place among the pass's other caret keys and the last Page in a pass wins. A Page whose own
/// event carries a modifier is left for the app or framework: the frame's modifiers can disagree with the Page when
/// the modifier's press or release is in the same pass.
pub(crate) fn translate_plain_pages_to_text_bounds(ctx: &Context) {
    ctx.input_mut(|input| {
        for event in &mut input.events {
            if let Event::Key { key, pressed: true, modifiers, .. } = event
                && modifiers.is_none()
                && matches!(*key, Key::PageUp | Key::PageDown)
            {
                *key = if *key == Key::PageUp { Key::ArrowUp } else { Key::ArrowDown };
                *modifiers = Modifiers { command: true, ctrl: false, ..Modifiers::NONE };
            }
        }
    });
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

/// What a `before_input` hook left of one event a text widget reads.
#[derive(Clone, Debug)]
pub(crate) enum Fate {
    /// The widget reads it.
    Stays,
    /// The widget never sees it.
    Gone,
    /// The widget reads this in its place.
    Becomes(Event),
}

/// Whether `event` is the one `recorded` stands for: egui marks a repeat itself, and a recorded paste names no content.
fn is_recorded(event: &Event, recorded: &Event) -> bool {
    match (event, recorded) {
        (Event::Key { key, pressed, modifiers, .. }, Event::Key { key: other, pressed: down, modifiers: held, .. }) => {
            (key, pressed, modifiers) == (other, down, held)
        }
        (Event::Paste(_), Event::Paste(_)) => true,
        _ => event == recorded,
    }
}

/// Gives each event of `answers` its fate in the input a text widget reads, and each typed text that is not among them
/// the one `typed` says. `answers` are in arrival order and hold every event the hook was asked about, so equal events
/// are told apart by counting from the end. Paste and the text of an input method are not typed.
pub(crate) fn answer_events(ctx: &Context, answers: Vec<(Event, Fate)>, mut typed: impl FnMut(&str) -> Fate) {
    // The hook runs outside the input lock, since it may read the context.
    let events = ctx.input(|input| input.events.clone());
    let mut fates: Vec<Option<Fate>> = vec![None; events.len()];
    for (recorded, fate) in answers.into_iter().rev() {
        if let Some((_, open)) = events.iter().zip(&mut fates).rev().find(|(event, fate)| fate.is_none() && is_recorded(event, &recorded)) {
            *open = Some(fate);
        }
    }
    let mut changed = false;
    let mut kept = Vec::with_capacity(events.len());
    for (event, fate) in events.into_iter().zip(fates) {
        let fate = match (fate, &event) {
            (Some(fate), _) => fate,
            (None, Event::Text(text)) => typed(text),
            (None, _) => Fate::Stays,
        };
        changed |= !matches!(fate, Fate::Stays);
        match fate {
            Fate::Stays => kept.push(event),
            Fate::Gone => {}
            Fate::Becomes(event) => kept.push(event),
        }
    }
    if changed {
        ctx.input_mut(|input| input.events = kept);
    }
}

/// The event `intent` came from, as a text widget's input holds it: the text, the clipboard event, or the key press at
/// `place` among the pass's events. `None` for what no event of the widget's gave, such as an AccessKit request.
pub(crate) fn recorded_event(ctx: &Context, intent: &Intent, place: usize) -> Option<Event> {
    let press = crate::runtime::keys::pass_events(ctx)
        .into_iter()
        .find_map(|(at, event)| (at == place && matches!(event, Event::Key { pressed: true, .. })).then_some(event));
    match intent {
        Intent::Text(text) => Some(Event::Text(text.to_string())),
        Intent::Edit(command) if press.is_none() => match command {
            EditCommand::Copy => Some(Event::Copy),
            EditCommand::Cut => Some(Event::Cut),
            EditCommand::Paste => Some(Event::Paste(String::new())),
            _ => None,
        },
        _ => press,
    }
}

/// What `reply` makes of the event a text widget reads. A replacement is the event that gives it: `rtl` says which of
/// Left and Right moves back.
pub(crate) fn fate_of(ctx: &Context, reply: &InputReply, rtl: bool) -> Fate {
    match reply {
        InputReply::Control | InputReply::ControlOnly => Fate::Stays,
        InputReply::App | InputReply::Around => Fate::Gone,
        InputReply::Instead(intent) => giving(ctx, intent, rtl).map_or(Fate::Gone, Fate::Becomes),
    }
}

/// The typed text or the key press that gives `intent` in a text, if there is one.
fn giving(ctx: &Context, intent: &Intent, rtl: bool) -> Option<Event> {
    use craft_keymap::Key;
    const KEYS: [Key; 10] = [Key::Up, Key::Down, Key::Left, Key::Right, Key::Home, Key::End, Key::PageUp, Key::PageDown, Key::Backspace, Key::Delete];
    const ROLE: KeyRole = KeyRole::new().text(true).value(true).deletes(true);
    let platform = craft_keymap::egui::platform(ctx);
    let os = crate::runtime::windows::os_of(ctx);
    let pressed = |mods: Mods, key: Key| {
        let (key, modifiers) = craft_keymap::Chord::new(mods, key).to_egui_input(platform);
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    };
    let flipped = match intent {
        Intent::Text(text) => return (!text.is_empty()).then(|| Event::Text(text.to_string())),
        Intent::Submit => return Some(pressed(Mods::NONE, Key::Enter)),
        Intent::SubmitForce => return Some(pressed(Mods::CMD, Key::Enter)),
        Intent::Tab => return Some(pressed(Mods::NONE, Key::Tab)),
        Intent::BackTab => return Some(pressed(Mods::SHIFT, Key::Tab)),
        Intent::Move(NavMove::Back, mods) if rtl => Intent::Move(NavMove::Forward, *mods),
        Intent::Move(NavMove::Forward, mods) if rtl => Intent::Move(NavMove::Back, *mods),
        Intent::Move(..) | Intent::Delete { .. } => intent.clone(),
        _ => return None,
    };
    let find = |wanted: &dyn Fn(Intent) -> bool| {
        // Fewest modifiers first, so a move never takes a key that goes further than the plain one.
        let held = (0..8).map(|bits| Mods { shift: bits & 1 != 0, cmd: bits & 2 != 0, alt: bits & 4 != 0, ..Mods::NONE });
        held.flat_map(|mods| KEYS.iter().map(move |key| (mods, *key)))
            .find(|(mods, key)| craft_behavior::keys::intent(os, *key, *mods, ROLE).is_some_and(wanted))
    };
    let wanted = in_text(flipped);
    let (mods, key) = find(&|given| in_text(given) == wanted)?;
    Some(pressed(mods, key))
}

/// A move as a text takes it: a text has no lead apart from the caret, and its Start and End by a unit or a word reach
/// the line's.
fn in_text(intent: Intent) -> Intent {
    match intent {
        Intent::Move(mv, mut mods) => {
            mods.lead = false;
            if matches!(mv, NavMove::Start | NavMove::End) && matches!(mods.by, Granularity::Unit | Granularity::Word) {
                mods.by = Granularity::Line;
            }
            Intent::Move(mv, mods)
        }
        other => other,
    }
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
