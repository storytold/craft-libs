//! Enter and Escape reach a tool holding a pending edit before the canvas has focus (Photoshop commits a transform
//! with Enter without a click on the canvas first); a focused field beside the canvas keeps its own Enter. On the
//! focused canvas or with nothing focused, a tool takes the deletes it claims in its state at the end of the last pass: the plain ones, and
//! with Alt held while it keeps the keyboard (Photoshop's polygonal lasso removes its last point while Alt holds the
//! freehand switch); a modal open over the canvas keeps them from it. Unclaimed deletes are the app's (Edit > Clear, Fill). Enter and Escape reach a tool as `Submit`
//! and `Cancel` with Alt carried, and Shift+Delete is no delete (Photoshop opens Fill, which the app binds). A
//! session control in the canvas body (a crop frame) takes the arrows, Enter and Escape before the tool, with the
//! canvas focused or nothing focused; with none shown, the arrows reach the tool with nothing focused. A tool that
//! claims the nudges declares Increment and Decrement on its node, and an AccessKit step moves what it holds as the
//! arrow toward or away from the reading end does. A key the tool claims, pressed under a held pointer, drags again.

use craft_behavior::geometry::CropBox;
use craft_behavior::kurbo::{Point, Rect, Size};
use craft_behavior::{CancelReason, CanvasView};
use craft_keymap::{Chord, Key as ChordKey, Mods};
use craft_ui::buttons::Button;
use craft_ui::canvas::{
    Canvas, CanvasTool, CropOverlay, ToolAccess, ToolAction, ToolClaims, ToolContext, ToolHost, ToolKey, ToolPath, ToolPointer, tool_pass,
};
use craft_ui::contract::{Bind, CommandSet, Commands as _, Show as _, ShowContainer as _, Tracked};
use craft_ui::dialog::Dialog;
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::popover::Popover;
use craft_ui::primitives::Draw;
use craft_ui::runtime::commands::{
    self, AppCatalog, Binding, CommandDef, CommandInput, CommandRef, CommandState, CommandStates, Dispatch, EditCommands, FireSource, Scope,
};
use craft_ui::runtime::focus::Initial;
use craft_ui::runtime::frame::take_output;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::{AccessActionKind, key_release};
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::layout::allocate;
use craft_ui::testing::{Fixture, ToolFixture, pointer, trial};
use egui::{Key, Modifiers, Ui};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Seen {
    Delete { forward: bool },
    Submit { alt: bool },
    Cancel { alt: bool },
    Kept,
}

/// A polygonal outline being drawn: it takes every key the host offers, and claims the keyboard and the deletes while
/// `keeps` (its outline is open). A press opens the outline when its release comes, as a lasso's first click does.
struct Outline {
    keeps: bool,
    seen: Vec<Seen>,
}

impl Outline {
    fn new(keeps: bool) -> Self {
        Outline { keeps, seen: Vec::new() }
    }
}

impl CanvasTool for Outline {
    fn claims(&self) -> ToolClaims {
        if self.keeps { ToolClaims::NONE.keyboard().deletes() } else { ToolClaims::NONE }
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.keeps = true;
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        let seen = match key {
            ToolKey::Delete { forward, .. } => Seen::Delete { forward: *forward },
            ToolKey::Submit => Seen::Submit { alt: cx.mods.alt },
            ToolKey::Cancel => Seen::Cancel { alt: cx.mods.alt },
            ToolKey::Kept(_) => Seen::Kept,
            _ => return false,
        };
        self.seen.push(seen);
        true
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Polygonal Lasso's selection form")
    }
}

#[trial]
fn a_tool_whose_release_opens_an_outline_takes_alt_backspace_in_the_next_frame() {
    let mut canvas = ToolFixture::new("Document", Outline::new(false));
    canvas.fixture().settle();
    let at = canvas.canvas().center();
    canvas.press_at(at);
    // The key comes in the frame right after the release: the claim is made from the tool's state after it.
    canvas.fixture().frame(vec![pointer::release(at)]).hold(Modifiers::ALT);
    canvas.fixture().frame(vec![key_press(Key::Backspace, Modifiers::ALT)]).frame(vec![key_release(Key::Backspace, Modifiers::ALT)]);
    canvas.fixture().hold(Modifiers::NONE).settle();
    assert_eq!(canvas.tool().seen, [Seen::Delete { forward: false }], "the outline the release opened takes Alt+Backspace");
}

/// With nothing focused, the deletes a tool claims are its own, as the arrows, Enter and Escape are: they never reach
/// the app's Edit > Clear while the tool has something to delete.
#[trial]
fn a_tool_takes_the_deletes_it_claims_with_nothing_focused() {
    let mut canvas = ToolFixture::new("Document", Outline::new(true));
    canvas.fixture().settle();
    assert_eq!(canvas.fixture().focused(), None, "nothing has focus");
    canvas.fixture().key(Key::Delete, Modifiers::NONE).key(Key::Backspace, Modifiers::NONE).settle();
    assert_eq!(canvas.tool().seen, [Seen::Delete { forward: true }, Seen::Delete { forward: false }]);
}

/// A modal layer open over the canvas keeps the deletes a tool claims from it while nothing is focused, as it keeps
/// the arrows: they are the modal's or the app's. Once the modal closes, the tool takes them again.
#[trial]
fn a_modal_keeps_the_deletes_a_tool_claims_with_nothing_focused() {
    let modal = Rc::new(Cell::new(true));
    let shown = Rc::clone(&modal);
    let mut canvas = ToolFixture::with_body("Document", Outline::new(true), move |ui, _| {
        let mut open = shown.get();
        if open {
            Dialog::new("Over the canvas").opened(Bind::bound(&mut open)).show(ui, |ui, _| {
                Text::new("Modal").show(ui);
            });
        }
    });
    canvas.fixture().settle();
    assert_eq!(canvas.fixture().focused(), None, "nothing has focus under the modal");
    canvas.fixture().key(Key::Delete, Modifiers::NONE).settle();
    assert_eq!(canvas.tool().seen, [], "the modal keeps the claimed Delete from the tool");
    modal.set(false);
    canvas.fixture().settle();
    canvas.fixture().key(Key::Delete, Modifiers::NONE).settle();
    assert_eq!(canvas.tool().seen, [Seen::Delete { forward: true }], "with the modal closed the tool takes it");
}

