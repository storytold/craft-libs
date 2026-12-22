//! The mapping of Wayland tablet tool events (`zwp_tablet_tool_v2`, tablet-v2) to pen samples and
//! pointer actions, pure and tested on every platform; `spawn_wayland_pointer` feeds it.
//!
//! A compositor gives a pen to a client that binds the tablet protocol through tablet tool events
//! only: it no longer emulates the pointer for it. So besides the pen sample, a tool's events
//! become the pointer moves and button presses the UI needs, grouped as the protocol groups them,
//! by `frame` events. Coordinates are surface-local (logical pixels of the window).
//!
//! Unlike [`super::PenEvent`], which reports each frame's state, a [`Tool`] reports the edges: a
//! tap that presses and releases within one frame, and a release while the tool re-enters, both
//! reach the app in order. A press waits for the tool's first position, and a contact released
//! before it has one is dropped.
//!
//! Moved from PhotoCraft (storytold/photocraft `crates/tablet/src/wl.rs`), where it is the reader
//! behind PhotoCraft's native Wayland pen; the slider (airbrush wheel) is new here.

use crate::pen::Sample;
use crate::w3c::Degrees;

/// `BTN_STYLUS`, `BTN_STYLUS2` and `BTN_STYLUS3` (linux/input-event-codes.h): the pen's barrel
/// buttons.
pub const BTN_STYLUS: u32 = 0x14b;
pub const BTN_STYLUS2: u32 = 0x14c;
pub const BTN_STYLUS3: u32 = 0x149;

/// `BTN_LEFT`, `BTN_RIGHT` and `BTN_MIDDLE`: the buttons of a tablet's mouse or lens tool.
pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;
pub const BTN_MIDDLE: u32 = 0x112;

/// The largest pressure the protocol reports (`zwp_tablet_tool_v2.pressure` is 0..65535).
const PRESSURE_MAX: f32 = 65535.0;

/// One tool event, as the platform glue decoded it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ToolEvent {
    /// The tool's type (sent before it is first used): `true` for an eraser, the eraser end of a
    /// pen included.
    Eraser(bool),
    /// The tool reports pressure.
    HasPressure,
    /// The tool came into proximity over a surface: `on_window` when it is this app's window.
    ProximityIn {
        on_window: bool,
    },
    ProximityOut,
    /// The tip (or eraser) touched the tablet.
    Down,
    Up,
    Motion {
        x: f64,
        y: f64,
    },
    /// Raw pressure 0..65535.
    Pressure(u32),
    /// Tilt in degrees, +x to the right, +y towards the user.
    Tilt {
        x: f64,
        y: f64,
    },
    /// Barrel rotation in degrees, clockwise.
    Rotation(f64),
    /// The slider (an airbrush's finger wheel), −[`super::SLIDER_MAX`]..=[`super::SLIDER_MAX`].
    Slider(i32),
    /// A tool button (`BTN_*` code).
    Button {
        code: u32,
        pressed: bool,
    },
    /// The tool went away (unplugged): like leaving proximity.
    Removed,
    /// The end of one group of events.
    Frame,
}

/// The most button changes one frame queues; past it, the queue keeps only each button's latest change.
const MOST_CHANGES: usize = 16;

/// The pointer button a tool's tip, barrel button or mouse button acts as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Button {
    /// The tip touching the tablet, or a mouse tool's left button.
    Primary,
    /// The first barrel button (`BTN_STYLUS`), a right click as with the pen on X11, or a mouse
    /// tool's right button.
    Secondary,
    /// The second barrel button (`BTN_STYLUS2`), or a mouse tool's middle button.
    Middle,
}

impl Button {
    const ALL: [Button; 3] = [Button::Primary, Button::Secondary, Button::Middle];

    fn index(self) -> usize {
        match self {
            Button::Primary => 0,
            Button::Secondary => 1,
            Button::Middle => 2,
        }
    }

    /// The button a tool button code acts as (`None` for buttons this app doesn't use).
    pub fn of_code(code: u32) -> Option<Self> {
        match code {
            BTN_LEFT => Some(Button::Primary),
            BTN_STYLUS | BTN_RIGHT => Some(Button::Secondary),
            BTN_STYLUS2 | BTN_MIDDLE => Some(Button::Middle),
            _ => None,
        }
    }
}

/// What one frame of tool events means for the window's pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Action {
    /// The pen is at (`x`, `y`) (surface-local) with this reading.
    Move { x: f64, y: f64, sample: Sample },
    /// A button went down or up at the pen's last position.
    Button { button: Button, pressed: bool },
    /// The pen left the window: the pointer is gone, and the next pointer is a mouse.
    Leave,
}

/// One pointer action with the producer evidence of that same move; other actions have none.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ReadingAction {
    pub action: Action,
    pub rotation_available: Option<bool>,
}

impl From<Action> for ReadingAction {
    fn from(action: Action) -> Self {
        Self { action, rotation_available: None }
    }
}

fn trim_readings(queued: &mut Vec<ReadingAction>, most: usize) {
    trim_by(queued, most, |reading| (0, matches!(reading.action, Action::Move { .. })));
}

