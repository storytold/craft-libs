//! The modifiers of the momentary Zoom: a Zoom that Ctrl+Space or Alt+Space started is the Hand again once its modifier
//! goes up while Space stays down, and those chords reach the canvas under the pointer while a list row elsewhere has
//! the focus. A held chord keeps its tool when an unbound modifier is added or the keymap changes during the hold.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CancelReason, CanvasView, Cursor, PaintedCursor, Selection, keyed};
use craft_keymap::{Chord, Mods, Platform};
use craft_ui::canvas::{
    Canvas, CanvasTool, Momentary, MomentaryCommands, MomentaryKeys, MomentaryTool, NavigationOptions, ToolAction, ToolContext, ToolHost, ToolPath,
    ToolPointer, tool_pass,
};
use craft_ui::contract::{Bind, CommandSet, SelectMode, ShowCollection as _, ShowContainer as _};
use craft_ui::list::{List, ListRow};
use craft_ui::primitives::Draw;
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandGate, CommandInput, CommandKind, FirePhase, Scope};
use craft_ui::runtime::frame;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::{key_press, key_repeat, text};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const DOCUMENT: Size = Size::new(1200.0, 900.0);

/// A selected tool that leaves every press alone.
struct Idle;

impl CanvasTool for Idle {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("none: the tool does nothing")
    }
}

/// The tool host a rig's canvas runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Host {
    /// One with the momentary set.
    WithSet,
    /// One without a momentary set.
    WithoutSet,
    /// None.
    Absent,
}

/// What a rig shows: the fixture, the tool host it runs, the canvas that host ran for, the momentary set, the momentary
/// tool the host ran in its last pass and the list's selection.
struct Rig {
    fixture: Fixture,
    host: Rc<Cell<Host>>,
    canvas: Rc<Cell<Option<egui::Id>>>,
    set: Rc<RefCell<Momentary>>,
    tool: Rc<Cell<Option<MomentaryTool>>>,
    selection: Rc<RefCell<Selection<usize>>>,
}

/// A multi-select list of four rows above a canvas whose tool host runs a momentary set, with the keys of Windows, where
/// Ctrl+Space is both the Zoom In chord and a list's toggle of its lead row.
fn list_above_a_canvas() -> Rig {
    list_above(true)
}

/// `list_above_a_canvas`, its tool host running the momentary set when `runs_set`; without it the canvas passes the
/// momentary keys on (`MomentaryKeys::PassedOn`).
fn list_above(runs_set: bool) -> Rig {
    let host = Rc::new(Cell::new(if runs_set { Host::WithSet } else { Host::WithoutSet }));
    let canvas_id = Rc::new(Cell::new(None));
    let shown_canvas = Rc::clone(&canvas_id);
    let set = Rc::new(RefCell::new(Momentary::new(NavigationOptions::default())));
    let tool = Rc::new(Cell::new(None));
    let selection = Rc::new(RefCell::new(Selection::<usize>::single(0)));
    let (shown_host, shown_set, shown_tool, shown_selection) = (Rc::clone(&host), Rc::clone(&set), Rc::clone(&tool), Rc::clone(&selection));
    let view = Cell::new(None::<CanvasView>);
    let mut idle = Idle;
    let mut fixture = Fixture::new(move |ui| {
        let rows = [0usize, 1, 2, 3];
        let source = keyed(&rows, |row| *row);
        let mut held = shown_selection.borrow().clone();
        let _ = List::<usize>::new("Layers").select(SelectMode::Multi).type_ahead(true).selection(Bind::bound(&mut held)).show_items(
            ui,
            &source,
            &mut |key, _| ListRow::new(format!("Row {key}")),
        );
        *shown_selection.borrow_mut() = held;
        let room = ui.available_rect_before_wrap();
        let current = view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 1.0));
        let mut reply = None;
        let canvas = Canvas::new("Document").document(DOCUMENT).view(current);
        let canvas = if runs_set { canvas } else { canvas.momentary_keys(MomentaryKeys::PassedOn) };
        let output = canvas.show_at(ui, room, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let mut set = shown_set.borrow_mut();
                let host = match shown_host.get() {
                    Host::WithSet => ToolHost::new().momentary(&mut set),
                    Host::WithoutSet => ToolHost::new(),
                    Host::Absent => return,
                };
                shown_canvas.set(Some(pass.id));
                reply = Some(host.run(ui, &pass, &mut idle));
            }
        });
        let reply = reply.unwrap_or_default();
        if let Some(cursor) = &reply.cursor {
            shown_tool.set(tool_of(cursor));
        }
        view.set(Some(reply.view.or(output.output.view).unwrap_or(current)));
    });
    fixture.os(Platform::Windows);
    fixture.settle();
    Rig { fixture, host, canvas: canvas_id, set, tool, selection }
}

/// The momentary tool that shows `cursor`, the host's cursor over the canvas: the Hand's hand, the Zoom's magnifier
/// (with a minus to zoom out), the Rotate View's, else none.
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
fn held(mods: Mods) -> Modifiers {
    Chord::new(mods, craft_keymap::Key::Space).to_egui_input(Platform::Windows).1
}

/// Ctrl+Space and Alt+Space start Zoom In and Zoom Out; letting go of the modifier with Space still down is the Hand,
/// pressing it again is the Zoom again, and a drag keeps the tool it began with whatever the modifier does.
#[trial]
fn a_zoom_whose_modifier_goes_up_while_space_stays_down_is_the_hand() {
    for (mods, zoom) in [(Mods::CMD, MomentaryTool::ZoomIn), (Mods::ALT, MomentaryTool::ZoomOut)] {
        let mut rig = list_above_a_canvas();
        let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
        let modifiers = held(mods);
        rig.fixture.frame(vec![pointer::moved(at)]).settle();
        rig.fixture.hold(modifiers).frame(vec![key_press(Key::Space, modifiers)]).settle();
        assert_eq!(rig.tool.get(), Some(zoom), "{mods:?}+Space starts the Zoom");
        rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
        assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "{mods:?} up with Space down is the Hand");
        rig.fixture.hold(modifiers).frame(vec![pointer::moved(at)]).settle();
        assert_eq!(rig.tool.get(), Some(zoom), "{mods:?} down again is the Zoom again");

        // A drag that began with the Zoom keeps it after the modifier goes up.
        rig.fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + Vec2::splat(20.0))]);
        rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + Vec2::splat(40.0))]);
        assert_eq!(rig.tool.get(), Some(zoom), "{mods:?}: the drag keeps the Zoom it began with");
        rig.fixture.frame(vec![pointer::release(at + Vec2::splat(40.0))]).frame(vec![pointer::moved(at)]).settle();
        assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "{mods:?}: after the drag, Space alone is the Hand");
        rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
        assert_eq!(rig.tool.get(), None, "{mods:?}: letting go of Space ends the momentary tool");
    }
}

/// When Space alone has no binding, releasing Ctrl resumes the selected tool and pressing Ctrl again restores Zoom In.
#[trial]
fn releasing_ctrl_from_a_held_zoom_resumes_the_selected_tool_when_space_is_unbound() {
    let mut rig = list_above_a_canvas();
    let h = Binding::parse("H").expect("the trial's chord parses");
    let catalog = AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::Hand.id(), vec![h]);
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "Ctrl+Space starts Zoom In");
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
    assert_eq!(rig.tool.get(), None, "Space alone leaves the selected tool in effect");
    rig.fixture.hold(ctrl).frame(vec![pointer::moved(at)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "Ctrl down again restores Zoom In");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// Ctrl+Space starts Zoom In even if Ctrl goes up in the same frame. With Space still down, the tool is the Hand.
#[trial]
fn ctrl_released_in_the_frame_that_pressed_ctrl_space_leaves_the_hand() {
    let mut rig = list_above_a_canvas();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_press(Key::Space, ctrl)]);
    rig.fixture.frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();

    assert_eq!(rig.set.borrow().held(), Some(MomentaryCommands::ZoomIn), "the press starts the Zoom In hold");
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "the pointer move with Space alone uses the Hand");
    rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// Space pressed first and the modifier added after switches to the Zoom and back to the Hand as the modifier goes down
/// and up.
#[trial]
fn a_modifier_added_to_a_held_space_switches_both_ways() {
    for (mods, zoom) in [(Mods::CMD, MomentaryTool::ZoomIn), (Mods::ALT, MomentaryTool::ZoomOut)] {
        let mut rig = list_above_a_canvas();
        let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
        let modifiers = held(mods);
        rig.fixture.frame(vec![pointer::moved(at), key_press(Key::Space, Modifiers::NONE)]).settle();
        assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Space is the Hand");
        rig.fixture.hold(modifiers).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
        assert_eq!(rig.tool.get(), Some(zoom), "{mods:?} added is the Zoom");
        rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at)]).settle();
        assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "{mods:?} up is the Hand again");
        rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    }
}