/// Edit ▸ Delete from a menu or the palette, while the focused canvas's tool claims Delete, reaches the tool as that
/// key, as the key does, and runs no app command; a tool that claims no delete gets none.
#[trial]
fn a_fired_command_whose_key_the_tool_claims_reaches_the_tool_as_that_key() {
    let mut canvas = ToolFixture::new("Document", Outline::new(true));
    canvas.fixture().settle();
    canvas.fixture().key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(canvas.fixture().focused(), Some(canvas.canvas_id()), "Tab focuses the canvas");
    take_output(canvas.fixture().ctx());
    commands::fire(canvas.fixture().ctx(), EditCommands::Delete, FireSource::Menu);
    canvas.fixture().settle();
    assert_eq!(canvas.tool().seen, [Seen::Delete { forward: true }], "the tool took Edit ▸ Delete as its Delete");
    assert!(take_output(canvas.fixture().ctx()).fired.is_empty(), "no app command ran");
    canvas.tool_mut().keeps = false;
    canvas.fixture().settle();
    commands::fire(canvas.fixture().ctx(), EditCommands::Delete, FireSource::Menu);
    canvas.fixture().settle();
    assert_eq!(canvas.tool().seen.len(), 1, "a tool that claims no delete gets none");
}

/// With nothing focused the window's canvas is the key target, as for its nudges: Edit ▸ Delete reaches the tool that
/// claims Delete (a Select All took the focus away), and no app command runs.
#[trial]
fn a_fired_command_whose_key_the_tool_claims_reaches_it_with_nothing_focused() {
    let mut canvas = ToolFixture::new("Document", Outline::new(true));
    canvas.fixture().settle();
    assert_eq!(canvas.fixture().focused(), None, "nothing is focused");
    take_output(canvas.fixture().ctx());
    commands::fire(canvas.fixture().ctx(), EditCommands::Delete, FireSource::Menu);
    canvas.fixture().settle();
    assert_eq!(canvas.tool().seen, [Seen::Delete { forward: true }], "the tool took Edit ▸ Delete as its Delete");
    assert!(take_output(canvas.fixture().ctx()).fired.is_empty(), "no app command ran");
}

/// A command a button fires runs as the button's command, though the tool claims its key: only a menu's or the
/// palette's stands for the key (a toolbar's tool button finishes a gesture the tool holds the keyboard for).
#[trial]
fn a_pointer_fired_command_whose_key_the_tool_claims_runs_as_a_command() {
    let mut canvas = ToolFixture::new("Document", Outline::new(true));
    canvas.fixture().settle();
    assert_eq!(canvas.fixture().focused(), None, "nothing is focused");
    take_output(canvas.fixture().ctx());
    assert!(commands::fire(canvas.fixture().ctx(), EditCommands::Delete, FireSource::Pointer), "Delete runs");
    canvas.fixture().settle();
    assert_eq!(canvas.tool().seen, [], "the tool got no Delete");
    let fired = take_output(canvas.fixture().ctx()).fired;
    assert!(fired.iter().any(|fired| fired.command.id == EditCommands::Delete.id()), "the app's Delete ran: {fired:?}");
}

/// A tool that takes every key the host offers it, except the arrow to the left while `declines_left`, and the lone Alt tap
/// while `taps`.
#[derive(Default)]
struct Taker {
    seen: Vec<ToolKey>,
    taps: bool,
    declines_left: bool,
}

impl CanvasTool for Taker {
    fn claims(&self) -> ToolClaims {
        if self.taps { ToolClaims::NONE.alt_tap() } else { ToolClaims::NONE }
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        let declined = self.declines_left && matches!(key, ToolKey::Nudge { direction, .. } if direction.x < 0.0);
        if !declined {
            self.seen.push(key.clone());
        }
        !declined
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the tool's form")
    }
}

/// What the crop frame reported: applied, discarded.
type Reports = Rc<Cell<(bool, bool)>>;

/// A canvas at 100 % with the document point (200, 150) at its centre, the `Taker` tool and, when `frame`, a crop
/// frame over (100, 80)-(300, 220).
fn session(frame: bool) -> (ToolFixture<Taker>, Rc<RefCell<CropBox>>, Reports) {
    let crop = Rc::new(RefCell::new(CropBox::new(Rect::new(100.0, 80.0, 300.0, 220.0), 0.0)));
    let reports: Reports = Rc::new(Cell::new((false, false)));
    let (c, r) = (Rc::clone(&crop), Rc::clone(&reports));
    let view = |rect| CanvasView::new(rect, Point::new(200.0, 150.0), 1.0);
    let canvas = ToolFixture::with_view("Document", Taker::default(), view, move |ui, body| {
        if !frame {
            return;
        }
        let out = CropOverlay::new("Crop", Bind::bound(&mut *c.borrow_mut())).show_at(ui, body.rect);
        let (applied, discarded) = r.get();
        r.set((applied || out.apply.is_some(), discarded || out.discard));
    });
    (canvas, crop, reports)
}

#[trial]
fn a_crop_frame_takes_the_arrows_enter_and_escape_before_the_tool() {
    let (mut canvas, crop, reports) = session(true);
    let start = crop.borrow().rect;
    // Nothing focused: the window's arrows and Escape reach the frame.
    canvas.fixture().key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(crop.borrow().rect, start + craft_behavior::kurbo::Vec2::new(1.0, 0.0), "the arrow moves the whole frame");
    canvas.fixture().key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(reports.get(), (false, true), "Escape discards");
    // The canvas focused: it is the first Tab stop, the frame the next.
    canvas.fixture().key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(canvas.fixture().focused(), Some(canvas.canvas_id()), "Tab focuses the canvas");
    canvas.fixture().key(Key::ArrowDown, Modifiers::SHIFT).settle();
    assert_eq!(crop.borrow().rect, start + craft_behavior::kurbo::Vec2::new(1.0, 10.0), "Shift moves the frame by ten");
    canvas.fixture().key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(reports.get(), (true, true), "Enter applies");
    assert!(canvas.tool().seen.is_empty(), "the tool gets none of the frame's keys: {:?}", canvas.tool().seen);
}

