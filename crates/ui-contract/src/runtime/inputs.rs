//! Tracked inputs: the framework inputs a view can read outside its props (the modifiers, the pointer, its presses, the
//! window's facts, the keyboard layout, the caret blink, the keymap, a drag, the focus, the open layers, the toast queues, the keys held,
//! the events sent to the focus, the requests to collections), each with a generation that moves when its value
//! changes. The accessor that reads one notes it into the records open around the running
//! code (`replay::note_input`); a memoized view's replay is refused when an input its run read has another generation
//! now (`runtime::lazy::settled`), so a change runs only the views that read it, and a view absent while it changed
//! runs when it is shown again.
//!
//! The scroll view a nested `Lazy` child decides by is noted too, as `Scroll`; it has no generation: the record keeps
//! the view it ran with, and a replay needs the same view. Caps Lock is compared by value too, only when read.

use crate::runtime::egui::pass;
use crate::runtime::frame::PerViewport;
use egui::Context;
use std::any::Any;

/// A framework input a view reads outside its props.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Input {
    /// The modifiers held (`Cx::modifiers`, `pointer::mods`).
    Modifiers,
    /// The pointer's frame (`pointer::frame`, `pointer::with_pass_pointer`).
    Pointer,
    /// The pointer's presses and releases, an outside press the layer stack absorbed included (`pointer::primary_press`,
    /// `overlay::absorbed_press`): a layer's dismissal reads them, so a press anywhere runs the views that show layers,
    /// and a pointer move does not.
    Press,
    /// The keys held and whether a key arrived (`keys::input::down`, `keyed`).
    Keys,
    /// The platform and window facts, including the window's focus (`WindowHost::focused`).
    Shell,
    /// The visible part of the viewport's content rect (`areas::safe_rect`). Moving a window across
    /// a monitor edge or resizing it need not change its focus or frame.
    SafeRect,
    /// The keyboard layout (`EnvView::keyboard_layout`).
    Keyboard,
    /// The system's caret blink (`Animate::blink`).
    Caret,
    /// The keymap: the chords commands show (`commands::chord`, `bindings`, `holder`, a resolved command's chord).
    Keymap,
    /// A drag session, its payloads and whether a target in another window holds the pointer (`drag::active`, `started`).
    Drag,
    /// Where key focus is (`focus::focused_rec`, `focus_in_scope`, `commands::focus_within`).
    Focus,
    /// The key, text, IME, clipboard and AccessKit action events of the frame, and the window losing the focus: a run that
    /// ends holding focus reads them (`replay::close`), so any such event runs the views the focus is in, and an idle
    /// frame replays them.
    Sent,
    /// The layers shown last frame (`overlay::is_open`, `any_open`, `top`, `family`, `entry`).
    Overlays,
    /// The cards queued in the running viewport's toast queues (`toast::cards`): a post, a close or an expiry runs the
    /// views that show them.
    Toasts,
    /// The requests to collections from outside them (`items::request_rename`), read by the item step that takes
    /// them, so a pending request runs the view that takes it.
    Requests,
    /// The view of the scroll area a nested `Lazy` child decides by. No generation: compared by value.
    Scroll,
    /// The lock value actually read. Like scroll it is compared by value. Taking a snapshot of
    /// every input for each new record must not force an X11 round trip to read Caps Lock.
    CapsOn,
    CapsOff,
}

impl Input {
    pub(crate) const ALL: [Input; 18] = [
        Input::Modifiers,
        Input::Pointer,
        Input::Press,
        Input::Keys,
        Input::Shell,
        Input::SafeRect,
        Input::Keyboard,
        Input::Caret,
        Input::Keymap,
        Input::Drag,
        Input::Focus,
        Input::Sent,
        Input::Overlays,
        Input::Toasts,
        Input::Requests,
        Input::Scroll,
        Input::CapsOn,
        Input::CapsOff,
    ];

    fn bit(self) -> u32 {
        const { assert!(Input::ALL.len() <= u32::BITS as usize) };
        1 << self as u32
    }
}

/// The inputs a run read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Inputs(u32);

impl Inputs {
    pub(crate) fn insert(&mut self, input: Input) {
        self.0 |= input.bit();
    }

    pub(crate) fn extend(&mut self, other: Inputs) {
        self.0 |= other.0;
    }

