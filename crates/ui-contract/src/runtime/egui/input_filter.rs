//! The input filter: the one owner of edits to the raw input a viewport's pass reads.
//!
//! A family crate hands the filter what it learned outside the window (a key equivalent the platform's menu
//! took) and the filter puts it into the viewport's input in the hook, ahead of the stages that read keys, so it
//! reaches the application as the key press the user made. No family crate touches `RawInput` or `egui::Event`.
//! The host's window-input policy (`FrameInput::window_input`) is applied here too, first.

use std::collections::HashMap;

use craft_keymap::{Button, Key, Mods};
use egui::{Context, Event, Id, ViewportId};

use super::injected::{key_press, key_release, key_repeat};
use super::memory::Service;
use super::repaint;
use crate::runtime::frame::WindowInput;
use crate::runtime::windows::KeyEquivalent;

#[derive(Default)]
struct Pending {
    by_viewport: HashMap<ViewportId, Vec<KeyEquivalent>>,
}

/// Queues `equivalent` for the next input of `viewport` and asks for a pass of it. When a pass of `viewport` is
/// running already, its input is taken: the pass is discarded, and the repeat reads the equivalent in its input.
pub(crate) fn add_key_equivalent(ctx: &Context, viewport: ViewportId, equivalent: KeyEquivalent) {
    Service::<Pending>::run(ctx, |pending| pending.by_viewport.entry(viewport).or_default().push(equivalent));
    repaint::request_of(ctx, viewport);
    repeat_running_pass(ctx, viewport, "craft_ui: a key equivalent reached a pass after its input was taken");
}

/// Discards the pass that is running for `viewport`, so the input hook runs again for it with what the filter holds
/// now. Nothing happens outside a pass of `viewport`, where the next input hook reads it.
fn repeat_running_pass(ctx: &Context, viewport: ViewportId, reason: &'static str) {
    if crate::runtime::frame::running(ctx).is_some() && super::pass::current_viewport(ctx) == viewport {
        super::sizing::request_discard(ctx, super::sizing::Rerun::Input(reason));
    }
}

/// A button press the input filter took out of the window's input for a component that records clicks
/// ([`record_clicks`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RecordedClick {
    /// The button pressed.
    pub button: Button,
    /// The modifiers held with it, read for the platform.
    pub mods: Mods,
    /// The keys other than modifiers that were down when it was pressed, in key order.
    pub held: Vec<Key>,
    /// The press stayed in the input for the control under the pointer: a plain primary press the owner let through.
    pub passed_on: bool,
}

#[derive(Default)]
struct ClickRecording {
    /// Per viewport: the component that asked during the last pass, and whether a plain primary press stays in the
    /// input. Each input hook takes it, so a recording that ends stops taking presses at the next input.
    asked: HashMap<ViewportId, (Id, bool)>,
    /// Per viewport: the owner and the presses taken from the latest input, for the passes of that frame to read.
    taken: HashMap<ViewportId, (Id, Vec<RecordedClick>)>,
    /// Per viewport: the buttons whose press was taken, so their release is taken as well.
    down: HashMap<ViewportId, Vec<egui::PointerButton>>,
    /// Per viewport: the keys other than modifiers that the window's input holds down, read from every input before
    /// any stage takes key events out of it. egui's own `keys_down` misses a key the runtime's key stage gave a
    /// recording field, which is the key a click recorder needs to see held.
    keys: HashMap<ViewportId, Vec<Key>>,
}

/// Asks for the button presses of the current viewport's next input to come to `owner` instead of the window: the
/// filter takes each press, and later its release, out of the input (a pointer move to the same place stays), so no
/// control under the pointer sees it, and [`take_recorded_clicks`] hands it to `owner`. A shortcut recorder calls it
/// in every pass while it records clicks. With `plain_passes`, a primary press with no modifier and no key held stays
/// in the input for the control under the pointer and is reported with [`RecordedClick::passed_on`].
pub fn record_clicks(ctx: &Context, owner: Id, plain_passes: bool) {
    let viewport = super::pass::current_viewport(ctx);
    Service::<ClickRecording>::run(ctx, |recording| recording.asked.insert(viewport, (owner, plain_passes)));
}

