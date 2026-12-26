//! `Canvas::editor`: the canvas's editor part holds key focus and the input method, and hands the pass's inputs to the
//! body through its `ToolPass`.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, EditCommand, EditorInput, Proposal, TextPos};
use craft_ui::buttons::Button;
use craft_ui::canvas::{Canvas, tool_pass};
use craft_ui::contract::{Bind, EditorStep, Show as _, ShowContainer as _};
use craft_ui::primitives::{EditorPurpose, EditorState};
use craft_ui::runtime::access::Role;
use craft_ui::runtime::commands::{
    AppCatalog, Binding, CommandDef, CommandInput, CommandRef, CommandState, EditCommands, Platform, QuitCommand, Scope, ToolWindowCommand,
    TypingRule, resolve,
};
use craft_ui::runtime::focus::{self, EditSet};
use craft_ui::runtime::frame;
use craft_ui::testing::focus::egui_focused;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Event, Id, ImeEvent, Key, Modifiers, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The page the canvas shows, in document units.
const PAGE: Size = Size::new(400.0, 300.0);

/// The fixture's room, the canvas's whole rect, in points.
const ROOM: Vec2 = Vec2::new(400.0, 300.0);

/// Where the body reports its caret, from the canvas's top left corner, in points.
const CARET: Vec2 = Vec2::new(40.0, 30.0);

/// What the trial's canvas reported: the inputs its body read, in order; whether its measuring run published a pass to
/// the body (`None` before one ran); the caret the body last reported; and the canvas's id.
#[derive(Default)]
struct Seen {
    inputs: RefCell<Vec<EditorInput>>,
    measured: Cell<Option<bool>>,
    caret: Cell<Option<Rect>>,
    id: Cell<Option<Id>>,
}

fn canvas<'a>(view: CanvasView) -> Canvas<'a> {
    Canvas::new("Page").document(PAGE).editor(EditorPurpose::Text).view(view)
}

#[trial]
fn a_canvas_editor_takes_focus_on_a_background_press_and_hands_its_inputs_to_the_tool_in_order() {
    let seen = Rc::new(Seen::default());
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(PAGE.width / 2.0, PAGE.height / 2.0), 1.0);
        // A measuring run of the same canvas, as a parent that sizes its children runs one before it shows them.
        let mut measured = canvas(view);
        let _ = measured.measure_in(ui, Proposal::Ideal, |_, body| shown.measured.set(Some(tool_pass(&body.env).is_some())));
        let output = canvas(view).show_at(ui, room, |ui, body| {
            let Some(pass) = tool_pass(&body.env) else { return };
            shown.inputs.borrow_mut().extend(pass.editor_input.iter().cloned());
            if let Some(editor) = &pass.editor {
                let caret = Rect::from_min_size(body.rect.min + CARET, Vec2::new(0.0, 16.0));
                editor.report(ui.ctx(), EditorState::new(caret, &[], TextPos::new(0, 0)));
                shown.caret.set(Some(caret));
            }
        });
        shown.id.set(Some(output.output.response.id));
    });
    fixture.room(ROOM);
    fixture.settle();
    assert_eq!(seen.measured.get(), Some(false), "a measuring run publishes no pass to the body");

    fixture.click_at((ROOM / 2.0).to_pos2());
    let canvas_id = seen.id.get().expect("the canvas showed");
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(canvas_id), "the background press focuses the canvas");
    let widget = egui_focused(fixture.ctx()).expect("a widget holds key focus");
    assert_ne!(widget, canvas_id, "the editor part's widget holds it, not the canvas's own");
    let ime = fixture.ime().expect("the focused editor owns the input method").clone();
    assert_eq!(ime.owner, widget, "the input-method owner is the editor part's widget");
    let caret = seen.caret.get().expect("the body reported through the pass's editor");
    assert_eq!(ime.caret, caret, "the report through `pass.editor` reaches the input-method note");

    seen.inputs.borrow_mut().clear();
    fixture.frame(vec![Event::Text("ab".into())]);
    fixture.key(Key::ArrowLeft, Modifiers::NONE);
    fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: "k".to_owned(), active_range_chars: None })]);
    let inputs = seen.inputs.take();
    assert!(
        matches!(
            inputs.as_slice(),
            [EditorInput::Text(text), EditorInput::Move(..), EditorInput::Preedit { text: composing, .. }]
                if &**text == "ab" && &**composing == "k"
        ),
        "typed text, a move and a composition reach the body's pass in the order typed, once each: {inputs:?}"
    );
}

