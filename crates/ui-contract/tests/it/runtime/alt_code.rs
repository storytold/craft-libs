//! SG-32: Alt+numpad codes, folded into typed text by the raw-input step of every viewport, so a focused text field
//! takes the character as typing.

use craft_behavior::{EditorInput, PartKey, Sense, TextPos};
use craft_host::target::Os;
use craft_keymap::{Binding, Scope};
use craft_ui::contract::{Common, Component, Cx, Input, PaintUi, PartsCx, Props as _, Role, Show as _, Tracked};
use craft_ui::primitives::{EditorLine, EditorPurpose, EditorRun, EditorState};
use craft_ui::runtime::commands::{AppCatalog, CommandDef, CommandInput, CommandState, CommandStates};
use craft_ui::runtime::egui::input::alt_code_digits_taken;
use craft_ui::runtime::env::{AltCodeKeys, AltCodePages, RootEnv};
use craft_ui::runtime::focus::{FocusTarget, KeyUse, host_canvas, request};
use craft_ui::runtime::frame::take_output;
use craft_ui::runtime::keys::{claim_alt_tap, leftover_events, take_alt_tap};
use craft_ui::runtime::windows::WindowHost;
use craft_ui::style::StyleCx;
use craft_ui::testing::focus::{named_id, take_claimed, widget};
use craft_ui::testing::input::{key_press, text};
use craft_ui::testing::pointer::click;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Event, Key, Modifiers, Pos2, Rect, Response, ViewportId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const AT: Rect = Rect { min: Pos2::new(10.0, 10.0), max: Pos2::new(210.0, 90.0) };
const SHOWN: &str = "abc";
const EDITOR: PartKey = PartKey::new("editor");

/// A text field that keeps what it is typed: text joins it and a Backspace takes its last character. It holds drafts,
/// so a lone Alt in it alerts (`FrameOutput::refused`) instead of focusing a menu bar: the trial reads that alert to
/// tell whether the key stage took an Alt release for a lone Alt.
#[derive(craft_ui::contract::Component)]
struct Probe<'a> {
    #[common]
    common: Common,
    typed: &'a RefCell<String>,
}

impl<'a> Probe<'a> {
    fn new(typed: &'a RefCell<String>) -> Self {
        Probe { common: Common::new(), typed }
    }
}

impl Component for Probe<'_> {
    const ROLE: Role = Role::MULTILINE_TEXT_INPUT;
    const INPUT: craft_ui::contract::Input = craft_ui::contract::Input::Editor;
    const KEYS: KeyUse = KeyUse::of(Input::Editor).with_holds_drafts();
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ProbeStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.editor(EDITOR, rect, EditorPurpose::Text);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        for input in cx.editor_input() {
            match input {
                EditorInput::Text(added) => self.typed.borrow_mut().push_str(&added),
                EditorInput::Delete { forward: false, .. } => {
                    self.typed.borrow_mut().pop();
                }
                _ => {}
            }
        }
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let positions: Vec<f32> = (0..SHOWN.len()).map(|at| at as f32 * 8.0).collect();
        let widths = vec![8.0; SHOWN.len()];
        let runs = [EditorRun::new(0..SHOWN.len(), false, &positions, &widths)];
        let line = Rect::from_min_size(cx.content_rect.min, egui::vec2(cx.content_rect.width(), 16.0));
        let lines = [EditorLine::new(SHOWN, line, line.bottom(), &runs)];
        let caret = Rect::from_min_size(line.min + egui::vec2(SHOWN.len() as f32 * 8.0, 0.0), egui::vec2(0.0, 16.0));
        cx.editor_state(EditorState::new(caret, &lines, TextPos::new(0, SHOWN.len())));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The field in a window on one OS with the app's code pages, focused by a click.
struct Session {
    frames: Frames,
    typed: Rc<RefCell<String>>,
    /// The next frames run a second pass, which egui gives none of the frame's events.
    rerun: Rc<Cell<bool>>,
}

/// What one input sequence did: the text it typed into the field and whether the key stage alerted for a lone Alt.
#[derive(Debug, PartialEq)]
struct Typed {
    text: String,
    lone_alt: bool,
}

impl Session {
    fn new(os: Os, pages: AltCodePages) -> Self {
        Self::with_root(os, RootEnv::default().alt_code_pages(pages))
    }

    /// The field in a window on one OS with the app's `root` values, focused by a click.
    fn with_root(os: Os, root: RootEnv) -> Self {
        let mut frames = Frames::new();
        craft_ui::testing::windows::set_os(&frames.ctx, os);
        frames.root(root);
        let mut session = Session { frames, typed: Rc::default(), rerun: Rc::default() };
        let mut show = session.show();
        session.frames.idle(3, &mut show);
        session.focus();
        session
    }

    /// The frame body: the field, and a discard of the first pass while `rerun` is set.
    fn show(&self) -> impl FnMut(&mut egui::Ui) + use<> {
        let (typed, rerun) = (Rc::clone(&self.typed), Rc::clone(&self.rerun));
        move |ui| {
            Probe::new(&typed).label("Text").id_salt("alt_code_field").show_at(ui, AT);
            if rerun.get() && ui.ctx().current_pass_index() == 0 {
                ui.ctx().request_discard("the trial reruns each input frame");
            }
        }
    }

    /// Clicks the field, which focuses it.
    fn focus(&mut self) {
        let mut show = self.show();
        click(&mut self.frames, AT.center(), &mut show);
        self.frames.idle(1, &mut show);
    }

    /// Plays `frames` of input, each frame running two passes, then a frame with none; returns what they typed.
    fn send(&mut self, frames: Vec<Vec<Event>>) -> Typed {
        let mut show = self.show();
        take_output(&self.frames.ctx);
        self.typed.borrow_mut().clear();
        self.rerun.set(true);
        for events in frames {
            let passes = self.frames.frame(events, &mut show);
            assert_eq!(passes, 2, "each input frame runs a second pass, which gets none of the frame's events");
        }
        self.rerun.set(false);
        self.frames.frame(Vec::new(), &mut show);
        Typed { text: self.typed.take(), lone_alt: take_output(&self.frames.ctx).refused }
    }
}

const ALT: Modifiers = Modifiers::ALT;

/// The logical key of `digit`; egui names keypad and top-row digits alike.
fn digit_key(digit: char) -> Key {
    const DIGITS: [Key; 10] = [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
    DIGITS[digit.to_digit(10).expect("a decimal digit") as usize]
}

/// A keypad digit's press, auto-repeat or release with Alt held: its physical key is the keypad one.
fn keypad(digit: char, pressed: bool, repeat: bool) -> Event {
    const KEYPAD: [Key; 10] =
        [Key::Numpad0, Key::Numpad1, Key::Numpad2, Key::Numpad3, Key::Numpad4, Key::Numpad5, Key::Numpad6, Key::Numpad7, Key::Numpad8, Key::Numpad9];
    let physical = KEYPAD[digit.to_digit(10).expect("a decimal digit") as usize];
    Event::Key { key: digit_key(digit), physical_key: Some(physical), pressed, repeat, modifiers: ALT }
}

fn key_release(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers }
}

/// Alt goes down or comes up, as the platform reports held modifiers.
fn alt(down: bool) -> Event {
    Event::ModifiersChanged(if down { ALT } else { Modifiers::NONE })
}

/// The frame of one keypad digit typed with Alt held: its press with the digit's own text (Linux sends it), then its
/// release.
fn digit(d: char) -> Vec<Event> {
    vec![keypad(d, true, false), text(&d.to_string()), keypad(d, false, false)]
}

/// The frame of one top-row digit typed with Alt held.
fn top_row_digit(d: char) -> Vec<Event> {
    let key = digit_key(d);
    vec![key_press(key, ALT), text(&d.to_string()), key_release(key, ALT)]
}