/// The presses the current viewport's latest input held for `owner` ([`record_clicks`]), in the order they came; each
/// press is handed over once.
pub fn take_recorded_clicks(ctx: &Context, owner: Id) -> Vec<RecordedClick> {
    let viewport = super::pass::current_viewport(ctx);
    Service::<ClickRecording>::run(ctx, |recording| match recording.taken.get_mut(&viewport) {
        Some((asked_by, clicks)) if *asked_by == owner => std::mem::take(clicks),
        _ => Vec::new(),
    })
}

/// The craft button of an egui pointer button.
const fn button_of(button: egui::PointerButton) -> Button {
    match button {
        egui::PointerButton::Primary => Button::Primary,
        egui::PointerButton::Secondary => Button::Secondary,
        egui::PointerButton::Middle => Button::Middle,
        egui::PointerButton::Extra1 => Button::Extra1,
        egui::PointerButton::Extra2 => Button::Extra2,
    }
}

/// The input hook's recording step ([`record_clicks`]): takes the presses a recording component asked for, and the
/// releases of presses it took, out of `input`.
fn take_recorded_presses(ctx: &Context, input: &mut egui::RawInput) {
    let viewport = input.viewport_id;
    // The keys down before this input, then as its key events change them.
    let (asked, mut down, mut held) = Service::<ClickRecording>::run(ctx, |recording| {
        recording.taken.remove(&viewport);
        (
            recording.asked.remove(&viewport),
            recording.down.remove(&viewport).unwrap_or_default(),
            recording.keys.remove(&viewport).unwrap_or_default(),
        )
    });
    let platform = craft_keymap::egui::platform(ctx);
    let mut taken = Vec::new();
    for event in &mut input.events {
        match event {
            Event::Key { key, pressed, .. } => {
                let Some(key) = Key::from_egui(*key) else { continue };
                held.retain(|k| *k != key);
                if *pressed {
                    held.push(key);
                }
            }
            &mut Event::PointerButton { pos, button, pressed: true, modifiers } => {
                let Some((_, plain_passes)) = asked else { continue };
                let mut keys = held.clone();
                keys.sort();
                let click = RecordedClick { button: button_of(button), mods: Mods::from_egui(&modifiers, platform), held: keys, passed_on: false };
                if plain_passes && click.button == Button::Primary && click.mods.is_none() && click.held.is_empty() {
                    taken.push(RecordedClick { passed_on: true, ..click });
                    continue;
                }
                down.push(button);
                taken.push(click);
                *event = Event::PointerMoved(pos);
            }
            &mut Event::PointerButton { pos, button, pressed: false, .. } => {
                if let Some(at) = down.iter().position(|b| *b == button) {
                    down.remove(at);
                    *event = Event::PointerMoved(pos);
                }
            }
            Event::WindowFocused(false) => {
                down.clear();
                held.clear();
            }
            _ => {}
        }
    }
    Service::<ClickRecording>::run(ctx, |recording| {
        if !down.is_empty() {
            recording.down.insert(viewport, down);
        }
        if !held.is_empty() {
            recording.keys.insert(viewport, held);
        }
        if let Some((owner, _)) = asked {
            recording.taken.insert(viewport, (owner, taken));
        }
    });
}

/// The input hook's filter step: drops every viewport's input under [`WindowInput::Dropped`], then adds the queued
/// key equivalents of `input.viewport_id` when live. Returns whether the window's button events were admitted.
pub(crate) fn input_hook(ctx: &Context, input: &mut egui::RawInput) -> bool {
    drop_window_input(ctx, input);
    let dismissed = dismiss_input(ctx, input);
    take_recorded_presses(ctx, input);
    let queued = Service::<Pending>::run(ctx, |pending| pending.by_viewport.remove(&input.viewport_id));
    if crate::runtime::frame::window_input(ctx) == WindowInput::Dropped {
        return false;
    }
    if let Some(queued) = queued {
        insert_equivalents(input, queued, craft_keymap::egui::platform(ctx));
    }
    !dismissed
}

