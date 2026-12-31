//! Space over a tool that keeps the keyboard: a lasso with an open outline gives Space to the momentary Hand between
//! presses, keeps its other keys and its drawing while the Hand runs, and keeps Space itself while its own press is down.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CancelReason, CanvasView};
use craft_keymap::Key as ChordKey;
use craft_ui::canvas::{
    Canvas, CanvasTool, Momentary, NavigationOptions, ToolAction, ToolClaims, ToolContext, ToolHost, ToolKey, ToolPath, ToolPointer, tool_pass,
};
use craft_ui::contract::{CommandSet, ShowContainer as _};
use craft_ui::primitives::Draw;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandInput};
use craft_ui::runtime::frame;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What the outline saw: its presses, the plain keys it was offered, and whether the last pass painted it.
#[derive(Default)]
struct Seen {
    presses: usize,
    keys: Vec<ChordKey>,
    painted: bool,
}

/// An open outline: it keeps the keyboard, also while its press is down.
struct Outline(Rc<RefCell<Seen>>);

impl CanvasTool for Outline {
    fn claims(&self) -> ToolClaims {
        ToolClaims::NONE.keyboard().deletes()
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.0.borrow_mut().presses += 1;
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        let key = match key {
            ToolKey::Kept(chord) => chord.key,
            ToolKey::Delete { forward: false, .. } => ChordKey::Backspace,
            _ => return false,
        };
        self.0.borrow_mut().keys.push(key);
        true
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {
        self.0.borrow_mut().painted = true;
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the lasso's selection form")
    }
}

/// The view the canvas shows, `None` before its first pass.
type ShownView = Rc<Cell<Option<CanvasView>>>;

/// A canvas of a 1200 x 900 document at 400 %, its host running the momentary set and the open outline.
fn outline_canvas() -> (Fixture, ShownView, Rc<RefCell<Seen>>) {
    let (view, seen) = (Rc::new(Cell::new(None::<CanvasView>)), Rc::new(RefCell::new(Seen::default())));
    let (shown, mut tool) = (Rc::clone(&view), Outline(Rc::clone(&seen)));
    let mut set = Momentary::new(NavigationOptions::default());
    let mut fixture = Fixture::new(move |ui| {
        let current = shown.get().unwrap_or_else(|| CanvasView::new(ui.available_rect_before_wrap(), Point::new(600.0, 450.0), 4.0));
        let mut reply = None;
        let output = Canvas::new("Document").document(Size::new(1200.0, 900.0)).view(current).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().momentary(&mut set).run(ui, &pass, &mut tool));
            }
        });
        shown.set(Some(reply.and_then(|reply| reply.view).or(output.output.view).unwrap_or(current)));
    });
    fixture.settle();
    (fixture, view, seen)
}

#[trial]
fn space_between_the_presses_of_an_open_outline_is_the_hand() {
    let (mut fixture, view, seen) = outline_canvas();
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let center = || view.get().expect("the canvas ran").center;
    let before = center();
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    seen.borrow_mut().painted = false;
    fixture.frame(vec![pointer::moved(at + Vec2::splat(1.0))]);
    assert!(seen.borrow().painted, "the outline stays on screen while the Hand runs");
    fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + Vec2::splat(40.0))]);
    fixture.frame(vec![pointer::release(at + Vec2::splat(40.0))]).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    let panned = center();
    assert_ne!(panned, before, "Space and a drag pan the view");
    assert_eq!(seen.borrow().presses, 0, "the outline had no press");
    assert!(seen.borrow().keys.is_empty(), "the outline is not offered the Hand's Space");

    // With Space up the outline has its presses and its keys again.
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]);
    fixture.frame(vec![key_press(Key::B, Modifiers::NONE)]).frame(vec![key_release(Key::B, Modifiers::NONE)]).settle();
    assert_eq!(seen.borrow().presses, 1);
    assert_eq!(seen.borrow().keys, [ChordKey::B]);
    assert_eq!(center(), panned, "the outline's press moves no view");
}

/// Backspace while Space is down reaches neither the outline nor the app; one that comes with Space's release is the
/// outline's again.
#[trial]
fn backspace_in_the_frame_that_lets_go_of_space_is_the_outlines() {
    let (mut fixture, _, seen) = outline_canvas();
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    fixture.frame(vec![key_press(Key::Backspace, Modifiers::NONE)]).frame(vec![key_release(Key::Backspace, Modifiers::NONE)]);
    assert!(seen.borrow().keys.is_empty(), "the Hand is in the outline's place");
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE), key_press(Key::Backspace, Modifiers::NONE)]).settle();
    assert_eq!(seen.borrow().keys, [ChordKey::Backspace]);
}

/// The trial's command of the `canvasHand` scope, bound to F.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "outlineHand", scope = "canvasHand")]
enum OutlineHandKeys {
    #[command(label = "Screen Mode")]
    Screen,
}

/// The ids of the app commands that fired since the last call.
fn fired(fixture: &Fixture) -> Vec<String> {
    frame::take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).collect()
}

/// A key the `canvasHand` scope binds runs its command while Space holds the Hand over an open outline; with Space up
/// the outline has the key, and a key the scope leaves unbound stays held from the app.
#[trial]
fn a_key_of_the_hands_scope_runs_over_an_open_outline() {
    let (mut fixture, _, seen) = outline_canvas();
    let keys = vec![Binding::parse("F").expect("the trial's key parses")];
    let catalog = AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(OutlineHandKeys::Screen.id(), keys);
    fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at)]).settle();
    let tap = |fixture: &mut Fixture, key| {
        fired(fixture);
        fixture.frame(vec![key_press(key, Modifiers::NONE)]);
        let ids = fired(fixture);
        fixture.frame(vec![key_release(key, Modifiers::NONE)]).settle();
        ids
    };

    assert!(tap(&mut fixture, Key::F).is_empty(), "with Space up, F is the outline's");
    assert_eq!(seen.borrow().keys, [ChordKey::F]);
    seen.borrow_mut().keys.clear();

    fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(tap(&mut fixture, Key::F), [OutlineHandKeys::Screen.id()], "F runs while Space holds the Hand");
    assert!(tap(&mut fixture, Key::B).is_empty(), "a letter the scope leaves unbound runs nothing");
    assert!(seen.borrow().keys.is_empty(), "the outline is offered no key while the Hand runs");
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

#[trial]
fn space_during_the_outlines_own_press_stays_the_outlines() {
    let (mut fixture, view, seen) = outline_canvas();
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::moved(at)]).frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + Vec2::splat(20.0))]);
    fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).frame(vec![pointer::moved(at + Vec2::splat(40.0))]);
    assert_eq!(seen.borrow().keys, [ChordKey::Space], "the tool that holds the press takes Space");
    fixture.frame(vec![pointer::release(at + Vec2::splat(40.0))]).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(view.get().expect("the canvas ran").center, before, "no pan");
}