/// With a list row clicked last, Ctrl+Space and Alt+Space over the canvas start its Zoom and leave the list's selection
/// as it was; with the pointer off the canvas, Ctrl+Space still toggles the list's lead row.
#[trial]
fn ctrl_or_alt_space_over_the_canvas_reaches_it_while_a_list_row_has_the_focus() {
    for (mods, zoom) in [(Mods::CMD, MomentaryCommands::ZoomIn), (Mods::ALT, MomentaryCommands::ZoomOut)] {
        let mut rig = list_above_a_canvas();
        let row = rig.fixture.by_label("Row 1").expect("the row shows");
        rig.fixture.click(&row).settle();
        assert!(rig.fixture.focused().is_some(), "the click gives the list the focus");
        assert_eq!(rig.selection.borrow().items, vec![1], "the click selects the row");
        let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
        let modifiers = held(mods);
        rig.fixture.frame(vec![pointer::moved(at)]).settle();
        rig.fixture.hold(modifiers).frame(vec![key_press(Key::Space, modifiers)]).settle();
        assert_eq!(rig.set.borrow().held(), Some(zoom), "{mods:?}+Space over the canvas holds its Zoom");
        assert_eq!(rig.selection.borrow().items, vec![1], "{mods:?}+Space over the canvas leaves the list's selection");
        rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
        assert_eq!(rig.set.borrow().held(), None, "{mods:?}: letting go of Space ends the Zoom");
    }

    // Off the canvas, the focused list keeps its Ctrl+Space.
    let mut rig = list_above_a_canvas();
    let row = rig.fixture.by_label("Row 1").expect("the row shows");
    rig.fixture.click(&row).settle();
    let modifiers = held(Mods::CMD);
    rig.fixture.hold(modifiers).frame(vec![key_press(Key::Space, modifiers)]).settle();
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(rig.set.borrow().held(), None, "off the canvas, Ctrl+Space holds no Zoom");
    assert!(rig.selection.borrow().items.is_empty(), "off the canvas, Ctrl+Space toggles the lead row out");
}

/// A hold binding for Zoom In takes Ctrl+Space over the canvas while the list keeps its selection.
#[trial]
fn a_ctrl_space_hold_over_the_canvas_leaves_the_focused_lists_selection() {
    let mut rig = list_above_a_canvas();
    let delay = 0.3;
    let binding = Binding::parse("Hold Cmd+Space").expect("the trial's hold binding parses");
    let catalog = AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::ZoomIn.id(), vec![binding]);
    rig.fixture.commands(CommandInput::new().catalog(catalog).holds(Some(delay))).settle();
    let row = rig.fixture.by_label("Row 1").expect("the row shows");
    rig.fixture.click(&row).settle();
    assert!(rig.fixture.focused().is_some(), "the click gives the list the focus");
    assert_eq!(rig.selection.borrow().items, vec![1], "the click selects the row");
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]);
    assert_eq!(rig.selection.borrow().items, vec![1], "Ctrl+Space leaves the list's selection");
    rig.fixture.advance(delay * 2.0).settle();
    assert_eq!(rig.set.borrow().held(), Some(MomentaryCommands::ZoomIn), "the hold delay starts Zoom In");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// The canvas's Zoom In takes Ctrl+Space when a disabled app command shares the chord.