/// One pass's editor inputs and pasted text, as the body read them from its `ToolPass`.
type PassPaste = (Vec<EditorInput>, Option<String>);

/// A paste event's text reaches the body with the editor part's paste in that pass's `ToolPass`, and in no later pass:
/// the framework takes the event out of egui's input, and the body can't read the installed clipboard where it can't
/// be opened.
#[trial]
fn a_paste_events_text_reaches_the_body_with_the_editors_paste() {
    let seen: Rc<RefCell<Vec<PassPaste>>> = Rc::default();
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(PAGE.width / 2.0, PAGE.height / 2.0), 1.0);
        let _ = canvas(view).show_at(ui, room, |_, body| {
            let Some(pass) = tool_pass(&body.env) else { return };
            shown.borrow_mut().push((pass.editor_input.to_vec(), pass.pasted.as_deref().map(str::to_owned)));
        });
    });
    fixture.room(ROOM);
    fixture.settle();
    fixture.click_at((ROOM / 2.0).to_pos2());
    seen.borrow_mut().clear();
    fixture.frame(vec![Event::Paste("from the platform".into())]);
    fixture.frame(vec![]);
    let passes = seen.take();
    let pasted: Vec<&PassPaste> = passes.iter().filter(|(_, text)| text.is_some()).collect();
    assert!(!pasted.is_empty(), "a pass carries the paste's text: {passes:?}");
    for (inputs, text) in &pasted {
        assert_eq!(text.as_deref(), Some("from the platform"));
        assert!(inputs.iter().any(|input| matches!(input, EditorInput::Edit(EditCommand::Paste))), "with the editor's paste: {inputs:?}");
    }
    assert!(passes.last().is_some_and(|(_, text)| text.is_none()), "a later pass carries none: {passes:?}");
}

/// Guards `EditorHandle::report` for an editor whose view describes its text (a page editor): its report has no lines,
/// so its caret reaches the input method and no empty text is announced on the canvas's node.
#[trial]
fn an_editor_report_with_no_lines_reaches_the_input_method_and_publishes_no_text() {
    let id: Rc<Cell<Option<Id>>> = Rc::default();
    let shown = Rc::clone(&id);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(PAGE.width / 2.0, PAGE.height / 2.0), 1.0);
        let output = canvas(view).show_at(ui, room, |ui, body| {
            let Some(pass) = tool_pass(&body.env) else { return };
            if let Some(editor) = &pass.editor {
                let caret = Rect::from_min_size(body.rect.min + CARET, Vec2::new(0.0, 16.0));
                editor.report(ui.ctx(), EditorState::new(caret, &[], TextPos::new(0, 0)));
            }
        });
        shown.set(Some(output.output.response.id));
    });
    fixture.room(ROOM);
    fixture.settle();
    fixture.click_at((ROOM / 2.0).to_pos2());
    let canvas_id = id.get().expect("the canvas showed");
    assert!(fixture.ime().is_some_and(|ime| ime.caret.is_finite()), "the caret reaches the input method");
    assert_ne!(fixture.tree().value(canvas_id), Some(""), "no empty text is announced on the canvas");
    assert_eq!(fixture.tree().text_selection(canvas_id), None, "and no caret in it");
}

/// Guards `focus::has` on a canvas: its editor part's widget holds egui focus under its own id, so a query of egui
/// focus by the canvas's id would answer no while the canvas has focus.
#[trial]
fn focus_has_answers_for_a_canvas_whose_editor_part_holds_focus() {
    let ids: Rc<Cell<Option<(Id, Id)>>> = Rc::default();
    let shown = Rc::clone(&ids);
    let mut fixture = Fixture::new(move |ui| {
        let mut notes = String::new();
        let field = TextField::new("Notes", Bind::bound(&mut notes)).show(ui).response;
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(PAGE.width / 2.0, PAGE.height / 2.0), 1.0);
        let output = canvas(view).show_at(ui, room, |_, _| {});
        shown.set(Some((output.output.response.id, field.id)));
    });
    fixture.room(ROOM);
    fixture.settle();
    let (canvas_id, field_id) = ids.get().expect("the canvas and the field showed");
    assert!(!focus::has(fixture.ctx(), canvas_id), "nothing has focus yet");

    let canvas_rect = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").rect;
    fixture.click_at(canvas_rect.center());
    assert!(focus::has(fixture.ctx(), canvas_id), "the canvas has focus while its editor part holds it");
    assert!(!focus::has(fixture.ctx(), field_id), "the field does not");

    let field_rect = fixture.by_role(Role::TEXT_INPUT).into_iter().next().expect("the field").rect;
    fixture.click_at(field_rect.center());
    assert!(focus::has(fixture.ctx(), field_id), "a click on the field moves focus there");
    assert!(!focus::has(fixture.ctx(), canvas_id), "and the canvas has it no more");
}