/// A dialog and a canvas that runs an `Outline`, with nothing in focus.
struct WithDialog {
    fixture: Fixture,
    tool: Rc<RefCell<Outline>>,
    /// Whether the dialog is open.
    open: Rc<Cell<bool>>,
    /// The footer button of each close of the dialog; `None` for a cancel.
    answers: Rc<RefCell<Vec<Option<usize>>>>,
    reports: Reports,
}

impl WithDialog {
    /// Presses `key` with nothing in focus. Returns the keys that the tool has seen and what the crop frame has reported
    /// since the start.
    fn press(&mut self, key: Key) -> (Vec<Seen>, (bool, bool)) {
        assert_eq!(self.fixture.focused(), None, "precondition: nothing has the focus before {key:?}");
        self.fixture.key(key, Modifiers::NONE).settle();
        (self.tool.borrow().seen.clone(), self.reports.get())
    }
}

/// An open dialog whose Enter is its OK, and a canvas at 100 % with, when `frame`, a crop frame over (100, 80)-(300, 220).
/// The canvas stands in the dialog's body when `inside`. Otherwise it lies under the dialog, and the app shows it first.
fn with_dialog(frame: bool, inside: bool) -> WithDialog {
    let tool = Rc::new(RefCell::new(Outline::new(false)));
    let open = Rc::new(Cell::new(true));
    let answers = Rc::new(RefCell::new(Vec::new()));
    let reports: Reports = Rc::new(Cell::new((false, false)));
    let (run, shown, answered, reported) = (Rc::clone(&tool), Rc::clone(&open), Rc::clone(&answers), Rc::clone(&reports));
    let mut crop = CropBox::new(Rect::new(100.0, 80.0, 300.0, 220.0), 0.0);
    let mut canvas = move |ui: &mut Ui, room: egui::Rect| {
        let view = CanvasView::new(room, Point::new(200.0, 150.0), 1.0);
        let _ = Canvas::new("Document").document(Size::new(400.0, 300.0)).view(view).show_at(ui, room, |ui, body| {
            if frame {
                let out = CropOverlay::new("Crop", Bind::bound(&mut crop)).show_at(ui, body.rect);
                let (applied, discarded) = reported.get();
                reported.set((applied || out.apply.is_some(), discarded || out.discard));
            }
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut *run.borrow_mut());
            }
        });
    };
    let mut fixture = Fixture::new(move |ui| {
        if !inside {
            let room = ui.available_rect_before_wrap();
            canvas(ui, room);
        }
        let mut is_open = shown.get();
        let dialog = Dialog::new("Settings").opened(Bind::bound(&mut is_open)).initial_focus(Initial::Keep).close_on_enter(true);
        let out = dialog.buttons([FooterButton::new("Done", DialogRole::Accept)]).show(ui, |ui, _| {
            let room = allocate(ui, egui::vec2(400.0, 300.0));
            if inside {
                canvas(ui, room);
            }
        });
        if out.output.closed.is_some() {
            answered.borrow_mut().push(out.output.picked);
        }
        shown.set(is_open);
    });
    fixture.settle();
    WithDialog { fixture, tool, open, answers, reports }
}

/// Enter and Escape, each with what the `Outline` sees of it and what a crop frame reports for it.
const ENTER_AND_ESCAPE: [(Key, Seen, (bool, bool)); 2] =
    [(Key::Enter, Seen::Submit { alt: false }, (true, false)), (Key::Escape, Seen::Cancel { alt: false }, (false, true))];

/// A dialog over the canvas takes Enter and Escape while nothing has the focus, although the canvas runs before it in
/// the pass: neither the tool nor a crop frame gets the key. Once the dialog is closed, the canvas takes it again.
#[trial]
fn a_dialog_over_the_canvas_takes_enter_and_escape_with_nothing_focused() {
    for frame in [false, true] {
        for (key, seen, reported) in ENTER_AND_ESCAPE {
            let at = format!("{key:?}, crop frame {frame}");
            let mut rig = with_dialog(frame, false);
            assert!(rig.open.get(), "{at}: precondition, the dialog is open");
            assert_eq!(rig.press(key), (vec![], (false, false)), "{at}: the canvas under the dialog gets no key");
            assert_eq!(*rig.answers.borrow(), [(key == Key::Enter).then_some(0)], "{at}: the dialog answers");
            assert!(!rig.open.get(), "{at}: the dialog is closed");

            let taken = if frame { (vec![], reported) } else { (vec![seen], (false, false)) };
            assert_eq!(rig.press(key), taken, "{at}: with the dialog closed, the canvas takes the key");
        }
    }
}

/// A canvas inside the top dialog takes Enter and Escape while nothing has the focus, and the dialog stays open.
#[trial]
fn a_canvas_inside_a_dialog_takes_enter_and_escape_with_nothing_focused() {
    for frame in [false, true] {
        for (key, seen, reported) in ENTER_AND_ESCAPE {
            let at = format!("{key:?}, crop frame {frame}");
            let mut rig = with_dialog(frame, true);
            let taken = if frame { (vec![], reported) } else { (vec![seen], (false, false)) };
            assert_eq!(rig.press(key), taken, "{at}: the canvas takes the key");
            assert!(rig.open.get() && rig.answers.borrow().is_empty(), "{at}: the dialog stays open and answers nothing");
        }
    }
}

