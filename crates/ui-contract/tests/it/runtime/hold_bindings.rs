//! `Fired::from_hold`: an app tells the command a key's hold binding fired from the key's other bindings, whatever ends
//! the key's wait.

use craft_behavior::{PartKey, PlainText, Sense};
use craft_keymap::Chord;
use craft_ui::contract::{Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Input, PartsCx, Props as _, Role, Show as _};
use craft_ui::primitives::{EditorPurpose, TextKey, TextOptions};
use craft_ui::runtime::commands::{
    AppCatalog, Binding, CommandDef, CommandInput, CommandKind, CommandRef, CommandState, EditCommands, FirePhase, Platform, Scope,
};
use craft_ui::runtime::focus::KeyUse;
use craft_ui::runtime::frame::take_output;
use craft_ui::style::StyleCx;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Event, Key, Modifiers, Pos2, Rect, Response};

const TAP: &str = "holdTrial.tap";
const HOLD: &str = "holdTrial.hold";
const OTHER: &str = "holdTrial.other";
const DELAY: f64 = 0.3;

/// What ends the wait of a key that went down.
#[derive(Clone, Copy, Debug)]
enum End {
    /// Its deadline, in a frame without input.
    Deadline,
    /// Its own release.
    Release,
    /// The press of another key.
    OtherKey,
    /// Alt going down.
    Modifier,
}

/// The command, phase, `from_hold` and matched chord of what L fires, in order: L goes down, its wait ends by `end` after `down` seconds,
/// and L goes up. L taps one tool command and holds another.
fn fired(end: End, down: f64) -> Vec<(String, FirePhase, bool, Option<Chord>)> {
    let mut fixture = Fixture::new(|_| {});
    fixture.os(Platform::Linux);
    let tool = |id: &str, chord: &str| {
        CommandDef::new(id, id, Scope::app())
            .with_kind(CommandKind::Tool { group: None })
            .with_default(Binding::parse(chord).expect("the trial's chord parses"))
    };
    let catalog = AppCatalog::new(vec![tool(TAP, "L"), tool(HOLD, "Hold L"), tool(OTHER, "K")], 1).expect("the trial's catalog is valid");
    fixture.commands(CommandInput::new().catalog(catalog).holds(Some(DELAY)));
    fixture.settle();
    take_output(fixture.ctx());

    fixture.frame(vec![key_press(Key::L, Modifiers::NONE)]);
    fixture.advance(down);
    let release = key_release(Key::L, Modifiers::NONE);
    match end {
        End::Deadline => fixture.frame(Vec::new()).frame(vec![release]),
        End::Release => fixture.frame(vec![release]),
        End::OtherKey => fixture.frame(vec![key_press(Key::K, Modifiers::NONE)]).frame(vec![release]),
        End::Modifier => fixture.frame(vec![Event::ModifiersChanged(Modifiers::ALT)]).frame(vec![Event::ModifiersChanged(Modifiers::NONE), release]),
    };
    let fired = take_output(fixture.ctx()).fired;
    fired
        .into_iter()
        .filter(|fired| fired.command.id != OTHER)
        .map(|fired| (fired.command.id, fired.phase, fired.from_hold, fired.shortcut_chord))
        .collect()
}

/// Past the delay the hold binding fires, marked, and the release of its tool command is marked too, whether the
/// deadline, the release, another key or a modifier change ended the wait.
#[trial]
fn a_hold_binding_marks_its_press_and_release_whatever_ends_the_wait() {
    for end in [End::Deadline, End::Release, End::OtherKey, End::Modifier] {
        let chord = Binding::parse("L").unwrap().trigger.chord();
        let expected = [(HOLD.to_owned(), FirePhase::Press, true, chord), (HOLD.to_owned(), FirePhase::Release, true, chord)];
        assert_eq!(fired(end, DELAY * 2.0), expected, "ended by {end:?}");
    }
}

/// Before the delay the key's ordinary binding fires, unmarked, also when a modifier change fires it without a place
/// among the pass's events, as a deadline fires a hold.
#[trial]
fn a_tap_that_settles_a_wait_is_not_marked() {
    for end in [End::Release, End::OtherKey, End::Modifier] {
        let chord = Binding::parse("L").unwrap().trigger.chord();
        let expected = [(TAP.to_owned(), FirePhase::Press, false, chord), (TAP.to_owned(), FirePhase::Release, false, chord)];
        assert_eq!(fired(end, DELAY / 3.0), expected, "ended by {end:?}");
    }
}