/// Cuts `queued` to `most` actions. The oldest moves that another move follows go first, so every
/// press, release and leave stays, each with the move that places it; only a queue with too few
/// such moves loses its oldest actions of any kind.
pub fn trim(queued: &mut Vec<Action>, most: usize) {
    trim_by(queued, most, |action| (0, matches!(action, Action::Move { .. })));
}

/// [`trim`] for a queue of several tools' actions: `tool_move` gives each entry's tool and whether it is a move. A
/// move goes only when its own tool's next entry is a move too, so each tool keeps the move that places its press.
pub(crate) fn trim_by<T>(queued: &mut Vec<T>, most: usize, tool_move: impl Fn(&T) -> (u32, bool)) {
    let mut over = queued.len().saturating_sub(most);
    if over == 0 {
        return;
    }
    // From the newest back: whether each tool's next entry is a move.
    let mut next_is_move = std::collections::HashMap::new();
    let mut spare = vec![false; queued.len()];
    for (at, entry) in queued.iter().enumerate().rev() {
        let (tool, is_move) = tool_move(entry);
        let next = next_is_move.insert(tool, is_move).unwrap_or(false);
        spare[at] = is_move && next;
    }
    let mut at = 0;
    queued.retain(|_| {
        let drop = over > 0 && spare[at];
        at += 1;
        over -= usize::from(drop);
        !drop
    });
    queued.drain(..over.min(queued.len()));
}

/// One tool's state across frames.
#[derive(Clone, Debug, Default)]
pub struct Tool {
    eraser: bool,
    has_pressure: bool,
    /// In proximity over this app's window.
    on_window: bool,
    pos: Option<(f64, f64)>,
    pressure: f32,
    tilt: (f32, f32),
    rotation: f32,
    rotation_available: Option<bool>,
    /// The slider as 0..=1, once an event has carried it.
    wheel: Option<f32>,
    /// Buttons held, by [`Button::index`].
    held: [bool; 3],
    /// This frame so far: whether a move is due, the button changes in order (kept past the frame
    /// until the tool has a position), and whether the tool left.
    moved: bool,
    changes: Vec<(Button, bool)>,
    left: bool,
    /// The latest positive pressure of this frame, so a tap that lets go within the frame still
    /// moves with its contact's pressure.
    contact_pressure: Option<f32>,
    /// The end of a visit to this window that left it for an untracked surface within this frame
    /// (its last move, releases and leave), sent ahead of the frame's own actions.
    departed: Vec<ReadingAction>,
}

impl Tool {
    /// Takes one event; a `Frame` returns the actions of the frame it ends, in order.
    pub fn handle(&mut self, event: ToolEvent) -> Vec<Action> {
        self.handle_readings(event).into_iter().map(|reading| reading.action).collect()
    }

    /// [`Tool::handle`] with each move's matching evidence, including queued departed visits.
    pub fn handle_readings(&mut self, event: ToolEvent) -> Vec<ReadingAction> {
        match event {
            ToolEvent::Eraser(eraser) => self.eraser = eraser,
            ToolEvent::HasPressure => self.has_pressure = true,
            ToolEvent::ProximityIn { on_window } => {
                if self.left && self.on_window && !on_window {
                    // Out of this window and into a surface it doesn't track within one frame: the
                    // visit ends now, so the app still hears the releases of what it was told is
                    // held, and the leave. (Back in over this window, the visit goes on instead.)
                    let mut departed = std::mem::take(&mut self.departed);
                    departed.extend(self.frame());
                    // Bounded against a compositor that floods one frame with visits.
                    trim_readings(&mut departed, 2 * MOST_CHANGES);
                    self.departed = departed;
                }
                self.on_window = on_window;
                self.left = false;
                // An earlier position, over this surface or another, isn't where the tool is now, and each visit
                // starts with no axes until the compositor sends them, as `wayland::Tool::proximity_in` does.
                self.pos = None;
                self.pressure = 0.0;
                self.tilt = (0.0, 0.0);
                self.rotation = 0.0;
                self.rotation_available = Some(false);
                self.wheel = None;
            }
            ToolEvent::ProximityOut | ToolEvent::Removed => self.left = true,
            ToolEvent::Down => self.change(Button::Primary, true),
            ToolEvent::Up => self.change(Button::Primary, false),
            ToolEvent::Motion { x, y } => {
                if x.is_finite() && y.is_finite() {
                    self.pos = Some((x, y));
                    self.moved = true;
                }
            }
            ToolEvent::Pressure(raw) => {
                self.pressure = (raw as f32 / PRESSURE_MAX).clamp(0.0, 1.0);
                if self.pressure > 0.0 {
                    self.contact_pressure = Some(self.pressure);
                }
                self.moved = true;
            }
            ToolEvent::Tilt { x, y } => {
                self.tilt = (x as f32, y as f32);
                self.moved = true;
            }
            ToolEvent::Rotation(degrees) => {
                self.rotation = degrees as f32;
                self.rotation_available = Some(degrees.is_finite() && self.rotation.is_finite());
                self.moved = true;
            }
            ToolEvent::Slider(position) => {
                let max = f64::from(super::SLIDER_MAX);
                self.wheel = Some(((f64::from(position) + max) / (2.0 * max)).clamp(0.0, 1.0) as f32);
                self.moved = true;
            }
            ToolEvent::Button { code, pressed } => {
                if let Some(button) = Button::of_code(code) {
                    self.change(button, pressed);
                }
            }
            ToolEvent::Frame => return self.frame(),
        }
        Vec::new()
    }