    pub(crate) fn contains(self, input: Input) -> bool {
        self.0 & input.bit() != 0
    }

    /// The inputs in the set that have a generation.
    pub(crate) fn generational(self) -> impl Iterator<Item = Input> {
        Input::ALL.into_iter().filter(move |input| !matches!(input, Input::Scroll | Input::CapsOn | Input::CapsOff) && self.contains(*input))
    }
}

/// The generations of the inputs a run read, taken when it started.
pub(crate) type Seen = [u64; Input::ALL.len()];

/// A viewport's generations, and the last value each observed input had.
#[derive(Default)]
struct Generations {
    gens: Seen,
    last: [Option<Box<dyn Any + Send + Sync>>; Input::ALL.len()],
}

impl crate::runtime::frame::Stored for Generations {}

fn with<R>(ctx: &Context, f: impl FnOnce(&mut Generations) -> R) -> R {
    PerViewport::<Generations>::with(ctx, pass::current_viewport(ctx), f)
}

/// Moves the generation of `input` in the running viewport: its value changed.
pub(crate) fn bump(ctx: &Context, input: Input) {
    bump_in(ctx, pass::current_viewport(ctx), input);
}

/// Moves the generation of `input` in `viewport`.
pub(crate) fn bump_in(ctx: &Context, viewport: egui::ViewportId, input: Input) {
    PerViewport::<Generations>::with(ctx, viewport, |generations| generations.gens[input as usize] += 1);
}

/// Notes the value of `input` in the running viewport and returns its generation, advanced if the value changed.
pub(crate) fn observe<T: PartialEq + Send + Sync + 'static>(ctx: &Context, input: Input, value: T) -> u64 {
    with(ctx, |generations| {
        let slot = &mut generations.last[input as usize];
        if slot.as_ref().and_then(|last| last.downcast_ref::<T>()) != Some(&value) {
            if slot.is_some() {
                generations.gens[input as usize] += 1;
            }
            *slot = Some(Box::new(value));
        }
        generations.gens[input as usize]
    })
}

/// Observes the inputs that can change while views run. The others already have their current
/// generations in the viewport's table, maintained by the input hooks, root env and request queues.
fn live_generation(ctx: &Context, input: Input) -> Option<u64> {
    Some(match input {
        Input::Keys => observe(ctx, input, crate::runtime::keys::keys_state(ctx)),
        Input::Sent => observe(ctx, input, crate::runtime::keys::sent(ctx)),
        Input::Drag => observe(ctx, input, crate::runtime::drag::state(ctx)),
        Input::Focus => observe(ctx, input, crate::runtime::focus::focus_state(ctx)),
        Input::Overlays => observe(ctx, input, crate::runtime::overlay::open_state(ctx)),
        Input::Toasts => observe(ctx, input, crate::runtime::toast::queued(ctx)),
        Input::Keymap => crate::runtime::commands::keymap_built(ctx),
        Input::CapsOn | Input::CapsOff => 0,
        Input::Modifiers | Input::Pointer | Input::Press | Input::Requests | Input::Scroll => return None,
        Input::Shell | Input::SafeRect | Input::Keyboard | Input::Caret => return None,
    })
}

/// The generation of one input now.
pub(crate) fn generation(ctx: &Context, input: Input) -> u64 {
    live_generation(ctx, input).unwrap_or_else(|| with(ctx, |generations| generations.gens[input as usize]))
}

/// The generation of every input now, for a run that starts.
pub(crate) fn seen(ctx: &Context) -> Seen {
    // Copy the table once. Release its borrow before querying other services in the same viewport.
    let mut seen = with(ctx, |generations| generations.gens);
    for input in Input::ALL {
        if let Some(current) = live_generation(ctx, input) {
            seen[input as usize] = current;
        }
    }
    seen
}

/// Whether a generation changed or the current lock state differs from a value the run read.
/// Nested runs contribute their bits too. If injected input changed during a run that read
/// both states, neither answer can replay the whole run.
pub(crate) fn moved(ctx: &Context, read: Inputs, seen: &Seen) -> bool {
    read.generational().any(|input| generation(ctx, input) != seen[input as usize])
        || (read.contains(Input::CapsOn) && !crate::runtime::lock_keys::caps_on(ctx))
        || (read.contains(Input::CapsOff) && crate::runtime::lock_keys::caps_on(ctx))
}
