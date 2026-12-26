//! What the key stage makes of the events that carry text or a chord without a plain press of their own: a text with
//! no press, a press an input method typed through with Alt, a second press of a held key, and a clipboard event with
//! Shift held. Each trial binds the window's Toggle Panels command to the chord under test and
//! reads whether it ran.

use craft_behavior::{EditCommand, Input};
use craft_host::target::Os;
use craft_keymap::{Chord, Key as ChordKey, Mods, Overrides};
use craft_ui::contract::Tracked;
use craft_ui::runtime::commands::{
    AppCatalog, Binding, ChromeCommand, CommandDef, CommandInput, CommandSet as _, CommandState, CommandStates, EditCommands, Scope, TypingRule,
};
use craft_ui::runtime::focus::{FocusTarget, KeyUse, request};
use craft_ui::runtime::frame::take_output;
use craft_ui::runtime::windows::{KeyEquivalent, WindowHost};
use craft_ui::testing::focus::{Stop, intents_of, key_release, named_id, register_stop, widget};
use craft_ui::testing::input::{key_press, text};
use craft_ui::testing::pointer::drag;
use craft_ui::testing::{Frames, trial};
use egui::{Event, ImeEvent, Key, Modifiers, Rect, Ui, ViewportId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// What the window's text field read in a pass: the texts egui's input held for it and the edits routed to it.
#[derive(Default)]
struct Field {
    typed: Vec<String>,
    edits: Vec<EditCommand>,
}

/// Frames of a window with a document canvas and a text field, whose Toggle Panels command is bound to `chord` alone.
fn frames_for(chord: Chord) -> Frames {
    let mut overrides = Overrides::default();
    overrides.insert(ChromeCommand::TogglePanels.id(), vec![chord.to_string()]);
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().overrides(Arc::new(overrides)));
    frames
}

/// The window's pass: the canvas and the field, which records what it read into `field`.
fn window(field: &RefCell<Field>) -> impl FnMut(&mut Ui) + '_ {
    move |ui: &mut Ui| {
        let (canvas, id) = (named_id("typed_canvas"), named_id("typed_field"));
        widget(ui, canvas);
        register_stop(ui.ctx(), Stop::new(canvas, KeyUse::CANVAS));
        widget(ui, id);
        register_stop(ui.ctx(), Stop::new(id, KeyUse::of(Input::Text)).text());
        let mut field = field.borrow_mut();
        ui.input(|input| {
            field.typed.extend(input.events.iter().filter_map(|event| match event {
                Event::Text(text) => Some(text.clone()),
                _ => None,
            }))
        });
        let mut intents = intents_of(ui.ctx(), Some(id), false);
        while let Some(edit) = intents.take_edit() {
            field.edits.push(edit);
        }
    }
}

/// Runs one frame of `events` and returns whether the bound command ran, clearing what the field read before it.
fn ran(frames: &mut Frames, show: &mut impl FnMut(&mut Ui), field: &RefCell<Field>, events: Vec<Event>) -> bool {
    *field.borrow_mut() = Field::default();
    frames.frame(events, &mut *show);
    !take_output(&frames.ctx).chrome_toggles.is_empty()
}

/// Settles the window with the field focused, or nothing focused.
fn settle(frames: &mut Frames, show: &mut impl FnMut(&mut Ui), focus_field: bool) {
    frames.idle(2, &mut *show);
    if focus_field {
        request(&frames.ctx, FocusTarget::Id(named_id("typed_field")));
        frames.idle(2, &mut *show);
    }
    take_output(&frames.ctx);
}

/// A text with no key press (Shift+~ arrives as `~` alone) runs the shortcut of the key it stands for with the held
/// modifiers, and a focused field types it instead. Guards against a key stage that read such a text as typing only,
/// so no shortcut and no claim ever saw it.
#[trial]
fn a_text_with_no_press_is_a_press_of_its_key() {
    let field = RefCell::new(Field::default());
    let mut frames = frames_for(Chord::new(Mods::SHIFT, ChordKey::Backtick));
    let mut show = window(&field);
    settle(&mut frames, &mut show, false);
    assert!(ran(&mut frames, &mut show, &field, vec![Event::ModifiersChanged(Modifiers::SHIFT), text("~")]), "`~` alone ran Shift+`");
    let mut frames = frames_for(Chord::new(Mods::SHIFT, ChordKey::Backtick));
    settle(&mut frames, &mut show, true);
    assert!(!ran(&mut frames, &mut show, &field, vec![Event::ModifiersChanged(Modifiers::SHIFT), text("~")]), "the field's typing");
    assert_eq!(field.borrow().typed, ["~"], "the focused field types it");
}