#[trial]
fn with_no_session_control_the_arrows_and_enter_reach_the_tool_with_nothing_focused() {
    let (mut canvas, ..) = session(false);
    canvas.fixture().key(Key::ArrowRight, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    let seen = &canvas.tool().seen;
    assert!(matches!(seen[..], [ToolKey::Nudge { .. }, ToolKey::Submit]), "{seen:?}");
}

/// A press of `key` and its release.
fn tap(key: Key) -> [egui::Event; 2] {
    [key_press(key, Modifiers::NONE), key_release(key, Modifiers::NONE)]
}

/// The nudges the tool got: the direction, and whether Shift was held.
fn nudges(canvas: &ToolFixture<Taker>) -> Vec<(f32, f32, bool)> {
    let nudge = |key: &ToolKey| match key {
        ToolKey::Nudge { direction, mods, .. } => Some((direction.x, direction.y, mods.shift)),
        _ => None,
    };
    canvas.tool().seen.iter().filter_map(nudge).collect()
}

/// Every arrow press that arrives in one frame is a nudge of the tool, in the order of the presses and with the modifiers
/// of each. So is every auto-repeat of a held arrow. Later frames without a press add none.
#[trial]
fn every_arrow_press_of_a_frame_is_a_nudge_in_order() {
    let (right, left, up) = ((1.0, 0.0, false), (-1.0, 0.0, false), (0.0, -1.0, false));
    let (none, shift) = (Modifiers::NONE, Modifiers::SHIFT);
    let far = [
        key_press(Key::ArrowRight, none),
        key_release(Key::ArrowRight, none),
        egui::Event::ModifiersChanged(shift),
        key_press(Key::ArrowRight, shift),
        key_release(Key::ArrowRight, shift),
        egui::Event::ModifiersChanged(none),
    ];
    let held = [
        key_press(Key::ArrowRight, none),
        key_repeat(Key::ArrowRight, none),
        key_repeat(Key::ArrowRight, none),
        key_repeat(Key::ArrowRight, none),
        key_release(Key::ArrowRight, none),
    ];
    let cases = [
        ("one", tap(Key::ArrowRight).to_vec(), vec![right]),
        ("ten", [Key::ArrowRight; 10].into_iter().flat_map(tap).collect(), vec![right; 10]),
        ("back", [Key::ArrowRight, Key::ArrowRight, Key::ArrowLeft].into_iter().flat_map(tap).collect(), vec![right, right, left]),
        ("two ways", [Key::ArrowRight, Key::ArrowUp].into_iter().flat_map(tap).collect(), vec![right, up]),
        ("with Shift", far.to_vec(), vec![right, (1.0, 0.0, true)]),
        ("held", held.to_vec(), vec![right; 4]),
    ];
    for (name, events, expected) in cases {
        for focused in [false, true] {
            let (mut canvas, ..) = session(false);
            canvas.fixture().settle();
            if focused {
                canvas.fixture().key(Key::Tab, none).settle();
                assert_eq!(canvas.fixture().focused(), Some(canvas.canvas_id()), "{name}: Tab focuses the canvas");
            }
            canvas.fixture().frame(events.clone()).settle();
            assert_eq!(nudges(&canvas), expected, "{name}, focused: {focused}");
            canvas.fixture().idle(3);
            assert_eq!(nudges(&canvas), expected, "{name}, focused: {focused}, after idle frames");
        }
    }
}

/// The arrows pressed in the frame whose Tab moves the focus to the canvas are nudges too.
#[trial]
fn arrows_in_the_frame_that_focuses_the_canvas_are_nudges() {
    let (mut canvas, ..) = session(false);
    canvas.fixture().settle();
    canvas.fixture().frame([Key::Tab, Key::ArrowRight, Key::ArrowRight].into_iter().flat_map(tap).collect()).settle();
    assert_eq!(canvas.fixture().focused(), Some(canvas.canvas_id()), "Tab focuses the canvas");
    assert_eq!(nudges(&canvas), [(1.0, 0.0, false); 2]);
}

/// An arrow, a command's key and an arrow in one frame are a move, the command and a move: the command runs after the first
/// move and before the second.
#[trial]
fn a_command_between_two_arrows_of_a_frame_runs_between_the_moves() {
    let step = CommandRef::new("canvasTrial.step");
    let stroke = |key: Key, mods: Modifiers| vec![key_press(key, mods), key_release(key, mods)];
    let (bare, right) = (vec![egui::Event::Text("g".to_owned())], tap(Key::ArrowRight).to_vec());
    let between = ["move", "command", "move"];
    let cases = [
        ("Undo", [stroke(Key::Z, Modifiers::COMMAND), right.clone()].concat(), CommandRef::from(EditCommands::Undo), &between[..]),
        ("G", [stroke(Key::G, Modifiers::NONE), right.clone()].concat(), step.clone(), &between[..]),
        ("a repeat of G", [vec![key_repeat(Key::G, Modifiers::NONE)], right.clone()].concat(), step.clone(), &between[..]),
        // The text of a key that arrives without its press is read as a press of the key.
        ("the text g", bare, step.clone(), &between[..2]),
    ];
    for (name, behind, command, expected) in cases {
        for focused in [false, true] {
            let case = format!("{name}, focused: {focused}");
            let (mut canvas, ..) = session(false);
            let def = CommandDef::new(step.clone(), "Step", Scope::app()).with_default(Binding::parse("G").expect("the trial's chord parses"));
            let input = CommandInput::new().catalog(AppCatalog::new(vec![def], 1).expect("the trial's catalog is valid"));
            canvas.fixture().commands(input.shortcut_repeats(egui::ViewportId::ROOT, vec![step.id.clone()].into()));
            canvas.fixture().settle();
            if focused {
                canvas.fixture().key(Key::Tab, Modifiers::NONE).settle();
            }
            take_output(canvas.fixture().ctx());
            let events = [right.clone(), behind.clone()].concat();
            let mut ran = Vec::new();
            // Within a frame the commands run before the tool gets its keys.
            for events in [events, Vec::new(), Vec::new(), Vec::new(), Vec::new()] {
                let before = nudges(&canvas).len();
                canvas.fixture().frame(events);
                ran.extend(take_output(canvas.fixture().ctx()).fired.iter().filter(|fired| fired.command.id == command.id).map(|_| "command"));
                ran.extend(vec!["move"; nudges(&canvas).len() - before]);
            }
            assert_eq!(ran, expected, "{case}");
        }
    }
}

/// A crop frame moves by every arrow press of a frame, and an Enter behind them applies the frame they moved.
#[trial]
fn a_crop_frame_moves_by_every_arrow_of_a_frame_before_enter_applies_it() {
    let (mut canvas, crop, reports) = session(true);
    let start = crop.borrow().rect;
    canvas.fixture().settle();
    canvas.fixture().frame([Key::ArrowRight; 10].into_iter().flat_map(tap).collect()).settle();
    assert_eq!(crop.borrow().rect, start + craft_behavior::kurbo::Vec2::new(10.0, 0.0), "ten presses move the frame by ten");
    let keys = [Key::ArrowDown, Key::ArrowDown, Key::Enter];
    let mut events: Vec<egui::Event> = keys.into_iter().flat_map(tap).collect();
    for _ in 0..5 {
        canvas.fixture().frame(std::mem::take(&mut events));
        if reports.get().0 {
            break;
        }
    }
    assert_eq!(reports.get(), (true, false), "Enter applies");
    assert_eq!(crop.borrow().rect, start + craft_behavior::kurbo::Vec2::new(10.0, 2.0), "both moves came before it");
}

/// The auto-repeat of an arrow behind an Enter in one frame moves the crop frame after the Enter has applied it.
#[trial]
fn an_arrows_repeat_behind_enter_moves_after_enter_applies() {
    let (mut canvas, crop, reports) = session(true);
    let start = crop.borrow().rect;
    canvas.fixture().settle();
    canvas.fixture().frame(vec![key_press(Key::ArrowRight, Modifiers::NONE)]).settle();
    let mut events = tap(Key::Enter).to_vec();
    events.push(key_repeat(Key::ArrowRight, Modifiers::NONE));
    for _ in 0..5 {
        canvas.fixture().frame(std::mem::take(&mut events));
        if reports.get().0 {
            break;
        }
    }
    assert_eq!(reports.get(), (true, false), "Enter applies");
    assert_eq!(crop.borrow().rect, start + craft_behavior::kurbo::Vec2::new(1.0, 0.0), "Enter applies the frame of the first press");
    canvas.fixture().frame(vec![key_release(Key::ArrowRight, Modifiers::NONE)]).settle();
    assert_eq!(crop.borrow().rect, start + craft_behavior::kurbo::Vec2::new(2.0, 0.0), "the repeat moves the frame after it");
}

/// The tool is offered every arrow of a frame, also behind one that it declines. The declined arrows stay for the canvas's
/// body, in their order.
#[trial]
fn arrows_behind_a_declined_one_are_still_the_tools() {
    for focused in [false, true] {
        let tool = Rc::new(RefCell::new(Taker { declines_left: true, ..Taker::default() }));
        let left: Rc<RefCell<Vec<egui::Vec2>>> = Rc::default();
        let (run, kept) = (Rc::clone(&tool), Rc::clone(&left));
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let view = CanvasView::new(room, Point::new(200.0, 150.0), 1.0);
            let _ = Canvas::new("Document").document(Size::new(400.0, 300.0)).view(view).show_at(ui, room, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    let _ = ToolHost::new().run(ui, &pass, &mut *run.borrow_mut());
                    let space = pass.space.as_ref().expect("a canvas with a view has a space");
                    kept.borrow_mut().extend(space.take_nudges(ui.ctx()).into_iter().map(|(direction, _)| direction));
                }
            });
        });
        fixture.settle();
        if focused {
            fixture.key(Key::Tab, Modifiers::NONE).settle();
            assert!(fixture.focused().is_some(), "Tab focuses the canvas");
        }
        fixture.frame([Key::ArrowLeft, Key::ArrowUp, Key::ArrowLeft, Key::ArrowRight].into_iter().flat_map(tap).collect()).settle();
        let direction = |key: &ToolKey| match key {
            ToolKey::Nudge { direction, .. } => Some(*direction),
            _ => None,
        };
        let taken: Vec<egui::Vec2> = tool.borrow().seen.iter().filter_map(direction).collect();
        assert_eq!(taken, [-egui::Vec2::Y, egui::Vec2::X], "focused: {focused}");
        assert_eq!(*left.borrow(), [-egui::Vec2::X; 2], "focused: {focused}");
    }
}