/// The frames of an Alt code: Alt down, each keypad digit in a frame of its own, then Alt up.
fn code(digits: &str) -> Vec<Vec<Event>> {
    std::iter::once(vec![alt(true)]).chain(digits.chars().map(digit)).chain([vec![alt(false)]]).collect()
}

/// `code(digits)` typed on the top row, which Windows does not compose.
fn top_row_code(digits: &str) -> Vec<Vec<Event>> {
    std::iter::once(vec![alt(true)]).chain(digits.chars().map(top_row_digit)).chain([vec![alt(false)]]).collect()
}

/// `code(digits)`, then a frame in which the platform sends `composed`, the character it made of the code itself.
fn code_then(digits: &str, composed: &str) -> Vec<Vec<Event>> {
    let mut frames = code(digits);
    frames.push(vec![text(composed)]);
    frames
}

fn typed(text: &str) -> Typed {
    Typed { text: text.to_owned(), lone_alt: false }
}

#[trial]
fn default_alt_codes_yield_a_top_row_digit_to_an_eligible_hold() {
    const HELD: &str = "altCodeTrial.hold";
    const DELAY: f64 = 0.3;
    let hold = Binding::parse("Hold Alt+1").expect("the trial's chord parses");
    let def = CommandDef::new(HELD, "Hold", Scope::app()).with_default(hold);
    let catalog = AppCatalog::new(vec![def.clone()], 1).expect("the trial's catalog is valid");
    let commands = CommandInput::new().catalog(catalog).holds(Some(DELAY));

    let tap = CommandDef::new("altCodeTrial.tap", "Tap", Scope::app()).with_default(Binding::parse("Alt+1").expect("the trial's tap chord parses"));
    let paired = AppCatalog::new(vec![def, tap], 2).expect("the paired catalog is valid");
    let paired_commands = CommandInput::new().catalog(paired).holds(Some(DELAY));

    for os in [Os::Windows, Os::Linux] {
        for (mode, commands) in [
            (AltCodeKeys::AllDigits, &commands),
            (AltCodeKeys::Keypad, &commands),
            (AltCodeKeys::AllDigits, &paired_commands),
            (AltCodeKeys::Keypad, &paired_commands),
        ] {
            let mut frames = Frames::new();
            craft_ui::testing::windows::set_os(&frames.ctx, os);
            frames.root(RootEnv::default().alt_code_keys(mode));
            frames.commands(commands.clone());
            let left = RefCell::new(Vec::new());
            let mut show = |ui: &mut egui::Ui| left.borrow_mut().extend(leftover_events(ui.ctx()));
            frames.idle(3, &mut show);
            frames.frame(vec![alt(true), key_press(Key::Num1, ALT), text("1")], &mut show);
            assert!(take_output(&frames.ctx).fired.is_empty(), "{os:?}: a press alone does not fire the hold");
            frames.advance(DELAY * 2.0);
            frames.idle(2, &mut show);
            let fired = take_output(&frames.ctx).fired;
            assert_eq!(fired.iter().map(|event| event.command.id.as_str()).collect::<Vec<_>>(), [HELD], "{os:?}: the Alt+1 hold fires");
            frames.frame(vec![key_release(Key::Num1, ALT), alt(false)], &mut show);
            assert!(take_output(&frames.ctx).fired.is_empty(), "{os:?}: release does not fire the hold again");
            assert!(!left.borrow().contains(&text("1")), "{os:?}: the held digit does not also reach the app as text");

            frames.frame(vec![alt(true), key_press(Key::Num1, ALT), text("kept during Alt")], &mut show);
            frames.frame(vec![text("kept in the next frame")], &mut show);
            frames.frame(vec![key_release(Key::Num1, ALT), alt(false)], &mut show);
            frames.frame(vec![text("unrelated")], &mut show);
            assert!(left.borrow().contains(&text("kept during Alt")), "{os:?}: only the held digit's own text is taken");
            assert!(left.borrow().contains(&text("kept in the next frame")), "{os:?}: later non-digit text is also kept");
            assert!(left.borrow().contains(&text("unrelated")), "{os:?}: the next text is kept when the held digit sent none");

            frames.frame(vec![alt(true), key_press(Key::Num1, ALT)], &mut show);
            let mut states = Tracked::new(CommandStates::new());
            states.set(HELD, CommandState::new().enabled(false));
            frames.commands(commands.clone().states(&states));
            let repeated = Event::Key { key: Key::Num1, physical_key: Some(Key::Num1), pressed: true, repeat: true, modifiers: ALT };
            for kept in ["kept after disable", "2"] {
                frames.frame(vec![repeated.clone(), text(kept)], &mut show);
                assert!(left.borrow().contains(&text(kept)), "{os:?}: a hold becoming disabled cannot claim unrelated text {kept:?}");
            }
            frames.frame(vec![key_release(Key::Num1, ALT), alt(false)], &mut show);

            take_output(&frames.ctx);
            frames.frame(vec![alt(true), keypad('1', true, false)], &mut show);
            frames.advance(DELAY * 2.0);
            frames.idle(2, &mut show);
            assert!(take_output(&frames.ctx).fired.is_empty(), "{os:?}: the keypad digit still goes to Alt-code entry");
            frames.frame(vec![keypad('1', false, false), alt(false)], &mut show);
        }

        let mut field = Session::new(os, AltCodePages::new(1252, 437));
        field.frames.commands(commands.clone());
        assert_eq!(field.send(top_row_code("0233")), typed("é"), "{os:?}: an unbound code still types its character");
        assert_eq!(field.send(top_row_code("0101")), typed("e"), "{os:?}: the text field can enter a code containing the held digit");
        assert_eq!(field.send(code("0101")), typed("e"), "{os:?}: the keypad still enters a code containing the held digit");
    }
}

/// An explicit canvas claim owns all of its text even when a hold uses the same digit.
#[trial]
fn an_explicit_alt_digit_claim_keeps_non_digit_text_from_shortcut_routing() {
    let binding = Binding::parse("Hold Alt+3").expect("the trial's chord parses");
    let def = CommandDef::new("altCodeTrial.claimed", "Hold", Scope::app()).with_default(binding);
    let catalog = AppCatalog::new(vec![def], 1).expect("the trial's catalog is valid");
    let commands = CommandInput::new().catalog(catalog).holds(Some(0.3));
    for os in [Os::Windows, Os::Linux] {
        for mode in [AltCodeKeys::AllDigits, AltCodeKeys::Keypad] {
            let mut frames = Frames::new();
            craft_ui::testing::windows::set_os(&frames.ctx, os);
            frames.root(RootEnv::default().alt_code_keys(mode));
            frames.commands(commands.clone());
            let canvas = named_id("claimed digit text");
            let left = RefCell::new(Vec::new());
            let mut show = |ui: &mut egui::Ui| {
                widget(ui, canvas);
                host_canvas(ui.ctx(), canvas, KeyUse::CANVAS.with_claims(&[ALT_3]));
                left.borrow_mut().extend(leftover_events(ui.ctx()));
            };
            frames.idle(3, &mut show);
            frames.frame(vec![alt(true), key_press(Key::Num3, ALT), text("claimed text")], &mut show);
            frames.advance(0.6);
            frames.idle(2, &mut show);
            assert!(!left.borrow().contains(&text("claimed text")), "{os:?}: the explicit claim owns non-digit text too");
            assert!(take_output(&frames.ctx).fired.is_empty(), "{os:?}: an explicit claim takes priority over a hold");
            frames.frame(vec![key_release(Key::Num3, ALT), alt(false)], &mut show);
        }
    }
}