#[trial]
fn ctrl_space_over_the_canvas_holds_zoom_in_despite_a_disabled_app_binding() {
    let mut rig = list_above_a_canvas();
    let ctrl_space = Binding::parse("Cmd+Space").expect("the trial's chord parses");
    let def = CommandDef::new("app.peek", "Peek", Scope::app()).with_default(ctrl_space);
    let catalog = AppCatalog::new(vec![def], 1).expect("the catalog is valid");
    rig.fixture.commands(CommandInput::new().catalog(catalog));
    rig.fixture.gate(CommandGate::new((), |_: &(), command| command.id != "app.peek")).settle();
    let row = rig.fixture.by_label("Row 1").expect("the row shows");
    rig.fixture.click(&row).settle();
    assert!(rig.fixture.focused().is_some(), "the click gives the list the focus");
    assert_eq!(rig.selection.borrow().items, vec![1], "the click selects the row");
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();

    assert_eq!(rig.set.borrow().held(), Some(MomentaryCommands::ZoomIn), "Ctrl+Space holds the canvas's Zoom In");
    assert_eq!(rig.selection.borrow().items, vec![1], "Ctrl+Space leaves the list's selection");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// A disabled binding ahead of Zoom In in the canvas scope leaves Ctrl+Space to Zoom In.
#[trial]
fn ctrl_space_over_the_canvas_skips_a_disabled_canvas_binding() {
    let mut rig = list_above_a_canvas();
    let ctrl_space = Binding::parse("Cmd+Space").expect("the trial's chord parses");
    let hand = MomentaryCommands::Hand.id();
    // The Hand comes before Zoom In in the canvas's command set.
    let catalog = AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(hand, vec![ctrl_space]);
    rig.fixture.commands(CommandInput::new().catalog(catalog));
    rig.fixture.gate(CommandGate::new((), |_: &(), command| command.id != MomentaryCommands::Hand.id())).settle();
    let row = rig.fixture.by_label("Row 1").expect("the row shows");
    rig.fixture.click(&row).settle();
    assert!(rig.fixture.focused().is_some(), "the click gives the list the focus");
    assert_eq!(rig.selection.borrow().items, vec![1], "the click selects the row");
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();

    assert_eq!(rig.set.borrow().held(), Some(MomentaryCommands::ZoomIn), "Ctrl+Space holds the canvas's Zoom In");
    assert_eq!(rig.selection.borrow().items, vec![1], "Ctrl+Space leaves the list's selection");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// An enabled app hold on Ctrl+Space leaves the focused list its toggle even when the canvas binds the tap.
#[trial]
fn ctrl_space_over_the_canvas_stays_with_the_list_when_an_app_hold_wins() {
    let mut rig = list_above_a_canvas();
    let ctrl_space = Binding::parse("Hold Cmd+Space").expect("the trial's hold binding parses");
    let def = CommandDef::new("app.peek", "Peek", Scope::app()).with_default(ctrl_space);
    let catalog = AppCatalog::new(vec![def], 1).expect("the catalog is valid");
    rig.fixture.commands(CommandInput::new().catalog(catalog).holds(Some(0.0))).settle();
    let row = rig.fixture.by_label("Row 1").expect("the row shows");
    rig.fixture.click(&row).settle();
    assert!(rig.fixture.focused().is_some(), "the click gives the list the focus");
    assert_eq!(rig.selection.borrow().items, vec![1], "the click selects the row");
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();

    assert!(rig.selection.borrow().items.is_empty(), "Ctrl+Space toggles the lead row out");
    assert_eq!(rig.set.borrow().held(), None, "Ctrl+Space starts no canvas hold");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// An enabled app binding ahead of the canvas's Zoom In leaves Ctrl+Space with the focused list.
#[trial]
fn ctrl_space_over_the_canvas_stays_with_the_list_when_an_app_binding_wins() {
    let mut rig = list_above_a_canvas();
    let ctrl_space = Binding::parse("Cmd+Space").expect("the trial's chord parses");
    let def = CommandDef::new("app.peek", "Peek", Scope::app()).with_default(ctrl_space);
    let catalog = AppCatalog::new(vec![def], 1).expect("the catalog is valid");
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let row = rig.fixture.by_label("Row 1").expect("the row shows");
    rig.fixture.click(&row).settle();
    assert_eq!(rig.selection.borrow().items, vec![1], "the click selects the row");
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();

    assert!(rig.selection.borrow().items.is_empty(), "Ctrl+Space toggles the lead row out");
    assert_eq!(rig.set.borrow().held(), None, "the list's Ctrl+Space starts no canvas hold");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// Space repeats and their text stay with the canvas when the held modifiers change to an unbound chord.
#[trial]
fn repeats_of_canvas_ctrl_space_stay_with_the_canvas_after_the_modifiers_change() {
    let mut rig = list_above_a_canvas();
    let row = rig.fixture.by_label("Row 1").expect("the row shows");
    rig.fixture.click(&row).settle();
    assert!(rig.fixture.focused().is_some(), "the click gives the list the focus");
    assert_eq!(rig.selection.borrow().items, vec![1], "the click selects the row");
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
    assert_eq!(rig.set.borrow().held(), Some(MomentaryCommands::ZoomIn), "Ctrl+Space starts the canvas hold");

    let alt_shift = held(Mods { alt: true, shift: true, ..Mods::NONE });
    rig.fixture.hold(alt_shift);
    for _ in 0..2 {
        rig.fixture.frame(vec![key_repeat(Key::Space, alt_shift), text(" ")]);
        assert!(
            rig.fixture.ctx().input(|input| !input.events.iter().any(|event| matches!(event, Event::Text(text) if text == " "))),
            "the canvas's repeat keeps its typed Space"
        );
    }
    assert_eq!(rig.selection.borrow().items, vec![1], "the repeats leave the list's selection");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// A canvas that runs no momentary set and passes their keys on leaves Ctrl+Space to the focused list over it too: the
/// toggle of the lead row runs.
#[trial]
fn ctrl_space_over_a_canvas_that_passes_the_momentary_keys_on_stays_with_the_focused_list() {
    let mut rig = list_above(false);
    let row = rig.fixture.by_label("Row 1").expect("the row shows");
    rig.fixture.click(&row).settle();
    assert_eq!(rig.selection.borrow().items, vec![1], "the click selects the row");
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let modifiers = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(modifiers).frame(vec![key_press(Key::Space, modifiers)]).settle();
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert!(rig.selection.borrow().items.is_empty(), "Ctrl+Space toggles the lead row out");
}

/// An app's own momentary command bound to Ctrl+Space in the application scope is no canvas command: Ctrl+Space over the
/// canvas stays with the focused list, whose lead row it toggles.
#[trial]
fn an_app_momentary_command_on_ctrl_space_leaves_the_key_to_the_focused_list() {
    let mut rig = list_above_a_canvas();
    let ctrl_space = Binding::parse("Cmd+Space").expect("the trial's chord parses");
    let mut def = CommandDef::new("app.peek", "Peek (Hold)", Scope::app()).with_default(ctrl_space);
    def.kind = CommandKind::Momentary;
    let catalog = AppCatalog::new(vec![def], 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::ZoomIn.id(), Vec::new());
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let row = rig.fixture.by_label("Row 1").expect("the row shows");
    rig.fixture.click(&row).settle();
    assert_eq!(rig.selection.borrow().items, vec![1], "the click selects the row");
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let modifiers = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(modifiers).frame(vec![key_press(Key::Space, modifiers)]).settle();
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert!(rig.selection.borrow().items.is_empty(), "Ctrl+Space toggles the lead row out");
}

/// Ctrl+Space's Zoom In with Shift added, then Ctrl let go while Shift and Space stay down: the Zoom's modifier is up, so
/// the Hand is in effect.
#[trial]
fn letting_go_of_ctrl_with_shift_still_down_ends_the_zoom() {
    let mut rig = list_above_a_canvas();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "Ctrl+Space is Zoom In");
    rig.fixture.hold(ctrl | Modifiers::SHIFT).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "Shift added keeps Zoom In");
    rig.fixture.hold(Modifiers::SHIFT).frame(vec![pointer::moved(at)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Ctrl up with Shift and Space down is the Hand");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// Releasing Ctrl while Shift and Space stay down restores the Hand even with a Hold Space binding for Zoom In.
#[trial]
fn letting_go_of_ctrl_ends_the_zoom_with_another_space_binding() {
    let mut rig = list_above_a_canvas();
    let ctrl_space = Binding::parse("Cmd+Space").expect("the trial's chord parses");
    let hold_space = Binding::parse("Hold Space").expect("the trial's hold binding parses");
    let catalog =
        AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::ZoomIn.id(), vec![ctrl_space, hold_space]);
    rig.fixture.commands(CommandInput::new().catalog(catalog).holds(Some(0.3))).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "Ctrl+Space is Zoom In");
    rig.fixture.hold(ctrl | Modifiers::SHIFT).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "Shift added keeps Zoom In");
    rig.fixture.hold(Modifiers::SHIFT).frame(vec![pointer::moved(at)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Ctrl up with Shift and Space down is the Hand");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// With Rotate View bound to Shift+Space, Alt added to that held chord leaves Rotate View in effect, and letting go of
/// both modifiers with Space still down is the Hand.
#[trial]
fn alt_added_to_a_held_rotate_view_chord_keeps_rotate_view() {
    let mut rig = list_above_a_canvas();
    let shift_space = Binding::parse("Shift+Space").expect("the trial's chord parses");
    let catalog =
        AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::RotateView.id(), vec![shift_space]);
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(Modifiers::SHIFT).frame(vec![key_press(Key::Space, Modifiers::SHIFT)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "Shift+Space holds Rotate View");
    rig.fixture.hold(Modifiers::SHIFT | Modifiers::ALT).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "Alt added keeps Rotate View");
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Space alone is the Hand");
    rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// The second press of Space holds Rotate View when the double press is bound to it.
#[trial]
fn a_double_press_of_space_holds_rotate_view() {
    let mut rig = list_above_a_canvas();
    let double_space = Binding::parse("Space Space").expect("the trial's double press parses");
    let catalog =
        AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::RotateView.id(), vec![double_space]);
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture
        .frame(vec![key_press(Key::Space, Modifiers::NONE)])
        .frame(vec![key_release(Key::Space, Modifiers::NONE)])
        .frame(vec![key_press(Key::Space, Modifiers::NONE)])
        .settle();

    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "the second Space holds Rotate View");
    rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// Rebinding Space while it holds the Hand keeps the Hand in effect until the key goes up.
#[trial]
fn rebinding_a_held_space_to_rotate_view_keeps_the_hand() {
    let mut rig = list_above_a_canvas();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Space holds the Hand");

    let h = Binding::parse("H").expect("the trial's chord parses");
    let space = Binding::parse("Space").expect("the trial's chord parses");
    let catalog = AppCatalog::new(Vec::new(), 1)
        .expect("the catalog is valid")
        .replace_defaults(MomentaryCommands::Hand.id(), vec![h])
        .replace_defaults(MomentaryCommands::RotateView.id(), vec![space]);
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();

    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "the new bindings leave the Hand in effect");
    rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(rig.tool.get(), None, "letting go of Space ends the Hand");
}

/// Rotate View held by a double press of Space stays in effect when Alt, whose Alt+Space is Zoom Out, is added to it.
#[trial]
fn alt_added_to_a_double_press_of_space_keeps_rotate_view() {
    let mut rig = list_above_a_canvas();
    let double_space = Binding::parse("Space Space").expect("the trial's double press parses");
    let catalog =
        AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::RotateView.id(), vec![double_space]);
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture
        .frame(vec![key_press(Key::Space, Modifiers::NONE)])
        .frame(vec![key_release(Key::Space, Modifiers::NONE)])
        .frame(vec![key_press(Key::Space, Modifiers::NONE)])
        .settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "the second Space holds Rotate View");

    rig.fixture.hold(held(Mods::ALT)).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "Alt added keeps Rotate View");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(rig.tool.get(), None, "letting go of Space ends Rotate View");
}

/// A binding that the keymap gains during a hold does not replace the hold's tool: Space with Shift added stays the Hand
/// when Shift+Space becomes Rotate View.
#[trial]
fn binding_the_held_chord_to_rotate_view_keeps_the_hand() {
    let mut rig = list_above_a_canvas();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    rig.fixture.hold(Modifiers::SHIFT).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Shift added keeps the Hand");

    let shift_space = Binding::parse("Shift+Space").expect("the trial's chord parses");
    let catalog =
        AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::RotateView.id(), vec![shift_space]);
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "the new binding leaves the Hand in effect");

    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    rig.fixture.hold(Modifiers::SHIFT).frame(vec![key_press(Key::Space, Modifiers::SHIFT)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "a fresh Shift+Space runs the new binding");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// Letting go of Ctrl reads Space in the keymap the hold began with: the Hand, though the keymap has since given Space to
/// Rotate View.
#[trial]
fn letting_go_of_ctrl_reads_the_bindings_the_hold_began_with() {
    let mut rig = list_above_a_canvas();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "Ctrl+Space is Zoom In");

    let h = Binding::parse("H").expect("the trial's chord parses");
    let space = Binding::parse("Space").expect("the trial's chord parses");
    let catalog = AppCatalog::new(Vec::new(), 1)
        .expect("the catalog is valid")
        .replace_defaults(MomentaryCommands::Hand.id(), vec![h])
        .replace_defaults(MomentaryCommands::RotateView.id(), vec![space]);
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "the new bindings leave Zoom In in effect");
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Ctrl up is the Hand");
    rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// With the Hand disabled and Rotate View on Space too, letting go of Ctrl runs Rotate View, as a fresh press of Space