    /// The pen's reading now. A tool without pressure presses at full pressure; hovering is
    /// pressure 0, as on X11 and macOS.
    pub fn sample(&self) -> Sample {
        self.reading(self.held[Button::Primary.index()], self.pressure)
    }

    /// The reading with the tip `touching` at `contact` pressure (for a tool that reports it).
    fn reading(&self, touching: bool, contact: f32) -> Sample {
        let pressure = match (touching, self.has_pressure) {
            (false, _) => 0.0,
            (true, true) => contact,
            (true, false) => 1.0,
        };
        let sample = Degrees { pressure, tilt_x: self.tilt.0, tilt_y: self.tilt.1, rotation: self.rotation, eraser: self.eraser }.sample();
        Sample { wheel: self.wheel, ..sample }
    }

    fn change(&mut self, button: Button, pressed: bool) {
        // Completed contacts without a position have no place to click. Remove all queued
        // changes for that button, keeping just one release if its earlier press was emitted.
        if !pressed && self.pos.is_none() {
            let held = self.held[button.index()];
            // That release keeps its place in the queue, so it stays before later buttons' changes.
            if let Some(first) = self.changes.iter().position(|&(b, p)| b == button && !p).filter(|_| held) {
                let mut at = 0;
                self.changes.retain(|&(b, _)| {
                    at += 1;
                    b != button || at - 1 == first
                });
                return;
            }
            self.changes.retain(|&(b, _)| b != button);
            if !held {
                return;
            }
        }
        // A press comes with a move, so a tap with no motion still reads the contact's pressure.
        if button == Button::Primary && pressed {
            self.moved = true;
        }
        // Bounded: a frame holds a handful of button events. In a flood from a broken compositor
        // only each button's latest change stays, with the press before it when that is a release,
        // so a tap within the frame still arrives as a press and a release.
        if self.changes.len() >= MOST_CHANGES {
            let mut keep = vec![false; self.changes.len()];
            for b in Button::ALL {
                let last = self.changes.iter().rposition(|&(c, _)| c == b);
                if let Some(last) = last {
                    keep[last] = true;
                    if !self.changes[last].1
                        && let Some(press) = self.changes[..last].iter().rposition(|&(c, pressed)| c == b && pressed)
                    {
                        keep[press] = true;
                    }
                }
            }
            let mut at = 0;
            self.changes.retain(|_| {
                at += 1;
                keep[at - 1]
            });
        }
        self.changes.push((button, pressed));
    }