/// Digit text ownership stays with ordinary Alt shortcuts where Alt-code folding does not apply.
#[trial]
fn alt_digit_shortcuts_keep_their_own_text_without_alt_code_folding() {
    const HELD: &str = "altCodeTrial.modifiedHold";
    let shifted = Modifiers::ALT | Modifiers::SHIFT;
    for (os, modifiers, binding, own_text) in [
        (Os::Mac, ALT, "Hold Alt+1", "¡"),
        (Os::Windows, shifted, "Hold Alt+Shift+1", "!"),
        (Os::Linux, shifted, "Hold Alt+Shift+1", "!"),
        (Os::Windows, ALT, "Alt+1", "1"),
        (Os::Linux, ALT, "Alt+1", "1"),
    ] {
        let hold = Binding::parse(binding).expect("the trial's chord parses");
        let def = CommandDef::new(HELD, "Hold", Scope::app()).with_default(hold);
        let catalog = AppCatalog::new(vec![def], 1).expect("the trial's catalog is valid");
        let mut frames = Frames::new();
        craft_ui::testing::windows::set_os(&frames.ctx, os);
        frames.root(RootEnv::default().alt_code_keys(AltCodeKeys::Keypad));
        frames.commands(CommandInput::new().catalog(catalog).holds(Some(0.3)));
        let left = RefCell::new(Vec::new());
        let mut show = |ui: &mut egui::Ui| left.borrow_mut().extend(leftover_events(ui.ctx()));
        frames.idle(3, &mut show);
        frames.frame(vec![Event::ModifiersChanged(modifiers), key_press(Key::Num1, modifiers), text(own_text)], &mut show);
        frames.advance(0.6);
        frames.idle(2, &mut show);
        let fired = take_output(&frames.ctx).fired;
        assert!(fired.iter().any(|event| event.command.id == HELD), "{os:?}: {binding} runs its command");
        assert!(!left.borrow().contains(&text(own_text)), "{os:?}: {binding} owns its shortcut text");
        frames.frame(vec![key_release(Key::Num1, modifiers), alt(false), text("later")], &mut show);
        assert!(left.borrow().contains(&text("later")), "{os:?}: text after release stays available");
    }
}

/// SG-32 and sh.K6: Alt with keypad digits types the character the app's code pages give the code, once, as the
/// text of the Alt release, and that release is no lone Alt. Every input frame runs a second pass: only the first
/// gets the frame's events, so no digit and no character is folded twice.
///
/// Windows composes the code itself and sends its character after the release: the same character is typed once; a
/// different one for a code up to 255 replaces ours (the platform knows the system's code pages better than the
/// app's locale guess); any other text then is dropped. The platform signal is the shell's OS, on every runtime:
/// unlike production's web build, a browser on Windows replaces the echo too, since it gets the composed character
/// as well. Linux composes nothing, so a different text after a code is what was typed next. macOS has no Alt
/// codes: Option with a digit types the platform's own character.
#[trial]
fn an_alt_numpad_code_types_its_character_once() {
    let western = AltCodePages::new(1252, 437);
    for os in [Os::Windows, Os::Linux] {
        let mut session = Session::new(os, western);
        let lone = session.send(vec![vec![alt(true)], vec![alt(false)]]);
        assert_eq!(lone, Typed { text: String::new(), lone_alt: true }, "{os:?}: a lone Alt in the field alerts");

        assert_eq!(session.send(code("0233")), typed("é"), "{os:?}: a leading 0 reads the ANSI page, the digits type nothing");
        assert_eq!(session.send(code("233")), typed("Θ"), "{os:?}: no leading 0 reads the OEM page");
        assert_eq!(session.send(code("8364")), typed("€"), "{os:?}: above 255 the code is the Unicode character");
        // With the repeat counted the code would be 02333, U+091D.
        let held = vec![keypad('3', true, false), text("3"), keypad('3', true, true), text("3"), keypad('3', false, false)];
        let held_digit = vec![vec![alt(true)], digit('0'), digit('2'), held, digit('3'), vec![alt(false)]];
        assert_eq!(session.send(held_digit), typed("é"), "{os:?}: a digit's auto-repeat adds nothing and types nothing");
        // Eight digits are kept: 00000233 is é, where all nine (2334) would be U+091E.
        assert_eq!(session.send(code("000002334")), typed("é"), "{os:?}: a ninth digit is ignored");

        // The platform composes the same character: it is typed once on every OS.
        assert_eq!(session.send(code_then("0233", "é")), typed("é"), "{os:?}: the composed echo of our character is dropped");
        let replaced = session.send(code_then("0233", "й"));
        let other_echo = session.send(code_then("8364", "¬"));
        match os {
            Os::Windows => {
                assert_eq!(replaced, typed("й"), "Windows: its own character for a code up to 255 replaces ours");
                assert_eq!(other_echo, typed("€"), "Windows: above 255 ours stays and the composed byte is dropped");
            }
            _ => {
                assert_eq!(replaced, typed("éй"), "{os:?}: a different text after a code is typed as normal");
                assert_eq!(other_echo, typed("€¬"), "{os:?}: a different text after a code is typed as normal");
            }
        }
        // Windows composes keypad codes only: after a top-row code, a different text is what was typed next.
        let mut top_row_then = top_row_code("0233");
        top_row_then.push(vec![text("й")]);
        assert_eq!(session.send(top_row_then), typed("éй"), "{os:?}: the text after a top-row code is typed as normal");

        // Focus going to another window ends the code: its Alt release types nothing and is no lone Alt.
        let away = vec![vec![alt(true)], digit('0'), digit('2'), vec![Event::WindowFocused(false)], vec![Event::WindowFocused(true), alt(false)]];
        assert_eq!(session.send(away), typed(""), "{os:?}: a focus loss drops the code");
        session.focus();
        assert_eq!(session.send(code("0233")), typed("é"), "{os:?}: the next code types again");

        // The Alt release of a code that lost focus went to another window: this window's next lone Alt still alerts.
        let stuck = vec![vec![alt(true)], digit('0'), vec![Event::WindowFocused(false)], vec![Event::WindowFocused(true)]];
        session.send(stuck);
        let lone = session.send(vec![vec![alt(true)], vec![alt(false)]]);
        assert_eq!(lone, Typed { text: String::new(), lone_alt: true }, "{os:?}: a code whose release went elsewhere leaves no mark");

        let mut cyrillic = Session::new(os, AltCodePages::new(1251, 866));
        assert_eq!(cyrillic.send(code("0233")), typed("й"), "{os:?}: the app's ANSI page decodes the code");
        assert_eq!(cyrillic.send(code("233")), typed("щ"), "{os:?}: the app's OEM page decodes the code");
    }

    let mut mac = Session::new(Os::Mac, western);
    let option = mac.send(code("0233"));
    assert!(!option.text.contains('é'), "macOS has no Alt codes: {option:?}");
    assert!(!option.lone_alt, "macOS has no lone Alt either");
}

/// Alt+Tab to another window: the Tab goes to the window manager, so the window sees Alt go down, the focus leave and
/// Alt come up, in either order. That release is no lone Alt, and the next lone Alt still is one.
#[trial]
fn an_alt_release_with_a_focus_loss_is_no_lone_alt() {
    for os in [Os::Windows, Os::Linux] {
        let mut session = Session::new(os, AltCodePages::new(1252, 437));
        let lost = || Event::WindowFocused(false);
        let back = || Event::WindowFocused(true);
        for leave in [
            vec![vec![alt(false), lost()], vec![back()]],
            vec![vec![alt(false), key_release(Key::Tab, Modifiers::NONE), lost()], vec![back()]],
            vec![vec![lost(), alt(false)], vec![back()]],
            vec![vec![lost()], vec![alt(false)], vec![back()]],
            vec![vec![lost()], vec![back(), alt(false)]],
        ] {
            let mut frames = vec![vec![alt(true)]];
            frames.extend(leave.clone());
            assert_eq!(session.send(frames), typed(""), "{os:?}: {leave:?} switches windows");
            session.focus();
            let lone = session.send(vec![vec![alt(true)], vec![alt(false)]]);
            assert!(lone.lone_alt, "{os:?}: a lone Alt after {leave:?} alerts");
        }
    }
}