/// Guards `Canvas::inactive_edits` with an editor part: inactive Cut stays owned by the editor and resolves disabled
/// (even when the app's Cut is enabled), inactive Undo and Redo fall through to app command states and fire the app
/// command while keeping canvas focus, and a separate text field resolves Cut from its own selection independently.
#[trial]
fn inactive_edits_disable_cut_and_let_undo_and_redo_fall_through_to_app_state() {
    let inactive = Rc::new(Cell::new(EditSet::NONE.with(EditCommand::Cut).with(EditCommand::Undo).with(EditCommand::Redo)));
    let text = Rc::new(RefCell::new("hello".to_owned()));
    let ids: Rc<Cell<Option<(Id, Id, Id)>>> = Rc::default();
    let (held_inactive, held_text, shown_ids) = (Rc::clone(&inactive), Rc::clone(&text), Rc::clone(&ids));
    let mut fixture = Fixture::new(move |ui| {
        let cut = Button::command(EditCommands::Cut).show(ui).id;
        let undo = Button::command(EditCommands::Undo).show(ui).id;
        let _ = TextField::new("Notes", Bind::bound(&mut *held_text.borrow_mut())).show(ui);
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(PAGE.width / 2.0, PAGE.height / 2.0), 1.0);
        let output = canvas(view).inactive_edits(held_inactive.get()).show_at(ui, room, |_, _| {});
        shown_ids.set(Some((output.output.response.id, cut, undo)));
    });
    fixture.command_state(EditCommands::Cut, CommandState::new().enabled(true));
    fixture.command_state(EditCommands::Undo, CommandState::new().enabled(false));
    fixture.command_state(EditCommands::Redo, CommandState::new().enabled(false));
    fixture.room(ROOM);
    fixture.settle();

    let (canvas_id, cut_id, undo_id) = ids.get().expect("the canvas and buttons showed");
    let canvas_rect = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").rect;
    fixture.click_at(canvas_rect.center());
    fixture.settle();
    assert!(focus::has(fixture.ctx(), canvas_id), "the canvas has focus");

    assert!(!resolve(fixture.ctx(), EditCommands::Cut).enabled, "inactive Cut resolves disabled despite app Cut state");
    assert!(fixture.tree().is_disabled(cut_id), "the Cut button reflects the inactive editor command");
    assert!(!resolve(fixture.ctx(), EditCommands::Undo).enabled, "inactive Undo falls through to disabled app state");
    assert!(!resolve(fixture.ctx(), EditCommands::Redo).enabled, "inactive Redo falls through to disabled app state");
    assert!(fixture.tree().is_disabled(undo_id), "the Undo button is disabled while app Undo is disabled");

    fixture.command_state(EditCommands::Undo, CommandState::new().enabled(true));
    fixture.command_state(EditCommands::Redo, CommandState::new().enabled(true));
    fixture.settle();
    assert!(resolve(fixture.ctx(), EditCommands::Undo).enabled, "inactive Undo follows enabled app state");
    assert!(resolve(fixture.ctx(), EditCommands::Redo).enabled, "inactive Redo follows enabled app state");
    assert!(!fixture.tree().is_disabled(undo_id), "the Undo button enables with app Undo");

    frame::take_output(fixture.ctx());
    let undo_node = fixture.by_label("Undo").expect("the Undo button shows");
    fixture.click(&undo_node);
    fixture.settle();
    let undo_ref = CommandRef::from(EditCommands::Undo).id;
    let fired: Vec<String> = frame::take_output(fixture.ctx()).fired.into_iter().map(|entry| entry.command.id).collect();
    assert!(fired.contains(&undo_ref), "clicking Undo while inactive on the editor fires the app command: {fired:?}");
    assert!(focus::has(fixture.ctx(), canvas_id), "the Undo button press keeps focus on the canvas");

    inactive.set(EditSet::NONE.with(EditCommand::Undo).with(EditCommand::Redo));
    // The canvas shows the new option in the first frame; the Cut button, shown before it, reads the resolved command a
    // frame later. Nothing asks for that frame (the option is not an input), so the test draws it.
    fixture.frame(Vec::new());
    fixture.settle();
    assert!(resolve(fixture.ctx(), EditCommands::Cut).enabled, "removing Cut from inactive_edits enables Cut");
    assert!(!fixture.tree().is_disabled(cut_id), "the Cut button enables once Cut is active on the editor");

    let field_rect = fixture.by_role(Role::TEXT_INPUT).into_iter().next().expect("the field").rect;
    fixture.click_at(field_rect.center());
    fixture.settle();
    assert!(!resolve(fixture.ctx(), EditCommands::Cut).enabled, "a focused TextField with no selection disables Cut independently");
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.settle();
    assert!(resolve(fixture.ctx(), EditCommands::Cut).enabled, "selecting text in the TextField enables Cut independently");
}