    fn frame(&mut self) -> Vec<ReadingAction> {
        let mut actions = std::mem::take(&mut self.departed);
        let moved = std::mem::take(&mut self.moved);
        if !self.on_window {
            // Over another surface (or a popup this reader doesn't track): nothing for this
            // window, and nothing held for it either.
            self.contact_pressure = None;
            self.changes.clear();
            self.held = [false; 3];
            self.left = false;
            return actions;
        }
        if self.pos.is_none() {
            // A tool may come in already touching, with no motion yet: what is down waits for the
            // first motion, which says where to press. What was let go before then is dropped.
            if !self.left {
                for button in Button::ALL {
                    if !self.held[button.index()] && self.changes.iter().rev().find(|&&(b, _)| b == button).is_some_and(|&(_, pressed)| !pressed) {
                        self.changes.retain(|&(b, _)| b != button);
                    }
                }
                // The contact's pressure waits with the press, for the move that places it.
                return actions;
            }
            // Gone again with no motion: these changes have no place; the leave below releases what is held.
            self.changes.clear();
        }
        let changes = std::mem::take(&mut self.changes);
        let contact_pressure = self.contact_pressure.take();
        // The move goes ahead of the frame's tip changes, with the contact's reading if the tip touched at any point
        // in the frame: a press with its pressure, a tap let go within the frame, or a stroke's last motion.
        if moved && let Some((x, y)) = self.pos {
            let tip_changed = changes.iter().any(|&(button, _)| button == Button::Primary);
            let touched = self.held[Button::Primary.index()] || changes.iter().any(|&(button, pressed)| button == Button::Primary && pressed);
            let sample = if tip_changed { self.reading(touched, contact_pressure.unwrap_or(self.pressure)) } else { self.sample() };
            actions.push(ReadingAction { action: Action::Move { x, y, sample }, rotation_available: self.rotation_available });
        }
        if self.pos.is_some() {
            // Only a change of state reaches the app, so it never gets a second press or a release of nothing.
            for (button, pressed) in changes {
                let held = &mut self.held[button.index()];
                if *held != pressed {
                    *held = pressed;
                    actions.push(Action::Button { button, pressed }.into());
                }
            }
        }
        if self.left {
            for button in Button::ALL {
                if std::mem::take(&mut self.held[button.index()]) {
                    actions.push(Action::Button { button, pressed: false }.into());
                }
            }
            actions.push(Action::Leave.into());
            self.on_window = false;
            self.left = false;
            self.pos = None;
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sample a reading in degrees makes (W3C convention, rotation clockwise 0..360).
    fn degrees(pressure: f32, tilt_x: f32, tilt_y: f32, rotation: f32, eraser: bool) -> Sample {
        Degrees { pressure, tilt_x, tilt_y, rotation, eraser }.sample()
    }

    fn run(tool: &mut Tool, events: &[ToolEvent]) -> Vec<Action> {
        events.iter().flat_map(|&e| tool.handle(e)).collect()
    }

    fn pen() -> Tool {
        let mut tool = Tool::default();
        run(&mut tool, &[ToolEvent::Eraser(false), ToolEvent::HasPressure]);
        tool
    }

    #[test]
    fn a_stroke_moves_presses_and_leaves() {
        let mut tool = pen();
        let a = run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Motion { x: 10.0, y: 20.0 }, ToolEvent::Frame]);
        assert_eq!(a, vec![Action::Move { x: 10.0, y: 20.0, sample: Sample { pressure: 0.0, ..Default::default() } }], "hovering is pressure 0");

        let a = run(&mut tool, &[ToolEvent::Down, ToolEvent::Pressure(32768), ToolEvent::Frame]);
        assert!(matches!(a.first(), Some(Action::Move { sample, .. }) if (sample.pressure - 0.5).abs() < 0.001), "{a:?}");
        assert_eq!(a.get(1), Some(&Action::Button { button: Button::Primary, pressed: true }));

        let a = run(
            &mut tool,
            &[ToolEvent::Motion { x: 12.0, y: 20.5 }, ToolEvent::Pressure(65535), ToolEvent::Tilt { x: 30.0, y: -10.0 }, ToolEvent::Frame],
        );
        assert_eq!(a, vec![Action::Move { x: 12.0, y: 20.5, sample: degrees(1.0, 30.0, -10.0, 0.0, false) }]);

        let a = run(&mut tool, &[ToolEvent::Up, ToolEvent::Pressure(0), ToolEvent::Frame]);
        assert_eq!(a.last(), Some(&Action::Button { button: Button::Primary, pressed: false }));

        let a = run(&mut tool, &[ToolEvent::ProximityOut, ToolEvent::Frame]);
        assert_eq!(a, vec![Action::Leave]);
    }