/// Alt held while the wheel turns (Alt+wheel zooms a canvas), two fingers pinch or turn a view, or a finger touches the
/// window: that release is no lone Alt, whether the turn or touch shares a frame with Alt's press or release or has
/// frames of its own, and the next lone Alt still is one.
#[trial]
fn an_alt_release_after_a_wheel_turn_or_a_touch_is_no_lone_alt() {
    let wheel = || Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move,
        modifiers: ALT,
        source: egui::MouseWheelSource::Wheel,
    };
    let touch = |phase| Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(1), phase, pos: AT.center(), force: None };
    for os in [Os::Windows, Os::Linux] {
        let mut session = Session::new(os, AltCodePages::new(1252, 437));
        for during in [
            vec![vec![alt(true)], vec![wheel()], vec![alt(false)]],
            vec![vec![alt(true), wheel()], vec![alt(false)]],
            vec![vec![alt(true)], vec![wheel(), alt(false)]],
            vec![vec![alt(true)], vec![Event::Zoom(1.2)], vec![alt(false)]],
            vec![vec![alt(true)], vec![Event::Rotate(0.2), alt(false)]],
            vec![vec![alt(true)], vec![touch(egui::TouchPhase::Move)], vec![alt(false)]],
            vec![vec![alt(true)], vec![touch(egui::TouchPhase::End), alt(false)]],
        ] {
            let used = session.send(during.clone());
            assert_eq!(used, typed(""), "{os:?}: Alt with {during:?} is no lone Alt and types nothing");
            let lone = session.send(vec![vec![alt(true)], vec![alt(false)]]);
            assert!(lone.lone_alt, "{os:?}: a lone Alt after {during:?} alerts");
        }
    }
}