/// does.
#[trial]
fn letting_go_of_ctrl_skips_a_disabled_space_binding() {
    let mut rig = list_above_a_canvas();
    let space = Binding::parse("Space").expect("the trial's chord parses");
    let catalog = AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::RotateView.id(), vec![space]);
    rig.fixture.commands(CommandInput::new().catalog(catalog));
    rig.fixture.gate(CommandGate::new((), |_: &(), command| command.id != MomentaryCommands::Hand.id())).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "a press of Space skips the disabled Hand");
    rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();

    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "Ctrl+Space is Zoom In");
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "Ctrl up with Space down is Rotate View");
    rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// The rig with an app command on a double press of Ctrl+Space, enabled when `enabled`, after a click on Row 1 and one
/// press and release of Ctrl+Space over the canvas. Ctrl stays down.
fn after_one_ctrl_space_with_an_app_double(enabled: bool) -> Rig {
    let mut rig = list_above_a_canvas();
    let double = Binding::parse("Cmd+Space Cmd+Space").expect("the trial's double press parses");
    let def = CommandDef::new("app.peek", "Peek", Scope::app()).with_default(double);
    let catalog = AppCatalog::new(vec![def], 1).expect("the catalog is valid");
    rig.fixture.commands(CommandInput::new().catalog(catalog));
    rig.fixture.gate(CommandGate::new(enabled, |enabled: &bool, command| *enabled || command.id != "app.peek")).settle();
    let row = rig.fixture.by_label("Row 1").expect("the row shows");
    rig.fixture.click(&row).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]);
    assert_eq!(rig.set.borrow().held(), Some(MomentaryCommands::ZoomIn), "the first Ctrl+Space holds Zoom In");
    assert_eq!(rig.selection.borrow().items, vec![1], "the first Ctrl+Space leaves the list's selection");
    rig.fixture.frame(vec![key_release(Key::Space, ctrl)]);
    rig
}

/// An enabled app command on a double press of Ctrl+Space wins the second press, so that press stays with the focused
/// list.
#[trial]
fn a_second_ctrl_space_stays_with_the_list_when_an_app_double_press_wins() {
    let mut rig = after_one_ctrl_space_with_an_app_double(true);
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![key_press(Key::Space, ctrl)]).settle();
    assert!(rig.selection.borrow().items.is_empty(), "the second Ctrl+Space toggles the lead row out");
    assert_eq!(rig.set.borrow().held(), None, "the second Ctrl+Space starts no canvas hold");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// Of several presses of Ctrl+Space in one frame, the first goes to the canvas and the others to the list: a press the
/// list took does not count toward the app's double press.
#[trial]
fn ctrl_space_presses_after_the_first_in_one_frame_go_to_the_list() {
    for to_list in [1, 2] {
        let mut rig = after_one_ctrl_space_with_an_app_double(true);
        // Past the double press time, so the presses below pair among themselves.
        rig.fixture.advance(craft_keymap::DOUBLE_PRESS * 2.0);
        let ctrl = held(Mods::CMD);
        let mut events = vec![key_press(Key::Space, ctrl)];
        for _ in 0..to_list {
            events.extend([key_release(Key::Space, ctrl), key_press(Key::Space, ctrl)]);
        }
        rig.fixture.frame(events);
        let fired = frame::take_output(rig.fixture.ctx()).fired;
        assert!(fired.iter().all(|fired| fired.command.id != "app.peek"), "{to_list} more: no press completes the app's double press");
        rig.fixture.settle();
        assert!(rig.selection.borrow().items.is_empty(), "{to_list} more: the list toggles its lead row out");
        assert_eq!(rig.set.borrow().held(), None, "{to_list} more: the last press starts no canvas hold");
        rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    }
}

/// A keymap change between the press of Hold Ctrl+Space and its deadline does not change the hold's tools: letting go of
/// Ctrl is the Hand, though the keymap has since given Space to Rotate View.
#[trial]
fn a_waiting_hold_keeps_the_bindings_of_its_press() {
    let mut rig = list_above_a_canvas();
    let delay = 0.3;
    let parse = |binding: &str| vec![Binding::parse(binding).expect("the trial's binding parses")];
    let catalog = |generation: u64| {
        AppCatalog::new(Vec::new(), generation)
            .expect("the catalog is valid")
            .replace_defaults(MomentaryCommands::ZoomIn.id(), parse("Hold Cmd+Space"))
    };
    rig.fixture.commands(CommandInput::new().catalog(catalog(1)).holds(Some(delay))).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]);
    assert_eq!(rig.set.borrow().held(), None, "the hold waits for its delay");

    let edited =
        catalog(2).replace_defaults(MomentaryCommands::Hand.id(), parse("H")).replace_defaults(MomentaryCommands::RotateView.id(), parse("Space"));
    rig.fixture.commands(CommandInput::new().catalog(edited).holds(Some(delay)));
    rig.fixture.advance(delay * 2.0).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "the hold delay starts Zoom In");
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Ctrl up is the Hand");
    rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// On a layout that types A at the US Q position, letting go of Shift from a held Shift+A reads A's binding, not Q's.
#[trial]
fn letting_go_of_shift_reads_the_typed_key_of_the_layout() {
    let mut rig = list_above_a_canvas();
    let parse = |binding: &str| vec![Binding::parse(binding).expect("the trial's binding parses")];
    let catalog = AppCatalog::new(Vec::new(), 1)
        .expect("the catalog is valid")
        .replace_defaults(MomentaryCommands::RotateView.id(), parse("Shift+A"))
        .replace_defaults(MomentaryCommands::Hand.id(), parse("A"))
        .replace_defaults(MomentaryCommands::ZoomIn.id(), parse("Q"));
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let key = |pressed, modifiers| Event::Key { key: Key::A, physical_key: Some(Key::Q), pressed, repeat: false, modifiers };
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(Modifiers::SHIFT).frame(vec![key(true, Modifiers::SHIFT)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "Shift+A holds Rotate View");
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "A alone is the Hand");
    rig.fixture.frame(vec![key(false, Modifiers::NONE)]).settle();
    assert_eq!(rig.tool.get(), None, "letting go of A ends the Hand");
}