    #[test]
    fn leaving_releases_what_is_held() {
        let mut tool = pen();
        run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Motion { x: 1.0, y: 1.0 }, ToolEvent::Frame]);
        run(&mut tool, &[ToolEvent::Down, ToolEvent::Button { code: BTN_STYLUS, pressed: true }, ToolEvent::Frame]);
        let a = run(&mut tool, &[ToolEvent::Removed, ToolEvent::Frame]);
        assert_eq!(
            a,
            vec![
                Action::Button { button: Button::Primary, pressed: false },
                Action::Button { button: Button::Secondary, pressed: false },
                Action::Leave
            ]
        );
        // Out of proximity, nothing happens until the pen comes back.
        assert_eq!(run(&mut tool, &[ToolEvent::Motion { x: 2.0, y: 2.0 }, ToolEvent::Frame]), vec![]);
    }

    #[test]
    fn barrel_buttons_are_secondary_and_middle() {
        let mut tool = pen();
        run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Motion { x: 1.0, y: 1.0 }, ToolEvent::Frame]);
        let a = run(&mut tool, &[ToolEvent::Button { code: BTN_STYLUS, pressed: true }, ToolEvent::Frame]);
        assert_eq!(a, vec![Action::Button { button: Button::Secondary, pressed: true }]);
        let a = run(
            &mut tool,
            &[ToolEvent::Button { code: BTN_STYLUS2, pressed: true }, ToolEvent::Button { code: BTN_STYLUS3, pressed: true }, ToolEvent::Frame],
        );
        assert_eq!(a, vec![Action::Button { button: Button::Middle, pressed: true }], "BTN_STYLUS3 isn't used");
        // A repeated press is no second press.
        assert_eq!(run(&mut tool, &[ToolEvent::Button { code: BTN_STYLUS, pressed: true }, ToolEvent::Frame]), vec![]);
    }

    #[test]
    fn another_surface_gets_nothing() {
        let mut tool = pen();
        let a =
            run(&mut tool, &[ToolEvent::ProximityIn { on_window: false }, ToolEvent::Motion { x: 1.0, y: 1.0 }, ToolEvent::Down, ToolEvent::Frame]);
        assert_eq!(a, vec![]);
        assert_eq!(run(&mut tool, &[ToolEvent::ProximityOut, ToolEvent::Frame]), vec![]);
    }

    #[test]
    fn leaving_for_another_surface_within_a_frame_releases_and_leaves() {
        let mut tool = pen();
        run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Motion { x: 1.0, y: 1.0 }, ToolEvent::Frame]);
        run(&mut tool, &[ToolEvent::Down, ToolEvent::Button { code: BTN_STYLUS, pressed: true }, ToolEvent::Frame]);
        let a = run(
            &mut tool,
            &[ToolEvent::ProximityOut, ToolEvent::ProximityIn { on_window: false }, ToolEvent::Motion { x: 9.0, y: 9.0 }, ToolEvent::Frame],
        );
        assert_eq!(
            a,
            vec![
                Action::Button { button: Button::Primary, pressed: false },
                Action::Button { button: Button::Secondary, pressed: false },
                Action::Leave
            ]
        );
        // Over the other surface, nothing more reaches this window.
        assert_eq!(run(&mut tool, &[ToolEvent::Up, ToolEvent::Motion { x: 9.5, y: 9.0 }, ToolEvent::Frame]), vec![]);
    }

    #[test]
    fn a_tap_within_a_frame_moves_with_its_pressure() {
        let mut tool = pen();
        run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Motion { x: 1.0, y: 1.0 }, ToolEvent::Frame]);
        let a = run(&mut tool, &[ToolEvent::Down, ToolEvent::Pressure(32768), ToolEvent::Up, ToolEvent::Pressure(0), ToolEvent::Frame]);
        assert!(
            matches!(
                a.as_slice(),
                [
                    Action::Move { sample, .. },
                    Action::Button { button: Button::Primary, pressed: true },
                    Action::Button { button: Button::Primary, pressed: false }
                ] if sample.pressure > 0.0
            ),
            "{a:?}"
        );
        // Hovering afterwards reads no pressure again.
        let a = run(&mut tool, &[ToolEvent::Motion { x: 2.0, y: 1.0 }, ToolEvent::Frame]);
        assert!(matches!(a.as_slice(), [Action::Move { sample, .. }] if sample.pressure == 0.0), "{a:?}");
    }

    #[test]
    fn eraser_and_tools_without_pressure() {
        let mut tool = Tool::default();
        run(
            &mut tool,
            &[ToolEvent::Eraser(true), ToolEvent::ProximityIn { on_window: true }, ToolEvent::Motion { x: 1.0, y: 1.0 }, ToolEvent::Frame],
        );
        // A tap with no motion still sends the contact's reading, ahead of the press.
        let a = run(&mut tool, &[ToolEvent::Down, ToolEvent::Frame]);
        assert_eq!(
            a,
            vec![
                Action::Move { x: 1.0, y: 1.0, sample: Sample { pressure: 1.0, eraser: true, ..Default::default() } },
                Action::Button { button: Button::Primary, pressed: true }
            ]
        );
        let a = run(&mut tool, &[ToolEvent::Motion { x: 2.0, y: 1.0 }, ToolEvent::Frame]);
        assert_eq!(a, vec![Action::Move { x: 2.0, y: 1.0, sample: Sample { pressure: 1.0, eraser: true, ..Default::default() } }]);
    }

    #[test]
    fn hostile_values_stay_in_range() {
        let mut tool = pen();
        let a = run(
            &mut tool,
            &[
                ToolEvent::ProximityIn { on_window: true },
                ToolEvent::Motion { x: f64::NAN, y: 1.0 },
                ToolEvent::Motion { x: 3.0, y: 4.0 },
                ToolEvent::Down,
                ToolEvent::Pressure(u32::MAX),
                ToolEvent::Tilt { x: 1e9, y: f64::NAN },
                ToolEvent::Rotation(-90.0),
                ToolEvent::Frame,
            ],
        );
        assert_eq!(a.first(), Some(&Action::Move { x: 3.0, y: 4.0, sample: degrees(1.0, 90.0, 0.0, 270.0, false) }));
        // A frame flooded with button events stays bounded.
        let flood: Vec<ToolEvent> =
            (0..10_000).map(|i| ToolEvent::Button { code: BTN_STYLUS, pressed: i % 2 == 0 }).chain([ToolEvent::Frame]).collect();
        assert!(run(&mut tool, &flood).len() <= 16);
        // And the release that follows a flood in its frame still arrives.
        let flood: Vec<ToolEvent> = [ToolEvent::Down]
            .into_iter()
            .chain((0..40).map(|i| ToolEvent::Button { code: BTN_STYLUS, pressed: i % 2 == 0 }))
            .chain([ToolEvent::Up, ToolEvent::Frame])
            .collect();
        let a = run(&mut tool, &flood);
        let last_tip = a.iter().rev().find(|a| matches!(a, Action::Button { button: Button::Primary, .. }));
        assert_eq!(last_tip, Some(&Action::Button { button: Button::Primary, pressed: false }), "{a:?}");
    }

    #[test]
    fn a_tool_coming_in_touching_presses_where_it_first_moves() {
        let mut tool = pen();
        // A position left over another surface.
        run(&mut tool, &[ToolEvent::ProximityIn { on_window: false }, ToolEvent::Motion { x: 500.0, y: 500.0 }, ToolEvent::Frame]);
        run(&mut tool, &[ToolEvent::ProximityOut, ToolEvent::Frame]);
        let a = run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Down, ToolEvent::Pressure(65535), ToolEvent::Frame]);
        assert_eq!(a, vec![]);
        let a = run(&mut tool, &[ToolEvent::Motion { x: 3.0, y: 4.0 }, ToolEvent::Frame]);
        assert!(matches!(a.first(), Some(Action::Move { x, sample, .. }) if *x == 3.0 && sample.pressure == 1.0), "{a:?}");
        assert_eq!(a.get(1), Some(&Action::Button { button: Button::Primary, pressed: true }));

        // Gone again before any motion: no release without its press.
        run(&mut tool, &[ToolEvent::ProximityOut, ToolEvent::Frame]);
        run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Down, ToolEvent::Frame]);
        assert_eq!(run(&mut tool, &[ToolEvent::ProximityOut, ToolEvent::Frame]), vec![Action::Leave]);

        // Let go again before any motion: neither a press nor a release.
        run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Down, ToolEvent::Frame]);
        run(&mut tool, &[ToolEvent::Up, ToolEvent::Frame]);
        let a = run(&mut tool, &[ToolEvent::Motion { x: 3.0, y: 4.0 }, ToolEvent::Frame]);
        assert!(matches!(a.as_slice(), [Action::Move { .. }]), "{a:?}");
    }

    #[test]
    fn contacts_released_before_first_motion_are_not_replayed() {
        for starts_again in [false, true] {
            let mut tool = pen();
            assert!(run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Down, ToolEvent::Frame]).is_empty());
            assert!(run(&mut tool, &[ToolEvent::Up]).is_empty());
            if starts_again {
                assert!(run(&mut tool, &[ToolEvent::Down, ToolEvent::Frame]).is_empty());
            }
            let a = run(&mut tool, &[ToolEvent::Motion { x: 3.0, y: 4.0 }, ToolEvent::Frame]);
            if starts_again {
                assert!(matches!(a.as_slice(), [Action::Move { .. }, Action::Button { button: Button::Primary, pressed: true }]), "{a:?}");
            } else {
                assert!(matches!(a.as_slice(), [Action::Move { .. }]), "{a:?}");
            }
        }
    }

    #[test]
    fn a_tip_held_through_a_reentry_is_released() {
        let mut tool = pen();
        let a =
            run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Down, ToolEvent::Motion { x: 1.0, y: 2.0 }, ToolEvent::Frame]);
        assert!(matches!(a.as_slice(), [Action::Move { .. }, Action::Button { button: Button::Primary, pressed: true }]), "{a:?}");
        // Out and back in before a frame, then the tip lifts before the first new position.
        assert!(run(&mut tool, &[ToolEvent::ProximityOut, ToolEvent::ProximityIn { on_window: true }, ToolEvent::Up, ToolEvent::Frame]).is_empty());
        let a = run(&mut tool, &[ToolEvent::Motion { x: 3.0, y: 4.0 }, ToolEvent::Frame]);
        assert!(
            matches!(a.as_slice(), [Action::Move { sample, .. }, Action::Button { button: Button::Primary, pressed: false }] if sample.pressure == 0.0),
            "{a:?}"
        );
    }

    #[test]
    fn a_new_contact_ending_during_reentry_is_not_replayed() {
        for touching in [false, true] {
            let mut tool = pen();
            let a = run(
                &mut tool,
                &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Down, ToolEvent::Motion { x: 1.0, y: 2.0 }, ToolEvent::Frame],
            );
            assert!(matches!(a.as_slice(), [Action::Move { .. }, Action::Button { button: Button::Primary, pressed: true }]));
            assert!(
                run(&mut tool, &[ToolEvent::ProximityOut, ToolEvent::ProximityIn { on_window: true }, ToolEvent::Up, ToolEvent::Down]).is_empty()
            );
            if !touching {
                assert!(run(&mut tool, &[ToolEvent::Up]).is_empty());
            }
            assert!(run(&mut tool, &[ToolEvent::Frame]).is_empty());
            let a = run(&mut tool, &[ToolEvent::Motion { x: 3.0, y: 4.0 }, ToolEvent::Frame]);
            if touching {
                assert!(
                    matches!(
                        a.as_slice(),
                        [
                            Action::Move { .. },
                            Action::Button { button: Button::Primary, pressed: false },
                            Action::Button { button: Button::Primary, pressed: true }
                        ]
                    ),
                    "{a:?}"
                );
            } else {
                assert!(
                    matches!(a.as_slice(), [Action::Move { sample, .. }, Action::Button { button: Button::Primary, pressed: false }] if sample.pressure == 0.0),
                    "{a:?}"
                );
            }
        }
    }

    #[test]
    fn a_held_release_keeps_its_place_before_other_buttons() {
        let mut tool = pen();
        let a =
            run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Down, ToolEvent::Motion { x: 1.0, y: 2.0 }, ToolEvent::Frame]);
        assert!(matches!(a.as_slice(), [Action::Move { .. }, Action::Button { button: Button::Primary, pressed: true }]), "{a:?}");
        let reentry = [
            ToolEvent::ProximityOut,
            ToolEvent::ProximityIn { on_window: true },
            ToolEvent::Up,
            ToolEvent::Button { code: BTN_STYLUS, pressed: true },
            ToolEvent::Down,
            ToolEvent::Up,
            ToolEvent::Motion { x: 3.0, y: 4.0 },
            ToolEvent::Frame,
        ];
        let a = run(&mut tool, &reentry);
        assert!(
            matches!(
                a.as_slice(),
                [
                    Action::Move { .. },
                    Action::Button { button: Button::Primary, pressed: false },
                    Action::Button { button: Button::Secondary, pressed: true }
                ]
            ),
            "{a:?}"
        );
    }

    #[test]
    fn barrel_button_released_before_first_motion_is_not_replayed() {
        let mut tool = pen();
        assert!(
            run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Button { code: BTN_STYLUS, pressed: true }, ToolEvent::Frame])
                .is_empty()
        );
        let a = run(&mut tool, &[ToolEvent::Button { code: BTN_STYLUS, pressed: false }, ToolEvent::Motion { x: 3.0, y: 4.0 }, ToolEvent::Frame]);
        assert!(matches!(a.as_slice(), [Action::Move { .. }]), "{a:?}");
    }

    #[test]
    fn a_mouse_tool_clicks() {
        let mut tool = Tool::default();
        run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Motion { x: 1.0, y: 1.0 }, ToolEvent::Frame]);
        for (code, button) in [(BTN_LEFT, Button::Primary), (BTN_RIGHT, Button::Secondary), (BTN_MIDDLE, Button::Middle)] {
            for pressed in [true, false] {
                let a = run(&mut tool, &[ToolEvent::Button { code, pressed }, ToolEvent::Frame]);
                assert_eq!(a.last(), Some(&Action::Button { button, pressed }), "{a:?}");
            }
        }
    }

    #[test]
    fn a_full_queue_gives_up_moves_before_presses_and_releases() {
        let at = |x: f64| Action::Move { x, y: 0.0, sample: Sample::default() };
        let press = Action::Button { button: Button::Primary, pressed: true };
        let release = Action::Button { button: Button::Primary, pressed: false };
        let mut queued = vec![at(1.0), press, at(2.0), at(3.0), at(4.0), release, Action::Leave];
        trim(&mut queued, 5);
        assert_eq!(queued, vec![at(1.0), press, at(4.0), release, Action::Leave]);
        // With no move left to give up, the oldest actions go and the bound holds.
        trim(&mut queued, 2);
        assert_eq!(queued, vec![release, Action::Leave]);
    }

    #[test]
    fn a_strokes_last_motion_with_its_lift_moves_with_the_contact() {
        let mut tool = pen();
        run(
            &mut tool,
            &[
                ToolEvent::ProximityIn { on_window: true },
                ToolEvent::Motion { x: 1.0, y: 1.0 },
                ToolEvent::Down,
                ToolEvent::Pressure(40000),
                ToolEvent::Frame,
            ],
        );
        let a = run(&mut tool, &[ToolEvent::Motion { x: 2.0, y: 1.0 }, ToolEvent::Up, ToolEvent::Frame]);
        assert!(
            matches!(a.as_slice(), [Action::Move { sample, .. }, Action::Button { button: Button::Primary, pressed: false }] if sample.pressure > 0.0),
            "{a:?}"
        );
    }

    #[test]
    fn a_tap_waiting_for_its_position_keeps_its_pressure() {
        let mut tool = pen();
        assert!(
            run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Down, ToolEvent::Pressure(32768), ToolEvent::Frame]).is_empty()
        );
        let a = run(&mut tool, &[ToolEvent::Motion { x: 1.0, y: 1.0 }, ToolEvent::Up, ToolEvent::Pressure(0), ToolEvent::Frame]);
        assert!(
            matches!(
                a.as_slice(),
                [
                    Action::Move { sample, .. },
                    Action::Button { button: Button::Primary, pressed: true },
                    Action::Button { button: Button::Primary, pressed: false }
                ] if sample.pressure > 0.0
            ),
            "{a:?}"
        );
    }

    #[test]
    fn a_tip_held_through_a_reentry_is_not_pressed_twice() {
        let mut tool = pen();
        run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Down, ToolEvent::Motion { x: 1.0, y: 2.0 }, ToolEvent::Frame]);
        let a = run(
            &mut tool,
            &[
                ToolEvent::ProximityOut,
                ToolEvent::ProximityIn { on_window: true },
                ToolEvent::Down,
                ToolEvent::Motion { x: 3.0, y: 4.0 },
                ToolEvent::Frame,
            ],
        );
        assert!(!a.contains(&Action::Button { button: Button::Primary, pressed: true }), "{a:?}");
    }

    #[test]
    fn a_flood_of_barrel_events_never_releases_a_tip_it_did_not_press() {
        let mut tool = pen();
        run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Motion { x: 1.0, y: 1.0 }, ToolEvent::Frame]);
        let mut events = vec![ToolEvent::Down];
        events.extend((1..MOST_CHANGES).map(|i| ToolEvent::Button { code: BTN_STYLUS, pressed: i % 2 == 1 }));
        events.extend([ToolEvent::Up, ToolEvent::Frame]);
        let a = run(&mut tool, &events);
        let tip = |pressed| a.iter().filter(|&&action| action == Action::Button { button: Button::Primary, pressed }).count();
        assert_eq!(tip(true), tip(false), "{a:?}");
        assert_eq!(tip(true), 1, "the tap within the frame still arrives: {a:?}");
    }

    #[test]
    fn a_new_visit_starts_without_the_last_visits_axes() {
        let mut tool = pen();
        run(
            &mut tool,
            &[
                ToolEvent::ProximityIn { on_window: true },
                ToolEvent::Motion { x: 1.0, y: 1.0 },
                ToolEvent::Tilt { x: 40.0, y: 0.0 },
                ToolEvent::Slider(300),
                ToolEvent::Frame,
            ],
        );
        run(&mut tool, &[ToolEvent::ProximityOut, ToolEvent::Frame]);
        let a = run(&mut tool, &[ToolEvent::ProximityIn { on_window: true }, ToolEvent::Motion { x: 1.0, y: 1.0 }, ToolEvent::Frame]);
        assert!(matches!(a.as_slice(), [Action::Move { sample, .. }] if sample.tilt == [0.0, 0.0] && sample.wheel.is_none()), "{a:?}");
    }

    #[test]
    fn a_full_queue_keeps_each_tools_placing_move() {
        let at = |x: f64| Action::Move { x, y: 0.0, sample: Sample::default() };
        let press = Action::Button { button: Button::Primary, pressed: true };
        let mut queued = vec![(7, at(1.0)), (8, at(2.0)), (7, press), (8, at(3.0))];
        trim_by(&mut queued, 3, |&(tool, action)| (tool, matches!(action, Action::Move { .. })));
        assert_eq!(queued, vec![(7, at(1.0)), (7, press), (8, at(3.0))]);
    }
}