/// A nudge carries the keys held when its arrow went down, in the order of the frame's events: a key let go after the
/// arrow in the same frame was held with it, and one pressed after it was not.
#[trial]
fn a_nudge_carries_the_keys_held_at_its_arrows_press() {
    let (mut canvas, ..) = session(false);
    canvas.fixture().settle();
    let none = Modifiers::NONE;
    canvas.fixture().frame(vec![key_press(Key::Backtick, none)]).settle();
    canvas.fixture().frame(vec![key_press(Key::ArrowRight, none), key_release(Key::Backtick, none), key_release(Key::ArrowRight, none)]).settle();
    canvas.fixture().frame(vec![key_press(Key::ArrowRight, none), key_press(Key::Backtick, none), key_release(Key::ArrowRight, none)]).settle();
    canvas.fixture().frame(vec![key_release(Key::Backtick, none)]).settle();
    let backtick: Vec<bool> = canvas
        .tool()
        .seen
        .iter()
        .filter_map(|key| match key {
            ToolKey::Nudge { held, .. } => Some(held.contains(&ChordKey::Backtick)),
            _ => None,
        })
        .collect();
    assert_eq!(backtick, [true, false], "Backtick is held with the first arrow and not with the second");
}

#[trial]
fn a_tool_that_claims_the_alt_tap_gets_it() {
    let (mut canvas, ..) = session(false);
    canvas.fixture().settle();
    let tap = |canvas: &mut ToolFixture<Taker>| {
        canvas
            .fixture()
            .frame(vec![egui::Event::ModifiersChanged(Modifiers::ALT)])
            .frame(vec![egui::Event::ModifiersChanged(Modifiers::NONE)])
            .settle();
    };
    tap(&mut canvas);
    assert!(canvas.tool().seen.is_empty(), "a tool that does not claim the tap gets none: {:?}", canvas.tool().seen);
    canvas.tool_mut().taps = true;
    canvas.fixture().settle();
    tap(&mut canvas);
    let seen = &canvas.tool().seen;
    assert!(matches!(seen[..], [ToolKey::AltTap]), "{seen:?}");
}

