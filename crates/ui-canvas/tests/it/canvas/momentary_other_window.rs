//! A momentary tool held over a canvas of one window while a canvas of another window shares the set (storytold/photocraft#27038).
//! The other window never sees the key, so its canvas must neither end the hold nor read its own modifiers into it; it ends
//! a hold only when the window that began it is gone.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CancelReason, CanvasView, Cursor, PaintedCursor};
use craft_keymap::{Chord, Mods, Platform};
use craft_ui::canvas::{
    Canvas, CanvasTool, Momentary, MomentaryCommands, MomentaryShift, MomentaryTool, NavigationOptions, ToolAction, ToolContext, ToolHost, ToolPath,
    ToolPointer, tool_pass,
};
use craft_ui::contract::ShowContainer as _;
use craft_ui::primitives::Draw;
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandInput, CommandSet as _};
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{pointer, trial};
use craft_ui_test_kit::windows::Windows;
use egui::{Event, Key, Modifiers, Vec2, ViewportBuilder, ViewportId};
use std::cell::{Cell, RefCell};

const DOCUMENT: Size = Size::new(4000.0, 3000.0);

/// The window a step's input goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
    Main,
    Floating,
}

impl At {
    fn other(self) -> At {
        if self == At::Main { At::Floating } else { At::Main }
    }
}

const BOTH: [At; 2] = [At::Main, At::Floating];

fn floating() -> ViewportId {
    ViewportId::from_hash_of("floating document")
}

/// The selected tool: it takes every press, as a brush does, and counts them.
struct Brush<'a>(&'a Cell<usize>);

impl CanvasTool for Brush<'_> {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.0.set(self.0.get() + 1);
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.0.set(self.0.get() + 1);
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("none: the tool only counts its calls")
    }
}

/// A canvas in the main window and one in a window of its own, whose hosts share one momentary set.
struct Rig {
    windows: Windows,
    set: RefCell<Momentary>,
    views: [Cell<Option<CanvasView>>; 2],
    tools: [Cell<Option<MomentaryTool>>; 2],
    /// The calls the selected tool got.
    strokes: Cell<usize>,
    open: Cell<bool>,
    /// The window that shows no canvas, although it stays open.
    without_canvas: Cell<Option<At>>,
    /// How many shapes each window painted in the last frame.
    painted: RefCell<Vec<(ViewportId, usize)>>,
}

impl Rig {
    fn new() -> Rig {
        let rig = Rig {
            windows: Windows::new(),
            set: RefCell::new(Momentary::new(NavigationOptions::default())),
            views: Default::default(),
            tools: Default::default(),
            strokes: Cell::new(0),
            open: Cell::new(true),
            without_canvas: Cell::new(None),
            painted: RefCell::default(),
        };
        craft_ui::testing::windows::set_os(&rig.windows.ctx, Platform::Windows);
        rig.step(At::Main, vec![]);
        rig.step(At::Main, vec![]);
        rig
    }

    fn canvas(&self, ui: &mut egui::Ui, at: At) {
        if self.without_canvas.get() == Some(at) {
            return;
        }
        let (index, name) = if at == At::Main { (0, "Main") } else { (1, "Floating") };
        let room = ui.available_rect_before_wrap();
        let view = self.views[index].get().unwrap_or_else(|| CanvasView::new(room, Point::new(2000.0, 1500.0), 1.0));
        let mut reply = None;
        let output = Canvas::new(name).document(DOCUMENT).view(view).show_at(ui, room, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let mut set = self.set.borrow_mut();
                reply = Some(ToolHost::new().momentary(&mut set).run(ui, &pass, &mut Brush(&self.strokes)));
            }
        });
        let reply = reply.unwrap_or_default();
        if let Some(cursor) = &reply.cursor {
            self.tools[index].set(tool_of(cursor));
        }
        self.views[index].set(Some(reply.view.or(output.output.view).unwrap_or(view)));
    }

    /// One frame with `events` in the window `at`.
    fn step(&self, at: At, events: Vec<Event>) {
        let mut root = Vec::new();
        match at {
            At::Main => root = events,
            At::Floating => self.windows.send(floating(), events),
        }
        let out = self.windows.frame(root, vec![], |ui| {
            self.canvas(ui, At::Main);
            if self.open.get() {
                ui.ctx().show_viewport_immediate(floating(), ViewportBuilder::default(), |ui, _| self.canvas(ui, At::Floating));
            }
        });
        *self.painted.borrow_mut() = out.shapes.iter().map(|(id, shapes)| (*id, shapes.len())).collect();
    }

    fn painted(&self, at: At) -> usize {
        let window = if at == At::Main { ViewportId::ROOT } else { floating() };
        self.painted.borrow().iter().find(|(id, _)| *id == window).expect("the window ran").1
    }

    fn quiet(&self, frames: usize) {
        (0..frames).for_each(|_| self.step(At::Main, vec![]));
    }

    /// Holds the modifiers `held` in the window `at` only.
    fn modifiers(&self, at: At, held: Modifiers) {
        match at {
            At::Main => self.step(at, vec![Event::ModifiersChanged(held)]),
            At::Floating => self.windows.child_modifiers(held),
        }
    }

    /// Gives the window `at` the keyboard, moves the pointer over its canvas and presses Space there with `mods` held.
    fn hold(&self, at: At, mods: Modifiers) {
        if at == At::Floating {
            self.step(At::Main, vec![Event::WindowFocused(false)]);
            self.windows.focus(floating());
        }
        self.step(at, vec![pointer::moved(self.view(at).rect.center())]);
        self.modifiers(at, mods);
        self.step(at, vec![key_press(Key::Space, mods)]);
        self.quiet(4);
    }

    fn view(&self, at: At) -> CanvasView {
        self.views[at as usize].get().expect("the canvas ran")
    }

    fn held(&self) -> Option<MomentaryCommands> {
        self.set.borrow().held()
    }

    /// The tool the canvas `at` shows at the pointer.
    fn tool(&self, at: At) -> Option<MomentaryTool> {
        self.tools[at as usize].get()
    }
}