/// A press of a key that is down already is a repeat, whatever the platform says: it runs no shortcut again. Guards
/// against a key stage that read the repeat flag from the raw event only.
#[trial]
fn a_second_press_of_a_held_key_runs_no_shortcut_again() {
    let field = RefCell::new(Field::default());
    let mut frames = frames_for(Chord::plain(ChordKey::S));
    let mut show = window(&field);
    settle(&mut frames, &mut show, false);
    assert!(ran(&mut frames, &mut show, &field, vec![key_press(Key::S, Modifiers::NONE)]), "the first press runs the command");
    assert!(!ran(&mut frames, &mut show, &field, vec![key_press(Key::S, Modifiers::NONE)]), "a second press with S still down is a repeat");
    frames.frame(vec![key_release(Key::S, Modifiers::NONE)], &mut show);
    assert!(ran(&mut frames, &mut show, &field, vec![key_press(Key::S, Modifiers::NONE)]), "a press after the release runs it again");
}

/// A held key equivalent's auto-repeat is a repeat, which runs no shortcut, and leaves the key free: the next tap of
/// the chord runs it again. Guards against a repeat that the filter turned into a fresh press (each repeat of a held
/// menu shortcut ran its command) and against one left down.
#[trial]
fn a_menu_key_equivalents_auto_repeat_runs_no_shortcut() {
    let field = RefCell::new(Field::default());
    let chord = Chord::new(Mods::CMD, ChordKey::S);
    let mut frames = frames_for(chord);
    let mut show = window(&field);
    settle(&mut frames, &mut show, false);
    let mut from_menu = |equivalent| {
        WindowHost::of(&frames.ctx).key_equivalent(ViewportId::ROOT, equivalent);
        ran(&mut frames, &mut show, &field, vec![Event::ModifiersChanged(Modifiers::COMMAND)])
    };
    assert!(from_menu(KeyEquivalent::Tap(chord)), "Cmd+S from the menu ran");
    assert!(!from_menu(KeyEquivalent::Repeat(chord)), "its auto-repeat runs nothing");
    assert!(from_menu(KeyEquivalent::Tap(chord)), "the next Cmd+S runs again");
}

/// Menu equivalents and injected keys must carry the same physical Control key on each platform.
#[trial]
fn synthetic_control_shortcuts_work_on_mac_and_windows() {
    let field = RefCell::new(Field::default());
    let chord = Chord::new(Mods::CTRL, ChordKey::S);
    for os in [Os::Mac, Os::Windows] {
        for menu in [true, false] {
            let mut frames = frames_for(chord);
            craft_ui::testing::windows::set_os(&frames.ctx, os);
            let mut show = window(&field);
            settle(&mut frames, &mut show, false);
            let host = WindowHost::of(&frames.ctx);
            if menu {
                host.key_equivalent(ViewportId::ROOT, KeyEquivalent::Tap(chord));
            } else {
                host.inject_key(ViewportId::ROOT, chord.key, chord.mods, false);
            }
            frames.idle(4, &mut show);
            assert_eq!(take_output(&frames.ctx).chrome_toggles.len(), 1, "{os:?}, menu equivalent: {menu}");
        }
    }
}

/// In a focused field, a bound Alt chord that an input method types through (its commit follows the press) is typing:
/// the field takes the commit and the command does not run. With its key's text the press runs the command. Guards
/// against a key stage that ran the command and let the input method's text through as well.
#[trial]
fn an_alt_chord_an_input_method_types_through_runs_no_command() {
    let field = RefCell::new(Field::default());
    let mut frames = frames_for(Chord::new(Mods::ALT, ChordKey::G));
    let mut show = window(&field);
    settle(&mut frames, &mut show, true);
    let alt_g =
        |then: Event| vec![Event::ModifiersChanged(Modifiers::ALT), key_press(Key::G, Modifiers::ALT), then, key_release(Key::G, Modifiers::ALT)];
    assert!(ran(&mut frames, &mut show, &field, alt_g(text("g"))), "with its key's text the press runs the command");
    assert!(!ran(&mut frames, &mut show, &field, alt_g(Event::Ime(ImeEvent::Commit("ğ".into())))), "an input method's commit is typing");
}