/// Under a typing rule that fires nothing while typing (`AllWait`), a canvas editor that lets command keys through
/// (`Canvas::editor_command_keys`) leaves a Cmd chord and a function key to the app's commands while it has the keys,
/// and a plain key bound to a command stays its typing; without it none of them fires. Guards a type tool whose app ran
/// its commands while typing.
#[trial]
fn a_canvas_editor_that_lets_command_keys_through_runs_them_while_typing() {
    const ALIGN: &str = "canvasTrial.alignRight";
    const ACTION: &str = "canvasTrial.action";
    const TOOL: &str = "canvasTrial.tool";
    for through in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let view = CanvasView::new(room, Point::new(PAGE.width / 2.0, PAGE.height / 2.0), 1.0);
            let _ = canvas(view).editor_command_keys(through).show_at(ui, room, |_, _| {});
        });
        fixture.os(Platform::Linux);
        let def =
            |id: &str, chord: &str| CommandDef::new(id, id, Scope::app()).with_default(Binding::parse(chord).expect("the trial's chord parses"));
        let catalog = AppCatalog::new(vec![def(ALIGN, "Cmd+Shift+R"), def(ACTION, "F7"), def(TOOL, "P")], 1)
            .expect("the trial's catalog is valid")
            .typing_rule(TypingRule::AllWait);
        fixture.commands(CommandInput::new().catalog(catalog));
        fixture.room(ROOM);
        fixture.settle();
        fixture.click_at((ROOM / 2.0).to_pos2());
        fixture.settle();
        frame::take_output(fixture.ctx());
        fixture.key(Key::R, Modifiers::COMMAND | Modifiers::SHIFT);
        fixture.key(Key::F7, Modifiers::NONE);
        fixture.key(Key::P, Modifiers::NONE);
        fixture.settle();
        let fired: Vec<String> =
            frame::take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).filter(|id| id.starts_with("canvasTrial.")).collect();
        let expected: Vec<String> = if through { vec![ALIGN.to_owned(), ACTION.to_owned()] } else { Vec::new() };
        assert_eq!(fired, expected, "command keys let through: {through}");
    }
}