fn tool_of(cursor: &Cursor) -> Option<MomentaryTool> {
    [
        (PaintedCursor::Hand, MomentaryTool::Hand),
        (PaintedCursor::RotateView, MomentaryTool::RotateView),
        (PaintedCursor::zoom(false), MomentaryTool::ZoomIn),
        (PaintedCursor::zoom(true), MomentaryTool::ZoomOut),
    ]
    .into_iter()
    .find(|(shows, _)| *cursor == Cursor::from(shows.clone()))
    .map(|(_, tool)| tool)
}

/// The modifiers of `mods` as egui reports them on Windows.
fn egui_mods(mods: Mods) -> Modifiers {
    Chord::new(mods, craft_keymap::Key::Space).to_egui_input(Platform::Windows).1
}

/// Space held in either window for several frames is the Hand, and a drag there pans that canvas and no other; the
/// selected tool gets nothing. Letting go ends it at once.
#[trial]
fn space_pans_the_canvas_it_is_held_over_while_another_window_is_open() {
    for at in BOTH {
        let rig = Rig::new();
        let other = at.other();
        let (before, still) = (rig.view(at), rig.view(other));
        rig.hold(at, Modifiers::NONE);
        assert_eq!(rig.held(), Some(MomentaryCommands::Hand), "{at:?}: the other window's canvas leaves the hold alone");
        let from = before.rect.center();
        rig.step(at, vec![pointer::press(from)]);
        for step in 1..=3 {
            rig.step(at, vec![pointer::moved(from + Vec2::splat(20.0 * step as f32))]);
        }
        rig.step(at, vec![pointer::release(from + Vec2::splat(60.0))]);
        assert_ne!(rig.view(at).center, before.center, "{at:?}: the drag pans");
        assert_eq!(rig.view(other).center, still.center, "{at:?}: the other canvas stays");
        assert_eq!(rig.strokes.get(), 0, "{at:?}: the selected tool gets no press");
        rig.step(at, vec![key_release(Key::Space, Modifiers::NONE)]);
        assert_eq!(rig.held(), None, "{at:?}: Space up ends the Hand");
    }
}