const AT: Rect = Rect { min: Pos2::new(10.0, 10.0), max: Pos2::new(210.0, 40.0) };
const PART: PartKey = PartKey::new("part");

/// A text part without an undo step that leaves command keys to the app while it types.
#[derive(craft_ui::contract::Component)]
struct TextPart<'a> {
    #[common]
    common: Common,
    value: Bind<'a, String>,
}

impl Component for TextPart<'_> {
    const ROLE: Role = Role::TEXT_INPUT;
    const INPUT: Input = Input::Text;
    const KEYS: KeyUse = KeyUse::of(Input::Text).with_command_keys();
    type Style = PlainStyle;
    type Output = EditResponse<String>;

    fn style(_: &StyleCx<'_>, _: TextPartStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let shown = cx.value().cloned().unwrap_or_default();
        cx.text(TextKey::<String>::new(PART), rect, &PlainText, &shown, &TextOptions::default());
    }

    fn bind(&mut self) -> Option<BindMut<'_, String>> {
        Some(self.value.reborrow())
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<String> {
        cx.edit_response()
    }
}

/// An editor part without an undo step that leaves command keys to the app while it types.
#[derive(craft_ui::contract::Component)]
struct EditorPart {
    #[common]
    common: Common,
}

impl Component for EditorPart {
    const ROLE: Role = Role::MULTILINE_TEXT_INPUT;
    const INPUT: Input = Input::Editor;
    const KEYS: KeyUse = KeyUse::of(Input::Editor).with_command_keys();
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: EditorPartStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.editor(PART, rect, EditorPurpose::Text);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The shortcut origin of each Undo the app receives when its `binding` goes down and up in one frame while
/// the text part or, with `editor`, the editor part has the focus. The hold delay is zero, so the release ends a hold.
fn undone(editor: bool, binding: &str) -> Vec<(bool, Option<Chord>)> {
    let mut fixture = Fixture::new(move |ui| {
        if editor {
            EditorPart { common: Common::new() }.id_salt("part").show_at(ui, AT);
        } else {
            let mut text = String::from("abc");
            TextPart { common: Common::new(), value: Bind::bound(&mut text) }.id_salt("part").show_at(ui, AT);
        }
    });
    fixture.os(Platform::Linux);
    let undo = CommandRef::from(EditCommands::Undo).id;
    let binding = Binding::parse(binding).expect("the trial's chord parses");
    let (key, mods) = binding.trigger.chord().expect("the trial's binding has a chord").to_egui_input(Platform::Linux);
    let catalog = AppCatalog::new(Vec::new(), 1).expect("the trial's catalog is valid").replace_defaults(undo.clone(), vec![binding]);
    fixture.commands(CommandInput::new().catalog(catalog).holds(Some(0.0)));
    fixture.command_state(EditCommands::Undo, CommandState::new().enabled(true));
    fixture.settle();
    fixture.click_at(AT.center()).settle();
    assert!(fixture.focused_stop().is_some(), "the click focuses the part");
    take_output(fixture.ctx());

    fixture.frame(vec![key_press(key, mods), key_release(key, mods)]).settle();
    let fired = take_output(fixture.ctx()).fired;
    fired.into_iter().filter(|fired| fired.command.id == undo).map(|fired| (fired.from_hold, fired.shortcut_chord)).collect()
}

/// An Undo that the focused text part or editor part has no step for goes on to the app with the origin of its binding: a
/// hold binding's is marked, an ordinary binding's is not.
#[trial]
fn an_undo_the_focused_part_has_no_step_for_keeps_its_origin() {
    for editor in [false, true] {
        let chord = Binding::parse("F8").unwrap().trigger.chord();
        assert_eq!(undone(editor, "Hold F8"), [(true, chord)], "a hold binding, editor part: {editor}");
        assert_eq!(undone(editor, "F8"), [(false, chord)], "an ordinary binding, editor part: {editor}");
        assert_eq!(undone(editor, "Ctrl+Z"), [(false, Some(Chord::parse("Cmd+Z").unwrap()))], "a Linux editing chord, editor part: {editor}");
    }
}