/// Adds `queued` to `input.events`. A key press takes the first key-up of its key that the window delivered and no
/// earlier press of the batch took: that key-up is its release. A tap without one gets its own release. Each press
/// then goes at the latest place that keeps it ahead of its key-up and keeps the queued order: ahead of its own key-up
/// and of every place a later press goes; with no key-up ahead, last. Each key-up is one press's release, so two taps
/// of a key in one batch are two whole taps, and no delivered event moves, so a key-up stays ahead of a later press of
/// its key.
fn insert_equivalents(input: &mut egui::RawInput, queued: Vec<KeyEquivalent>, platform: craft_keymap::Platform) {
    let mut taken = vec![false; input.events.len()];
    let mut placed: Vec<Placed> = Vec::with_capacity(queued.len());
    for equivalent in queued {
        let (chord, tap) = match equivalent {
            KeyEquivalent::Copy => {
                placed.push(Placed { events: vec![Event::Copy], release: None, key: None });
                continue;
            }
            KeyEquivalent::Cut => {
                placed.push(Placed { events: vec![Event::Cut], release: None, key: None });
                continue;
            }
            KeyEquivalent::Press(chord) => (chord, false),
            KeyEquivalent::Tap(chord) | KeyEquivalent::Repeat(chord) => (chord, true),
        };
        let (key, modifiers) = chord.to_egui_input(platform);
        let press = if matches!(equivalent, KeyEquivalent::Repeat(_)) { key_repeat(key, modifiers) } else { key_press(key, modifiers) };
        let release =
            input.events.iter().zip(&taken).position(|(e, taken)| !taken && matches!(e, Event::Key { key: up, pressed: false, .. } if *up == key));
        match release.and_then(|at| Some((at, taken.get_mut(at)?))) {
            Some((at, taken)) => {
                *taken = true;
                placed.push(Placed { events: vec![press], release: Some(at), key: Some((key, modifiers)) });
            }
            None if tap => placed.push(Placed { events: vec![press, key_release(key, modifiers)], release: None, key: Some((key, modifiers)) }),
            None => placed.push(Placed { events: vec![press], release: None, key: Some((key, modifiers)) }),
        }
    }
    // From the last equivalent back: each goes ahead of its own key-up and of where the ones after it go.
    let mut at = input.events.len();
    let mut points = vec![at; placed.len()];
    for (point, placed) in points.iter_mut().zip(&placed).rev() {
        at = placed.release.map_or(at, |release| release.min(at));
        *point = at;
    }
    // A press moved ahead of its key-up past a later press of its key would read that one as a repeat: it gets its own
    // release instead, and the key-up it took is left as a release of nothing.
    for i in 0..placed.len() {
        let Some(Placed { release: Some(release), key: Some((key, modifiers)), .. }) = placed.get(i) else { continue };
        let (release, key, modifiers) = (*release, *key, *modifiers);
        let crossed = placed.iter().zip(&points).skip(i + 1).any(|(other, point)| *point <= release && other.key.is_some_and(|(k, _)| k == key));
        if crossed && let Some(placed) = placed.get_mut(i) {
            placed.events.push(key_release(key, modifiers));
        }
    }
    let mut before: Vec<Vec<Event>> = vec![Vec::new(); input.events.len() + 1];
    for (Placed { events, .. }, point) in placed.into_iter().zip(points) {
        if let Some(slot) = before.get_mut(point) {
            slot.extend(events);
        }
    }
    let delivered = std::mem::take(&mut input.events);
    input.events =
        before.into_iter().zip(delivered.into_iter().map(Some).chain([None])).flat_map(|(events, event)| events.into_iter().chain(event)).collect();
}