/// The Zoom of Ctrl+Space and Alt+Space keeps its direction, although the other window holds no modifier, and a drag that
/// began with it keeps it after the keys go up. A held Rotate View lasts too.
#[trial]
fn the_held_zoom_and_rotate_view_last_while_another_window_is_open() {
    for at in BOTH {
        for (mods, tool) in [(Mods::CMD, MomentaryTool::ZoomIn), (Mods::ALT, MomentaryTool::ZoomOut)] {
            let rig = Rig::new();
            rig.hold(at, egui_mods(mods));
            assert_eq!(rig.tool(at), Some(tool), "{at:?}: {mods:?}+Space keeps its Zoom");
            let from = rig.view(at).rect.center();
            rig.step(at, vec![pointer::press(from)]);
            rig.step(at, vec![pointer::moved(from + Vec2::splat(20.0))]);
            rig.modifiers(at, Modifiers::NONE);
            rig.step(at, vec![key_release(Key::Space, Modifiers::NONE)]);
            rig.step(at, vec![pointer::moved(from + Vec2::splat(40.0))]);
            assert_eq!(rig.tool(at), Some(tool), "{at:?}: the drag keeps the Zoom it began with");
            rig.step(at, vec![pointer::release(from + Vec2::splat(40.0))]);
            assert_eq!(rig.strokes.get(), 0, "{at:?}: the selected tool gets no part of the drag");
            assert_eq!(rig.held(), None, "{at:?}: the keys are up");
        }

        let rig = Rig::new();
        let space = Binding::parse("Space").expect("the chord parses");
        let catalog = AppCatalog::new(Vec::new(), 1)
            .expect("the catalog is valid")
            .replace_defaults(MomentaryCommands::Hand.id(), vec![])
            .replace_defaults(MomentaryCommands::RotateView.id(), vec![space]);
        rig.windows.commands(CommandInput::new().catalog(catalog));
        rig.quiet(2);
        rig.hold(at, Modifiers::NONE);
        assert_eq!(rig.tool(at), Some(MomentaryTool::RotateView), "{at:?}: the held Rotate View lasts");
    }
}

/// The hold ends as its window loses the focus, and when that window closes with the key down, so no release ever comes.
#[trial]
fn a_hold_ends_with_the_focus_or_the_window_it_began_in() {
    for at in BOTH {
        let rig = Rig::new();
        rig.hold(at, Modifiers::NONE);
        assert_eq!(rig.held(), Some(MomentaryCommands::Hand), "{at:?}: Space holds the Hand");
        rig.step(at, vec![Event::WindowFocused(false)]);
        assert_eq!(rig.held(), None, "{at:?}: the lost focus ends the Hand");
    }

    let rig = Rig::new();
    rig.hold(At::Floating, Modifiers::NONE);
    assert_eq!(rig.held(), Some(MomentaryCommands::Hand), "Space holds the Hand in the floating window");
    rig.open.set(false);
    rig.quiet(3);
    rig.step(At::Main, vec![pointer::press(rig.view(At::Main).rect.center())]);
    assert_eq!(rig.held(), None, "the closed window's hold is over for the canvas that is left");
    assert_eq!(rig.strokes.get(), 1, "its next press goes to the selected tool");
}

/// With repeats on, a Space that is down in the main window too takes the Hand over as the window that held it closes: the
/// Hand then follows the modifiers of the main window. Each window counts its own presses, so both are the first one.
#[trial]
fn a_repeat_takes_over_the_hold_of_a_window_that_closed() {
    let rig = Rig::new();
    let mut root = craft_ui::runtime::env::RootEnv::new();
    root.shortcuts_repeat = true;
    rig.windows.root_env(root);
    *rig.set.borrow_mut() = Momentary::new(NavigationOptions::default()).shift(MomentaryShift::RotateView);
    // Neither window loses the focus, so both keep their Space down; the floating window's press is the later one.
    for at in BOTH {
        rig.step(at, vec![pointer::moved(rig.view(at).rect.center())]);
        rig.step(at, vec![key_press(Key::Space, Modifiers::NONE)]);
        rig.quiet(2);
        assert_eq!(rig.held(), Some(MomentaryCommands::Hand), "{at:?}: Space holds the Hand");
    }
    rig.open.set(false);
    for _ in 0..4 {
        rig.step(At::Main, vec![craft_ui::testing::input::key_repeat(Key::Space, Modifiers::NONE)]);
        assert_eq!(rig.held(), Some(MomentaryCommands::Hand), "Space is down in the main window");
    }
    rig.modifiers(At::Main, Modifiers::SHIFT);
    rig.quiet(2);
    assert_eq!(rig.tool(At::Main), Some(MomentaryTool::RotateView), "the Hand follows the Shift of the main window");
    rig.modifiers(At::Main, Modifiers::NONE);
    rig.step(At::Main, vec![key_release(Key::Space, Modifiers::NONE)]);
    assert_eq!(rig.held(), None, "Space up ends the Hand");
}

/// The modifiers held in the other window change nothing about the tool a key holds in this one.
#[trial]
fn the_other_windows_modifiers_leave_the_held_tool_alone() {
    for at in BOTH {
        let rig = Rig::new();
        rig.hold(at, egui_mods(Mods::CMD));
        rig.modifiers(at.other(), egui_mods(Mods::ALT));
        rig.step(at.other(), vec![pointer::moved(rig.view(at.other()).rect.center())]);
        assert_eq!(rig.tool(at.other()), Some(MomentaryTool::ZoomIn), "{at:?}: Alt in the other window does not make it Zoom Out");
        assert_eq!(rig.held(), Some(MomentaryCommands::ZoomIn), "{at:?}: the hold lasts");
    }
}