#[cfg(test)]
mod reading_tests {
    use super::*;

    fn move_reading(tool: &mut Tool) -> ReadingAction {
        tool.handle_readings(ToolEvent::Motion { x: 1.0, y: 2.0 });
        tool.handle_readings(ToolEvent::Frame).into_iter().find(|r| matches!(r.action, Action::Move { .. })).unwrap()
    }

    #[test]
    fn rotation_evidence_belongs_to_the_tool_and_its_proximity_visit() {
        let mut first = Tool::default();
        let mut second = Tool::default();
        for tool in [&mut first, &mut second] {
            tool.handle_readings(ToolEvent::ProximityIn { on_window: true });
        }
        first.handle_readings(ToolEvent::Rotation(0.0));
        assert_eq!(move_reading(&mut first).rotation_available, Some(true));
        assert_eq!(move_reading(&mut second).rotation_available, Some(false));
        first.handle_readings(ToolEvent::Rotation(f64::NAN));
        assert_eq!(move_reading(&mut first).rotation_available, Some(false));
        first.handle_readings(ToolEvent::Rotation(90.0));
        assert_eq!(move_reading(&mut first).rotation_available, Some(true));
        first.handle_readings(ToolEvent::ProximityOut);
        first.handle_readings(ToolEvent::Frame);
        first.handle_readings(ToolEvent::ProximityIn { on_window: true });
        assert_eq!(move_reading(&mut first).rotation_available, Some(false));
    }