/// A Cut with Cmd and Shift held is Cmd+Shift+X, the app's chord, not the focused field's Cut; a plain Cmd+X Cut stays
/// the field's. Guards against a key stage that gave every clipboard event to a field that lists the edit, whatever
/// the modifiers.
#[trial]
fn a_cut_with_shift_held_is_the_apps_chord() {
    let field = RefCell::new(Field::default());
    let mut frames = frames_for(Chord::new(Mods { shift: true, ..Mods::CMD }, ChordKey::X));
    let mut show = window(&field);
    settle(&mut frames, &mut show, true);
    let shifted = vec![Event::ModifiersChanged(Modifiers::COMMAND | Modifiers::SHIFT), Event::Cut];
    assert!(ran(&mut frames, &mut show, &field, shifted), "Cmd+Shift+X ran its command");
    assert!(field.borrow().edits.is_empty(), "the field cut nothing: {:?}", field.borrow().edits);
    assert!(!ran(&mut frames, &mut show, &field, vec![Event::ModifiersChanged(Modifiers::COMMAND), Event::Cut]), "Cmd+X runs no command");
    assert_eq!(field.borrow().edits, [EditCommand::Cut], "a plain Cut is the field's");
}

/// A Paste or a Cut with only Shift held came from Shift+Insert or Shift+Delete and runs what those chords are bound
/// to; it is never a Cmd+Shift chord, and neither is a Copy with only Shift held (they fall back to the plain clipboard
/// chord when the Shift key is free). Guards against a key stage that added Cmd to every clipboard event, so a
/// Shift+Insert paste ran Cmd+Shift+V (an app's paste as instance) and a Shift+Insert or Shift+Delete binding never ran.
#[trial]
fn a_clipboard_event_with_only_shift_held_is_its_shift_chord() {
    let field = RefCell::new(Field::default());
    let mut show = window(&field);
    let shift = |event: Event| vec![Event::ModifiersChanged(Modifiers::SHIFT), event];
    let cmd_shift = |key: ChordKey| Chord::new(Mods { shift: true, ..Mods::CMD }, key);
    let cases = [
        (Chord::new(Mods::SHIFT, ChordKey::Insert), Event::Paste("p".into()), true),
        (Chord::new(Mods::SHIFT, ChordKey::Delete), Event::Cut, true),
        (cmd_shift(ChordKey::V), Event::Paste("p".into()), false),
        (cmd_shift(ChordKey::X), Event::Cut, false),
        (cmd_shift(ChordKey::C), Event::Copy, false),
    ];
    for (chord, event, runs) in cases {
        let named = format!("{chord} for {event:?}");
        let mut frames = frames_for(chord);
        settle(&mut frames, &mut show, false);
        assert_eq!(ran(&mut frames, &mut show, &field, shift(event)), runs, "{named} with only Shift held");
    }
}