/// A Zoom pressed and held still, and the glide after a flick of the Hand, move the canvas they began on and no other,
/// although the canvases share the tools.
#[trial]
fn a_held_zoom_and_a_flick_move_only_the_canvas_they_began_on() {
    for at in BOTH {
        let rig = Rig::new();
        rig.hold(at, egui_mods(Mods::CMD));
        let (before, still) = (rig.view(at), rig.view(at.other()));
        let from = before.rect.center();
        rig.step(at, vec![pointer::press(from)]);
        for step in 0..60 {
            // Moves in the other window too, so its canvas runs every frame.
            rig.step(at.other(), vec![pointer::moved(still.rect.center() + Vec2::splat((step % 2) as f32))]);
        }
        assert!(rig.view(at).zoom > before.zoom, "{at:?}: the held press zooms its canvas");
        assert_eq!(rig.view(at.other()).zoom, still.zoom, "{at:?}: the other canvas keeps its zoom");

        let rig = Rig::new();
        rig.hold(at, Modifiers::NONE);
        let still = rig.view(at.other());
        let from = rig.view(at).rect.center();
        rig.step(at, vec![pointer::press(from)]);
        for step in 1..=6 {
            rig.step(at, vec![pointer::moved(from + Vec2::new(15.0 * step as f32, 0.0))]);
        }
        rig.step(at, vec![pointer::release(from + Vec2::new(90.0, 0.0))]);
        rig.step(at, vec![key_release(Key::Space, Modifiers::NONE)]);
        let let_go = rig.view(at);
        for step in 0..20 {
            rig.step(at.other(), vec![pointer::moved(still.rect.center() + Vec2::splat((step % 2) as f32))]);
        }
        assert_ne!(rig.view(at).center, let_go.center, "{at:?}: the flicked canvas glides on");
        assert_eq!(rig.view(at.other()).center, still.center, "{at:?}: the other canvas stays");
    }
}

/// A Zoom pressed in one window leaves the glide of a flick in the other one running there.
#[trial]
fn a_zoom_press_leaves_the_glide_in_the_other_window_alone() {
    for at in BOTH {
        let rig = Rig::new();
        rig.hold(at, Modifiers::NONE);
        let from = rig.view(at).rect.center();
        rig.step(at, vec![pointer::press(from)]);
        for step in 1..=6 {
            rig.step(at, vec![pointer::moved(from + Vec2::new(15.0 * step as f32, 0.0))]);
        }
        rig.step(at, vec![pointer::release(from + Vec2::new(90.0, 0.0))]);
        rig.step(at, vec![key_release(Key::Space, Modifiers::NONE)]);

        rig.hold(at.other(), egui_mods(Mods::CMD));
        let zoomed = rig.view(at.other());
        rig.step(at.other(), vec![pointer::press(zoomed.rect.center())]);
        let gliding = rig.view(at);
        for step in 0..10 {
            rig.step(at, vec![pointer::moved(from + Vec2::splat((step % 2) as f32))]);
        }
        assert_ne!(rig.view(at).center, gliding.center, "{at:?}: the glide goes on where it began");
        let moved = (rig.view(at.other()).center - zoomed.center).hypot();
        assert!(moved < 1.0, "{at:?}: it does not pan the zoomed canvas, which moved by {moved}");
    }
}

/// Shift added to a held Hand is Rotate View in every window, and the drag's compass shows only on the canvas it turns.
#[trial]
fn shift_turns_the_hand_in_every_window_and_only_the_turned_canvas_shows_the_compass() {
    for at in BOTH {
        let rig = Rig::new();
        *rig.set.borrow_mut() = Momentary::new(NavigationOptions::default()).shift(MomentaryShift::RotateView);
        rig.hold(at, Modifiers::NONE);
        rig.modifiers(at, Modifiers::SHIFT);
        rig.quiet(2);
        rig.step(at.other(), vec![pointer::moved(rig.view(at.other()).rect.center())]);
        rig.quiet(1);
        assert_eq!(rig.tool(at), Some(MomentaryTool::RotateView), "{at:?}: Shift gives Rotate View");
        assert_eq!(rig.tool(at.other()), Some(MomentaryTool::RotateView), "{at:?}: the other canvas shows the same tool");

        let before = (rig.painted(at), rig.painted(at.other()));
        let from = rig.view(at).rect.center() + Vec2::new(80.0, 0.0);
        rig.step(at, vec![pointer::moved(from)]);
        rig.step(at, vec![pointer::press(from)]);
        rig.step(at, vec![pointer::moved(from + Vec2::new(0.0, 60.0))]);
        rig.quiet(1);
        assert!(rig.painted(at) > before.0, "{at:?}: the turned canvas shows the compass");
        assert_eq!(rig.painted(at.other()), before.1, "{at:?}: the other canvas shows none");
    }
}