/// With Rotate View bound to Shift+Space, Shift added to a held Space is Rotate View, Ctrl added to that keeps it, and
/// letting go of Shift with Ctrl down is Zoom In.
#[trial]
fn an_unbound_modifier_keeps_the_tool_that_an_added_modifier_chose() {
    let mut rig = list_above_a_canvas();
    let shift_space = Binding::parse("Shift+Space").expect("the trial's chord parses");
    let catalog =
        AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::RotateView.id(), vec![shift_space]);
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    let steps = [
        (Modifiers::SHIFT, MomentaryTool::RotateView, "Shift added is Rotate View"),
        (ctrl | Modifiers::SHIFT, MomentaryTool::RotateView, "Ctrl added keeps Rotate View"),
        (Modifiers::SHIFT, MomentaryTool::RotateView, "Ctrl up keeps Rotate View"),
        (ctrl | Modifiers::SHIFT, MomentaryTool::RotateView, "Ctrl down again keeps Rotate View"),
        (ctrl, MomentaryTool::ZoomIn, "Shift up with Ctrl down is Zoom In"),
        (Modifiers::NONE, MomentaryTool::Hand, "Space alone is the Hand"),
    ];
    rig.fixture.frame(vec![pointer::moved(at), key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Space is the Hand");
    for (index, (modifiers, tool, step)) in steps.into_iter().enumerate() {
        let to = at + Vec2::splat(if index % 2 == 0 { 1.0 } else { 0.0 });
        rig.fixture.hold(modifiers).frame(vec![pointer::moved(to)]).settle();
        assert_eq!(rig.tool.get(), Some(tool), "{step}");
    }
    rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(rig.tool.get(), None, "letting go of Space ends the momentary tool");
}

/// Rotate View held by Shift+Space is the tool again when Shift goes back down with Alt, whose Shift+Alt+Space is
/// unbound.
#[trial]
fn the_press_modifiers_back_down_with_an_unbound_one_restore_its_tool() {
    let mut rig = list_above_a_canvas();
    let shift_space = Binding::parse("Shift+Space").expect("the trial's chord parses");
    let catalog =
        AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::RotateView.id(), vec![shift_space]);
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.hold(Modifiers::SHIFT).frame(vec![key_press(Key::Space, Modifiers::SHIFT)]).settle();
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Shift up is the Hand");
    rig.fixture.hold(Modifiers::SHIFT | Modifiers::ALT).frame(vec![pointer::moved(at)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "Shift down again, with Alt, is Rotate View");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// The trial's command of the `canvasHand` scope, unbound by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "trialHand", scope = "canvasHand")]
enum HandKeys {
    #[command(label = "Screen Mode")]
    Screen,
}

/// The ids of the app commands that fired since the last call.
fn fired(rig: &Rig) -> Vec<String> {
    frame::take_output(rig.fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).collect()
}

/// `list_above_a_canvas` with the pointer over the canvas, at the returned place, and the `canvasHand` command on F,
/// Ctrl+F and Alt+F: a press of F names it with the modifiers of a Zoom held too.
fn hand_keys_on_f() -> (Rig, egui::Pos2) {
    let mut rig = list_above_a_canvas();
    let keys = ["F", "Cmd+F", "Alt+F"].map(|key| Binding::parse(key).expect("the trial's key parses")).to_vec();
    let catalog = AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(HandKeys::Screen.id(), keys);
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    (rig, at)
}

/// Runs a frame of `before` and a press of F with `mods`, then lets go of F; the ids of the app commands that fired.
fn press_f_after(rig: &mut Rig, before: Vec<Event>, mods: Modifiers) -> Vec<String> {
    fired(rig);
    rig.fixture.frame(before.into_iter().chain([key_press(Key::F, mods)]).collect());
    let ids = fired(rig);
    rig.fixture.frame(vec![key_release(Key::F, mods)]);
    ids
}

/// The keys of the `canvasHand` scope work while the Hand is in effect, whether Space alone started it or Ctrl went up
/// from a held Ctrl+Space; they do not work while that hold is Zoom In, nor once Space is up.
#[trial]
fn the_hands_own_keys_work_when_letting_go_of_ctrl_makes_the_hold_the_hand() {
    let (mut rig, at) = hand_keys_on_f();
    let ctrl = held(Mods::CMD);
    let tap_f = |rig: &mut Rig, mods| press_f_after(rig, Vec::new(), mods);
    rig.fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(tap_f(&mut rig, Modifiers::NONE), [HandKeys::Screen.id()], "F runs while Space holds the Hand");
    rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();

    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "Ctrl+Space is Zoom In");
    assert!(tap_f(&mut rig, ctrl).is_empty(), "Ctrl+F does not run while the hold is Zoom In");
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Ctrl up is the Hand");
    assert_eq!(tap_f(&mut rig, Modifiers::NONE), [HandKeys::Screen.id()], "F runs while the hold is the Hand");
    rig.fixture.hold(ctrl).frame(vec![pointer::moved(at)]).settle();
    assert!(tap_f(&mut rig, ctrl).is_empty(), "Ctrl+F does not run once Ctrl makes the hold Zoom In again");

    // A drag keeps the keys of the tool it began with.
    rig.fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + Vec2::splat(20.0))]);
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + Vec2::splat(40.0))]);
    assert!(tap_f(&mut rig, Modifiers::NONE).is_empty(), "F does not run while a drag keeps Zoom In");
    rig.fixture.frame(vec![pointer::release(at + Vec2::splat(40.0))]).frame(vec![pointer::moved(at)]).settle();
    assert_eq!(tap_f(&mut rig, Modifiers::NONE), [HandKeys::Screen.id()], "F runs once the drag ends and the hold is the Hand");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert!(tap_f(&mut rig, Modifiers::NONE).is_empty(), "F does not run with Space up");
}

/// F pressed in the frame that lets go of a held Zoom's modifier runs the `canvasHand` command: the hold is the Hand by
/// then.
#[trial]
fn a_key_pressed_as_the_zooms_modifier_goes_up_is_the_hands() {
    for mods in [Mods::CMD, Mods::ALT] {
        let (mut rig, _) = hand_keys_on_f();
        let modifiers = held(mods);
        rig.fixture.hold(modifiers).frame(vec![key_press(Key::Space, modifiers)]).settle();
        rig.fixture.hold(Modifiers::NONE);
        let ids = press_f_after(&mut rig, vec![Event::ModifiersChanged(Modifiers::NONE)], Modifiers::NONE);
        assert_eq!(ids, [HandKeys::Screen.id()], "{mods:?} up, then F");
        assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "{mods:?} up is the Hand");
        rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    }
}

/// F pressed in the frame that puts a held Zoom's modifier down again does not run the `canvasHand` command, and one
/// pressed before the modifier in that frame does.
#[trial]
fn a_key_pressed_as_the_zooms_modifier_goes_down_again_is_not_the_hands() {
    for (mods, zoom) in [(Mods::CMD, MomentaryTool::ZoomIn), (Mods::ALT, MomentaryTool::ZoomOut)] {
        let (mut rig, at) = hand_keys_on_f();
        let modifiers = held(mods);
        rig.fixture.hold(modifiers).frame(vec![key_press(Key::Space, modifiers)]).settle();
        rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
        assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "{mods:?} up is the Hand");

        rig.fixture.hold(modifiers);
        let ids = press_f_after(&mut rig, vec![Event::ModifiersChanged(modifiers)], modifiers);
        assert_eq!(ids, Vec::<String>::new(), "{mods:?} down, then F");
        assert_eq!(rig.tool.get(), Some(zoom), "{mods:?} down again is the Zoom");

        rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at)]).settle();
        fired(&rig);
        rig.fixture.hold(modifiers).frame(vec![key_press(Key::F, Modifiers::NONE), Event::ModifiersChanged(modifiers)]);
        assert_eq!(fired(&rig), [HandKeys::Screen.id()], "F, then {mods:?} down");
        rig.fixture.frame(vec![key_release(Key::F, modifiers)]);
        rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    }
}

/// F pressed after Space in one frame runs the `canvasHand` command, and F pressed after Space goes up in one frame does
/// not.
#[trial]
fn a_key_pressed_as_space_goes_down_or_up_follows_the_hold() {
    let (mut rig, _) = hand_keys_on_f();
    let ids = press_f_after(&mut rig, vec![key_press(Key::Space, Modifiers::NONE)], Modifiers::NONE);
    assert_eq!(ids, [HandKeys::Screen.id()], "Space down, then F");
    let ids = press_f_after(&mut rig, vec![key_release(Key::Space, Modifiers::NONE)], Modifiers::NONE);
    assert_eq!(ids, Vec::<String>::new(), "Space up, then F");
}

/// F pressed in the frame that starts a Zoom and lets go of its modifier again runs the `canvasHand` command.
#[trial]
fn a_key_pressed_as_a_new_zooms_modifier_goes_up_is_the_hands() {
    for mods in [Mods::CMD, Mods::ALT] {
        let (mut rig, _) = hand_keys_on_f();
        let modifiers = held(mods);
        let before = vec![Event::ModifiersChanged(modifiers), key_press(Key::Space, modifiers), Event::ModifiersChanged(Modifiers::NONE)];
        assert_eq!(press_f_after(&mut rig, before, Modifiers::NONE), [HandKeys::Screen.id()], "{mods:?}+Space, {mods:?} up, then F");
        assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "{mods:?} up is the Hand");
        rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    }
}

/// With R holding Rotate View over a held Ctrl+Space, F does not run the `canvasHand` command, whether Ctrl goes up in
/// the frame of F or went up before R: the tool in effect is Rotate View.
#[trial]
fn a_key_pressed_as_an_earlier_holds_modifier_goes_up_follows_the_later_hold() {
    for hand_first in [false, true] {
        let (mut rig, _) = hand_keys_on_f();
        let parse = |keys: &[&str]| keys.iter().map(|key| Binding::parse(key).expect("the trial's key parses")).collect::<Vec<_>>();
        let catalog = AppCatalog::new(Vec::new(), 2)
            .expect("the catalog is valid")
            .replace_defaults(HandKeys::Screen.id(), parse(&["F"]))
            .replace_defaults(MomentaryCommands::RotateView.id(), parse(&["R", "Cmd+R"]));
        rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
        let ctrl = held(Mods::CMD);
        rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
        let mods = if hand_first { Modifiers::NONE } else { ctrl };
        rig.fixture.hold(mods).settle();
        rig.fixture.frame(vec![key_press(Key::R, mods)]).settle();
        assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "R holds Rotate View");
        rig.fixture.hold(Modifiers::NONE);
        let ids = press_f_after(&mut rig, vec![Event::ModifiersChanged(Modifiers::NONE)], Modifiers::NONE);
        assert_eq!(ids, Vec::<String>::new(), "Ctrl up, then F, the hold the Hand before R: {hand_first}");
        for key in [Key::R, Key::Space] {
            rig.fixture.frame(vec![key_release(key, Modifiers::NONE)]).settle();
        }
    }
}