/// Guards `ToolPass::editor_steps`: key-fired `Scope::app()` shortcuts arrive interleaved with `EditorInput` in
/// exact event arrival order, and taken app commands are omitted from `FrameOutput::fired` while `ToolPass::editor_input`
/// remains intact.
#[trial]
fn tool_pass_editor_steps_interleaves_app_shortcuts_and_inputs_in_event_order() {
    const CLOSE: &str = "canvasTrial.close";
    const BOLD: &str = "canvasTrial.bold";
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen_editor_input: Rc<RefCell<Vec<EditorInput>>> = Rc::default();
    let (log_ref, input_ref) = (Rc::clone(&log), Rc::clone(&seen_editor_input));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(PAGE.width / 2.0, PAGE.height / 2.0), 1.0);
        let _ = canvas(view).show_at(ui, room, |ui, body| {
            let Some(pass) = tool_pass(&body.env) else { return };
            input_ref.borrow_mut().extend(pass.editor_input.iter().cloned());
            for step in pass.editor_steps(ui.ctx()) {
                match step {
                    EditorStep::Input(EditorInput::Text(text)) => log_ref.borrow_mut().push(format!("text:{text}")),
                    EditorStep::Command(cmd, _) => {
                        log_ref.borrow_mut().push(format!("cmd:{}", cmd.id));
                        if cmd.id == CLOSE {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        });
    });
    fixture.os(Platform::Linux);
    let def = |id: &str, chord: &str| CommandDef::new(id, id, Scope::app()).with_default(Binding::parse(chord).expect("valid chord"));
    let catalog = AppCatalog::new(vec![def(CLOSE, "Cmd+W"), def(BOLD, "Cmd+B")], 1).expect("valid catalog").typing_rule(TypingRule::PlainKeysWait);
    fixture.commands(CommandInput::new().catalog(catalog));
    fixture.room(ROOM);
    fixture.settle();
    fixture.click_at((ROOM / 2.0).to_pos2());
    fixture.settle();
    frame::take_output(fixture.ctx());

    // 1. Shortcut before text in the same frame: CLOSE runs first and stops "x" from being applied.
    log.borrow_mut().clear();
    seen_editor_input.borrow_mut().clear();
    fixture.frame(vec![
        Event::Key { key: Key::W, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND },
        Event::Text("x".into()),
    ]);
    assert_eq!(*log.borrow(), vec!["cmd:canvasTrial.close"]);
    assert!(
        matches!(seen_editor_input.borrow().as_slice(), [EditorInput::Text(t)] if &**t == "x"),
        "ToolPass::editor_input still exposes the pass's inputs: {:?}",
        *seen_editor_input.borrow()
    );
    assert!(
        frame::take_output(fixture.ctx()).fired.into_iter().all(|f| f.command.id != CLOSE),
        "taken shortcut must not re-fire in FrameOutput::fired"
    );
    fixture.frame(vec![Event::Key { key: Key::W, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }]);

    // 2. Typing before AND after CLOSE in the same frame: "a" runs before CLOSE, "x" after it is dropped.
    log.borrow_mut().clear();
    fixture.frame(vec![
        Event::Text("a".into()),
        Event::Key { key: Key::W, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND },
        Event::Text("x".into()),
    ]);
    assert_eq!(*log.borrow(), vec!["text:a", "cmd:canvasTrial.close"]);
    frame::take_output(fixture.ctx());

    // 3. Formatting shortcut before text in the same frame: BOLD runs before "z".
    log.borrow_mut().clear();
    fixture.frame(vec![
        Event::Key { key: Key::B, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND },
        Event::Text("z".into()),
    ]);
    assert_eq!(*log.borrow(), vec!["cmd:canvasTrial.bold", "text:z"]);
    frame::take_output(fixture.ctx());
}

/// Guards `ToolPass::editor_steps` boundaries: an unfocused canvas takes no app shortcuts, non-key fires
/// (button clicks) remain in `FrameOutput::fired`, and `ToolWindowCommand` and `QuitCommand` remain in
/// `FrameOutput::fired`.
#[trial]
fn tool_pass_editor_steps_leaves_unfocused_non_key_and_quit_commands_in_frame_output() {
    const CLOSE: &str = "canvasTrial.close";
    const BOLD: &str = "canvasTrial.bold";
    let steps_seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let steps_ref = Rc::clone(&steps_seen);
    let notes = Rc::new(RefCell::new(String::new()));
    let notes_ref = Rc::clone(&notes);
    let mut fixture = Fixture::new(move |ui| {
        let _ = Button::command(CommandRef::new(BOLD)).show(ui);
        let _ = TextField::new("Notes", Bind::bound(&mut *notes_ref.borrow_mut())).show(ui);
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(PAGE.width / 2.0, PAGE.height / 2.0), 1.0);
        let _ = canvas(view).show_at(ui, room, |ui, body| {
            let Some(pass) = tool_pass(&body.env) else { return };
            for step in pass.editor_steps(ui.ctx()) {
                match step {
                    EditorStep::Input(EditorInput::Text(t)) => steps_ref.borrow_mut().push(format!("text:{t}")),
                    EditorStep::Command(cmd, _) => steps_ref.borrow_mut().push(format!("cmd:{}", cmd.id)),
                    _ => {}
                }
            }
        });
    });
    fixture.os(Platform::Linux);
    let def = |id: &str, chord: &str| CommandDef::new(id, id, Scope::app()).with_default(Binding::parse(chord).expect("valid chord"));
    let catalog = AppCatalog::new(vec![def(CLOSE, "Cmd+W"), def(BOLD, "Cmd+B")], 1).expect("valid catalog").typing_rule(TypingRule::PlainKeysWait);
    fixture.commands(CommandInput::new().catalog(catalog));
    fixture.room(ROOM);
    fixture.settle();

    // Unfocused canvas: TextField holds focus, so Mod+W stays in FrameOutput::fired.
    let field_rect = fixture.by_role(Role::TEXT_INPUT).into_iter().next().expect("the field").rect;
    fixture.click_at(field_rect.center());
    fixture.settle();
    frame::take_output(fixture.ctx());
    steps_seen.borrow_mut().clear();
    fixture.key(Key::W, Modifiers::COMMAND);
    assert!(steps_seen.borrow().is_empty(), "unfocused canvas must not drain app shortcuts");
    let fired: Vec<String> = frame::take_output(fixture.ctx()).fired.into_iter().map(|f| f.command.id).collect();
    assert_eq!(fired, vec![CLOSE.to_owned()], "unfocused Mod+W stays in FrameOutput::fired");

    // Focused canvas + button click (non-key): BOLD stays in FrameOutput::fired.
    let canvas_rect = fixture.by_role(Role::CANVAS).into_iter().next().expect("the canvas").rect;
    fixture.click_at(canvas_rect.center());
    fixture.settle();
    frame::take_output(fixture.ctx());
    steps_seen.borrow_mut().clear();
    let bold_btn = fixture.by_label(BOLD).expect("the Bold button");
    fixture.click(&bold_btn);
    fixture.settle();
    assert!(steps_seen.borrow().is_empty(), "pointer-fired app commands are not taken by editor_steps");
    let fired: Vec<String> = frame::take_output(fixture.ctx()).fired.into_iter().map(|f| f.command.id).collect();
    assert_eq!(fired, vec![BOLD.to_owned()], "button click stays in FrameOutput::fired");

    // Focused canvas + Next Tool Window (Ctrl+F6): it stays in FrameOutput::fired, where take_output moves the window
    // focus.
    fixture.click_at(canvas_rect.center());
    fixture.settle();
    frame::take_output(fixture.ctx());
    steps_seen.borrow_mut().clear();
    fixture.frame(vec![
        Event::Key { key: Key::F6, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::CTRL },
        Event::Text("x".into()),
    ]);
    assert_eq!(*steps_seen.borrow(), vec!["text:x"]);
    let fired: Vec<String> = frame::take_output(fixture.ctx()).fired.into_iter().map(|f| f.command.id).collect();
    assert_eq!(fired, vec![CommandRef::from(ToolWindowCommand::NextToolWindow).id], "Next Tool Window stays in FrameOutput::fired");

    // Focused canvas + QuitCommand (Cmd+Q): QuitCommand stays in FrameOutput::fired for take_output.
    fixture.click_at(canvas_rect.center());
    fixture.settle();
    frame::take_output(fixture.ctx());
    steps_seen.borrow_mut().clear();
    fixture.frame(vec![
        Event::Key { key: Key::Q, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND },
        Event::Text("y".into()),
    ]);
    assert_eq!(*steps_seen.borrow(), vec!["text:y"]);
    let fired: Vec<String> = frame::take_output(fixture.ctx()).fired.into_iter().map(|f| f.command.id).collect();
    assert_eq!(fired, vec![CommandRef::from(QuitCommand::Quit).id], "QuitCommand stays in FrameOutput::fired");
}