/// Alt pressed during a drag modifies the drag: its release is no lone Alt, whether the button comes up before Alt,
/// after it or in Alt's release frame, and whether the button went down before Alt or after it. The next lone Alt
/// still is one.
#[trial]
fn an_alt_pressed_during_a_drag_is_no_lone_alt() {
    let button = |pressed| Event::PointerButton { pos: AT.center(), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let moved = || Event::PointerMoved(AT.center());
    for os in [Os::Windows, Os::Linux] {
        let mut session = Session::new(os, AltCodePages::new(1252, 437));
        for during in [
            vec![vec![moved(), button(true)], vec![alt(true)], vec![button(false)], vec![alt(false)]],
            vec![vec![moved(), button(true)], vec![alt(true)], vec![alt(false)], vec![button(false)]],
            vec![vec![moved(), button(true)], vec![alt(true)], vec![button(false), alt(false)]],
            vec![vec![moved(), button(true), alt(true)], vec![button(false)], vec![alt(false)]],
            vec![vec![alt(true)], vec![moved(), button(true)], vec![button(false)], vec![alt(false)]],
        ] {
            let used = session.send(during.clone());
            assert_eq!(used, typed(""), "{os:?}: Alt with {during:?} is no lone Alt and types nothing");
            let lone = session.send(vec![vec![alt(true)], vec![alt(false)]]);
            assert!(lone.lone_alt, "{os:?}: a lone Alt after {during:?} alerts");
        }
    }
}

/// A button let go before Alt goes down in the same frame holds no drag, so that Alt is a lone Alt. A button held when
/// the window loses the focus, whose release never arrives, holds no drag once the focus is back: the next plain Alt is
/// a lone Alt, and a new press of the button starts a drag again.
#[trial]
fn an_alt_after_the_drag_ends_or_the_focus_leaves_is_a_lone_alt() {
    let button = |pressed| Event::PointerButton { pos: AT.center(), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let moved = || Event::PointerMoved(AT.center());
    for os in [Os::Windows, Os::Linux] {
        let mut session = Session::new(os, AltCodePages::new(1252, 437));
        let ended = session.send(vec![vec![moved(), button(true)], vec![button(false), alt(true)], vec![alt(false)]]);
        assert_eq!(ended, Typed { text: String::new(), lone_alt: true }, "{os:?}: Alt pressed as the drag ends is a lone Alt");

        session.send(vec![vec![moved(), button(true)], vec![Event::WindowFocused(false)], vec![Event::WindowFocused(true)]]);
        let lone = session.send(vec![vec![alt(true)], vec![alt(false)]]);
        assert!(lone.lone_alt, "{os:?}: a button whose release went to another window holds no drag");
        let used = session.send(vec![vec![button(true)], vec![alt(true)], vec![button(false)], vec![alt(false)]]);
        assert!(!used.lone_alt, "{os:?}: a fresh press of the same button after focus recovery modifies a new drag");
    }
}

/// Each window follows its own buttons: a button held in another window holds no drag in this one, so a plain Alt here
/// is a lone Alt, and a button held here still makes this window's Alt no lone Alt.
#[trial]
fn a_button_held_in_another_window_holds_no_drag_here() {
    let other = ViewportId::from_hash_of("alt_code_other_window");
    let button = |pressed| Event::PointerButton { pos: AT.center(), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let moved = || Event::PointerMoved(AT.center());
    let mut session = Session::new(Os::Windows, AltCodePages::new(1252, 437));
    let tool = named_id("child Alt tool");
    let taps = Cell::new(0);
    let child_frame = |session: &mut Session, events| {
        session.frames.frame_in_viewport(other, events, |ui| {
            taps.set(taps.get() + usize::from(take_alt_tap(ui.ctx(), tool)));
            claim_alt_tap(ui.ctx(), tool);
        });
    };
    child_frame(&mut session, Vec::new());
    child_frame(&mut session, vec![moved(), button(true)]);
    child_frame(&mut session, vec![alt(true)]);
    child_frame(&mut session, vec![button(false)]);
    child_frame(&mut session, vec![alt(false)]);
    assert_eq!(taps.get(), 0, "a button held in the child makes its Alt no lone Alt");
    child_frame(&mut session, vec![button(true)]);
    let lone = session.send(vec![vec![alt(true)], vec![alt(false)]]);
    assert!(lone.lone_alt, "a button held in another window holds no drag here");

    child_frame(&mut session, vec![button(false)]);
    let used = session.send(vec![vec![moved(), button(true)], vec![alt(true)], vec![alt(false)]]);
    assert!(!used.lone_alt, "a button held here makes this window's Alt no lone Alt");
    child_frame(&mut session, vec![alt(true)]);
    child_frame(&mut session, vec![alt(false)]);
    assert_eq!(taps.get(), 1, "the root's held button leaves the child's plain Alt lone");
}

/// Releasing one button leaves the other held, so Alt still modifies the drag.
#[trial]
fn an_alt_with_one_of_two_buttons_still_held_is_no_lone_alt() {
    let button = |button, pressed| Event::PointerButton { pos: AT.center(), button, pressed, modifiers: Modifiers::NONE };
    let mut session = Session::new(Os::Windows, AltCodePages::new(1252, 437));
    let used = session.send(vec![
        vec![button(egui::PointerButton::Primary, true), button(egui::PointerButton::Secondary, true)],
        vec![button(egui::PointerButton::Primary, false), alt(true)],
        vec![button(egui::PointerButton::Secondary, false)],
        vec![alt(false)],
    ]);
    assert!(!used.lone_alt, "the secondary button still holds a drag after the primary release");
}

/// A focus loss under an app modal ends a button hold even when its release goes elsewhere.
#[trial]
fn a_button_lost_under_a_modal_holds_no_drag_after_it_closes() {
    let mut session = Session::new(Os::Windows, AltCodePages::new(1252, 437));
    session.send(vec![vec![Event::PointerButton {
        pos: AT.center(),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]]);
    let dialog = ViewportId::from_hash_of("alt_button_dialog");
    session.frames.frame_in_viewport(dialog, Vec::new(), |_| {});
    session.frames.app_modal(Some(dialog));
    session.send(vec![vec![], vec![Event::WindowFocused(false)], vec![Event::WindowFocused(true)]]);
    session.frames.app_modal(None);
    session.send(vec![vec![]]);
    let lone = session.send(vec![vec![alt(true)], vec![alt(false)]]);
    assert!(lone.lone_alt, "the button lost under the modal holds no drag");
}

/// Events the key stage holds for the next frame (here behind a Tab) count for the Alt rules only when they arrive: a
/// button marked stale by a lost focus stays stale until then, so the Alt pressed before its release is a lone Alt.
#[trial]
fn a_deferred_button_release_does_not_seed_a_stale_drag() {
    let mut session = Session::new(Os::Windows, AltCodePages::new(1252, 437));
    let button = |pressed| Event::PointerButton { pos: AT.center(), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    session.send(vec![vec![button(true)], vec![Event::WindowFocused(false)], vec![Event::WindowFocused(true)]]);
    let mut show = session.show();
    take_output(&session.frames.ctx);
    session.frames.frame(vec![text("x"), key_press(Key::Tab, Modifiers::NONE), alt(true), button(false)], &mut show);
    assert!(!take_output(&session.frames.ctx).refused, "the Alt behind Tab has not been delivered");
    let lone = session.send(vec![vec![], vec![alt(false)]]);
    assert!(lone.lone_alt, "the deferred release cannot make the stale press count before Alt");
}

/// Alt+Tab away and back with Alt still down: the platform reports Alt held again when the focus returns, before or
/// after the focus event, or while the window is still away. That hold began in another window, so its release is no
/// lone Alt, and the next lone Alt still is one.
#[trial]
fn an_alt_held_into_a_window_that_gets_the_focus_back_is_no_lone_alt() {
    let lost = || Event::WindowFocused(false);
    let back = || Event::WindowFocused(true);
    for comes_back in [vec![vec![alt(true), back()]], vec![vec![back(), alt(true)]], vec![vec![alt(true)], vec![back()]]] {
        let mut session = Session::new(Os::Windows, AltCodePages::new(1252, 437));
        let mut frames = vec![vec![alt(true)], vec![alt(false), lost()]];
        frames.extend(comes_back.clone());
        frames.push(vec![alt(false)]);
        assert!(!session.send(frames).lone_alt, "Alt held back in with {comes_back:?}, then let go: no lone Alt");
        let lone = session.send(vec![vec![alt(true)], vec![alt(false)]]);
        assert!(lone.lone_alt, "a lone Alt after coming back with {comes_back:?} alerts");
    }
}

/// An app modal in another window drops the held window's input, Alt's release and its focus loss (Alt+Tab) among it.
/// The Alt hold ends with them, so the first modifier change after the modal closes is no lone Alt, and the next lone
/// Alt still is one.
#[trial]
fn an_alt_hold_a_modal_elsewhere_cuts_into_is_no_lone_alt() {
    let dialog = ViewportId::from_hash_of("alt_code_dialog");
    let ctrl = |down| Event::ModifiersChanged(if down { Modifiers::CTRL } else { Modifiers::NONE });
    let lost = || Event::WindowFocused(false);
    for under_modal in [vec![alt(false)], vec![alt(false), lost()], vec![lost(), alt(false)], vec![lost()]] {
        let mut session = Session::new(Os::Windows, AltCodePages::new(1252, 437));
        assert_eq!(session.send(vec![vec![alt(true)]]), typed(""), "Alt goes down");
        session.frames.frame_in_viewport(dialog, Vec::new(), |_| {});
        // The modal blocks the window from the frame after it opens, and lets it go in the frame after it closes.
        session.frames.app_modal(Some(dialog));
        let blocked = session.send(vec![vec![], under_modal.clone(), vec![Event::WindowFocused(true)]]);
        assert!(!blocked.lone_alt, "the modal takes {under_modal:?}");
        session.frames.app_modal(None);
        let after = session.send(vec![vec![], vec![ctrl(true)], vec![ctrl(false)]]);
        assert!(!after.lone_alt, "{under_modal:?} under the modal, then Ctrl: no lone Alt");
        let lone = session.send(vec![vec![alt(true)], vec![alt(false)]]);
        assert!(lone.lone_alt, "a lone Alt after {under_modal:?} under the modal alerts");
    }
}

/// The press, text and release that winit on Windows reports a composed Alt code's character with: the press has no
/// physical key, and its key is the one egui names the character by.
fn composed_on_key(key: Key, composed: &str) -> Vec<Event> {
    let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    vec![event(true), text(composed), event(false)]
}

/// On Windows the platform's character for a code can come on a key press of its own, with no physical key, after
/// the Alt release: in the release's frame or in the next one. For a character egui has a key for (`\` is
/// `Key::Backslash`, `A` is `Key::A`), that press is the platform's carrier of the character, not a key the user
/// pressed: the character is typed once and the press does not reach egui, where a single-key shortcut could take
/// it. Above 255 the carried character is the one of the byte Windows reduces the code to, and ours stays. A key the
/// user presses after a code still types as normal, also one with no physical key in egui.
#[trial]
fn a_composed_character_on_a_key_press_of_its_own_is_typed_once() {
    let typed = Rc::new(RefCell::new(String::new()));
    let reached = Rc::new(RefCell::new(Vec::<(Key, bool)>::new()));
    let mut show = {
        let (typed, reached) = (Rc::clone(&typed), Rc::clone(&reached));
        move |ui: &mut egui::Ui| {
            let keys: Vec<(Key, bool)> = ui.input(|input| {
                input
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        Event::Key { key, pressed, .. } => Some((*key, *pressed)),
                        _ => None,
                    })
                    .collect()
            });
            reached.borrow_mut().extend(keys);
            Probe::new(&typed).label("Text").id_salt("alt_code_field").show_at(ui, AT);
        }
    };
    let mut frames = Frames::new();
    craft_ui::testing::windows::set_os(&frames.ctx, Os::Windows);
    frames.root(RootEnv::default().alt_code_pages(AltCodePages::new(1252, 437)));
    frames.idle(3, &mut show);
    // Plays `sequence`, then a frame with none; returns the field's text and the key events that reached egui, each
    // with whether it is a press.
    let send = |frames: &mut Frames, show: &mut dyn FnMut(&mut egui::Ui), sequence: Vec<Vec<Event>>| {
        reached.borrow_mut().clear();
        typed.borrow_mut().clear();
        for events in sequence {
            frames.frame(events, &mut *show);
        }
        frames.frame(Vec::new(), &mut *show);
        (typed.take(), reached.take())
    };
    let next_frame = || {
        let mut frames = code("0092");
        frames.push(composed_on_key(Key::Backslash, "\\"));
        frames
    };
    let same_frame = || {
        let mut frames = code("65");
        if let Some(release) = frames.last_mut() {
            release.extend(composed_on_key(Key::A, "A"));
        }
        frames
    };
    let then_pressed = || {
        let mut frames = code("0233");
        frames.push(vec![key_press(Key::A, Modifiers::NONE), text("a"), key_release(Key::A, Modifiers::NONE)]);
        frames
    };
    // Above 255 Windows reduces the code to a byte: 321 is 65, `A`, while ours is U+0141.
    let reduced = || {
        let mut frames = code("321");
        frames.push(composed_on_key(Key::A, "A"));
        frames
    };
    // A key egui has no physical key for (a JIS key typing `\`) pressed after a code whose character is `A`.
    let unmapped = || {
        let mut frames = code("65");
        frames.push(composed_on_key(Key::Backslash, "\\"));
        frames
    };

    // With nothing focused, egui's input holds every key event no component took. The digits' releases reach it too.
    let of = |keys: Vec<(Key, bool)>, key: Key| keys.into_iter().filter(|(k, _)| *k == key).collect::<Vec<_>>();
    let (_, keys) = send(&mut frames, &mut show, next_frame());
    assert_eq!(of(keys, Key::Backslash), [], "a carrier press and its release in the next frame do not reach egui");
    let (_, keys) = send(&mut frames, &mut show, same_frame());
    assert_eq!(of(keys, Key::A), [], "a carrier press and its release in the release's frame do not reach egui");
    let (_, keys) = send(&mut frames, &mut show, then_pressed());
    assert_eq!(of(keys, Key::A), [(Key::A, true), (Key::A, false)], "a key the user presses after a code reaches egui");
    let (_, keys) = send(&mut frames, &mut show, reduced());
    assert_eq!(of(keys, Key::A), [], "the carrier of the byte a code above 255 reduces to does not reach egui");
    let (_, keys) = send(&mut frames, &mut show, unmapped());
    assert_eq!(of(keys, Key::Backslash), [(Key::Backslash, true), (Key::Backslash, false)], "another key with no physical key reaches egui");
    // The carrier's release never comes (the platform drops it with a held backslash key's), then the user presses
    // that key with no physical key in egui: its release reaches egui with its press.
    let mut lost_release = code("0092");
    lost_release.push(composed_on_key(Key::Backslash, "\\")[..2].to_vec());
    lost_release.push(composed_on_key(Key::Backslash, "\\"));
    let (_, keys) = send(&mut frames, &mut show, lost_release);
    assert_eq!(of(keys, Key::Backslash), [(Key::Backslash, true), (Key::Backslash, false)], "a carrier with no release keeps no later release");
    // A code the platform sends nothing after, then focus leaves the window and comes back: a key with no physical key
    // in egui that types the code's character is the user's.
    let mut refocused = code("0092");
    refocused.push(vec![Event::WindowFocused(false)]);
    refocused.push(vec![Event::WindowFocused(true)]);
    refocused.push(composed_on_key(Key::Backslash, "\\"));
    let (_, keys) = send(&mut frames, &mut show, refocused);
    assert_eq!(of(keys, Key::Backslash), [(Key::Backslash, true), (Key::Backslash, false)], "a focus loss ends the code's echo");
    // Windows composes nothing for a top-row code: a key with no physical key in egui that types the code's character
    // right after it, with no focus change, is the user's.
    let top_row = || {
        let mut frames = top_row_code("0092");
        frames.push(composed_on_key(Key::Backslash, "\\"));
        frames
    };
    let (_, keys) = send(&mut frames, &mut show, top_row());
    assert_eq!(of(keys, Key::Backslash), [(Key::Backslash, true), (Key::Backslash, false)], "a press after a top-row code reaches egui");

    click(&mut frames, AT.center(), &mut show);
    frames.idle(1, &mut show);
    assert_eq!(send(&mut frames, &mut show, reduced()).0, "\u{141}", "above 255 ours stays and the carried byte is dropped");
    assert_eq!(send(&mut frames, &mut show, unmapped()).0, "A\\", "another key with no physical key types as normal");
    assert_eq!(send(&mut frames, &mut show, next_frame()).0, "\\", "a carrier press in the next frame types nothing more");
    assert_eq!(send(&mut frames, &mut show, same_frame()).0, "A", "a carrier press in the release's frame types nothing more");
    assert_eq!(send(&mut frames, &mut show, then_pressed()).0, "éa", "a key the user presses after a code types as normal");
    assert_eq!(send(&mut frames, &mut show, top_row()).0, "\\\\", "a key pressed after a top-row code types as normal");
}

/// Alt with the digit 3, which the host canvas of the next trial claims.
const ALT_3: craft_keymap::Chord = craft_keymap::Chord::new(craft_keymap::Mods::ALT, craft_keymap::Key::Num3);

/// An app's Alt+digit shortcut on Windows and Linux: the app's own egui canvas (`host_canvas`) claims Alt+3. With
/// nothing focused the canvas is the window's key target, so Alt-code entry leaves the claimed press and egui's input
/// keeps it for the app, on the keypad or the top row (egui names both digits `Num3`), while an unclaimed Alt+5 still
/// folds into a code. With the canvas focused, the claimed press still reaches egui. A focused text field types Alt
/// codes again, with the claimed digit among them.
#[trial]
fn an_alt_digit_a_host_canvas_claims_reaches_the_app_and_a_field_still_types_codes() {
    for os in [Os::Windows, Os::Linux] {
        let canvas = named_id("alt digit canvas");
        let typed = Rc::new(RefCell::new(String::new()));
        let reached = Rc::new(RefCell::new(Vec::<Key>::new()));
        let mut show = {
            let (typed, reached) = (Rc::clone(&typed), Rc::clone(&reached));
            move |ui: &mut egui::Ui| {
                let alt_digits: Vec<Key> = ui.input(|input| {
                    input
                        .events
                        .iter()
                        .filter_map(|event| match event {
                            Event::Key { key, pressed: true, modifiers, .. } if modifiers.alt => Some(*key),
                            _ => None,
                        })
                        .collect()
                });
                reached.borrow_mut().extend(alt_digits);
                widget(ui, canvas);
                host_canvas(ui.ctx(), canvas, KeyUse::CANVAS.with_claims(&[ALT_3]));
                Probe::new(&typed).label("Text").id_salt("alt_code_field").show_at(ui, AT);
            }
        };
        let mut frames = Frames::new();
        craft_ui::testing::windows::set_os(&frames.ctx, os);
        frames.root(RootEnv::default().alt_code_pages(AltCodePages::new(1252, 437)));
        frames.idle(3, &mut show);
        // Plays `sequence`, then a frame with none; returns the Alt presses that reached egui and the field's text.
        let send = |frames: &mut Frames, show: &mut dyn FnMut(&mut egui::Ui), sequence: Vec<Vec<Event>>| {
            reached.borrow_mut().clear();
            typed.borrow_mut().clear();
            for events in sequence {
                frames.frame(events, &mut *show);
            }
            frames.frame(Vec::new(), &mut *show);
            (reached.take(), typed.take())
        };

        let (keys, _) = send(&mut frames, &mut show, code("3"));
        assert!(keys.contains(&Key::Num3), "{os:?}: with nothing focused, the canvas's claimed Alt+3 reaches egui: {keys:?}");
        let (keys, _) = send(&mut frames, &mut show, top_row_code("3"));
        assert!(keys.contains(&Key::Num3), "{os:?}: the canvas's claimed top-row Alt+3 reaches egui too: {keys:?}");
        let (keys, _) = send(&mut frames, &mut show, code("5"));
        assert!(!keys.contains(&Key::Num5), "{os:?}: an unclaimed Alt+5 folds into an Alt code: {keys:?}");

        request(&frames.ctx, FocusTarget::Id(canvas));
        let (keys, _) = send(&mut frames, &mut show, code("3"));
        assert!(keys.contains(&Key::Num3), "{os:?}: the focused canvas's claimed Alt+3 reaches egui: {keys:?}");

        click(&mut frames, AT.center(), &mut show);
        frames.idle(1, &mut show);
        let (keys, text) = send(&mut frames, &mut show, code("0233"));
        assert_eq!(text, "é", "{os:?}: the focused field types the code, its 3 included");
        assert!(keys.is_empty(), "{os:?}: no digit of the code reaches egui: {keys:?}");
    }
}

/// The root of an app that keeps Alt codes to the keypad.
fn keypad_root() -> RootEnv {
    RootEnv::default().alt_code_pages(AltCodePages::new(1252, 437)).alt_code_keys(AltCodeKeys::Keypad)
}

/// An app that keeps Alt codes to the keypad (`AltCodeKeys::Keypad`) on Windows and Linux: keypad digits type codes
/// as before, and a top-row Alt+digit stays a key press. With nothing focused it reaches egui for the app's
/// shortcuts; a focused text field types the digit's own text, and the Alt release after it is no lone Alt. A top-row
/// digit typed during a keypad code ends that code like any other key. macOS has no Alt codes either way.
#[trial]
fn with_keypad_alt_codes_a_top_row_alt_digit_stays_a_key_press() {
    for os in [Os::Windows, Os::Linux] {
        let typed = Rc::new(RefCell::new(String::new()));
        let reached = Rc::new(RefCell::new(Vec::<Key>::new()));
        let mut show = {
            let (typed, reached) = (Rc::clone(&typed), Rc::clone(&reached));
            move |ui: &mut egui::Ui| {
                let alt_digits: Vec<Key> = ui.input(|input| {
                    input
                        .events
                        .iter()
                        .filter_map(|event| match event {
                            Event::Key { key, pressed: true, modifiers, .. } if modifiers.alt => Some(*key),
                            _ => None,
                        })
                        .collect()
                });
                reached.borrow_mut().extend(alt_digits);
                Probe::new(&typed).label("Text").id_salt("alt_code_field").show_at(ui, AT);
            }
        };
        let mut frames = Frames::new();
        craft_ui::testing::windows::set_os(&frames.ctx, os);
        frames.root(keypad_root());
        frames.idle(3, &mut show);
        // Plays `sequence`, then a frame with none; returns the Alt presses that reached egui and the field's text.
        let send = |frames: &mut Frames, show: &mut dyn FnMut(&mut egui::Ui), sequence: Vec<Vec<Event>>| {
            reached.borrow_mut().clear();
            typed.borrow_mut().clear();
            for events in sequence {
                frames.frame(events, &mut *show);
            }
            frames.frame(Vec::new(), &mut *show);
            (reached.take(), typed.take())
        };

        let (keys, _) = send(&mut frames, &mut show, top_row_code("5"));
        assert!(keys.contains(&Key::Num5), "{os:?}: with nothing focused, a top-row Alt+5 reaches egui: {keys:?}");
        let (keys, _) = send(&mut frames, &mut show, code("5"));
        assert!(!keys.contains(&Key::Num5), "{os:?}: a keypad Alt+5 folds into an Alt code: {keys:?}");

        click(&mut frames, AT.center(), &mut show);
        frames.idle(1, &mut show);
        let (keys, text) = send(&mut frames, &mut show, code("0233"));
        assert_eq!(text, "é", "{os:?}: the focused field types a keypad code");
        assert!(keys.is_empty(), "{os:?}: no digit of the keypad code reaches egui: {keys:?}");
        let mixed = vec![vec![alt(true)], digit('0'), digit('2'), top_row_digit('9'), digit('6'), digit('5'), vec![alt(false)]];
        let (_, text) = send(&mut frames, &mut show, mixed);
        assert_eq!(text, "9A", "{os:?}: a top-row digit ends the keypad code under way and types its own text");

        let mut field = Session::with_root(os, keypad_root());
        let top_row = field.send(top_row_code("0233"));
        assert_eq!(top_row, self::typed("0233"), "{os:?}: the top-row digits type their own text, and Alt's release is no lone Alt");
        let lone = field.send(vec![vec![alt(true)], vec![alt(false)]]);
        assert_eq!(lone, Typed { text: String::new(), lone_alt: true }, "{os:?}: a lone Alt in the field alerts");
    }

    let mut mac = Session::with_root(Os::Mac, keypad_root());
    let option = mac.send(code("0233"));
    assert!(!option.text.contains('é'), "macOS has no Alt codes: {option:?}");
    assert!(!option.lone_alt, "macOS has no lone Alt either");
}

/// Alt with the digit 2, which the focused canvas of the next trial claims, as a tool that edits text there can.
const ALT_2: craft_keymap::Chord = craft_keymap::Chord::new(craft_keymap::Mods::ALT, craft_keymap::Key::Num2);

/// An app that keeps Alt codes to the keypad, with a focused canvas that claims Alt+2, on Windows and Linux: the
/// keypad 2 of a code is a digit of the code and not the claimed chord, so Alt with keypad 0 2 3 3 types é and no
/// Alt+2 press reaches egui. A top-row Alt+2 is still the canvas's chord and reaches egui.
#[trial]
fn with_keypad_alt_codes_a_claimed_keypad_digit_still_types_the_code() {
    for os in [Os::Windows, Os::Linux] {
        let canvas = named_id("claimed keypad digit canvas");
        let reached = Rc::new(RefCell::new(Vec::<Key>::new()));
        let texts = Rc::new(RefCell::new(Vec::<String>::new()));
        let mut show = {
            let (reached, texts) = (Rc::clone(&reached), Rc::clone(&texts));
            move |ui: &mut egui::Ui| {
                ui.input(|input| {
                    for event in &input.events {
                        match event {
                            Event::Key { key, pressed: true, modifiers, .. } if modifiers.alt => reached.borrow_mut().push(*key),
                            Event::Text(text) => texts.borrow_mut().push(text.clone()),
                            _ => {}
                        }
                    }
                });
                widget(ui, canvas);
                host_canvas(ui.ctx(), canvas, KeyUse::CANVAS.with_claims(&[ALT_2]));
            }
        };
        let mut frames = Frames::new();
        craft_ui::testing::windows::set_os(&frames.ctx, os);
        frames.root(keypad_root());
        frames.idle(3, &mut show);
        request(&frames.ctx, FocusTarget::Id(canvas));
        frames.idle(1, &mut show);
        // Plays `sequence`, then a frame with none; returns the Alt presses and the texts that reached egui.
        let send = |frames: &mut Frames, show: &mut dyn FnMut(&mut egui::Ui), sequence: Vec<Vec<Event>>| {
            reached.borrow_mut().clear();
            texts.borrow_mut().clear();
            for events in sequence {
                frames.frame(events, &mut *show);
            }
            frames.frame(Vec::new(), &mut *show);
            (reached.take(), texts.take())
        };

        let (keys, texts) = send(&mut frames, &mut show, code("0233"));
        assert_eq!(texts, ["é"], "{os:?}: the keypad code types its character, its claimed 2 included");
        assert!(!keys.contains(&Key::Num2), "{os:?}: the keypad 2 of a code does not run the claimed chord: {keys:?}");
        let (keys, _) = send(&mut frames, &mut show, top_row_code("2"));
        assert!(keys.contains(&Key::Num2), "{os:?}: a top-row Alt+2 is still the canvas's chord: {keys:?}");
    }
}

/// An app that keeps Alt codes to the keypad, with a capture of Alt+2 (as a dialog holds its Alt+digit keys whatever
/// has focus) and a focused text field, on Windows and Linux: the keypad 2 of a code is a digit of the code and the
/// capture does not take it, so Alt with keypad 0 2 3 3 types é in the field. A top-row Alt+2 is still the capture's.
#[trial]
fn with_keypad_alt_codes_a_captured_keypad_digit_still_types_the_code() {
    for os in [Os::Windows, Os::Linux] {
        let typed = Rc::new(RefCell::new(String::new()));
        let taken = Rc::new(Cell::new(0_usize));
        let mut show = {
            let (typed, taken) = (Rc::clone(&typed), Rc::clone(&taken));
            move |ui: &mut egui::Ui| {
                let owner = named_id("captured keypad digit keys");
                craft_ui::runtime::keys::capture(ui.ctx(), owner, ALT_2);
                while take_claimed(ui.ctx(), owner, ALT_2) {
                    taken.set(taken.get() + 1);
                }
                Probe::new(&typed).label("Text").id_salt("alt_code_field").show_at(ui, AT);
            }
        };
        let mut frames = Frames::new();
        craft_ui::testing::windows::set_os(&frames.ctx, os);
        frames.root(keypad_root());
        frames.idle(3, &mut show);
        click(&mut frames, AT.center(), &mut show);
        frames.idle(1, &mut show);
        // Plays `sequence`, then a frame with none; returns how often the capture took Alt+2 and the field's text.
        let send = |frames: &mut Frames, show: &mut dyn FnMut(&mut egui::Ui), sequence: Vec<Vec<Event>>| {
            taken.set(0);
            typed.borrow_mut().clear();
            for events in sequence {
                frames.frame(events, &mut *show);
            }
            frames.frame(Vec::new(), &mut *show);
            (taken.get(), typed.take())
        };

        let (count, text) = send(&mut frames, &mut show, code("0233"));
        assert_eq!(text, "é", "{os:?}: the keypad code types its character, its captured 2 included");
        assert_eq!(count, 0, "{os:?}: the keypad 2 of a code is not the capture's");
        let (count, text) = send(&mut frames, &mut show, top_row_code("2"));
        assert_eq!(count, 1, "{os:?}: a top-row Alt+2 is still the capture's");
        assert_eq!(text, "", "{os:?}: the captured top-row press types nothing");
    }
}

/// A host that composes keypad codes itself, from the platform's own key messages, takes their digits out of the
/// input and says so (`alt_code_digits_taken`). The raw-input step then sees Alt go down and up with no key between,
/// and the release is still no lone Alt: a field that holds drafts does not alert, and with nothing focused a tool
/// that claims the Alt tap does not get it (nor would the menu bar take focus). The mark ends at that release, and a
/// focus loss before it clears it, so the next lone Alt alerts again.
#[trial]
fn an_alt_hold_whose_digits_the_host_took_out_is_no_lone_alt() {
    for os in [Os::Windows, Os::Linux] {
        let mut session = Session::with_root(os, keypad_root());
        let mut show = session.show();
        take_output(&session.frames.ctx);
        session.frames.frame(vec![alt(true)], &mut show);
        alt_code_digits_taken(&session.frames.ctx, ViewportId::ROOT);
        for events in [Vec::new(), vec![alt(false), text("é")], Vec::new()] {
            session.frames.frame(events, &mut show);
        }
        let composed = Typed { text: session.typed.take(), lone_alt: take_output(&session.frames.ctx).refused };
        assert_eq!(composed, typed("é"), "{os:?}: the host's character is typed and its Alt release does not alert");
        let lone = session.send(vec![vec![alt(true)], vec![alt(false)]]);
        assert_eq!(lone, Typed { text: String::new(), lone_alt: true }, "{os:?}: the next lone Alt alerts");

        // The hold's release went to another window: the mark goes with it.
        session.frames.frame(vec![alt(true)], &mut show);
        alt_code_digits_taken(&session.frames.ctx, ViewportId::ROOT);
        for events in [vec![Event::WindowFocused(false)], vec![Event::WindowFocused(true)], Vec::new()] {
            session.frames.frame(events, &mut show);
        }
        let lone = session.send(vec![vec![alt(true)], vec![alt(false)]]);
        assert_eq!(lone, Typed { text: String::new(), lone_alt: true }, "{os:?}: a mark whose release went elsewhere leaves nothing");
    }

    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let tool = named_id("alt tap tool");
        let taps = Rc::new(Cell::new(0));
        let mut show = {
            let taps = Rc::clone(&taps);
            move |ui: &mut egui::Ui| {
                taps.set(taps.get() + usize::from(take_alt_tap(ui.ctx(), tool)));
                claim_alt_tap(ui.ctx(), tool);
            }
        };
        let mut frames = Frames::new();
        craft_ui::testing::windows::set_os(&frames.ctx, os);
        frames.root(keypad_root());
        frames.idle(2, &mut show);
        frames.frame(vec![alt(true)], &mut show);
        alt_code_digits_taken(&frames.ctx, ViewportId::ROOT);
        for events in [Vec::new(), vec![alt(false), text("é")], Vec::new()] {
            frames.frame(events, &mut show);
        }
        assert_eq!(taps.get(), 0, "{os:?}: the Alt release of the host's code is no Alt tap");
        frames.frame(vec![alt(true)], &mut show);
        frames.frame(vec![alt(false)], &mut show);
        frames.idle(1, &mut show);
        assert_eq!(taps.get(), 1, "{os:?}: the next lone Alt is a tap");
    }
}

/// Cancels the injected step that the next frame takes behind a real press, which holds it for the frame after.
fn cancel_held(session: &mut Session) {
    let mut show = session.show();
    let at = AT.center();
    session.frames.frame(vec![craft_ui::testing::pointer::moved(at), craft_ui::testing::pointer::press(at)], &mut show);
    assert!(WindowHost::of(&session.frames.ctx).cancel_injected(), "the step was still pending");
}

/// An injected Alt release that completes a code owns the character it types: cancelled while held, it types nothing.
#[trial]
fn a_cancelled_alt_release_types_no_character() {
    for cancelled in [false, true] {
        let mut session = Session::new(Os::Linux, AltCodePages::new(1252, 437));
        let mut show = session.show();
        // A chord is two steps: the press, then the release of the key and Alt together.
        WindowHost::of(&session.frames.ctx).inject_key(ViewportId::ROOT, craft_keymap::Key::Num6, craft_keymap::Mods::ALT, false);
        session.frames.frame(Vec::new(), &mut show);
        if cancelled {
            cancel_held(&mut session);
        }
        session.frames.frame(vec![craft_ui::testing::pointer::release(AT.center())], &mut show);
        session.frames.idle(3, &mut show);
        assert_eq!(session.typed.borrow().is_empty(), cancelled, "cancelled: {cancelled}, typed {:?}", session.typed.borrow());
    }
}

/// A cancelled Alt+digit press of which nothing arrived holds nothing after, though the Alt-code fold took its digit out.
#[trial]
fn a_cancelled_alt_digit_holds_nothing() {
    let mut session = Session::new(Os::Linux, AltCodePages::new(1252, 437));
    let host = WindowHost::of(&session.frames.ctx);
    host.inject_key(ViewportId::ROOT, craft_keymap::Key::Num6, craft_keymap::Mods::ALT, true);
    cancel_held(&mut session);
    host.end_injection();
    let seen: Rc<RefCell<Vec<Event>>> = Rc::default();
    let log = Rc::clone(&seen);
    session.frames.idle(4, move |ui| ui.input(|input| log.borrow_mut().extend(input.events.iter().cloned())));
    let released = seen.borrow().iter().any(|event| matches!(event, Event::Key { .. } | Event::ModifiersChanged(_)));
    assert!(!released, "ending the session has nothing to release: {:?}", seen.borrow());
}

/// A cancelled Alt+digit press of which nothing arrived leaves the Alt code too: the next code is only its own digits,
/// whether or not the input session ended in between.
#[trial]
fn a_cancelled_alt_digit_is_not_in_the_next_code() {
    for ended in [false, true] {
        let mut session = Session::new(Os::Linux, AltCodePages::new(1252, 437));
        let mut show = session.show();
        let host = WindowHost::of(&session.frames.ctx);
        host.inject_key(ViewportId::ROOT, craft_keymap::Key::Num6, craft_keymap::Mods::ALT, true);
        cancel_held(&mut session);
        if ended {
            host.end_injection();
        }
        session.frames.frame(vec![craft_ui::testing::pointer::release(AT.center())], &mut show);
        session.frames.idle(3, &mut show);
        host.inject_key(ViewportId::ROOT, craft_keymap::Key::Num5, craft_keymap::Mods::ALT, false);
        session.frames.idle(4, &mut show);
        assert_eq!(*session.typed.borrow(), "♣", "session ended: {ended}");
    }
}

/// A cancelled injected digit leaves the code the user is typing as the user typed it, digits typed while the
/// injected one was held included.
#[trial]
fn a_cancelled_alt_digit_keeps_the_users_own_code() {
    use craft_ui::testing::pointer::{press, release};
    let mut session = Session::new(Os::Linux, AltCodePages::new(1252, 437));
    let mut show = session.show();
    for events in [vec![alt(true)], digit('0'), digit('2')] {
        session.frames.frame(events, &mut show);
    }
    let host = WindowHost::of(&session.frames.ctx);
    host.inject_key(ViewportId::ROOT, craft_keymap::Key::Num9, craft_keymap::Mods::ALT, true);
    // One press arrives in each frame, so the step behind the third is still held after the next frame.
    let at = AT.center();
    session.frames.frame(vec![press(at), release(at), press(at), release(at), press(at)], &mut show);
    session.frames.frame(digit('3'), &mut show);
    assert!(host.cancel_injected(), "the step was still pending");
    session.frames.frame(digit('3'), &mut show);
    session.frames.frame(vec![release(at), alt(false)], &mut show);
    session.frames.idle(3, &mut show);
    assert_eq!(*session.typed.borrow(), "é");
}