/// The other window follows the Shift of the window that holds Space also once that window shows no canvas any more.
#[trial]
fn the_held_tool_follows_the_modifiers_of_its_window_without_a_canvas_there() {
    for at in BOTH {
        let rig = Rig::new();
        *rig.set.borrow_mut() = Momentary::new(NavigationOptions::default()).shift(MomentaryShift::RotateView);
        rig.hold(at, Modifiers::NONE);
        rig.modifiers(at, Modifiers::SHIFT);
        rig.step(at.other(), vec![pointer::moved(rig.view(at.other()).rect.center())]);
        rig.without_canvas.set(Some(at));
        rig.quiet(3);
        assert_eq!(rig.tool(at.other()), Some(MomentaryTool::RotateView), "{at:?}: Shift is still down");
        rig.modifiers(at, Modifiers::NONE);
        rig.quiet(3);
        assert_eq!(rig.tool(at.other()), Some(MomentaryTool::Hand), "{at:?}: Shift is up and Space still down");
    }
}

/// A window that shows no canvas sends its keys to the canvas of the other window. Letting go of Ctrl there, with Space
/// still down, gives the Hand again on that canvas, as in a single window.
#[trial]
fn a_modifier_let_go_in_a_window_without_a_canvas_gives_the_hand_again() {
    for at in BOTH {
        let rig = Rig::new();
        rig.without_canvas.set(Some(at));
        rig.quiet(2);
        rig.hold(at, egui_mods(Mods::CMD));
        rig.step(at.other(), vec![pointer::moved(rig.view(at.other()).rect.center())]);
        assert_eq!(rig.tool(at.other()), Some(MomentaryTool::ZoomIn), "{at:?}: Ctrl+Space is Zoom In");
        rig.modifiers(at, Modifiers::NONE);
        rig.quiet(3);
        assert_eq!(rig.held(), Some(MomentaryCommands::ZoomIn), "{at:?}: Space is still down");
        assert_eq!(rig.tool(at.other()), Some(MomentaryTool::Hand), "{at:?}: Ctrl is up and Space still down");
    }
}

/// The canvas that took the press stops showing while its window stays open. Letting go of Ctrl there, with Space still
/// down, gives the Hand again on the canvas of the other window, as in a single window.
#[trial]
fn a_modifier_let_go_after_the_pressing_canvas_stops_showing_gives_the_hand_again() {
    for at in BOTH {
        let rig = Rig::new();
        rig.hold(at, egui_mods(Mods::CMD));
        rig.step(at.other(), vec![pointer::moved(rig.view(at.other()).rect.center())]);
        assert_eq!(rig.tool(at.other()), Some(MomentaryTool::ZoomIn), "{at:?}: Ctrl+Space is Zoom In");
        rig.without_canvas.set(Some(at));
        rig.quiet(3);
        assert_eq!(rig.held(), Some(MomentaryCommands::ZoomIn), "{at:?}: Space is still down");
        rig.modifiers(at, Modifiers::NONE);
        rig.quiet(3);
        assert_eq!(rig.held(), Some(MomentaryCommands::ZoomIn), "{at:?}: Space is still down after Ctrl is up");
        assert_eq!(rig.tool(at.other()), Some(MomentaryTool::Hand), "{at:?}: Ctrl is up and Space still down");
    }
}

/// A key pressed over a canvas with the Hand held leaves the glide of a flick in the other window running.
#[trial]
fn a_key_leaves_the_glide_in_the_other_window_alone() {
    for at in BOTH {
        let rig = Rig::new();
        rig.hold(at, Modifiers::NONE);
        let from = rig.view(at).rect.center();
        rig.step(at, vec![pointer::press(from)]);
        for step in 1..=6 {
            rig.step(at, vec![pointer::moved(from + Vec2::new(15.0 * step as f32, 0.0))]);
        }
        rig.step(at, vec![pointer::release(from + Vec2::new(90.0, 0.0))]);
        rig.step(at, vec![key_release(Key::Space, Modifiers::NONE)]);

        rig.hold(at.other(), Modifiers::NONE);
        rig.step(at.other(), vec![key_press(Key::ArrowRight, Modifiers::NONE)]);
        let after_key = rig.view(at);
        rig.quiet(10);
        assert_ne!(rig.view(at).center, after_key.center, "{at:?}: the glide goes on");
    }
}