/// A Paste or a Cut with only Shift held whose Shift chord is bound to a command that is disabled now is that chord
/// and nothing else: it runs nothing, and it is not the plain clipboard chord either; with the Shift chord unbound it
/// is the plain chord (Cmd+V, Cmd+X). Guards against a key stage that fell back to Cmd+V or Cmd+X whenever the Shift
/// chord could not run, so a disabled Shift+Insert binding still pasted.
#[trial]
fn a_shift_clipboard_event_whose_shift_chord_is_bound_but_disabled_runs_nothing_else() {
    const HELD: &str = "typedTrial.heldShiftChord";
    let field = RefCell::new(Field::default());
    let mut show = window(&field);
    let shift = |event: Event| vec![Event::ModifiersChanged(Modifiers::SHIFT), event];
    let cases = [(ChordKey::Insert, ChordKey::V, Event::Paste("p".into())), (ChordKey::Delete, ChordKey::X, Event::Cut)];
    for (shift_key, plain_key, event) in cases {
        let named = format!("{event:?} with only Shift held");
        // The plain clipboard chord runs the window's command; the Shift chord is bound to a disabled app command.
        let mut overrides = Overrides::default();
        overrides.insert(ChromeCommand::TogglePanels.id(), vec![Chord::new(Mods::CMD, plain_key).to_string()]);
        let binding = Binding::parse(&Chord::new(Mods::SHIFT, shift_key).to_string()).expect("the trial's chord parses");
        let catalog = AppCatalog::new(vec![CommandDef::new(HELD, "Held Shift chord", Scope::app()).with_default(binding)], 1)
            .expect("the trial's catalog is valid");
        let mut states = CommandStates::new();
        states.set(HELD, CommandState::new().enabled(false));
        let mut frames = Frames::new();
        frames.commands(CommandInput::new().catalog(catalog).states(&Tracked::new(states)).overrides(Arc::new(overrides.clone())));
        settle(&mut frames, &mut show, false);
        assert!(!ran(&mut frames, &mut show, &field, shift(event.clone())), "{named}: a disabled Shift chord binding keeps it from the plain chord");
        // The same window with the Shift chord unbound: the event is the plain clipboard chord.
        let mut frames = Frames::new();
        frames.commands(CommandInput::new().overrides(Arc::new(overrides)));
        settle(&mut frames, &mut show, false);
        assert!(ran(&mut frames, &mut show, &field, shift(event)), "{named}: with the Shift chord unbound it is the plain chord");
    }
}

/// With Shift alone held, a Cut is Shift+Delete and a Paste is Shift+Insert, the Windows clipboard keys the platform
/// sends as those events, so their own bindings run; with Cmd beside Shift a Cut is Cmd+Shift+X again. Guards against a
/// key stage that read every clipboard event as a Cmd chord, so Shift+Delete (Ripple Delete) never ran (#199).
#[trial]
fn a_shift_only_cut_or_paste_is_shift_delete_or_shift_insert() {
    let field = RefCell::new(Field::default());
    let mut show = window(&field);
    let shift_only = |event: Event| vec![Event::ModifiersChanged(Modifiers::SHIFT), event];
    let cmd_shift_cut = || vec![Event::ModifiersChanged(Modifiers::COMMAND | Modifiers::SHIFT), Event::Cut];
    let paste = || Event::Paste("pasted".into());

    let mut frames = frames_for(Chord::new(Mods::SHIFT, ChordKey::Delete));
    settle(&mut frames, &mut show, false);
    assert!(ran(&mut frames, &mut show, &field, shift_only(Event::Cut)), "a Shift Cut ran Shift+Delete's command");
    assert!(field.borrow().edits.is_empty(), "nothing cut in the field: {:?}", field.borrow().edits);
    assert!(!ran(&mut frames, &mut show, &field, shift_only(paste())), "a Shift Paste is no Shift+Delete");
    assert!(!ran(&mut frames, &mut show, &field, cmd_shift_cut()), "with Cmd held the Cut is no Shift+Delete");

    let mut frames = frames_for(Chord::new(Mods::SHIFT, ChordKey::Insert));
    settle(&mut frames, &mut show, false);
    assert!(ran(&mut frames, &mut show, &field, shift_only(paste())), "a Shift Paste ran Shift+Insert's command");
    assert!(field.borrow().edits.is_empty(), "nothing pasted in the field: {:?}", field.borrow().edits);
    assert!(!ran(&mut frames, &mut show, &field, shift_only(Event::Cut)), "a Shift Cut is no Shift+Insert");

    let mut frames = frames_for(Chord::new(Mods { shift: true, ..Mods::CMD }, ChordKey::X));
    settle(&mut frames, &mut show, false);
    assert!(ran(&mut frames, &mut show, &field, cmd_shift_cut()), "Cmd and Shift with a Cut is Cmd+Shift+X");
    assert!(!ran(&mut frames, &mut show, &field, shift_only(Event::Cut)), "Shift alone with a Cut is no Cmd+Shift+X");
}