/// Guards that when a focused editor has no Undo/Redo history and a key-fired Undo falls through to `Scope::app()`,
/// it retains the key event's place and arrives in `ToolPass::editor_steps` before subsequent same-frame typing.
#[trial]
fn tool_pass_editor_steps_keeps_fall_through_undo_order() {
    let steps_seen: Rc<RefCell<Vec<String>>> = Rc::default();
    let steps_ref = Rc::clone(&steps_seen);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(PAGE.width / 2.0, PAGE.height / 2.0), 1.0);
        let _ = canvas(view).show_at(ui, room, |ui, body| {
            let Some(pass) = tool_pass(&body.env) else { return };
            for step in pass.editor_steps(ui.ctx()) {
                match step {
                    EditorStep::Input(EditorInput::Text(t)) => steps_ref.borrow_mut().push(format!("text:{t}")),
                    EditorStep::Command(cmd, _) => steps_ref.borrow_mut().push(format!("cmd:{}", cmd.id)),
                    _ => {}
                }
            }
        });
    });
    fixture.os(Platform::Linux);
    fixture.command_state(EditCommands::Undo, CommandState::new().enabled(true));
    fixture.room(ROOM);
    fixture.settle();

    let canvas_rect = fixture.by_role(Role::CANVAS).into_iter().next().expect("the canvas").rect;
    fixture.click_at(canvas_rect.center());
    fixture.settle();
    frame::take_output(fixture.ctx());
    steps_seen.borrow_mut().clear();

    // Active focused canvas with empty Undo history: [Text("a"), Cmd+Z (fall-through Undo), Text("b")]. The Undo waits
    // for the frame after the typing before it, with the typing after it.
    let events = vec![
        Event::Text("a".into()),
        Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND },
        Event::Text("b".into()),
    ];
    fixture.frame(events).settle();
    let undo_id = CommandRef::from(EditCommands::Undo).id;
    assert_eq!(
        *steps_seen.borrow(),
        vec!["text:a".to_owned(), format!("cmd:{undo_id}"), "text:b".to_owned()],
        "fall-through Undo must run between earlier and later same-frame typing"
    );
    assert!(frame::take_output(fixture.ctx()).fired.is_empty(), "taken fall-through Undo must not remain in FrameOutput::fired");
}

