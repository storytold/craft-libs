//! A running primary press that holds the pointer: hidden, with endless motion, put back at the press point.
//!
//! The component asks on each pass of its press ([`hold_pointer`]). The end sweep of the pass (`settle`) takes the
//! hold when the press first asks, keeps it while it asks, and lets go in the first shown pass that has no ask. While
//! the hold runs, the frame's input hook (`rewrite`) turns the system pointer's moves into the moves of an endless
//! pointer, so every press reads its usual positions and deltas and no window edge stops it.
//!
//! The hold is a fact about the OS pointer that spans frames (the grab, the press point, the put-back on its way), so
//! it is kept in one context record, beside the input stage's other records, and dropped when the hold ends.

use crate::runtime::egui::memory::Service;
use crate::runtime::egui::{pass, repaint, viewports};
use crate::runtime::{cursor, frame, measure, replay, windows};
use craft_behavior::{Cursor, CursorPriority, PaintedCursor};
use craft_host::target::{Backend, Os, Runtime, ShellInfo};
use egui::{Context, CursorGrab, Event, Pos2, ViewportCommand, ViewportId};
use std::any::TypeId;

/// Points from the press point within which a system pointer move is the put-back arriving: the system rounds it to
/// whole pixels.
const PUT_BACK_REACH: f32 = 1.0;

/// Asks each pass of a running primary press to hold the pointer, which has no effect in a browser: hidden at the drag
/// priority, with endless motion, and back at the press point. The request is applied once per frame by the frame's input
/// stage and ends when no press asks for it.
pub fn hold_pointer(ctx: &Context) {
    if !measure::effect(ctx, "pointer_hold::hold_pointer") {
        return;
    }
    let shell = windows::base_shell(ctx);
    // A trial on the fixtures' machine shell, which it gave no OS: the pointer events it sends are the hand's moves,
    // which only the put-back hold reads the way every host does, so it runs the same on every OS.
    #[cfg(feature = "testing")]
    let hold = if windows::has_machine_shell(ctx) { PointerHold::PutBack } else { PointerHold::of(&shell) };
    #[cfg(not(feature = "testing"))]
    let hold = PointerHold::of(&shell);
    if hold == PointerHold::Free {
        return;
    }
    // A settled view's replay asks again, as its run did.
    replay::journal_distinct(ctx, || (), |ctx, _: &()| hold_pointer(ctx));
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    Service::<Holds>::run(ctx, |holds| holds.asked = Some(Ask { viewport, pass_nr, hold }));
    frame::register_end_sweep(ctx, TypeId::of::<Holds>(), settle);
    cursor::request(ctx, Cursor::Painted(PaintedCursor::Hidden), CursorPriority::Drag);
}

/// How the platform holds the pointer during a hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PointerHold {
    /// The pointer moves freely: no hold.
    Free,
    /// The platform locks the pointer in place and reports motion.
    Locked,
    /// The pointer moves and is put back at the press point.
    PutBack,
    /// As `PutBack`, with the put-back folded into the motion the window reports.
    PutBackFolded,
}

impl PointerHold {
    /// The hold the platform of `shell` takes. A browser cannot hold the pointer. macOS locks it and reports raw
    /// motion, and so does Wayland, which lets no client move the pointer. X11 reports the put-back's own move among
    /// the others; Windows folds its waiting moves into one, read from where it put the pointer.
    pub fn of(shell: &ShellInfo) -> PointerHold {
        if shell.runtime == Runtime::Web {
            return PointerHold::Free;
        }
        match (shell.os, shell.backend) {
            (Os::Mac, _) => PointerHold::Locked,
            (Os::Windows, _) => PointerHold::PutBackFolded,
            (_, Backend::Wayland) => PointerHold::Locked,
            _ => PointerHold::PutBack,
        }
    }

    /// Whether the hold puts the pointer back at the press point after each frame.
    fn puts_back(self) -> bool {
        matches!(self, PointerHold::PutBack | PointerHold::PutBackFolded)
    }
}

/// The ask of the latest pass that asked.
#[derive(Clone, Copy, Debug)]
struct Ask {
    viewport: ViewportId,
    pass_nr: u64,
    hold: PointerHold,
}