/// A Copy or a Cut while a read-only label holds a text selection is the selection's: egui copies the selected text
/// and the app's chord for the event (Cmd+X here) does not run, nor does any field edit; with no selection the same
/// Cut is the app's chord. Guards against a key stage that turned every clipboard event into a chord, so a selected
/// status message could never be copied (#2295).
#[trial]
fn a_label_selection_keeps_copy_and_cut() {
    const TEXT: &str = "selectable label text";
    let field = RefCell::new(Field::default());
    let label = Rc::new(Cell::new(Rect::NOTHING));
    let at = Rc::clone(&label);
    let mut base = window(&field);
    let mut show = move |ui: &mut Ui| {
        base(ui);
        at.set(ui.add(egui::Label::new(TEXT).selectable(true)).rect);
    };
    let cmd = |event: Event| vec![Event::ModifiersChanged(Modifiers::COMMAND), event];
    let mut frames = frames_for(Chord::new(Mods::CMD, ChordKey::X));
    settle(&mut frames, &mut show, false);
    assert!(ran(&mut frames, &mut show, &field, cmd(Event::Cut)), "with no selection a Cut is the app's Cmd+X");

    let rect = label.get();
    drag(&mut frames, rect.left_center() + egui::vec2(1.0, 0.0), egui::vec2(rect.width() - 2.0, 0.0), &mut show);
    take_output(&frames.ctx);
    assert!(!ran(&mut frames, &mut show, &field, cmd(Event::Cut)), "a Cut with a label selection runs no Cmd+X");
    assert!(field.borrow().edits.is_empty(), "the field cut nothing: {:?}", field.borrow().edits);
    assert!(!ran(&mut frames, &mut show, &field, cmd(Event::Copy)), "a Copy with a label selection runs no chord");
    assert!(
        frames.copied().iter().any(|copied| !copied.is_empty() && TEXT.contains(copied.as_str())),
        "the selection's Copy copied its text: {:?}",
        frames.copied()
    );
}

/// An app's alternate key for Cut (F2) is no edit of a focused field: under a typing rule that fires nothing while
/// typing it leaves the field alone, while the platform's Cmd+X still cuts. Guards against a key stage that gave a
/// field every binding of an edit command, the app's function-key aliases included.
#[trial]
fn an_apps_alternate_edit_key_is_no_field_edit() {
    let field = RefCell::new(Field::default());
    let alternate = CommandDef::new(EditCommands::Cut, "Cut", Scope::app()).with_default(Binding::parse("F2").expect("the trial's chord parses"));
    let catalog = AppCatalog::new(vec![alternate], 1).expect("the trial's catalog is valid").typing_rule(TypingRule::AllWait);
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    let mut show = window(&field);
    settle(&mut frames, &mut show, true);
    ran(&mut frames, &mut show, &field, vec![key_press(Key::F2, Modifiers::NONE), key_release(Key::F2, Modifiers::NONE)]);
    assert!(field.borrow().edits.is_empty(), "F2 cut nothing in the field: {:?}", field.borrow().edits);
    ran(&mut frames, &mut show, &field, vec![key_press(Key::X, Modifiers::COMMAND), key_release(Key::X, Modifiers::COMMAND)]);
    assert_eq!(field.borrow().edits, [EditCommand::Cut], "the platform's Cmd+X is the field's Cut");
}