/// Alt held while the wheel turns over the canvas (Alt+wheel zooms) is no tap: a tool that claims the tap (a pen that
/// cycles its action on it) gets none when Alt comes up, and gets the next lone tap.
#[trial]
fn an_alt_wheel_zoom_is_no_alt_tap() {
    let (mut canvas, ..) = session(false);
    canvas.tool_mut().taps = true;
    canvas.fixture().settle();
    let over = canvas.canvas().center();
    canvas.move_to(over);
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::ALT,
        source: egui::MouseWheelSource::Wheel,
    };
    canvas
        .fixture()
        .frame(vec![egui::Event::ModifiersChanged(Modifiers::ALT)])
        .frame(vec![wheel])
        .frame(vec![egui::Event::ModifiersChanged(Modifiers::NONE)])
        .settle();
    assert!(canvas.tool().seen.is_empty(), "Alt released after a wheel turn is no tap: {:?}", canvas.tool().seen);
    canvas.fixture().frame(vec![egui::Event::ModifiersChanged(Modifiers::ALT)]).frame(vec![egui::Event::ModifiersChanged(Modifiers::NONE)]).settle();
    let seen = &canvas.tool().seen;
    assert!(matches!(seen[..], [ToolKey::AltTap]), "the next lone tap reaches the tool: {seen:?}");
}

/// Escape reaches the active tool as `Cancel` with nothing focused and with the canvas focused, so a tool steps back
/// out of what it holds (a comment or fill tool leaves for Select) without a gesture to cancel.
#[trial]
fn escape_reaches_the_tool_as_cancel_with_nothing_or_the_canvas_focused() {
    let (mut canvas, ..) = session(false);
    canvas.fixture().settle();
    canvas.fixture().key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(canvas.tool().seen, [ToolKey::Cancel], "nothing focused: the window's Escape is the tool's");
    canvas.fixture().key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(canvas.fixture().focused(), Some(canvas.canvas_id()), "Tab focuses the canvas");
    canvas.fixture().key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(canvas.tool().seen, [ToolKey::Cancel, ToolKey::Cancel], "the focused canvas's Escape is the tool's");
}

/// The chords `Claimer` takes through `ToolClaims::keys`.
fn enter_and_escape() -> &'static [Chord] {
    static KEYS: std::sync::OnceLock<[Chord; 2]> = std::sync::OnceLock::new();
    KEYS.get_or_init(|| [Chord::new(Mods::NONE, ChordKey::Enter), Chord::new(Mods::NONE, ChordKey::Escape)])
}

/// A tool that claims Enter and Escape as single chords and takes every key it is offered.
#[derive(Default)]
struct Claimer {
    seen: Vec<ToolKey>,
}

impl CanvasTool for Claimer {
    fn claims(&self) -> ToolClaims {
        ToolClaims::NONE.keys(enter_and_escape())
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        self.seen.push(key.clone());
        true
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the claimer's form")
    }
}

#[trial]
fn an_open_layer_takes_enter_and_escape_before_a_tools_claim() {
    let open = Rc::new(Cell::new(false));
    let shown = Rc::clone(&open);
    let mut canvas = ToolFixture::with_body("Document", Claimer::default(), move |ui, _| {
        let opener = Button::new("Options").show(ui);
        let mut is_open = shown.get();
        Popover::new("Options panel", Bind::bound(&mut is_open)).opened_by(&opener).show(ui, |ui, _| {
            let _ = Button::new("Item").show(ui);
        });
        shown.set(is_open);
    });
    canvas.fixture().settle();
    open.set(true);
    canvas.fixture().idle(4);
    // The layer's keys come first: Enter goes to it, and Escape closes it.
    canvas.fixture().key(Key::Enter, Modifiers::NONE).key(Key::Escape, Modifiers::NONE).settle();
    assert!(canvas.tool().seen.is_empty(), "the open layer took both keys: {:?}", canvas.tool().seen);
    assert!(!open.get(), "Escape closed the layer");
    canvas.fixture().idle(10);
    // Escape returned focus to the opener, whose Enter it is; the tool's chords hold while the canvas has focus, and
    // the canvas is the stop before the opener.
    canvas.fixture().key(Key::Tab, Modifiers::SHIFT).settle();
    assert_eq!(canvas.fixture().focused_stop().map(|(id, _)| id), Some(canvas.canvas_id()), "Shift+Tab focuses the canvas");
    canvas.fixture().key(Key::Enter, Modifiers::NONE).key(Key::Escape, Modifiers::NONE).settle();
    let kept = canvas.tool().seen.iter().filter(|key| matches!(key, ToolKey::Kept(_))).count();
    assert_eq!(kept, 2, "with the layer closed both chords reach the tool as Kept: {:?}", canvas.tool().seen);
}

/// A marker the arrows move one unit along x while `held`; it describes itself as `Marker` at its place.
struct Marker {
    held: bool,
    x: f64,
}