/// `list_above_a_canvas` with the pointer over the canvas, at the returned place, and `keys` bound to `command`.
fn momentary_on(command: MomentaryCommands, keys: &[&str]) -> (Rig, egui::Pos2) {
    let mut rig = list_above_a_canvas();
    let keys = keys.iter().map(|key| Binding::parse(key).expect("the trial's key parses")).collect();
    let catalog = AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(command.id(), keys);
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    (rig, at)
}

/// With R holding Rotate View over an earlier Space or Ctrl+Space, letting go of Space keeps Rotate View until R goes up,
/// also when Space goes up during a drag of the earlier tool.
#[trial]
fn a_held_tool_outlasts_the_release_of_an_earlier_key() {
    for (mods, first) in [(Modifiers::NONE, MomentaryTool::Hand), (held(Mods::CMD), MomentaryTool::ZoomIn)] {
        for drag in [false, true] {
            let (mut rig, at) = momentary_on(MomentaryCommands::RotateView, &["R"]);
            rig.fixture.hold(mods).frame(vec![key_press(Key::Space, mods)]).settle();
            assert_eq!(rig.tool.get(), Some(first), "Space with {mods:?}");
            rig.fixture.hold(Modifiers::NONE).settle();
            if drag {
                rig.fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + Vec2::splat(20.0))]);
            }
            rig.fixture.frame(vec![key_press(Key::R, Modifiers::NONE)]).frame(vec![key_release(Key::Space, Modifiers::NONE)]);
            if drag {
                rig.fixture.frame(vec![pointer::release(at + Vec2::splat(20.0))]).frame(vec![pointer::moved(at)]);
            }
            rig.fixture.settle();
            assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "Space up, from {first:?}, during a drag: {drag}");
            rig.fixture.frame(vec![key_release(Key::R, Modifiers::NONE)]).settle();
            assert_eq!(rig.tool.get(), None, "R up, from {first:?}, during a drag: {drag}");
        }
    }
}

/// With Space and H both holding the Hand, it stays in effect until both are up, whichever goes up first, and follows the
/// modifiers of the key still down: Shift makes Space, and not H, hold Rotate View.
#[trial]
fn the_hand_stays_until_every_key_that_holds_it_is_up() {
    for (up, down, with_shift) in [(Key::Space, Key::H, MomentaryTool::Hand), (Key::H, Key::Space, MomentaryTool::RotateView)] {
        let mut rig = list_above_a_canvas();
        let parse = |keys: &[&str]| keys.iter().map(|key| Binding::parse(key).expect("the trial's key parses")).collect::<Vec<_>>();
        let catalog = AppCatalog::new(Vec::new(), 1)
            .expect("the catalog is valid")
            .replace_defaults(MomentaryCommands::Hand.id(), parse(&["Space", "H"]))
            .replace_defaults(MomentaryCommands::RotateView.id(), parse(&["Shift+Space"]));
        rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
        let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
        rig.fixture.frame(vec![pointer::moved(at)]).settle();
        for key in [Key::Space, Key::H] {
            rig.fixture.frame(vec![key_press(key, Modifiers::NONE)]).settle();
        }
        rig.fixture.frame(vec![key_release(up, Modifiers::NONE)]).settle();
        assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "{up:?} up, {down:?} still down");
        rig.fixture.hold(Modifiers::SHIFT).frame(vec![pointer::moved(at + Vec2::splat(1.0))]).settle();
        assert_eq!(rig.tool.get(), Some(with_shift), "Shift with {down:?} still down");
        rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at)]).settle();
        rig.fixture.frame(vec![key_release(down, Modifiers::NONE)]).settle();
        assert_eq!(rig.tool.get(), None, "both keys up");
    }
}

/// `hand_keys_on_f` with the Hand on Space and H, and Zoom In on Ctrl+Space and Ctrl+H, both held down in that order.
fn zoom_held_by_two_keys() -> (Rig, egui::Pos2) {
    let (mut rig, at) = hand_keys_on_f();
    let parse = |keys: &[&str]| keys.iter().map(|key| Binding::parse(key).expect("the trial's key parses")).collect::<Vec<_>>();
    let catalog = AppCatalog::new(Vec::new(), 2)
        .expect("the catalog is valid")
        .replace_defaults(HandKeys::Screen.id(), parse(&["F"]))
        .replace_defaults(MomentaryCommands::Hand.id(), parse(&["Space", "H"]))
        .replace_defaults(MomentaryCommands::ZoomIn.id(), parse(&["Cmd+Space", "Cmd+H"]));
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let ctrl = held(Mods::CMD);
    for key in [Key::Space, Key::H] {
        rig.fixture.hold(ctrl).frame(vec![key_press(key, ctrl)]).settle();
        assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "{key:?} holds Zoom In");
    }
    (rig, at)
}

/// With Ctrl+Space and Ctrl+H both holding Zoom In, F pressed in the frame that lets go of H and then Ctrl runs the
/// `canvasHand` command: Space, the key still down, holds the Hand by then. During a drag of Zoom In it does not.
#[trial]
fn a_key_pressed_as_one_of_two_holds_goes_up_follows_the_other() {
    for drag in [false, true] {
        let (mut rig, at) = zoom_held_by_two_keys();
        if drag {
            rig.fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + Vec2::splat(20.0))]);
        }
        rig.fixture.hold(Modifiers::NONE);
        let before = vec![key_release(Key::H, held(Mods::CMD)), Event::ModifiersChanged(Modifiers::NONE)];
        let ids = press_f_after(&mut rig, before, Modifiers::NONE);
        let (runs, tool) = if drag { (vec![], MomentaryTool::ZoomIn) } else { (vec![HandKeys::Screen.id()], MomentaryTool::Hand) };
        assert_eq!(ids, runs, "H and Ctrl up, then F, during a drag: {drag}");
        assert_eq!(rig.tool.get(), Some(tool), "Space is still down, during a drag: {drag}");
        rig.fixture.frame(vec![pointer::release(at), key_release(Key::Space, Modifiers::NONE)]).settle();
        assert_eq!(press_f_after(&mut rig, Vec::new(), Modifiers::NONE), Vec::<String>::new(), "F with both keys up");
    }
}

/// A drag of the Hand that Ctrl up made of a held Zoom In keeps the `canvasHand` keys when one of the two keys that hold
/// it goes up during the drag.
#[trial]
fn a_drag_keeps_the_hands_keys_when_one_of_two_holds_goes_up() {
    let (mut rig, at) = zoom_held_by_two_keys();
    rig.fixture.hold(Modifiers::NONE).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Ctrl up is the Hand");
    rig.fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + Vec2::splat(20.0))]);
    let ids = press_f_after(&mut rig, vec![key_release(Key::H, Modifiers::NONE)], Modifiers::NONE);
    assert_eq!(ids, [HandKeys::Screen.id()], "H up, then F in one frame during the drag");
    assert_eq!(press_f_after(&mut rig, Vec::new(), Modifiers::NONE), [HandKeys::Screen.id()], "F later in the drag");
    rig.fixture.frame(vec![pointer::release(at), key_release(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(rig.tool.get(), None, "both keys up");
}

/// A drag of the Hand that Ctrl up made of a held Ctrl+Space keeps the `canvasHand` keys when Ctrl+H, which holds Zoom In
/// too, goes down during the drag and one of the two keys goes up, whichever it is.
#[trial]
fn a_drag_keeps_the_hands_keys_after_another_hold_of_its_command_in_it() {
    for (up, down) in [(Key::H, Key::Space), (Key::Space, Key::H)] {
        let (mut rig, at) = zoom_held_by_two_keys();
        let ctrl = held(Mods::CMD);
        rig.fixture.frame(vec![key_release(Key::H, ctrl)]);
        rig.fixture.hold(Modifiers::NONE).settle();
        assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Ctrl up is the Hand");
        rig.fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + Vec2::splat(20.0))]);
        rig.fixture.hold(ctrl).frame(vec![key_press(Key::H, ctrl)]).frame(vec![key_release(up, ctrl)]);
        rig.fixture.hold(Modifiers::NONE);
        let ids = press_f_after(&mut rig, Vec::new(), Modifiers::NONE);
        assert_eq!(ids, [HandKeys::Screen.id()], "F after Ctrl+H in the drag, {up:?} up");
        rig.fixture.frame(vec![pointer::release(at)]).frame(vec![pointer::moved(at)]).settle();
        assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "{down:?} is still down after the drag");
        rig.fixture.frame(vec![key_release(down, Modifiers::NONE)]).settle();
        assert_eq!(rig.tool.get(), None, "both keys up");
    }
}