/// On Windows/Linux where Ctrl folds into `cmd`, a Ctrl+Alt / AltGr key press keeps its `last_press` link to its
/// following `Event::Text` (preserving `claimed` when a bound shortcut claims the Alt chord so its text does not leak,
/// while unbound AltGr types normally); by contrast, a non-Alt Cmd chord followed in the same batch by `Event::Text`
/// without a key release does not pair with that text and still fires.
#[trial]
fn windows_alt_gr_preserves_last_press_while_cmd_chord_before_text_fires() {
    let field = RefCell::new(Field::default());
    let mut frames = frames_for(Chord::new(Mods { alt: true, ..Mods::CMD }, ChordKey::E));
    craft_ui::testing::windows::set_os(&frames.ctx, Os::Windows);
    let mut show = window(&field);
    settle(&mut frames, &mut show, true);
    let alt_gr_bound = vec![
        Event::ModifiersChanged(Modifiers::CTRL | Modifiers::ALT),
        key_press(Key::E, Modifiers::CTRL | Modifiers::ALT),
        text("€"),
        key_release(Key::E, Modifiers::CTRL | Modifiers::ALT),
    ];
    assert!(ran(&mut frames, &mut show, &field, alt_gr_bound), "bound Windows Ctrl+Alt chord still runs");
    assert!(field.borrow().typed.is_empty(), "last_press claims the Alt chord's text instead of leaking into the field");

    let alt_gr_unbound = vec![
        Event::ModifiersChanged(Modifiers::CTRL | Modifiers::ALT),
        key_press(Key::Q, Modifiers::CTRL | Modifiers::ALT),
        text("@"),
        key_release(Key::Q, Modifiers::CTRL | Modifiers::ALT),
    ];
    assert!(!ran(&mut frames, &mut show, &field, alt_gr_unbound), "unbound AltGr key runs no chord");
    assert_eq!(field.borrow().typed, ["@"], "focused field receives unbound AltGr character");

    let mut frames = frames_for(Chord::new(Mods::CMD, ChordKey::W));
    craft_ui::testing::windows::set_os(&frames.ctx, Os::Windows);
    let mut show = window(&field);
    settle(&mut frames, &mut show, true);
    let cmd_then_text = vec![Event::ModifiersChanged(Modifiers::COMMAND), key_press(Key::W, Modifiers::COMMAND), text("x")];
    assert!(ran(&mut frames, &mut show, &field, cmd_then_text), "Cmd+W before same-batch text still fires");
}

/// winit on Windows reports a press with AltGr held on a layout that has it as the right Alt key and no modifiers.
/// Outside typing it runs the command of Ctrl+Alt and never the bare key's; in a field it types and runs nothing. A
/// symbol the layout types with AltGr stays the symbol's own key while nothing binds the Ctrl+Alt chord. Once AltGr is
/// up, also when a modal in another window took its release, a bare key is a bare key again (storytold/photocraft#27027).
#[trial]
fn windows_alt_gr_without_modifiers_is_ctrl_alt_outside_typing() {
    let event = |key, physical, pressed| Event::Key { key, physical_key: Some(physical), pressed, repeat: false, modifiers: Modifiers::NONE };
    let alt_gr = |pressed| event(Key::AltRight, Key::AltRight, pressed);
    let tap = |key, physical| vec![event(key, physical, true), event(key, physical, false)];
    let with_alt_gr = |taps: Vec<Event>| [vec![alt_gr(true)], taps, vec![alt_gr(false)]].concat();
    let ctrl_alt = |key| Chord::new(Mods { alt: true, ..Mods::CMD }, key);
    let field = RefCell::new(Field::default());
    let mut show = window(&field);
    let mut opened = |chord, focus_field| {
        let mut frames = frames_for(chord);
        craft_ui::testing::windows::set_os(&frames.ctx, Os::Windows);
        settle(&mut frames, &mut show, focus_field);
        frames
    };
    let mut on_canvas = opened(ctrl_alt(ChordKey::Num0), false);
    let mut bare = opened(Chord::plain(ChordKey::Num0), false);
    let mut in_field = opened(ctrl_alt(ChordKey::Q), true);
    let mut bracket = opened(Chord::plain(ChordKey::OpenBracket), false);

    let mut show = window(&field);
    assert!(ran(&mut on_canvas, &mut show, &field, with_alt_gr(tap(Key::Num0, Key::Num0))), "AltGr+0 runs Ctrl+Alt+0");
    assert!(ran(&mut on_canvas, &mut show, &field, with_alt_gr(tap(Key::CloseCurlyBracket, Key::Num0))), "also where it types a brace");
    assert!(!ran(&mut on_canvas, &mut show, &field, tap(Key::Num0, Key::Num0)), "a bare 0 is no Ctrl+Alt+0");

    assert!(!ran(&mut bare, &mut show, &field, with_alt_gr(tap(Key::Num0, Key::Num0))), "AltGr+0 runs no bare 0");
    assert!(ran(&mut bare, &mut show, &field, tap(Key::Num0, Key::Num0)), "a bare 0 after AltGr is up runs");
    let dialog = ViewportId::from_hash_of("alt_gr_dialog");
    ran(&mut bare, &mut show, &field, vec![alt_gr(true)]);
    bare.frame_in_viewport(dialog, Vec::new(), |_| {});
    bare.app_modal(Some(dialog));
    bare.idle(1, &mut show);
    ran(&mut bare, &mut show, &field, vec![alt_gr(false)]);
    bare.app_modal(None);
    bare.idle(2, &mut show);
    assert!(ran(&mut bare, &mut show, &field, tap(Key::Num0, Key::Num0)), "a bare 0 runs after the modal took AltGr's release");

    let at = || vec![event(Key::Q, Key::Q, true), text("@"), event(Key::Q, Key::Q, false)];
    assert!(!ran(&mut in_field, &mut show, &field, with_alt_gr(at())), "AltGr+Q in a field runs no Ctrl+Alt+Q");
    assert_eq!(field.borrow().typed, ["@"], "the field types it");
    request(&in_field.ctx, FocusTarget::Id(named_id("typed_canvas")));
    in_field.idle(2, &mut show);
    let tab_then_at = [tap(Key::Tab, Key::Tab), with_alt_gr(at())].concat();
    assert!(!ran(&mut in_field, &mut show, &field, tab_then_at), "nor right behind the Tab that moves to the field");
    assert!(!ran(&mut in_field, &mut show, &field, Vec::new()), "nor in the frame after it");
    assert_eq!(field.borrow().typed, ["@"], "the field the Tab reached types it");
    request(&in_field.ctx, FocusTarget::Id(named_id("typed_canvas")));
    in_field.idle(2, &mut show);
    request(&in_field.ctx, FocusTarget::Id(named_id("typed_field")));
    assert!(!ran(&mut in_field, &mut show, &field, with_alt_gr(at())), "nor right after a request that moves the focus to the field");
    assert!(!ran(&mut in_field, &mut show, &field, Vec::new()), "nor in the frame after it");
    assert_eq!(field.borrow().typed, ["@"], "the field the request reached types it");
    request(&on_canvas.ctx, FocusTarget::Id(named_id("typed_field")));
    on_canvas.idle(2, &mut show);
    let tab_then_zero = [tap(Key::Tab, Key::Tab), with_alt_gr(tap(Key::Num0, Key::Num0))].concat();
    let behind_tab = ran(&mut on_canvas, &mut show, &field, tab_then_zero);
    let after_it = ran(&mut on_canvas, &mut show, &field, Vec::new());
    assert!(behind_tab || after_it, "AltGr+0 right behind the Tab that leaves the field runs Ctrl+Alt+0");

    assert!(ran(&mut bracket, &mut show, &field, with_alt_gr(tap(Key::OpenBracket, Key::Num8))), "`[` typed with AltGr is the `[` key");
}