/// Guards `Canvas::keeps_tab` with an editor part: Tab reaches the part as editor input and the canvas keeps focus, as
/// a word processor's page types a tab; the arrows still reach it as moves. Without it, Tab moves focus on to the
/// button after the canvas, as before.
#[trial]
fn a_canvas_editor_that_keeps_tab_takes_tab_as_input_and_keeps_focus() {
    for keeps in [false, true] {
        let seen = Rc::new(Seen::default());
        let shown = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap().shrink2(Vec2::new(0.0, 40.0));
            let view = CanvasView::new(room, Point::new(PAGE.width / 2.0, PAGE.height / 2.0), 1.0);
            let output = canvas(view).keeps_tab(keeps).show_at(ui, room, |_, body| {
                let Some(pass) = tool_pass(&body.env) else { return };
                shown.inputs.borrow_mut().extend(pass.editor_input.iter().cloned());
            });
            shown.id.set(Some(output.output.response.id));
            let _ = Button::new("After").show(ui);
        });
        fixture.room(ROOM);
        fixture.settle();
        let canvas_rect = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").rect;
        fixture.click_at(canvas_rect.center());
        let canvas_id = seen.id.get().expect("the canvas showed");
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(canvas_id), "the press focuses the canvas");

        seen.inputs.borrow_mut().clear();
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.settle();
        let inputs = seen.inputs.take();
        let focused = fixture.focused_stop().map(|(id, _)| id);
        if keeps {
            assert!(inputs.iter().any(|input| matches!(input, EditorInput::Tab)), "Tab reaches the editor: {inputs:?}");
            assert_eq!(focused, Some(canvas_id), "the canvas keeps focus on Tab");
            for key in [Key::ArrowDown, Key::ArrowRight] {
                fixture.key(key, Modifiers::NONE);
                fixture.settle();
                let inputs = seen.inputs.take();
                assert!(inputs.iter().any(|input| matches!(input, EditorInput::Move(..))), "{key:?} reaches the editor as a move: {inputs:?}");
                assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(canvas_id), "the canvas keeps focus on {key:?}");
            }
        } else {
            assert!(!inputs.iter().any(|input| matches!(input, EditorInput::Tab)), "Tab is no editor input: {inputs:?}");
            assert_ne!(focused, Some(canvas_id), "Tab moves focus off the canvas");
        }
    }
}