/// The running hold.
#[derive(Clone, Copy, Debug)]
struct Held {
    /// The window whose input the hold rewrites.
    viewport: ViewportId,
    hold: PointerHold,
    /// Where the press began: the pointer is kept there and comes back there.
    anchor: Pos2,
    /// Where the system's pointer is.
    seen: Pos2,
    /// Where the passes see the pointer: the anchor plus every move since, as far as it goes.
    at: Pos2,
    /// A put-back is on its way: the system pointer move that brings it back is no motion. It ends with that move, or
    /// with the first frame after it that reports moves, so a put-back the system refused or placed short of the
    /// press point stops neither the later ones nor the hand's motion.
    putting_back: bool,
    /// The press let go: the next frame shows the pointer back at the anchor and drops the hold.
    let_go: bool,
    /// When the press that took the hold began (`PointerState::press_start_time`): a press that began after it, in the
    /// frame that released this one, keeps the hold until it is released.
    press: Option<f64>,
}

impl Held {
    /// Puts the pointer back at the press point when it has moved off it and no put-back is on its way yet.
    fn put_back(&mut self, commands: &mut Vec<ViewportCommand>) {
        if !self.hold.puts_back() || self.putting_back || self.seen.distance(self.anchor) <= PUT_BACK_REACH {
            return;
        }
        commands.push(ViewportCommand::CursorPosition(self.anchor));
        // A folding system reads every later move from where it put the pointer, its own move folded in.
        if self.hold == PointerHold::PutBackFolded {
            self.seen = self.anchor;
        } else {
            self.putting_back = true;
        }
    }
}