/// A digit held down, then AltGr pressed on a layout where it types a symbol: the key's repeat is the symbol's Ctrl+Alt
/// press the key stage runs, so a hold reads the symbol's chord as held (storytold/photocraft#27027).
#[trial]
fn a_held_digit_repeating_with_alt_gr_holds_the_chord_of_the_symbol_it_types() {
    let event = |key, physical, pressed, repeat| Event::Key { key, physical_key: Some(physical), pressed, repeat, modifiers: Modifiers::NONE };
    let ctrl_alt = |key| Chord::new(Mods { alt: true, ..Mods::CMD }, key);
    let held = Cell::new(false);
    let field = RefCell::new(Field::default());
    let mut inner = window(&field);
    let mut show = |ui: &mut Ui| {
        inner(ui);
        let keys = craft_ui::runtime::keys::held_keys(ui.ctx());
        held.set(keys.holds(&ctrl_alt(ChordKey::OpenBracket), Mods::NONE));
    };
    let mut frames = frames_for(ctrl_alt(ChordKey::OpenBracket));
    craft_ui::testing::windows::set_os(&frames.ctx, Os::Windows);
    settle(&mut frames, &mut show, false);
    frames.frame(vec![event(Key::Num8, Key::Num8, true, false)], &mut show);
    assert!(!held.get(), "8 alone holds no Ctrl+Alt+[");
    let alt_gr = event(Key::AltRight, Key::AltRight, true, false);
    frames.frame(vec![alt_gr, event(Key::OpenBracket, Key::Num8, true, true)], &mut show);
    assert!(held.get(), "the repeat with AltGr holds Ctrl+Alt+[");
}