    #[test]
    fn a_queued_departed_visit_retains_its_rotation_evidence() {
        let mut tool = Tool::default();
        for event in [
            ToolEvent::ProximityIn { on_window: true },
            ToolEvent::Rotation(0.0),
            ToolEvent::Motion { x: 1.0, y: 2.0 },
            ToolEvent::Down,
            ToolEvent::ProximityOut,
            ToolEvent::ProximityIn { on_window: false },
        ] {
            tool.handle_readings(event);
        }
        let departed = tool.handle_readings(ToolEvent::Frame);
        assert!(departed.iter().any(|r| matches!(r.action, Action::Move { .. }) && r.rotation_available == Some(true)));
        assert!(departed.iter().any(|r| r.action == Action::Leave));
        tool.handle_readings(ToolEvent::ProximityIn { on_window: true });
        assert_eq!(move_reading(&mut tool).rotation_available, Some(false));
    }

    #[test]
    fn reading_actions_preserve_the_legacy_numeric_and_button_sequence() {
        let mut legacy = Tool::default();
        let mut current = Tool::default();
        for event in [
            ToolEvent::ProximityIn { on_window: true },
            ToolEvent::Rotation(0.0),
            ToolEvent::Motion { x: 1.0, y: 2.0 },
            ToolEvent::Down,
            ToolEvent::Frame,
            ToolEvent::Up,
            ToolEvent::ProximityOut,
            ToolEvent::Frame,
        ] {
            assert_eq!(legacy.handle(event), current.handle_readings(event).into_iter().map(|r| r.action).collect::<Vec<_>>());
        }
    }
}