/// How far `at` is from the straight way from `from` to `to`.
fn off_path(at: Pos2, from: Pos2, to: Pos2) -> f32 {
    let way = to - from;
    let along = if way.length_sq() > 0.0 { ((at - from).dot(way) / way.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
    (from + way * along).distance(at)
}

/// The hold of the context: the last ask and the running hold.
#[derive(Default)]
struct Holds {
    asked: Option<Ask>,
    held: Option<Held>,
    /// The latest input that moved the pointer carried raw motion (`Event::MouseMoved`): a hand moves a system pointer.
    /// Input that moves it by absolute moves alone (injected input, the frames of a test or another headless run)
    /// takes no hold: such a system neither locks nor moves its pointer, so a lock would drop those moves, a folded
    /// put-back would count each one again from the press point, and a put-back would take a move back to the press
    /// point for its arrival.
    raw_motion: bool,
}

/// What a settle sends to the window.
#[derive(Default)]
struct Settled {
    commands: Vec<ViewportCommand>,
    repaint: bool,
}

impl Holds {
    /// The end of a shown pass of `viewport`: a press that asked in it takes or keeps the hold; a hold nobody asked for
    /// lets go, the pointer put back and its grab released. `pointer` is where the press began and where the pointer is.
    /// A press whose pointer never left the press point sends no put-back: nothing moved, so nothing moves back. A hold
    /// is taken only while the latest input that moved the pointer carried raw motion (`raw_motion`).
    fn settle(&mut self, viewport: ViewportId, pass_nr: u64, pointer: (Option<Pos2>, Option<Pos2>), press: (bool, Option<f64>)) -> Settled {
        let mut settled = Settled::default();
        let ask = self.asked.filter(|ask| ask.viewport == viewport && ask.pass_nr == pass_nr);
        let held = self.held.as_mut().filter(|held| held.viewport == viewport && !held.let_go);
        match (ask, held) {
            (Some(_), Some(held)) => held.put_back(&mut settled.commands),
            // A press that began in the frame that released the held one (a release and a new press in one frame) has
            // not asked yet: its drag starts a pass later. Letting go now would show the pointer back at the old press
            // point while the new press is down, and move it; the hold runs on until that press is released or asks.
            (None, Some(held)) if press.0 && press.1.is_some() && press.1 != held.press => held.put_back(&mut settled.commands),
            (Some(ask), None) => {
                let (origin, latest) = pointer;
                let Some(seen) = latest else { return settled };
                if !self.raw_motion {
                    return settled;
                }
                if ask.hold == PointerHold::Locked {
                    settled.commands.push(ViewportCommand::CursorGrab(CursorGrab::Locked));
                }
                let mut held = Held {
                    viewport,
                    hold: ask.hold,
                    anchor: origin.unwrap_or(seen),
                    seen,
                    at: seen,
                    putting_back: false,
                    let_go: false,
                    press: press.1,
                };
                held.put_back(&mut settled.commands);
                self.held = Some(held);
            }
            (None, Some(held)) => {
                // Put back before the grab ends: Wayland moves only a locked pointer.
                if !held.putting_back && held.seen.distance(held.anchor) > PUT_BACK_REACH {
                    settled.commands.push(ViewportCommand::CursorPosition(held.anchor));
                }
                if held.hold == PointerHold::Locked {
                    settled.commands.push(ViewportCommand::CursorGrab(CursorGrab::None));
                }
                held.let_go = true;
                settled.repaint = true;
            }
            (None, None) => {}
        }
        settled
    }

    /// Notes whether events of a pass of `viewport` that move the pointer carry raw motion, and rewrites them for the
    /// running hold; `zoom` turns raw motion into points.
    fn rewrite(&mut self, viewport: ViewportId, zoom: f32, events: &mut Vec<Event>) {
        let moves = |event: &Event| matches!(event, Event::PointerMoved(_) | Event::MouseMoved(_));
        if events.iter().any(moves) {
            self.raw_motion = events.iter().any(|event| matches!(event, Event::MouseMoved(_)));
        }
        let Some(held) = self.held.as_mut().filter(|held| held.viewport == viewport) else { return };
        if held.let_go {
            events.insert(0, Event::PointerMoved(held.anchor));
            self.held = None;
            return;
        }
        let waiting = held.putting_back;
        let mut moved = false;
        for event in std::mem::take(events) {
            match event {
                Event::PointerMoved(to) => {
                    moved = true;
                    // The put-back arrives on its way from where the pointer was to the press point: there, rounded,
                    // or clamped short of it. A move off that way is the hand's, reported before the put-back or in
                    // place of one the system never made, and counts in full; so is a move that stays within reach of
                    // where the pointer was away from the press point: a slow hand's half-point move on that way, which
                    // a put-back, a jump toward the press point, never is.
                    let lands = to.distance(held.anchor) <= PUT_BACK_REACH || to.distance(held.seen) > PUT_BACK_REACH;
                    let put_back = held.putting_back && lands && off_path(to, held.seen, held.anchor) <= PUT_BACK_REACH;
                    held.putting_back &= !put_back;
                    if held.hold.puts_back() && !put_back {
                        held.at += to - held.seen;
                        events.push(Event::PointerMoved(held.at));
                    }
                    held.seen = to;
                }
                Event::MouseMoved(delta) => {
                    if held.hold == PointerHold::Locked {
                        held.at += delta / zoom;
                        events.push(Event::PointerMoved(held.at));
                    }
                    events.push(event);
                }
                Event::PointerButton { button, pressed, modifiers, .. } => {
                    events.push(Event::PointerButton { pos: held.at, button, pressed, modifiers })
                }
                // The held pointer never leaves the window: the press goes on.
                Event::PointerGone => {}
                other => events.push(other),
            }
        }
        if waiting && moved {
            held.putting_back = false;
        }
    }
}

/// The frame's input hook stage: while a hold runs in the window `viewport`, the system pointer's moves in `events` become moves of the
/// endless pointer the passes see, and a press or release happens where that pointer is. A hold that let go shows the
/// pointer back at the press point first. egui runs the hook for every pass, but a later pass of a frame carries no
/// events, and a hold lets go only in a frame's last pass ([`settle`]), so each event is rewritten once.
pub(crate) fn rewrite(ctx: &Context, viewport: ViewportId, events: &mut Vec<Event>) {
    let zoom = ctx.zoom_factor().max(f32::EPSILON);
    Service::<Holds>::run(ctx, |holds| holds.rewrite(viewport, zoom, events));
}

/// The end sweep of a pass: settles the hold ([`Holds::settle`]) once per shown frame. A pass egui runs again settles
/// nothing; the pass that repeats it asks again and settles.
fn settle(ctx: &Context) {
    if frame::will_rerun(ctx) {
        return;
    }
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    let (pointer, press) = crate::runtime::egui::input::hold_pointer_read(ctx);
    let settled = Service::<Holds>::run(ctx, |holds| holds.settle(viewport, pass_nr, pointer, press));
    for command in settled.commands {
        viewports::command(ctx, viewport, command);
    }
    if settled.repaint {
        repaint::request_of(ctx, viewport);
    }
}