/// A queued key equivalent on its way into the input: its events, the index of the delivered key-up it took, and its
/// key with the modifiers held.
struct Placed {
    events: Vec<Event>,
    release: Option<usize>,
    key: Option<(egui::Key, egui::Modifiers)>,
}

/// Under [`WindowInput::Dropped`] every viewport drops window-system events and files. Injected input joins later.
fn drop_window_input(ctx: &Context, input: &mut egui::RawInput) {
    if crate::runtime::frame::window_input(ctx) != WindowInput::Dropped {
        return;
    }
    input.events.clear();
    input.hovered_files.clear();
    input.dropped_files.clear();
}

/// What the platform's menu reports about itself, per viewport: whether a menu is open, whether the next closing
/// press may still be taken from the window, and whether the platform is to close its menu.
#[derive(Clone, Copy)]
pub struct NativeMenuInput {
    open: bool,
    armed: bool,
    close: bool,
}

impl Default for NativeMenuInput {
    fn default() -> Self {
        NativeMenuInput { open: false, armed: true, close: false }
    }
}

impl NativeMenuInput {
    /// A raw-input host uses the same dismissal filter as a window host. Returns whether
    /// the platform menu is to close, including when its tracking state is stale.
    pub fn dismiss(&mut self, tracking: bool, input: &mut egui::RawInput) -> bool {
        self.menu_open(tracking);
        self.filter(input);
        self.take_close()
    }

    /// Record whether the native menu is tracking. Closed menus re-arm the dismissal filter.
    /// Returns true when the menu just opened.
    pub fn menu_open(&mut self, open: bool) -> bool {
        let opened = open && !self.open;
        self.open = open;
        self.armed |= !open;
        opened
    }

    /// Take the pending request to cancel native menu tracking.
    pub fn take_close(&mut self) -> bool {
        std::mem::take(&mut self.close)
    }

    /// Drop the pointer/escape events that dismiss a tracked menu once. Pointer moves stay;
    /// a platform that continues reporting an open menu cannot consume every later press.
    pub fn filter(&mut self, input: &mut egui::RawInput) -> bool {
        let dismissing = input
            .events
            .iter()
            .any(|e| matches!(e, Event::PointerButton { pressed: true, .. } | Event::Key { key: egui::Key::Escape, pressed: true, .. }));
        if !dismissing {
            return false;
        }
        self.close = true;
        let drop = self.open && self.armed;
        self.armed &= !drop;
        if drop {
            input.events.retain(|e| !matches!(e, Event::PointerButton { .. } | Event::Key { key: egui::Key::Escape, .. }));
        }
        drop
    }
}

#[derive(Default)]
struct Menus {
    by_viewport: HashMap<ViewportId, NativeMenuInput>,
}

/// Records whether the platform's menu of `viewport` is open. A report of "closed" re-arms the filter: a menu that
/// keeps reporting itself open costs the window one press, not every press.
pub(crate) fn set_menu_open(ctx: &Context, viewport: ViewportId, open: bool) {
    let opened = Service::<Menus>::run(ctx, |menus| menus.by_viewport.entry(viewport).or_default().menu_open(open));
    // A menu that opens after the pass took its input: the repeat drops the click that belongs to the menu.
    if opened {
        repeat_running_pass(ctx, viewport, "craft_ui: the platform's menu opened after the pass took its input");
    }
}

/// Whether the filter saw a press or Escape since the last call: the platform's menu is to close.
pub(crate) fn take_menu_close(ctx: &Context, viewport: ViewportId) -> bool {
    Service::<Menus>::run(ctx, |menus| menus.by_viewport.get_mut(&viewport).is_some_and(|state| state.take_close()))
}

/// The input hook's dismiss step: a press or Escape in `input` asks the platform's menu to close, and while one is
/// open (and not already taken from the window once) the pointer and Escape events are dropped, since they belong
/// to the menu. Pointer moves stay.
fn dismiss_input(ctx: &Context, input: &mut egui::RawInput) -> bool {
    Service::<Menus>::run(ctx, |menus| menus.by_viewport.entry(input.viewport_id).or_default().filter(input))
}