impl CanvasTool for Marker {
    fn claims(&self) -> ToolClaims {
        if self.held { ToolClaims::NONE.nudges() } else { ToolClaims::NONE }
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        let ToolKey::Nudge { direction, .. } = key else { return false };
        self.x += f64::from(direction.x);
        true
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn access(&self, _: &ToolContext<'_>) -> Option<ToolAccess> {
        Some(ToolAccess::new("Marker").bounds(Rect::new(self.x, 0.0, self.x + 10.0, 10.0)))
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the marker's form")
    }
}

#[trial]
fn a_tool_that_claims_the_nudges_takes_increment_and_decrement_on_its_node() {
    let mut canvas = ToolFixture::new("Document", Marker { held: false, x: 0.0 });
    canvas.fixture().settle();
    let node = canvas.fixture().by_label("Marker").expect("the tool's node").node;
    let steps = |canvas: &mut ToolFixture<Marker>| {
        let tree = canvas.fixture().tree();
        (tree.declares_key(node, Declared::Increment), tree.declares_key(node, Declared::Decrement))
    };
    assert_eq!(steps(&mut canvas), (false, false), "a tool that holds nothing to nudge declares no step");
    canvas.tool_mut().held = true;
    canvas.fixture().settle();
    assert_eq!(steps(&mut canvas), (true, true), "a tool that claims the nudges declares both steps on its node");
    let target = canvas.fixture().by_label("Marker").expect("the tool's node");
    canvas.fixture().access(AccessActionKind::Increment, &target).settle();
    assert_eq!(canvas.tool().x, 1.0, "Increment moves the marker toward the reading end");
    canvas.fixture().access(AccessActionKind::Decrement, &target).access(AccessActionKind::Decrement, &target).settle();
    assert_eq!(canvas.tool().x, -1.0, "Decrement moves it back");
}

/// A ring sized by a drag: it claims the keyboard while its press is down, and each drag call records whether
/// Backtick was held (a flare's rings place anew while it is).
#[derive(Default)]
struct Ring {
    busy: bool,
    backtick: Vec<bool>,
}

impl CanvasTool for Ring {
    fn claims(&self) -> ToolClaims {
        if self.busy { ToolClaims::NONE.keyboard() } else { ToolClaims::NONE }
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.busy = true;
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.backtick.push(cx.held(ChordKey::Backtick));
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.busy = false;
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        matches!(key, ToolKey::Kept(_))
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the ring's form")
    }
}

/// A key the tool claims, pressed or let go under a still pointer, changes what the drag reads: the held pointer gets
/// a drag in that pass, as for a modifier change.
#[trial]
fn a_claimed_key_under_a_held_pointer_drags_again() {
    let mut canvas = ToolFixture::new("Document", Ring::default());
    canvas.fixture().settle();
    let at = canvas.canvas().center() + egui::vec2(40.0, 0.0);
    canvas.press_at(canvas.canvas().center()).move_to(at);
    canvas.fixture().frame(vec![key_press(Key::Backtick, Modifiers::NONE)]).frame(Vec::new());
    canvas.fixture().frame(vec![key_release(Key::Backtick, Modifiers::NONE)]).frame(Vec::new());
    let seen = canvas.tool().backtick.clone();
    assert!(seen.ends_with(&[false, true, false]), "the press and the release each drag once: {seen:?}");
}

/// A tool that records, on each drag, whether its rebindable holds are held: S that Shift may join (a stencil hold
/// whose drag Shift snaps), S alone, and `?`, a shifted symbol.
#[derive(Default)]
struct Holds {
    busy: bool,
    seen: Vec<[bool; 3]>,
    /// Whether Ctrl+Alt+S was held in the last drag pass.
    ctrl_alt: bool,
}

impl CanvasTool for Holds {
    fn claims(&self) -> ToolClaims {
        if self.busy { ToolClaims::NONE.keyboard() } else { ToolClaims::NONE }
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.busy = true;
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) {
        let s = Chord::new(Mods::NONE, ChordKey::S);
        let question = Chord::new(Mods::NONE, ChordKey::Questionmark);
        self.seen.push([cx.held_chord(&s, Mods::SHIFT), cx.held_chord(&s, Mods::NONE), cx.held_chord(&question, Mods::NONE)]);
        self.ctrl_alt = cx.held_chord(&Chord::new(Mods { alt: true, ..Mods::CMD }, ChordKey::S), Mods::NONE);
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.busy = false;
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        matches!(key, ToolKey::Kept(_))
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the holds' form")
    }
}

/// A rebindable hold is a chord matched as a shortcut's press is (production TextureCraft's keymap holds): a held key
/// with an extra modifier ends a hold that does not allow it and keeps one that does, and a shifted symbol is held
/// when its key is down with Shift, whatever key position typed it.
#[trial]
fn a_held_chord_reads_modifiers_and_shifted_symbols_as_a_shortcut_press_does() {
    let mut canvas = ToolFixture::new("Document", Holds::default());
    canvas.fixture().settle();
    let at = canvas.canvas().center() + egui::vec2(40.0, 0.0);
    canvas.press_at(canvas.canvas().center()).move_to(at);
    let last = |canvas: &ToolFixture<Holds>| canvas.tool().seen.last().copied().unwrap_or_default();
    canvas.fixture().frame(vec![key_press(Key::S, Modifiers::NONE)]).frame(Vec::new());
    assert_eq!(last(&canvas), [true, true, false], "S alone holds both S holds");
    canvas.fixture().frame(vec![egui::Event::ModifiersChanged(Modifiers::SHIFT)]).frame(Vec::new());
    assert_eq!(last(&canvas), [true, false, false], "Shift joining keeps only the hold that allows it");
    canvas.fixture().frame(vec![key_release(Key::S, Modifiers::SHIFT)]).frame(Vec::new());
    let slash =
        egui::Event::Key { key: Key::Questionmark, physical_key: Some(Key::Slash), pressed: true, repeat: false, modifiers: Modifiers::SHIFT };
    canvas.fixture().frame(vec![slash]).frame(Vec::new());
    assert_eq!(last(&canvas), [false, false, true], "Shift and the slash key hold the question mark");
}

/// The command of a panel beside the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "trialSidePanel", scope = "trialSidePanel")]
enum SideKeys {
    #[command(label = "Show Rows")]
    Show,
}

/// A canvas with the `Taker` tool and a panel in the scope of `SideKeys`.
fn beside_a_panel() -> ToolFixture<Taker> {
    ToolFixture::with_body("Document", Taker::default(), |ui, _| {
        Stack::new().command_scope(SideKeys::SCOPE).show(ui, |ui, panel| {
            while panel.take_command::<SideKeys>().is_some() {}
            Text::new("Rows").show(ui);
        });
    })
}

/// An arrow that only another panel binds is the focused canvas's nudge, so a command's key behind it in the same frame
/// runs after the move.
#[trial]
fn an_arrow_another_panel_binds_moves_before_the_command_behind_it() {
    let mut canvas = beside_a_panel();
    let chord = |text: &str| Binding::parse(text).expect("the trial's chord parses");
    let step = CommandRef::new("canvasTrial.step");
    let def = CommandDef::new(step.clone(), "Step", Scope::app()).with_default(chord("G"));
    let catalog = AppCatalog::new(vec![def], 1).expect("the catalog is valid").replace_defaults(SideKeys::Show.id(), vec![chord("Shift+Alt+Right")]);
    canvas.fixture().commands(CommandInput::new().catalog(catalog));
    canvas.fixture().settle();
    canvas.fixture().key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(canvas.fixture().focused(), Some(canvas.canvas_id()), "Tab focuses the canvas");
    take_output(canvas.fixture().ctx());
    let shift_alt = Modifiers::SHIFT | Modifiers::ALT;
    let arrow = vec![key_press(Key::ArrowRight, shift_alt), key_release(Key::ArrowRight, shift_alt)];
    let mut ran = Vec::new();
    // Within a frame the commands run before the tool gets its keys.
    for events in [[arrow, tap(Key::G).to_vec()].concat(), Vec::new(), Vec::new(), Vec::new()] {
        let before = nudges(&canvas).len();
        canvas.fixture().frame(events);
        ran.extend(take_output(canvas.fixture().ctx()).fired.iter().filter(|fired| fired.command.id == step.id).map(|_| "command"));
        ran.extend(vec!["move"; nudges(&canvas).len() - before]);
    }
    assert_eq!(ran, ["move", "command"]);
}

/// An arrow with modifiers that only another panel binds stays the focused canvas's nudge, though the panel's command is
/// enabled and would run through panel fallthrough. One bound to an app command is that command's also while the command
/// is disabled, or when the app handles its keys itself: it nudges nothing.
#[trial]
fn a_modified_arrow_nudges_unless_a_binding_applies_to_the_canvas() {
    let mut canvas = beside_a_panel();
    let chord = |text: &str| Binding::parse(text).expect("the trial's chord parses");
    let app = CommandRef::new("canvasTrial.zoomOut");
    let zoom_out = CommandDef::new(app.clone(), "Zoom Out", Scope::app()).with_default(chord("Ctrl+Left"));
    let own = CommandDef::new("canvasTrial.own", "Own", Scope::app()).with_dispatch(Dispatch::App).with_default(chord("Alt+Up"));
    let catalog = AppCatalog::new(vec![zoom_out, own], 1)
        .expect("the catalog is valid")
        .replace_defaults(SideKeys::Show.id(), vec![chord("Shift+Alt+Right"), chord("Shift+Alt+P")]);
    let mut states = Tracked::new(CommandStates::new());
    states.set(app, CommandState::new().enabled(false));
    canvas.fixture().commands(CommandInput::new().catalog(catalog).states(&states));
    canvas.fixture().settle();
    canvas.fixture().key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(canvas.fixture().focused(), Some(canvas.canvas_id()), "Tab focuses the canvas");
    let mut press = |key, mods| {
        canvas.tool_mut().seen.clear();
        take_output(canvas.fixture().ctx());
        canvas.fixture().key(key, mods).settle();
        let nudged = canvas.tool().seen.iter().any(|key| matches!(key, ToolKey::Nudge { .. }));
        let output = take_output(canvas.fixture().ctx());
        (nudged, output.fired.len() + output.delivered.len())
    };
    let shift_alt = Modifiers::SHIFT | Modifiers::ALT;
    assert_eq!(press(Key::P, shift_alt), (false, 1), "the panel's other key runs from the canvas");
    assert_eq!(press(Key::ArrowRight, shift_alt), (true, 0), "the panel's arrow is the canvas's nudge");
    assert_eq!(press(Key::ArrowLeft, Modifiers::CTRL), (false, 0), "the disabled app command's arrow does nothing");
    assert_eq!(press(Key::ArrowUp, Modifiers::ALT), (false, 0), "an arrow the app handles itself is left to the app");
}

/// On Windows a key pressed with AltGr is a Ctrl+Alt press that the platform reports without modifiers. A hold reads it
/// as the shortcuts do, until AltGr goes up (storytold/photocraft#27027).
#[trial]
fn a_key_pressed_with_alt_gr_on_windows_holds_the_ctrl_alt_chord() {
    let mut canvas = ToolFixture::new("Document", Holds::default());
    craft_ui::testing::windows::set_os(canvas.fixture().ctx(), craft_host::target::Os::Windows);
    canvas.fixture().settle();
    let at = canvas.canvas().center() + egui::vec2(40.0, 0.0);
    canvas.press_at(canvas.canvas().center()).move_to(at);
    let held = |canvas: &ToolFixture<Holds>| (canvas.tool().ctrl_alt, canvas.tool().seen.last().is_some_and(|seen| seen[1]));
    canvas.fixture().frame(vec![key_press(Key::AltRight, Modifiers::NONE), key_press(Key::S, Modifiers::NONE)]).frame(Vec::new());
    assert_eq!(held(&canvas), (true, false), "AltGr+S holds Ctrl+Alt+S and not S");
    canvas.fixture().frame(vec![key_release(Key::AltRight, Modifiers::NONE)]).frame(Vec::new());
    assert_eq!(held(&canvas), (false, true), "S alone is left once AltGr is up");
    canvas.fixture().frame(vec![key_release(Key::S, Modifiers::NONE)]).frame(vec![key_press(Key::S, Modifiers::NONE)]);
    canvas.fixture().frame(vec![key_press(Key::AltRight, Modifiers::NONE), key_repeat(Key::S, Modifiers::NONE)]).frame(Vec::new());
    assert_eq!(held(&canvas), (true, false), "AltGr joining an S pressed alone makes its repeats hold Ctrl+Alt+S");
}