/// A Rotate View or a Hand that the app itself puts in effect over a held Space stays when Space repeats and goes up, until
/// the app ends it.
#[trial]
fn a_tool_the_app_fired_outlasts_the_release_of_a_held_key() {
    for command in [MomentaryCommands::RotateView, MomentaryCommands::Hand] {
        let (mut rig, _) = momentary_on(MomentaryCommands::RotateView, &[]);
        let mut root = craft_ui::runtime::env::RootEnv::new();
        root.shortcuts_repeat = true;
        rig.fixture.root(root).settle();
        rig.fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
        rig.set.borrow_mut().fired(command, FirePhase::Press);
        rig.fixture.settle();
        rig.fixture.frame(vec![key_repeat(Key::Space, Modifiers::NONE)]).settle();
        assert_eq!(rig.tool.get(), Some(command.into()), "a repeat of Space keeps the app's {command:?}");
        rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
        assert_eq!(rig.tool.get(), Some(command.into()), "Space up keeps the app's {command:?}");
        rig.set.borrow_mut().fired(command, FirePhase::Release);
        rig.fixture.settle();
        assert_eq!(rig.tool.get(), None, "the app ends its {command:?}");
    }
}

/// Once the app itself puts Rotate View in effect over a held Ctrl+Space, F pressed in the frame that lets go of Ctrl does
/// not run the `canvasHand` command.
#[trial]
fn a_key_pressed_after_the_app_fires_another_tool_is_not_the_hands() {
    let (mut rig, _) = hand_keys_on_f();
    let ctrl = held(Mods::CMD);
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
    rig.set.borrow_mut().fired(MomentaryCommands::RotateView, FirePhase::Press);
    rig.fixture.settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "the app's Rotate View is in effect");
    rig.fixture.hold(Modifiers::NONE);
    let ids = press_f_after(&mut rig, vec![Event::ModifiersChanged(Modifiers::NONE)], Modifiers::NONE);
    assert_eq!(ids, Vec::<String>::new(), "Ctrl up, then F");
    rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// Ends the drag that Zoom In runs: the app cancels it between two frames when `cancel`, else the pointer lets go.
fn end_drag(rig: &mut Rig, at: egui::Pos2, cancel: bool) {
    assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "the drag keeps the Zoom it began with");
    if cancel {
        let canvas = rig.canvas.get().expect("the canvas ran its host");
        let mut set = rig.set.borrow_mut();
        let reply = ToolHost::new().momentary(&mut set).cancel(rig.fixture.ctx(), canvas, &mut Idle, CancelReason::HostChanged);
        assert!(reply.cancelled, "the app ends the drag");
    } else {
        rig.fixture.frame(vec![pointer::release(at)]);
    }
}

/// Once the app itself puts Rotate View in effect during a Ctrl+Space drag, F pressed in the first frame after the drag
/// ends, as Ctrl goes up, does not run the `canvasHand` command, whether the pointer's release or the app ends the drag.
#[trial]
fn a_key_pressed_right_after_a_drag_the_app_fired_another_tool_in_is_not_the_hands() {
    for cancel in [false, true] {
        let (mut rig, at) = hand_keys_on_f();
        let ctrl = held(Mods::CMD);
        rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
        rig.fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + Vec2::splat(20.0))]);
        rig.set.borrow_mut().fired(MomentaryCommands::RotateView, FirePhase::Press);
        rig.fixture.frame(vec![pointer::moved(at + Vec2::splat(40.0))]);
        end_drag(&mut rig, at, cancel);
        rig.fixture.hold(Modifiers::NONE);
        let ids = press_f_after(&mut rig, vec![Event::ModifiersChanged(Modifiers::NONE)], Modifiers::NONE);
        assert_eq!(ids, Vec::<String>::new(), "Ctrl up, then F, the app ended the drag: {cancel}");
        assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "the app's Rotate View is in effect after the drag");
        rig.fixture.frame(vec![pointer::release(at), key_release(Key::Space, Modifiers::NONE)]).settle();
    }
}

/// The modifiers changed during a drag count for a key pressed in the first frame after it: with Rotate View on
/// Shift+Space, Ctrl let go and Shift added during a Ctrl+Space drag make the hold Rotate View, which an unbound Alt added
/// in that frame keeps, so Shift+Alt+F does not run the `canvasHand` command.
#[trial]
fn a_key_pressed_right_after_a_drag_follows_the_modifiers_changed_in_it() {
    for cancel in [false, true] {
        let (mut rig, at) = hand_keys_on_f();
        let parse = |key: &str| vec![Binding::parse(key).expect("the trial's key parses")];
        let catalog = AppCatalog::new(Vec::new(), 2)
            .expect("the catalog is valid")
            .replace_defaults(HandKeys::Screen.id(), parse("Shift+Alt+F"))
            .replace_defaults(MomentaryCommands::RotateView.id(), parse("Shift+Space"));
        rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
        let ctrl = held(Mods::CMD);
        rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
        rig.fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + Vec2::splat(20.0))]);
        rig.fixture.hold(Modifiers::SHIFT).frame(vec![pointer::moved(at + Vec2::splat(40.0))]);
        end_drag(&mut rig, at, cancel);
        let both = Modifiers::SHIFT | Modifiers::ALT;
        rig.fixture.hold(both);
        let ids = press_f_after(&mut rig, vec![Event::ModifiersChanged(both)], both);
        assert_eq!(ids, Vec::<String>::new(), "Alt added, then Shift+Alt+F, the app ended the drag: {cancel}");
        assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "Alt added keeps Rotate View");
        rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::release(at), key_release(Key::Space, Modifiers::NONE)]).settle();
    }
}

/// A drag of the Hand that Ctrl up made of a held Ctrl+Space keeps the `canvasHand` keys when R, which holds Rotate View,
/// goes down during it. Once the drag ends, Rotate View is in effect and F does not run.
#[trial]
fn a_drag_keeps_the_hands_keys_when_another_hold_starts() {
    let (mut rig, at) = hand_keys_on_f();
    let parse = |key: &str| vec![Binding::parse(key).expect("the trial's key parses")];
    let catalog = AppCatalog::new(Vec::new(), 2)
        .expect("the catalog is valid")
        .replace_defaults(HandKeys::Screen.id(), parse("F"))
        .replace_defaults(MomentaryCommands::RotateView.id(), parse("R"));
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let ctrl = held(Mods::CMD);
    rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
    rig.fixture.hold(Modifiers::NONE).settle();
    rig.fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + Vec2::splat(20.0))]);
    let ids = press_f_after(&mut rig, vec![key_press(Key::R, Modifiers::NONE)], Modifiers::NONE);
    assert_eq!(ids, [HandKeys::Screen.id()], "R, then F in one frame during the drag");
    let ids = press_f_after(&mut rig, Vec::new(), Modifiers::NONE);
    assert_eq!(ids, [HandKeys::Screen.id()], "F later in the drag");
    rig.fixture.frame(vec![pointer::release(at + Vec2::splat(20.0))]).frame(vec![pointer::moved(at)]).settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "R holds Rotate View after the drag");
    assert_eq!(press_f_after(&mut rig, Vec::new(), Modifiers::NONE), Vec::<String>::new(), "F after the drag");
    for key in [Key::R, Key::Space] {
        rig.fixture.frame(vec![key_release(key, Modifiers::NONE)]).settle();
    }
}

/// Once the canvas runs no momentary set, a held Ctrl+Space whose Ctrl goes up, then or before, does not give F to the
/// `canvasHand` command: no Hand is in effect.
#[trial]
fn a_key_pressed_after_the_canvas_drops_its_momentary_set_is_not_the_hands() {
    for (host, hand_first) in [(Host::WithoutSet, false), (Host::WithoutSet, true), (Host::Absent, false), (Host::Absent, true)] {
        let (mut rig, _) = hand_keys_on_f();
        let ctrl = held(Mods::CMD);
        rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
        assert_eq!(rig.tool.get(), Some(MomentaryTool::ZoomIn), "Ctrl+Space is Zoom In");
        if hand_first {
            rig.fixture.hold(Modifiers::NONE).settle();
            assert_eq!(rig.tool.get(), Some(MomentaryTool::Hand), "Ctrl up is the Hand");
        }
        rig.host.set(host);
        rig.fixture.settle();
        rig.fixture.hold(Modifiers::NONE);
        let ids = press_f_after(&mut rig, vec![Event::ModifiersChanged(Modifiers::NONE)], Modifiers::NONE);
        assert_eq!(ids, Vec::<String>::new(), "{host:?}: Ctrl up, then F, the hold the Hand before: {hand_first}");
        rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    }
}

/// During a drag that began with Zoom In, F pressed in the frame that lets go of Ctrl does not run the `canvasHand`
/// command, in the first frame after the press or a later one: the drag keeps its tool.
#[trial]
fn a_key_pressed_as_the_modifier_goes_up_during_a_drag_keeps_the_drags_tool() {
    for moves in [0u8, 2] {
        let (mut rig, at) = hand_keys_on_f();
        let ctrl = held(Mods::CMD);
        rig.fixture.hold(ctrl).frame(vec![key_press(Key::Space, ctrl)]).settle();
        rig.fixture.frame_held(vec![pointer::press(at)]);
        for step in 0..moves {
            rig.fixture.frame(vec![pointer::moved(at + Vec2::splat(20.0 + f32::from(step)))]);
        }
        rig.fixture.hold(Modifiers::NONE);
        let ids = press_f_after(&mut rig, vec![Event::ModifiersChanged(Modifiers::NONE)], Modifiers::NONE);
        assert_eq!(ids, Vec::<String>::new(), "Ctrl up, then F, {moves} moves into the drag");
        rig.fixture.frame(vec![pointer::release(at)]).settle();
        rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    }
}

/// A `canvasHand` command on the keys that hold the tools does not change the tool: with one on Space, the Hand that Ctrl
/// up leaves stays the Hand in every later pass, and with one on Rotate View's Shift+Space, Shift added to a held Space
/// is Rotate View.
#[trial]
fn a_canvas_hand_command_on_the_held_chord_keeps_the_tool_in_every_pass() {
    let cases = [
        ("Space", held(Mods::CMD), Modifiers::NONE, MomentaryTool::Hand),
        ("Shift+Space", Modifiers::NONE, Modifiers::SHIFT, MomentaryTool::RotateView),
    ];
    for (binding, pressed, then, tool) in cases {
        let mut rig = list_above_a_canvas();
        let parse = |binding: &str| vec![Binding::parse(binding).expect("the trial's chord parses")];
        let catalog = AppCatalog::new(Vec::new(), 1)
            .expect("the catalog is valid")
            .replace_defaults(MomentaryCommands::RotateView.id(), parse("Shift+Space"))
            .replace_defaults(HandKeys::Screen.id(), parse(binding));
        rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
        let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
        rig.fixture.frame(vec![pointer::moved(at)]).settle();
        rig.fixture.hold(pressed).frame(vec![key_press(Key::Space, pressed)]).settle();
        rig.fixture.hold(then);
        let shown: Vec<_> = (0..6)
            .map(|_| {
                rig.fixture.frame(Vec::new());
                rig.tool.get()
            })
            .collect();
        assert_eq!(shown, [Some(tool); 6], "{binding} bound: the tool of each pass after the modifiers change");
        rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
        assert_eq!(rig.tool.get(), None, "{binding} bound: letting go of Space ends the tool");
    }
}

/// With repeats on and a list row focused, Ctrl added to a Space that holds the Hand: the key's repeats run neither the
/// app's command on Ctrl+Space nor the list's toggle, and the hold stays the Hand's.
#[trial]
fn repeats_of_a_held_space_run_no_command_of_the_chord_an_added_ctrl_makes() {
    let mut rig = list_above_a_canvas();
    let mut root = craft_ui::runtime::env::RootEnv::new();
    root.shortcuts_repeat = true;
    rig.fixture.root(root);
    let ctrl_space = Binding::parse("Cmd+Space").expect("the trial's chord parses");
    let def = CommandDef::new("app.peek", "Peek", Scope::app()).with_default(ctrl_space);
    let catalog = AppCatalog::new(vec![def], 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::ZoomIn.id(), Vec::new());
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let row = rig.fixture.by_label("Row 1").expect("the row shows");
    rig.fixture.click(&row).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture.frame(vec![key_press(Key::Space, Modifiers::NONE), text(" ")]).settle();
    assert_eq!(rig.set.borrow().held(), Some(MomentaryCommands::Hand), "Space holds the Hand");
    fired(&rig);
    rig.fixture.hold(ctrl);
    for _ in 0..2 {
        rig.fixture.frame(vec![key_repeat(Key::Space, ctrl)]);
    }
    assert_eq!(fired(&rig), Vec::<String>::new(), "the repeats run no app command");
    assert_eq!(rig.selection.borrow().items, vec![1], "the repeats leave the list's selection");
    assert_eq!(rig.set.borrow().held(), Some(MomentaryCommands::Hand), "the hold is still the Hand's");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// With repeats on, the repeats of a double press of Space that holds Rotate View leave it held: they do not fire the
/// Hand, the command of Space alone.
#[trial]
fn repeats_of_a_double_press_keep_its_tool() {
    let mut rig = list_above_a_canvas();
    let mut root = craft_ui::runtime::env::RootEnv::new();
    root.shortcuts_repeat = true;
    rig.fixture.root(root);
    let double_space = Binding::parse("Space Space").expect("the trial's double press parses");
    let catalog =
        AppCatalog::new(Vec::new(), 1).expect("the catalog is valid").replace_defaults(MomentaryCommands::RotateView.id(), vec![double_space]);
    rig.fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let at = rig.fixture.by_role(craft_ui::runtime::access::Role::CANVAS)[0].rect.center();
    rig.fixture.frame(vec![pointer::moved(at)]).settle();
    rig.fixture
        .frame(vec![key_press(Key::Space, Modifiers::NONE)])
        .frame(vec![key_release(Key::Space, Modifiers::NONE)])
        .frame(vec![key_press(Key::Space, Modifiers::NONE)])
        .frame(vec![key_repeat(Key::Space, Modifiers::NONE)])
        .settle();
    assert_eq!(rig.tool.get(), Some(MomentaryTool::RotateView), "the repeat leaves Rotate View in effect");
    rig.fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(rig.tool.get(), None, "letting go of Space ends Rotate View");
}

/// A Paste that no component takes reaches the app's shortcuts between two presses of Ctrl+Space and ends their pair:
/// the second press holds the canvas's Zoom In and leaves the list's selection.
#[trial]
fn a_paste_before_the_second_ctrl_space_ends_the_double_press() {
    let mut rig = after_one_ctrl_space_with_an_app_double(true);
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![Event::Paste("x".to_owned()), key_press(Key::Space, ctrl)]).settle();
    assert_eq!(rig.set.borrow().held(), Some(MomentaryCommands::ZoomIn), "the second Ctrl+Space holds Zoom In");
    assert_eq!(rig.selection.borrow().items, vec![1], "the second Ctrl+Space leaves the list's selection");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// A letter the list takes as type-ahead between two presses of Ctrl+Space does not reach the app's shortcuts, so the
/// pair stands: the second press stays with the list and the app's double press does not run.
#[trial]
fn a_letter_the_list_takes_leaves_the_double_press_pair() {
    let mut rig = after_one_ctrl_space_with_an_app_double(true);
    let ctrl = held(Mods::CMD);
    fired(&rig);
    rig.fixture.frame(vec![key_press(Key::Z, Modifiers::NONE), text("z"), key_press(Key::Space, ctrl)]);
    assert_eq!(fired(&rig), Vec::<String>::new(), "the app's double press does not run");
    rig.fixture.settle();
    assert!(rig.selection.borrow().items.is_empty(), "the second Ctrl+Space toggles the lead row out");
    assert_eq!(rig.set.borrow().held(), None, "the second Ctrl+Space starts no canvas hold");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// A disabled app command on a double press of Ctrl+Space leaves the second press to the canvas's Zoom In.
#[trial]
fn a_second_ctrl_space_holds_zoom_in_despite_a_disabled_app_double_press() {
    let mut rig = after_one_ctrl_space_with_an_app_double(false);
    let ctrl = held(Mods::CMD);
    rig.fixture.frame(vec![key_press(Key::Space, ctrl)]).settle();
    assert_eq!(rig.set.borrow().held(), Some(MomentaryCommands::ZoomIn), "the second Ctrl+Space holds Zoom In");
    assert_eq!(rig.selection.borrow().items, vec![1], "the second Ctrl+Space leaves the list's selection");
    rig.fixture.hold(Modifiers::NONE).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}
