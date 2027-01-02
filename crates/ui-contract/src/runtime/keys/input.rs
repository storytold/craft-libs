//! The input hook's key steps (H3): what it strips from each raw key event and records.

use super::route::{self, is_arrow, layout_of, leaves_field, types_text, undeclared_arrow};
use super::{AltTrack, Batch, EscapePress, LastPress, LeftClip, MenuKey, NavKeys, Press, Released, Shortcut, Stage, TabPress, Typed, current, with};
use crate::runtime::commands::{self, EditCommands, FirePhase, NavCommand, WindowShortcut};
use crate::runtime::egui::alt_code::DigitOwner;
use crate::runtime::egui::input::{self as raw_input, Arrived, KeyEvent, RawInput};
use crate::runtime::env::Env;
use crate::runtime::focus::{self, EditSet, EndKey, KeyUse};
use crate::runtime::frame::{ChromeToggle, request_chrome_toggle};
use crate::runtime::overlay;
use crate::runtime::sampler;
use craft_behavior::{EditCommand, OwnerClass};
use craft_host::target::{Os, Runtime};
use craft_keymap::{Chord, Key, KeyInput, Layout, Mods};
use egui::{Context, Event, Id, ViewportId};
use std::collections::HashMap;
use std::sync::Arc;

/// What the strip of one event decided.
struct Strip<'a> {
    os: Os,
    layout: &'a Layout,
    keeps_tab: bool,
    /// The focused stop keeps plain Tab but lets Shift+Tab move the focus (`KeyUse::shift_tab_leaves`).
    shift_tab_leaves: bool,
    pages: bool,
    /// The focused component reads every press as a chord (`OwnerClass::Recorder`).
    records: bool,
    /// The focused stop reads what is typed (`FocusedRecord::typed`).
    typed: bool,
    /// The focus is on something that takes text editing keys (`focus::typing`), a document editor included.
    typing: bool,
    /// The focused stop's key use, if a stop has the focus.
    stop_keys: Option<KeyUse>,
    /// A command waits for the clipboard content it asked for (`commands::request_paste_at`).
    paste_requested: bool,
    /// The focused stop takes the arrows as nudges (`FocusedRecord::nudges`).
    nudges: bool,
    /// The key use of the window's document canvas while nothing has the focus (`target_canvas`).
    canvas_keys: Option<KeyUse>,
    /// A press or a drag session is open: an Escape cancels it whatever the modifiers.
    press_captured: bool,
    claims: &'a Claims,
    /// The edit commands the focused framework component takes as `Intent::Edit`.
    edits: &'a dyn Fn(EditCommand) -> bool,
    /// The chords bound to the edit commands that are the platform's text-editing chords.
    edit_chords: &'a [(EditCommand, Chord)],
    /// The chords bound to the window's keys (`commands::window_shortcuts`).
    window_shortcuts: &'a [(WindowShortcut, Chord)],
    menu_bar: bool,
    /// The registered bar takes only the Alt+letter chords it claims (`FocusedRecord::menu_bar_by_claim`): every other
    /// Alt+letter is an ordinary press.
    menu_bar_by_claim: bool,
    /// Alt does not reach the registered bar (`FocusedRecord::menu_bar_without_alt`): a lone Alt neither focuses it nor
    /// alerts in a field that holds drafts, and an Alt+letter is an ordinary press.
    menu_bar_without_alt: bool,
    /// The registered bar holds the focus (F10 or a lone Alt gave it a title) with no menu open.
    bar_focused: bool,
    /// The focused stop holds drafts (`KeyUse::holds_drafts`): a lone Alt alerts instead of focusing the menu bar.
    holds_drafts: bool,
    /// The focused stop that holds drafts lets a lone Alt do nothing instead of alerting (`KeyUse::quiet_alt`).
    quiet_alt: bool,
    /// A dialog keeps a canvas open and Space belongs to it: the press is the canvas's momentary command chord.
    canvas_space: bool,
    /// An app's own egui widget or popup has the focus (`FocusedRecord::foreign`): Escape, the plain Enter and the
    /// clipboard events are its own, and no window intent comes of them.
    foreign: bool,
    /// A bare Tab is egui's: an app's own popup is open, or the app's own focused widget keeps Tab by its egui key
    /// filter (`FocusedRecord::tab_in_egui`), or the window has no stop to move the focus to and nothing focused
    /// (`focus::tab_has_no_stop`), so the Tab is the app's own binding's.
    tab_in_egui: bool,
    /// A bare Tab without Shift brings back the panels of an empty document area (`focus::host_empty_canvas`), so a
    /// window left with no stop does not leave it to egui.
    tab_shows_panels: bool,
    /// The focused stop is the app's own egui widget (`Stop::host`, `FocusedRecord::host`), which reads its keys from
    /// egui: its Escape stays there, as an app's own focused widget's does. Tab and the arrows follow its `KeyUse`, as
    /// the framework's navigation reads it.
    host: bool,
    /// The edit set whose clipboard events and edit chords stay in egui's input: the focused stop's when it is the
    /// app's own widget (`host`), else the window canvas's with nothing focused (`target_canvas`).
    egui_edits: EditSet,
    /// egui holds a label text selection, which a copy or cut event copies.
    label_selection: bool,
    /// A tool host claimed the lone Alt tap: it goes to the claimer on every OS, not to the menu bar.
    alt_claimed: bool,
    /// The focus is in a menu (`FocusedRecord::menu`).
    in_menu: bool,
    /// An Alt release in this input ended an Alt+numpad code (`raw_input::take_alt_code_ended`): the code's digits
    /// never reach this stage, so without this the release would read as a lone Alt.
    alt_code_ended: bool,
    /// Whether the window's keymap binds a chord to a command that is enabled now (`commands::runs_now`).
    bound: &'a dyn Fn(&Chord) -> bool,
    /// Whether the window's keymap binds a chord to a command at all, enabled or not (`commands::binds_now`).
    bound_any: &'a dyn Fn(&Chord) -> bool,
    /// Whether the press can start an enabled Hold in the viewport's recorded scope.
    hold_bound: &'a dyn Fn(&Layout, &KeyInput) -> bool,
    /// Whether an enabled command the app runs itself binds a chord (`commands::app_runs_now`).
    app_bound: &'a dyn Fn(&Chord) -> bool,
    /// Whether an arrow chord is a command's and no nudge of the document canvas it goes to (`route::canvas_arrow_runs`).
    canvas_arrow_runs: &'a dyn Fn(&Chord) -> bool,
    /// A press that moves the focus (Tab, Ctrl+Tab, a pane key) came earlier in this input, or the next begin hook moves
    /// focus to another component (`focus::move_waits_in`): focus is elsewhere when the presses are routed, so the chords
    /// a capture releases then (`Claims::unless_tabbed`) are not claimed, and any arrow may be a nudge (`is_nudge`).
    focus_moved: std::cell::Cell<bool>,
}

/// How the strip reads one raw event beside its key reading: when it arrived, and what its neighbours say of it.
#[derive(Clone, Copy)]
struct Arrival {
    /// The event's arrival time (`Arrived::at`).
    at: Option<f64>,
    /// An input method's commit follows the event: a press it follows typed through the input method.
    ime_next: bool,
    /// A press that can type text follows the event: text before it is that press's (the web sends a press's text first).
    press_next: bool,
    /// The window loses the focus later in the frame.
    focus_lost_next: bool,
    /// The window gets the focus back in the frame, before or after the event.
    focus_gained: bool,
}

/// The key a typed `text` stands for: one character that names a key, or the US base key of a shifted character no key
/// names (`~` is typed on Backtick).
fn text_key(text: &str) -> Option<Key> {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return None };
    Key::from_char(c).or(match c {
        '~' => Some(Key::Backtick),
        _ => None,
    })
}

/// A held menu-focus shortcut still owns its text. Use the platform-aware repeat check so another
/// Mac web tap with no key-up still toggles the menu.
fn discard_focus_repeat(batch: &mut Batch, menu_keys: usize, repeated: bool, typed: Option<Key>, non_typing_cmd: bool, ime_next: bool) {
    if !(repeated && matches!(batch.menu.get(menu_keys), Some(MenuKey::Focus))) {
        return;
    }
    batch.menu.pop();
    // The browser can deliver the character before its press. Match adjacent text by logical key.
    // Only the last recorded press can already own the latest text. If this repeat claims it,
    // clear last_press so the repeat cannot also claim the following text.
    if !non_typing_cmd
        && !ime_next
        && batch.presses.last().and_then(|press| press.text).is_none_or(|index| index + 1 != batch.texts.len())
        && let Some(text) = batch.texts.last_mut()
        && !text.claimed
        && text.place + 1 == batch.place
        && typed.is_some_and(|key| text_key(&text.text) == Some(key) || (key == Key::Space && text.text == " "))
    {
        text.claimed = true;
        batch.last_press = None;
    }
}

/// The chord a clipboard event of `command` stands for with `mods` held: Cmd and the command's key, with the modifiers
/// held beside Cmd (Cmd+Shift+V pastes in place). With Shift alone held the event came from Shift+Insert (a Paste) or
/// Shift+Delete (a Cut): it is that chord when `bound` says the keymap binds it to a command at all (a disabled one
/// too, which then runs nothing and the event does nothing else), and only when it is unbound the plain clipboard
/// chord without Shift (Cmd+V, Cmd+X), never the app's Cmd+Shift one (TextureCraft's paste as instance).
fn clip_chord(command: EditCommand, mods: Mods, bound: &dyn Fn(&Chord) -> bool) -> (Key, KeyInput) {
    let shift_only = mods.shift && !mods.cmd && !mods.ctrl && !mods.alt;
    let shift_key = match command {
        EditCommand::Cut => Some(Key::Delete),
        EditCommand::Paste => Some(Key::Insert),
        _ => None,
    };
    if let Some(key) = shift_key.filter(|key| shift_only && bound(&Chord::new(mods, *key))) {
        return (key, KeyInput::new(mods).with_typed(key));
    }
    let key = match command {
        EditCommand::Cut => Key::X,
        EditCommand::Paste => Key::V,
        _ => Key::C,
    };
    let chord_mods = if shift_only { Mods::CMD } else { Mods { cmd: true, ..mods } };
    (key, KeyInput::new(chord_mods).with_typed(key))
}

/// Whether a press of `key` with `mods` is a chord that a platform sends a clipboard event for: Cmd with C, X, V or
/// Insert, Shift+Insert or Shift+Delete, with any other modifiers.
fn is_clip_press(key: Key, mods: Mods) -> bool {
    match key {
        Key::C | Key::X | Key::V => mods.cmd,
        Key::Insert => mods.cmd || mods.shift,
        Key::Delete => mods.shift,
        _ => false,
    }
}

/// Whether a clipboard event with `mods` held is the focused editor's edit: the platform sends it for the edit's own
/// chord, and for Cmd with Shift or Alt too (Cmd+Shift+X), which is no text-editing chord but the app's (a binding of it
/// to the edit still reaches the editor, through the command).
fn clip_is_edit(mods: Mods) -> bool {
    !((mods.cmd || mods.ctrl) && (mods.shift || mods.alt))
}

impl Strip<'_> {
    /// Whether an Alt press matches an enabled shortcut, including a hold. The menu bar yields to it.
    /// Text ownership is recorded separately, with top-row Alt-only digits limited to their matching digit off macOS.
    fn alt_shortcut(&self, input: &KeyInput) -> bool {
        input.mods.alt && (self.layout.candidates(input).iter().any(|chord| (self.bound)(chord)) || (self.hold_bound)(self.layout, input))
    }

    /// Whether `event` is a key press the platform reports with AltGr held and without Ctrl or Alt: on Windows, whatever
    /// has the focus, it is Ctrl+Alt or typing by the focus it is read with (`alt_gr_chord`).
    fn alt_gr_press(os: Os, event: &Event, right_alt: bool) -> bool {
        right_alt && os == Os::Windows && raw_input::with_ctrl_alt(event).is_some()
    }

    /// The press `event` as the Ctrl+Alt press AltGr stands for on Windows, `None` for an event that stays as it is.
    /// The platform reports a press with AltGr held without Ctrl or Alt, which would run the bare key's command. Where
    /// text is typed AltGr picks the layout's characters, so the press stays as reported. So does the press of a symbol
    /// the layout types with AltGr (`[` on German) while nothing takes the Ctrl+Alt chord: it is the symbol's own key.
    fn alt_gr_chord(&self, event: &Event, latin: &[(egui::Key, char)], right_alt: bool) -> Option<Event> {
        if self.typing || !Self::alt_gr_press(self.os, event, right_alt) {
            return None;
        }
        let chord = raw_input::with_ctrl_alt(event)?;
        let KeyEvent::Press { key, input, .. } = raw_input::key_event(&chord, self.os, latin, Mods::NONE) else { return None };
        let typed_symbol = key.is_symbol() && input.physical.is_some_and(|physical| physical != key);
        let taken = || {
            !matches!(self.use_of(key, &input), PressUse::Press)
                || self.layout.candidates(&input).iter().any(|chord| (self.bound_any)(chord) || (self.app_bound)(chord))
                || (self.hold_bound)(self.layout, &input)
        };
        (!typed_symbol || taken()).then_some(chord)
    }

    /// Whether the press `input` is the chord of an enabled command the app runs itself (`Dispatch::App`): the bar's access
    /// keys yield to it as to the keymap's shortcuts, and the press stays in the raw input for the app's own key handling.
    fn app_shortcut(&self, input: &KeyInput) -> bool {
        self.layout.candidates(input).iter().any(|chord| (self.app_bound)(chord))
    }

    /// Records `event` in `batch` and returns whether egui keeps it.
    ///
    /// `consumed` holds the keys whose press the strip took and whose release has not come yet: the release goes
    /// with the press, in this pass or a later one. `down` holds the keys down before the event; a press of a key
    /// already down is a repeat, as egui reads it, whatever the platform said.
    fn event(&self, batch: &mut Batch, alt: &mut AltTrack, consumed: &mut Vec<Key>, down: &[Key], event: KeyEvent, arrival: Arrival) -> bool {
        let at = arrival.at;
        if matches!(event, KeyEvent::Clip { .. }) {
            // A clipboard event stands for its chord's press, which types nothing.
            batch.last_press = None;
        }
        match event {
            KeyEvent::Press { key, input, repeat, keypad_enter } => {
                alt.other_key = true;
                let repeat = Self::repeats_key(&input, repeat, down);
                let pushed = batch.presses.len();
                let claims = batch.claimed.len();
                let menu_keys = batch.menu.len();
                // Text an input method commits for the press is typing, whatever the press's chord binds.
                let shortcut_text = self.alt_shortcut(&input) && !arrival.ime_next;
                let shortcuts = batch.shortcuts.len();
                let kept = self.press(batch, key, &input, repeat, at);
                for shortcut in batch.shortcuts.iter_mut().skip(shortcuts) {
                    shortcut.alt_command = shortcut_text;
                }
                // The canvas's Space keeps its text from every field, as a claim does.
                let canvas = batch.presses.get(pushed).is_some_and(|press| press.canvas);
                // Cmd and Ctrl chords (except Windows AltGr, Ctrl+Alt, and IME-committed presses) never type text, so a
                // following `Event::Text` in the same frame is separate typing rather than this press's character.
                // Off macOS, Ctrl folds into `cmd`, so Windows AltGr and Ctrl+Alt carry `cmd` with `alt`.
                let ctrl_alt = input.mods.alt && (input.mods.ctrl || (self.os != Os::Mac && input.mods.cmd));
                let non_typing_cmd = (input.mods.cmd || input.mods.ctrl) && !ctrl_alt && !arrival.ime_next;
                let claimed = batch.claimed.len() > claims || canvas || batch.menu.len() > menu_keys;
                let repeats_here = batch.repeats.last() == Some(&batch.place);
                // The raw fold already takes a digit hold's own digit. Other text it leaves beside the press
                // remains typing, including after a hold becomes disabled and a paired single binding stays enabled.
                let digit_only = !claimed
                    && shortcut_text
                    && self.os != Os::Mac
                    && input.mods == Mods::ALT
                    && input.physical.is_some_and(Key::is_digit)
                    && input.typed.is_some_and(Key::is_digit);
                batch.last_press = (!non_typing_cmd).then_some(LastPress {
                    input,
                    pressed: (batch.presses.len() > pushed).then_some(pushed),
                    // A mnemonic's text (a plain letter on the focused bar) is no field's typing.
                    claimed: claimed || shortcut_text,
                    digit_only,
                    repeat: repeats_here,
                });
                discard_focus_repeat(batch, menu_keys, repeats_here, input.typed, non_typing_cmd, arrival.ime_next);
                // The release key is kept for withheld presses too: the held-over rule matches repeats by it.
                if let Some(press) = batch.presses.get_mut(pushed) {
                    press.release = input.physical.or(input.typed);
                    press.ime = arrival.ime_next;
                    press.keypad_enter = keypad_enter;
                    press.held = down.iter().copied().filter(|key| Some(*key) != press.release).collect();
                    if kept {
                        press.in_egui = Some(batch.egui_presses);
                    }
                }
                if kept {
                    batch.egui_presses += 1;
                }
                // The canvas's Space is a momentary chord: its release ends the command, so it stays readable.
                let held_by_canvas = key == Key::Space && self.canvas_space;
                if let Some(held) = input.physical.or(input.typed) {
                    // A withheld repeat of a key already down here (a canvas tool's claimed Space during its drag) leaves
                    // the release with the press it repeats: a momentary command that press holds ends at the key-up.
                    let repeats_seen_press = down.contains(&held);
                    if kept || !repeats_seen_press {
                        consumed.retain(|k| *k != held);
                        if !kept && !held_by_canvas {
                            consumed.push(held);
                        }
                    }
                }
                kept
            }
            KeyEvent::Release { input } => {
                // The press's text comes before its release: a text after it is no press's.
                let key = input.physical.or(input.typed);
                if batch.last_press.as_ref().is_some_and(|last| last.input.physical.or(last.input.typed) == key) {
                    batch.last_press = None;
                }
                if let Some(at) = key.and_then(|held| consumed.iter().position(|k| *k == held)) {
                    consumed.swap_remove(at);
                    return false;
                }
                batch.shortcuts.push(Shortcut {
                    input,
                    phase: FirePhase::Release,
                    press: None,
                    canvas: false,
                    alt_command: false,
                    at,
                    place: batch.place,
                });
                true
            }
            KeyEvent::Text(text) => {
                alt.other_key = true;
                let mut claimed = false;
                let last = batch.last_press.take();
                if let Some(last) = &last {
                    if let Some(physical) = last.input.physical.filter(|_| !alt.right) {
                        batch.learned.push((physical, last.input.mods, text.clone()));
                    }
                    claimed = last.claims_text(&text);
                    if let Some(press) = last.pressed.and_then(|at| batch.presses.get_mut(at)) {
                        press.text = Some(batch.texts.len());
                    }
                }
                claimed |= self.text_as_key(batch, last.as_ref(), &text, alt, arrival);
                // Every text stays for now: the begin hook's routing decides which reader gets it (`route::begin`).
                batch.texts.push(Typed { text, claimed, in_egui: Some(batch.egui_texts), place: batch.place });
                batch.egui_texts += 1;
                true
            }
            KeyEvent::Clip { command, pasted, mods } if (self.edits)(command) && clip_is_edit(mods) => {
                batch.clips.push((command, batch.place, None));
                // A paste of text and one of an image in the same pass are one paste of both.
                if let Some(pasted) = pasted {
                    let content = batch.paste.get_or_insert_default();
                    content.text = pasted.text.or(content.text.take());
                    content.image = pasted.image.or(content.image.take());
                }
                false
            }
            KeyEvent::Clip { .. } if self.foreign => true,
            KeyEvent::Clip { command, .. } if self.egui_edits.contains(command) => true,
            KeyEvent::Clip { command: EditCommand::Copy | EditCommand::Cut, .. } if self.label_selection => true,
            // A clipboard event behind an open menu reaches nothing: the menu keeps it, as a platform menu does. The
            // chord's own key press still runs its command, which closes the menu.
            KeyEvent::Clip { .. } if self.in_menu => false,
            KeyEvent::Clip { command, pasted, mods } => {
                // The platform sends the clipboard event in place of the chord: an unlisted one is the chord. The
                // web sends the chord's press as well, so one event is one shortcut, at the press the web sent or at
                // the event. A paste's content goes with the command the chord fires.
                let left = pasted.clone();
                if let Some(pasted) = pasted.filter(|_| command == EditCommand::Paste) {
                    let content = batch.app_paste.get_or_insert_default();
                    content.text = pasted.text.or(content.text.take());
                    content.image = pasted.image.or(content.image.take());
                }
                let (key, input) = clip_chord(command, mods, self.bound_any);
                let sent = batch
                    .shortcuts
                    .iter()
                    .any(|shortcut| shortcut.phase == FirePhase::Press && shortcut.input.mods == input.mods && shortcut.input.typed == Some(key));
                // A component that reads every chord gets the event as the chord's press, the way the key made it.
                if self.records && !sent {
                    self.press(batch, key, &input, false, at);
                }
                if !self.records {
                    if !sent {
                        batch.shortcuts.push(Shortcut {
                            input,
                            phase: FirePhase::Press,
                            press: None,
                            canvas: false,
                            alt_command: false,
                            at,
                            place: batch.place,
                        });
                    }
                    // No component took it, so a host that reads what is left over (`leftover_events`) gets the event back,
                    // in its place among the events egui keeps. Every such event stays, whatever shortcut it shares with
                    // another: two pastes of one pass are two pastes, and the second one's chord is the first one's.
                    let text = left.as_ref().and_then(|left| left.text.as_deref());
                    let event = match (command, left.as_ref().and_then(|left| left.image.as_ref())) {
                        (EditCommand::Cut, _) => Event::Cut,
                        (EditCommand::Paste, Some(image)) if text.is_none() => Event::PasteImage(Arc::clone(image)),
                        (EditCommand::Paste, _) => Event::Paste(text.unwrap_or_default().to_owned()),
                        _ => Event::Copy,
                    };
                    batch.left_clips.push(LeftClip { event, input, at: batch.egui_events });
                }
                // The event stands for the chord, so the shortcut path is its only reader: egui does not copy or paste
                // on top of the command.
                false
            }
            KeyEvent::PointerPress | KeyEvent::PointerUse => {
                alt.other_key = true;
                true
            }
            KeyEvent::RightAlt(down) => {
                alt.right = down;
                // AltGr types characters: its Alt is no lone Alt, whichever of this event and the modifier change
                // arrives first.
                if down {
                    alt.other_key = true;
                }
                true
            }
            KeyEvent::Modifiers(held) => {
                let last = alt.last.unwrap_or(Mods::NONE);
                if (held.cmd, held.ctrl, held.alt) != (last.cmd, last.ctrl, last.alt) {
                    batch.mods.push((batch.shortcuts.len(), held));
                }
                self.alt_change(batch, alt, held, arrival);
                alt.last = Some(held);
                true
            }
            KeyEvent::Access(request) => {
                batch.access.push((request, batch.place));
                true
            }
            _ => true,
        }
    }

    /// Reads a one-character `text` as a press of the key it stands for (`text_key`) where no press typed it. A text
    /// with no press before it (`last`) or after it is a tap of that key with the held modifiers, which a claim takes or
    /// the shortcut dispatcher reads (Shift+~ arrives as `~` alone). A text Alt typed with a press no claim took is its
    /// key's for a claim (Option+8 types `[` on a Turkish Mac). Cmd and Ctrl chords type nothing, and the Alt that typed
    /// the character is no part of its key's chord. Returns whether a claim or a mnemonic took the text.
    fn text_as_key(&self, batch: &mut Batch, last: Option<&LastPress>, text: &str, alt: &AltTrack, arrival: Arrival) -> bool {
        let Some(key) = text_key(text) else { return false };
        let lone = last.is_none() && !arrival.press_next;
        let mods = match last {
            None if lone => alt.last.unwrap_or(Mods::NONE),
            Some(last) if !last.claims_text(text) && last.input.mods.alt => last.input.mods,
            _ => return false,
        };
        if mods.cmd || mods.ctrl {
            return false;
        }
        let input = KeyInput::new(Mods { alt: false, ..mods }).with_typed(key);
        if !lone {
            let PressUse::Claimed { chord, .. } = self.use_of(key, &input) else { return false };
            batch.claimed.push(chord);
            batch.claimed_places.push(batch.place);
            if last.is_some_and(|last| last.repeat) {
                batch.repeats.push(batch.place);
            }
            return true;
        }
        let (pushed, claims, menu_keys) = (batch.presses.len(), batch.claimed.len(), batch.menu.len());
        self.press(batch, key, &input, false, arrival.at);
        if let Some(press) = batch.presses.get_mut(pushed) {
            press.text = Some(batch.texts.len());
            // The tap has no release event: it ends where it began.
            if !press.canvas {
                batch.shortcuts.push(Shortcut {
                    input,
                    phase: FirePhase::Release,
                    press: None,
                    canvas: false,
                    alt_command: false,
                    at: arrival.at,
                    place: batch.place,
                });
            }
        }
        batch.claimed.len() > claims || batch.menu.len() > menu_keys
    }

    /// A lone Alt press, pressed with no pointer button held and released with no other key, pointer press, wheel turn,
    /// touch or Shift, Ctrl or Cmd between, goes to the tool that claims it on every OS, else focuses the menu bar off a
    /// Mac (9.7). In a field that holds drafts it only alerts, so the draft keeps its focus (L-52); in one that asks for
    /// a quiet Alt (`KeyUse::quiet_alt`, the canvas text editor) it does nothing. A release that ended an Alt+numpad code
    /// is no lone Alt: the code's digits were the keys between. Nor is one the window loses the focus with, before or
    /// after it in the frame: Alt+Tab switched windows, and its Tab never came. A bar registered without Alt
    /// (`menu_bar_without_alt`) is not focused, and a field that holds drafts does not alert.
    fn alt_change(&self, batch: &mut Batch, alt: &mut AltTrack, held: Mods, arrival: Arrival) {
        // An Alt reported held while the window is away, or in the frame the focus comes back, is a hold that began in
        // another window (Alt+Tab and back with Alt still down), not a press here: its release is no lone Alt.
        // An Alt pressed during a drag modifies the drag.
        if held.alt && !alt.down {
            alt.other_key = alt.right || alt.away || arrival.focus_gained || !alt.buttons.is_empty();
        }
        // Alt with Shift, Ctrl or Cmd is a chord (Windows reads Alt+Shift as the input-language switch).
        if held.alt && (held.shift || held.ctrl || held.cmd) {
            alt.other_key = true;
        }
        let lone = !alt.other_key && !self.alt_code_ended && !arrival.focus_lost_next;
        if !held.alt && alt.down && lone && (self.alt_claimed || self.os != Os::Mac) {
            if self.holds_drafts {
                batch.refused = !self.menu_bar_without_alt && !self.quiet_alt;
            } else if self.alt_claimed {
                batch.alt_tap = true;
            } else if self.menu_bar && !self.menu_bar_without_alt {
                batch.menu.push(MenuKey::Focus);
            }
        }
        alt.down = held.alt;
    }

    /// What the key stage makes of a press of `key` with `input`.
    fn use_of(&self, key: Key, input: &KeyInput) -> PressUse {
        let mods = input.mods;
        let matches = |claims: &[Chord]| claims.iter().find(|chord| self.layout.matches(chord, input, self.os)).copied();
        let claimed = matches(&self.claims.framework)
            .map(|chord| (chord, false))
            .or_else(|| matches(&self.claims.host).map(|chord| (chord, true)))
            .or_else(|| matches(&self.claims.unless_tabbed).filter(|_| !self.focus_moved.get()).map(|chord| (chord, false)));
        let ctrl_tab = key == Key::Tab && (if self.os == Os::Mac { mods.ctrl && !mods.cmd } else { mods.cmd });
        let ctrl_tab = ctrl_tab && self.pages && !self.keeps_tab;
        let bare_tab = key == Key::Tab && !mods.cmd && !mods.ctrl && !mods.alt;
        let plain_enter = key == Key::Enter && mods.is_none();
        // Alt and Shift ride along, as with Enter: a canvas tool reads them; Cmd and Ctrl chords are the app's. While
        // the focused stop records, Escape with any modifier held is a chord for the recorder; only plain Escape is a
        // scope escape. Over an open press any Escape is the press's cancel: a borrowed tool's drag holds Cmd. Shift or
        // Alt with Escape that the keymap binds to an enabled command is that command's chord.
        let bound = || !mods.is_none() && self.layout.candidates(input).iter().any(|chord| (self.bound)(chord));
        let escape = key == Key::Escape && (self.press_captured || (!mods.cmd && !mods.ctrl && !(self.records && !mods.is_none()) && !bound()));
        // A shortcut comes before a mnemonic: an Alt+letter the keymap binds to an enabled command runs it, and one an
        // enabled command the app runs itself binds stays in the raw input for the app. On the
        // focused bar a letter without Alt, Ctrl or Cmd is a title's access key, and one no title holds goes nowhere
        // (the bar's access mode), so it runs no shortcut either.
        let on_bar = self.bar_focused && !mods.alt && !mods.ctrl && !mods.cmd;
        let mnemonic = self.menu_bar
            && !self.menu_bar_by_claim
            // A bar registered without Alt takes only the letters of the focused bar.
            && (!self.menu_bar_without_alt || on_bar)
            && self.os != Os::Mac
            && key.is_letter()
            && ((mods == Mods::ALT && !self.alt_shortcut(input) && !self.app_shortcut(input)) || on_bar);
        let edit = self.edit_chords.iter().find(|(command, chord)| (self.edits)(*command) && self.layout.matches(chord, input, self.os));
        let egui_edit =
            self.edit_chords.iter().any(|(command, chord)| self.egui_edits.contains(*command) && self.layout.matches(chord, input, self.os));
        // The chrome keys are Tab's, which the bare-Tab arm and `take_nav` read.
        let window_shortcut = self
            .window_shortcuts
            .iter()
            .find(|(key, chord)| !matches!(key, WindowShortcut::Chrome(_)) && self.layout.matches(chord, input, self.os))
            .map(|(key, _)| *key);
        if let Some((chord, egui)) = claimed {
            PressUse::Claimed { chord, egui }
        } else if let Some((command, chord)) = edit {
            PressUse::Edit(*command, chord.effective(self.os))
        } else if key == Key::Space && self.canvas_space {
            PressUse::CanvasSpace
        } else if (self.foreign && (escape || plain_enter))
            || (bare_tab && self.tab_in_egui && (mods.shift || !self.tab_shows_panels))
            || (self.host && escape && !self.press_captured)
            || egui_edit
        {
            PressUse::Egui
        } else if bare_tab && (!self.keeps_tab || (mods.shift && self.shift_tab_leaves)) {
            PressUse::Tab
        } else if ctrl_tab {
            PressUse::CtrlTab
        } else if let Some(WindowShortcut::Pane { forward }) = window_shortcut
            && !self.records
        {
            // A focused recorder takes the pane keys as chords to record, as it takes a modified Escape.
            PressUse::Pane(forward)
        } else if escape {
            PressUse::Escape
        } else if window_shortcut == Some(WindowShortcut::MenuBar) && self.menu_bar {
            PressUse::MenuBar
        } else if mnemonic {
            PressUse::Mnemonic(key.name().chars().next().unwrap_or('A'))
        } else {
            PressUse::Press
        }
    }

    /// Whether a press of `key` with `input` shows the focus ring of the stop that has the focus. The app's commands and
    /// Escape act elsewhere and leave it as it is: a Cmd or Ctrl chord, and a key an enabled command is bound to
    /// when the stop reads no typing. The keys that move within a stop or activate it show it whatever is bound to them,
    /// except an arrow with modifiers the stop leaves to the shortcuts (`route::undeclared_arrow`), which counts as any
    /// other key. A chord read by a shortcut recorder shows the ring.
    fn shows_ring(&self, key: Key, input: &KeyInput) -> bool {
        let undeclared = self.stop_keys.is_some_and(|keys| undeclared_arrow(&keys, key, input.mods));
        let stop_key = !undeclared
            && matches!(
                key,
                Key::Up | Key::Down | Key::Left | Key::Right | Key::Home | Key::End | Key::PageUp | Key::PageDown | Key::Enter | Key::Space
            );
        match self.use_of(key, input) {
            PressUse::Escape => false,
            PressUse::Press if !stop_key && !self.records => {
                let bound = || self.layout.candidates(input).iter().any(|chord| (self.bound)(chord) || (self.app_bound)(chord));
                !(input.mods.cmd || input.mods.ctrl || (!self.typed && bound()))
            }
            _ => true,
        }
    }

    fn press(&self, batch: &mut Batch, key: Key, input: &KeyInput, repeat: bool, at: Option<f64>) -> bool {
        let mods = input.mods;
        match self.use_of(key, input) {
            PressUse::Claimed { chord, egui } => {
                batch.claimed.push(chord);
                batch.claimed_places.push(batch.place);
                egui
            }
            PressUse::Edit(command, chord) => {
                batch.clips.push((command, batch.place, Some(chord)));
                false
            }
            PressUse::CanvasSpace => {
                // The canvas has Space while the pointer is over it (`runtime::sampler`): only the shortcut dispatcher reads
                // it, so the dialog's focused control does not activate, and a focused field neither types its space nor
                // keeps its momentary command from firing (production pans under a dialog whatever has focus).
                batch.presses.push(Press {
                    keypad_enter: false,
                    key,
                    mods,
                    repeat,
                    in_egui: None,
                    release: None,
                    text: None,
                    canvas: true,
                    place: batch.place,
                    held: Vec::new(),
                    ime: false,
                });
                if !repeat {
                    batch.shortcuts.push(Shortcut {
                        input: *input,
                        phase: FirePhase::Press,
                        press: Some(batch.presses.len() - 1),
                        canvas: true,
                        alt_command: false,
                        at,
                        place: batch.place,
                    });
                }
                false
            }
            // The app's own focused widget (a host stop included) or popup, or the canvas with nothing focused, reads
            // the key from egui; the runtime routes nothing for it, so no shortcut toggles the chrome or fires an edit
            // command with it either.
            PressUse::Egui => true,
            PressUse::Tab => {
                self.focus_moved.set(true);
                batch.tabs.push(TabPress { input: *input, repeat, at, place: batch.place });
                false
            }
            PressUse::CtrlTab => {
                self.focus_moved.set(true);
                batch.presses.push(Press {
                    keypad_enter: false,
                    key,
                    mods,
                    repeat,
                    in_egui: None,
                    release: None,
                    text: None,
                    canvas: false,
                    place: batch.place,
                    held: Vec::new(),
                    ime: false,
                });
                false
            }
            PressUse::Pane(forward) => {
                self.focus_moved.set(true);
                batch.nav.panes.push(forward);
                false
            }
            PressUse::Escape => {
                batch.escapes.push(EscapePress { mods, repeat, place: batch.place });
                false
            }
            PressUse::MenuBar => {
                batch.menu.push(MenuKey::Focus);
                false
            }
            PressUse::Mnemonic(letter) => {
                batch.menu.push(MenuKey::Letter(letter));
                false
            }
            PressUse::Press => {
                batch.presses.push(Press {
                    keypad_enter: false,
                    key,
                    mods,
                    repeat,
                    in_egui: None,
                    release: None,
                    text: None,
                    canvas: false,
                    place: batch.place,
                    held: Vec::new(),
                    ime: false,
                });
                // The command board checks repeat policy once it knows the receiving viewport and command.
                batch.shortcuts.push(Shortcut {
                    input: *input,
                    phase: if repeat { FirePhase::Repeat } else { FirePhase::Press },
                    press: Some(batch.presses.len() - 1),
                    canvas: false,
                    alt_command: false,
                    at,
                    place: batch.place,
                });
                true
            }
        }
    }

    fn access_owner(ctx: &Context, request: &raw_input::Action) -> u64 {
        request.1.as_ref().map_or_else(|| crate::runtime::access::text::owner_node(ctx, request.node()), |report| report.owner)
    }

    fn access_may_move_focus(ctx: &Context, viewport: ViewportId, request: &raw_input::Action) -> bool {
        (request.edits_text() || request.selects_text())
            && focus::record(ctx, viewport).focused.map(crate::runtime::egui::access::node_key) != Some(Self::access_owner(ctx, request))
    }

    /// Whether a press is an auto-repeat of a held key: the platform marked it one (`repeat`), or its key is among those
    /// `down` before it. egui marks repeats itself, after the input hook, so a desktop window's come here unmarked.
    fn repeats_key(input: &KeyInput, repeat: bool, down: &[Key]) -> bool {
        repeat || input.physical.or(input.typed).is_some_and(|held| down.contains(&held))
    }

    /// Whether the keys and clipboard events of `batch` may change what `command`, an Undo or a Redo after them, has to
    /// act on: typing, any other key press, a cut or a paste, and the opposite command. The focused part answers for the
    /// history it had before the pass, so a command in the same pass would go on to the app instead of undoing them.
    /// `command` itself is `repeats_step`'s.
    fn history_moves(batch: &Batch, command: EditCommand) -> bool {
        !batch.texts.is_empty()
            || !batch.presses.is_empty()
            || !batch.claimed.is_empty()
            || batch.clips.iter().any(|(before, _, _)| *before != command && !matches!(before, EditCommand::Copy | EditCommand::SelectAll))
    }

    /// Whether `command`, an Undo or a Redo, follows the same command in `batch` in an editor that has a step for it. The
    /// first one may take the last step, which only the editor's next report says, so the second waits for that report
    /// and then goes to the editor or on to the app. An editor with no step passes both on, and a text field looks for a
    /// step at each command, so neither waits.
    fn repeats_step(ctx: &Context, viewport: ViewportId, batch: &Batch, command: EditCommand) -> bool {
        batch.clips.iter().any(|(before, _, _)| *before == command)
            && crate::runtime::ime::editor_has_step(ctx, viewport, command == EditCommand::Redo)
    }

    /// Whether the router makes a nudge of a press of `key` with `mods`: an arrow on a focused stop that takes nudges, or,
    /// with nothing focused, an arrow the window's document canvas acts on, or any arrow in a window without one. An arrow
    /// that belongs to a command bound on the document canvas is none (`route::canvas_arrow_runs`), and another stop takes
    /// its nudge whatever the keymap binds the arrow to. Where the focus moves before the press is routed (`focus_moved`),
    /// the next stop may take nudges, so every arrow counts as one.
    fn is_nudge(&self, key: Key, mods: Mods) -> bool {
        if !is_arrow(key) {
            return false;
        }
        if self.focus_moved.get() {
            return true;
        }
        let takes = match (&self.stop_keys, &self.canvas_keys) {
            (Some(_), _) => self.nudges,
            (None, Some(canvas)) => canvas.nudge_mods.contains(mods),
            (None, None) => !self.foreign,
        };
        takes && !(self.canvas_arrow_runs)(&Chord::new(mods, key))
    }

    /// A nudge with `mods` waits for an earlier nudge with other modifiers or a key that acts on the component.
    /// These keys include claimed chords, Escape, edit commands, Enter, Space, Delete, Backspace, Page Up, Page Down, Home and
    /// End.
    fn nudge_waits(&self, batch: &Batch, mods: Mods) -> bool {
        let acts = |press: &Press| {
            matches!(press.key, Key::Enter | Key::Space | Key::Delete | Key::Backspace | Key::PageUp | Key::PageDown | Key::Home | Key::End)
        };
        batch.presses.iter().any(|press| press.mods != mods && self.is_nudge(press.key, press.mods))
            || !batch.claimed.is_empty()
            || !batch.escapes.is_empty()
            || !batch.clips.is_empty()
            || batch.presses.iter().any(acts)
    }

    /// Whether `batch` has a key that can open a list with a search field from the focused control: Enter, Space, or Up or
    /// Down with Alt, or a chord the control claims that types no text, as F4 is. The field takes the focus after the pass
    /// that opens the list, so text behind the key waits for it. In a text field the text belongs to that field.
    fn opens_list(&self, batch: &Batch) -> bool {
        self.opens_with(batch, |chord| !types_text(chord))
    }

    /// Whether a clipboard event, or the press of its chord that the web sends before it, waits for the next pass: behind a
    /// key that can open a list (`opens_list`), or while the next begin hook still has to move the focus
    /// (`focus::move_waits_in`). A clipboard chord that the control claims is no opening key, so the event behind its press
    /// stays in the pass of the press. An edit that the focused component takes (`listed`) is routed by the focus after the
    /// begin hook, so it does not wait for the move.
    fn clip_waits(&self, ctx: &Context, viewport: ViewportId, batch: &Batch, listed: bool) -> bool {
        self.opens_with(batch, |chord| !types_text(chord) && !is_clip_press(chord.key, chord.mods))
            || (!listed && focus::move_waits_in(ctx, viewport))
    }

    /// Whether `batch` has a press that can open a list from the focused control, or a chord the control claims for which
    /// `claim_opens` holds.
    fn opens_with(&self, batch: &Batch, claim_opens: impl Fn(Chord) -> bool) -> bool {
        let opens = |press: &Press| match press.key {
            Key::Enter | Key::Space => !(press.mods.cmd || press.mods.ctrl || press.mods.alt),
            Key::Down | Key::Up => press.mods.alt,
            _ => false,
        };
        self.stop_keys.is_some_and(|keys| keys.owner != OwnerClass::Text)
            && (batch.presses.iter().any(|press| !press.repeat && opens(press)) || batch.claimed.iter().any(|&chord| claim_opens(chord)))
    }

    /// Whether the focused text field has marked text at the event being read and `batch` has an edit command or a key that
    /// deletes or moves the caret. Such input ends the composition, and a text field puts the text typed beside marked text
    /// in its place before it applies the pass's other edits, so text behind that input waits for it.
    fn edited_beside_marked(&self, ctx: &Context, viewport: ViewportId, batch: &Batch) -> bool {
        let edits = |press: &Press| is_arrow(press.key) || matches!(press.key, Key::Backspace | Key::Delete | Key::Home | Key::End);
        self.in_text_field()
            && (batch.clips.iter().any(|(command, _, _)| *command != EditCommand::Copy) || batch.presses.iter().any(edits))
            && crate::runtime::ime::marked_at(ctx, viewport, batch.place)
    }

    /// Whether `text` is typed behind a key that can open a list (`opens_list`). The space that a press of Space types is
    /// part of that press.
    fn text_follows_opening(&self, batch: &Batch, text: &str) -> bool {
        let of_space = text == " " && batch.presses.last().is_some_and(|press| press.key == Key::Space);
        !of_space && self.opens_list(batch)
    }

    /// Where the input behind a press of `key` with `mods` at `place` starts to wait for the next frame, when the press takes
    /// the focus off a text field (`leaves_field`): behind the press, or behind the end of a composition that runs in the
    /// field (`ime::split_behind`).
    fn split_behind(&self, ctx: &Context, viewport: ViewportId, key: Key, mods: Mods, place: usize) -> Option<crate::runtime::ime::InputSplit> {
        leaves_field(ctx, viewport, self.os, key, mods).then(|| crate::runtime::ime::split_behind(ctx, viewport, place))
    }

    /// Whether `event` and later events wait in `HeldInput`: a text-editing AccessKit request or an AccessKit Focus
    /// request after key input, or a Tab, a pane key or a key that leaves a text field (`leaves_field`) after key input or
    /// a text-editing request. AccessKit requests to another node after a text edit wait unless they only scroll. A press
    /// with AltGr held on Windows (`alt_gr`, see `alt_gr_press`) waits for a Tab or pane key before it, or for a focus
    /// request made between passes. Key input waits for a request that may move focus, a key that leaves a text field
    /// (`split_behind`) or a text field replacement that must commit before the next draft. Editors apply replacements in
    /// input order.
    /// An Undo or Redo waits for input before it that may change what there is to undo (`history_moves`), and a second
    /// press of it for the first one's step (`repeats_step`). A canvas Space, another key, text without a press of its
    /// own, a claimed chord, an Escape or a clipboard event waits for a nudge before it (`is_nudge`). A nudge waits for
    /// the keys before it that a component reads apart from its nudges (`nudge_waits`), so a move, an undo and a move run
    /// in that order.
    /// Text and a key that types text wait for a key before them that can open a list (`opens_list`,
    /// `text_follows_opening`), and for an edit before them that ends a composition (`edited_beside_marked`). A clipboard
    /// event and the press of a clipboard chord wait for an opening key and for a focus request too (`clip_waits`), except
    /// for the answer to a paste that the app asked for. Nudges with the same modifiers do not wait for one another. The
    /// auto-repeats of a held key do not wait for one another either: they run in one pass, so the key does not go on after
    /// its release when frames are slow.
    /// `down` are the keys held before `event`.
    fn ends_pass(&self, ctx: &Context, viewport: ViewportId, batch: &Batch, (event, alt_gr): (&KeyEvent, bool), down: &[Key]) -> bool {
        let typed = !batch.texts.is_empty()
            || !batch.presses.is_empty()
            || !batch.clips.is_empty()
            || !batch.claimed.is_empty()
            || !batch.escapes.is_empty()
            || !batch.releases.is_empty();
        let edited = batch.access.iter().any(|(request, _)| request.edits_text());
        let selected = batch.access.iter().any(|(request, _)| request.selects_text());
        let owner = |request: &raw_input::Action| Self::access_owner(ctx, request);
        let waits_for_access = || {
            batch.access.iter().any(|(request, _)| {
                (request.edits_text() && request.1.as_ref().is_none_or(|report| !report.editor))
                    || Self::access_may_move_focus(ctx, viewport, request)
            })
        };
        // The commands of a pass run before its components read their nudges, and a component reads its nudges apart from
        // its other keys, so a key and a nudge run in their order only in passes of their own.
        let nudged = || batch.presses.iter().any(|press| self.is_nudge(press.key, press.mods));
        // Every press of a pass is routed from the stop that has the focus as the pass begins.
        let waits_for_leave = || {
            batch.presses.iter().filter(|press| !press.repeat).any(|press| {
                let split = self.split_behind(ctx, viewport, press.key, press.mods, press.place);
                split.is_some_and(|split| split.holds(batch.place))
            })
        };
        match event {
            KeyEvent::Press { key, input, repeat, .. } => {
                let repeats = Self::repeats_key(input, *repeat, down);
                // On Windows AltGr is Ctrl+Alt or typing by what has the focus (`alt_gr_chord`), which a Tab or pane key
                // before it moves, as does a request made between passes, which the next pass's begin hook applies. The
                // press as reported decides, not its reading by the focus before the move.
                let after_move = alt_gr && !(batch.tabs.is_empty() && batch.nav.panes.is_empty() && !focus::request_pending_in(ctx, viewport));
                let leaves = || !repeats && (typed || edited || selected) && leaves_field(ctx, viewport, self.os, *key, input.mods);
                let press_use = self.use_of(*key, input);
                let held = match press_use {
                    PressUse::Tab | PressUse::Pane(_) => typed || edited || selected,
                    PressUse::Press if self.is_nudge(*key, input.mods) => self.nudge_waits(batch, input.mods) || leaves(),
                    PressUse::Press => {
                        nudged()
                            || (types_text(Chord::new(input.mods, *key))
                                && ((!repeats && self.opens_list(batch)) || self.edited_beside_marked(ctx, viewport, batch)))
                            || leaves()
                    }
                    PressUse::Edit(command @ (EditCommand::Undo | EditCommand::Redo), _) => {
                        edited
                            || Self::history_moves(batch, command)
                            || (!repeats && Self::repeats_step(ctx, viewport, batch, command))
                            || crate::runtime::ime::queued_before(ctx, viewport, batch.place)
                    }
                    PressUse::Claimed { .. } | PressUse::CanvasSpace | PressUse::Edit(..) | PressUse::Escape => nudged(),
                    _ => false,
                };
                let clip = is_clip_press(*key, input.mods) && self.clip_waits(ctx, viewport, batch, matches!(press_use, PressUse::Edit(..)));
                after_move || held || clip || waits_for_access() || waits_for_leave()
            }
            KeyEvent::Text(text) => {
                // Text that no press typed is read as a press of its key (`text_as_key`).
                (batch.last_press.is_none() && nudged())
                    || self.text_follows_opening(batch, text)
                    || self.edited_beside_marked(ctx, viewport, batch)
                    || waits_for_access()
                    || waits_for_leave()
            }
            KeyEvent::Clip { command, pasted, .. } => {
                // The answer to a paste the app asked for goes to the command that asked, also behind an opening key and
                // while a request still has to move the focus.
                let answers = self.paste_requested && *command == EditCommand::Paste && pasted.is_some();
                nudged() || (!answers && self.clip_waits(ctx, viewport, batch, (self.edits)(*command))) || waits_for_access() || waits_for_leave()
            }
            KeyEvent::Access(request) => {
                (typed && (request.edits_text() || request.selects_text() || matches!(request.kind(), raw_input::ActionKind::Focus)))
                    || (request.edits_text()
                        && focus::record(ctx, viewport)
                            .focused
                            .is_some_and(|focused| crate::runtime::egui::access::node_key(focused) != owner(request))
                        && crate::runtime::ime::queued_before(ctx, viewport, batch.place))
                    || (request.selects_text()
                        && request.1.as_ref().is_some_and(|report| report.editor)
                        && (edited || crate::runtime::ime::queued_before(ctx, viewport, batch.place)))
                    || (!request.scrolls()
                        && batch.access.iter().any(|(before, _)| {
                            (before.edits_text() || (before.selects_text() && before.1.as_ref().is_some_and(|report| report.editor)))
                                && owner(before) != owner(request)
                        }))
            }
            _ => false,
        }
    }

    /// Whether a text field has the focus. A document editor reads the input method's edits and its keys in the order they
    /// arrived, so it is none.
    fn in_text_field(&self) -> bool {
        self.stop_keys.is_some_and(|keys| keys.owner == OwnerClass::Text && !keys.is_document_editor())
    }

    /// Whether `event` waits for the next frame: an event before it split the pass there, or `ends` says that it ends the
    /// pass (`ends_pass`). An accessibility request that may move focus splits the pass behind itself when IME edits arrived
    /// after it, and so does a press that leaves a text field, there or behind the end of a composition (`split_behind`).
    /// Input that changes the text of a text field splits the pass before the input method's edit behind it
    /// (`ime::split_after_typed`).
    fn hold_later(
        &self,
        ctx: &Context,
        viewport: ViewportId,
        place: usize,
        event: &KeyEvent,
        ends: impl FnOnce() -> bool,
        split: &mut Option<crate::runtime::ime::InputSplit>,
    ) -> bool {
        use crate::runtime::ime::{self, InputSplit};

        if split.is_some_and(|split| split.holds(place)) {
            return true;
        }
        if ends() {
            *split = Some(InputSplit::before(place));
            return true;
        }
        // The IME events have already been extracted from the raw stream. Let the event move focus before the old owner
        // reads any IME text that arrived after it.
        let behind = match event {
            KeyEvent::Access(request) => Self::access_may_move_focus(ctx, viewport, request).then(|| InputSplit::behind(place)),
            KeyEvent::Press { key, input, .. } if matches!(self.use_of(*key, input), PressUse::Press) => {
                self.split_behind(ctx, viewport, *key, input.mods, place).or_else(|| {
                    let deletes = matches!(key, Key::Backspace | Key::Delete) && self.in_text_field();
                    deletes.then(|| ime::split_after_typed(ctx, viewport, place, "")).flatten()
                })
            }
            KeyEvent::Text(text) if self.in_text_field() => ime::split_after_typed(ctx, viewport, place, text),
            KeyEvent::Clip { command, .. } if self.in_text_field() && *command != EditCommand::Copy => {
                ime::split_after_typed(ctx, viewport, place, "")
            }
            _ => None,
        };
        if let Some(behind) = behind.filter(|behind| ime::queued_edits_behind(ctx, viewport, *behind)) {
            *split = Some(behind);
        }
        false
    }
}

/// What the key stage makes of one press (`Strip::use_of`).
enum PressUse {
    /// The key target or a capture claims the chord. `egui`: the claim is an app's own egui widget's
    /// (`Stop::host`), which reads the press from egui's input, so egui keeps it.
    Claimed {
        chord: Chord,
        egui: bool,
    },
    /// The chord of an edit command the focused component lists.
    Edit(EditCommand, Chord),
    /// The Space of the canvas a dialog keeps open.
    CanvasSpace,
    /// The app's own widget or popup, or the canvas with nothing focused, reads the key from egui.
    Egui,
    /// A bare Tab: a focus move or a chrome toggle, which `take_nav` decides.
    Tab,
    /// The page switch of the focused stop.
    CtrlTab,
    /// A pane move, forward when `true`.
    Pane(bool),
    Escape,
    /// The window's key that focuses the menu bar.
    MenuBar,
    /// Alt and a letter: the menu bar's mnemonic.
    Mnemonic(char),
    /// Any other press: routing and the shortcut dispatcher read it.
    Press,
}

/// The chords the focused component of `record` claims: its stop's, the state-dependent ones (`keys::claim`) of the
/// component, its arena root and its menu level, and a bare End where it declares `EndKey::EndMode`. With nothing
/// focused and no modal layer open, the window's document canvas's state-dependent claims hold instead, except Tab and
/// Shift+Tab.
pub(super) fn focused_claims(record: &focus::FocusedRecord, stage: &Stage) -> Vec<Chord> {
    let mut claims = record.claims.clone();
    claims.extend(state_claims(record, stage));
    claims
}

/// The chords of `focused_claims` that the focused stop does not declare: the state-dependent ones (the unfocused
/// canvas's included) and the End of `EndKey::EndMode`.
fn state_claims(record: &focus::FocusedRecord, stage: &Stage) -> Vec<Chord> {
    let mut claims = Vec::new();
    let canvas = record.canvas.filter(|_| !record.foreign);
    // A text field in a menu (Help's search) keeps its typing: the letters the menu level claims for its rows'
    // mnemonics hold only while focus is on a row.
    let menu = record.menu.filter(|_| !record.keys.is_some_and(|keys| keys.owner == OwnerClass::Text));
    let holds = |owner: Id| [record.focused, record.root, menu, record.menu_bar].contains(&Some(owner));
    // The unfocused canvas's tool never takes Tab or Shift+Tab: with nothing focused they move focus into the window,
    // so a tool that claims the plain keys cannot trap keyboard navigation.
    let canvas_holds =
        |owner: Id, chord: &Chord| Some(owner) == canvas && !(chord.key == Key::Tab && (chord.mods == Mods::NONE || chord.mods == Mods::SHIFT));
    claims.extend(stage.claims.iter().filter(|(owner, chord)| holds(*owner) || canvas_holds(*owner, chord)).map(|(_, chord)| *chord));
    // A bare End belongs to a stop that declares `EndKey::EndMode`: it reads the key as a claimed chord and toggles its
    // mode, so no collection navigation or scroll owner takes it as a move to the end.
    if record.keys.is_some_and(|keys| keys.end == EndKey::EndMode) {
        claims.push(Chord::plain(Key::End));
    }
    claims
}

/// Whether a bare Tab press that a chrome command is bound to toggles the window's panels (spec 1.8) instead of
/// moving focus. `enabled` is `RootEnv.tab_toggles_chrome`; `canvas` is whether the window registered a document
/// canvas (a stop with `KeyUse::chrome_key`) in its last pass, or for Tab without Shift declared its document area empty
/// (`focus::host_empty_canvas`); `layer` is what the layer stack says about the focus
/// and `focused` is the `KeyUse` of the focused component, `None` when nothing is focused.
///
/// `pressed` is whether the user reached the focused component by a pointer press, also when a flyout or a menu that
/// closed gave it the focus back since (`focus::reached_by_press`).
///
/// A modal or dialog layer never toggles: Tab moves focus inside it. In a window with a canvas the toggle is on when
/// nothing is focused, the canvas is, or a press focused a component other than a text field, as clicking a panel's row
/// and pressing Tab hides the panels in Photoshop; read-only text a press focused to select from (a stop only a press
/// reaches, a label's selection part) is no text field. Tab moves focus from a text field however it got the focus (Tab
/// commits a typed value and goes to the next field), from a component that declares it (`KeyUse::tab_moves_on`) and from
/// one the keyboard or a request focused. Elsewhere it is on only when the canvas is focused. A component that keeps Tab
/// never reaches this function: the press is its own.
fn tab_toggles_chrome(enabled: bool, canvas: bool, layer: overlay::LayerKeys, focused: Option<&focus::Stop>, pressed: bool) -> bool {
    let closed = matches!(layer, overlay::LayerKeys::Blocked | overlay::LayerKeys::Class(OwnerClass::Dialog));
    if !enabled || closed {
        return false;
    }
    let on_canvas = focused.is_some_and(|stop| stop.keys.chrome_key);
    let pressed_control = pressed && focused.is_some_and(|stop| !stop.keys.tab_moves_on && (stop.keys.owner != OwnerClass::Text || stop.press_only));
    if canvas { focused.is_none() || on_canvas || pressed_control } else { on_canvas }
}

/// Whether a bare Tab, or Shift+Tab with `shift`, pressed now in the running viewport would toggle its panels rather than
/// move focus, by [`tab_toggles_chrome`] over the viewport's root env, canvas, layers and focus.
pub(super) fn tab_toggles_now(ctx: &Context, shift: bool) -> bool {
    let viewport = crate::runtime::egui::pass::current_viewport(ctx);
    let enabled = Env::root_for(ctx, viewport).is_some_and(|env| env.tab_toggles_chrome);
    let focused = focus::focused_rec(ctx);
    let canvas = focus::canvas_stop(ctx, viewport).is_some() || (!shift && focus::canvas_empty(ctx, viewport));
    let layer = overlay::key_layer(ctx, &focused.as_ref().map(|rec| focus::scope_chain(ctx, rec)).unwrap_or_default(), None);
    let pressed = focused.as_ref().is_some_and(|rec| focus::reached_by_press(ctx, rec));
    tab_toggles_chrome(enabled, canvas, layer, focused.as_ref().map(|rec| &rec.stop), pressed)
}

/// Whether `chord` is the key of a chrome command (`ChromeCommand`), as the window's keymap binds it.
pub(super) fn is_chrome_chord(ctx: &Context, chord: &Chord) -> bool {
    commands::window_shortcuts(ctx).iter().any(|(key, bound)| matches!(key, WindowShortcut::Chrome(_)) && bound == chord)
}

/// The toggle of the chrome command whose bound chord `input` presses, when that command is enabled.
pub(super) fn chrome_toggle_of(ctx: &Context, input: &KeyInput) -> Option<ChromeToggle> {
    let os = crate::runtime::windows::os_of(ctx);
    let layout = layout_of(ctx);
    let command = commands::window_shortcuts(ctx).iter().find_map(|(key, chord)| match key {
        WindowShortcut::Chrome(command) if layout.matches(chord, input, os) => Some(*command),
        _ => None,
    })?;
    commands::resolve(ctx, command).enabled.then_some(command.toggle())
}

/// Starts a pass's buttons for the Alt rules from `held`, the buttons egui holds, less the stale ones from a lost
/// focus or an ended touch contact. A button egui no longer holds is no longer marked.
fn seed_alt_buttons(alt: &mut AltTrack, held: &[egui::PointerButton]) {
    alt.stale.retain(|button| held.contains(button));
    alt.buttons = held.iter().copied().filter(|button| !alt.stale.contains(button)).collect();
}

/// Follows `event` into the buttons held for the Alt rules. A press or release of a button ends its stale mark, and a
/// lost focus marks every button held, since its release can go to another window. When `ends_touch`, the event ends
/// the pointer contact, and a primary press still counted is marked stale: egui may still hold it.
fn follow_alt_buttons(alt: &mut AltTrack, event: &egui::Event, ends_touch: bool) {
    match *event {
        egui::Event::PointerButton { button, pressed, .. } => {
            alt.stale.retain(|held| *held != button);
            alt.buttons.retain(|held| *held != button);
            if pressed {
                alt.buttons.push(button);
            }
        }
        egui::Event::WindowFocused(false) => alt.stale.append(&mut alt.buttons),
        _ => {}
    }
    if ends_touch && alt.buttons.contains(&egui::PointerButton::Primary) {
        alt.buttons.retain(|button| *button != egui::PointerButton::Primary);
        alt.stale.push(egui::PointerButton::Primary);
    }
}

/// Whether the accessibility request shows the focus ring, hides it, or leaves it as it is. `nodes` is the stage's
/// registered tree: the hook runs before a viewport's first pass, the only pass that carries input, and the begin hook
/// routes that pass against this tree. The context's pass index is not read here: for a child window it is the parent's.
fn access_modality(action: &raw_input::Action, nodes: &HashMap<u64, super::Node>) -> Option<bool> {
    match action.kind() {
        raw_input::ActionKind::Focus => nodes.get(&action.node()).filter(|node| node.focusable && !node.inert && !node.exiting).map(|_| true),
        // An accessibility activation is not the preceding key: a menu it opens must wait for its own navigation.
        raw_input::ActionKind::Click | raw_input::ActionKind::ShowContextMenu => Some(false),
        _ => None,
    }
}

/// The input hook's key steps (H3) on `events`, the input's events with their arrival times. Reads only `RawInput`
/// and records keyed by `input.viewport_id`. Returns whether the pass held or removed input, so the hook asks for a repaint, and
/// the events that wait for the next frame (`Strip::ends_pass`), in order.
pub(crate) fn input_hook(
    ctx: &Context,
    input: &RawInput,
    events: &mut Vec<Arrived>,
) -> (bool, Vec<Arrived>, Option<crate::runtime::ime::InputSplit>) {
    let viewport = input.viewport_id;
    // Taken first, before any early return: the raw-input step set it in this hook call, and it must not reach a later
    // one.
    let alt_code_ended = raw_input::take_alt_code_ended(ctx, viewport);
    // The canvas a modal layer keeps open takes the events its reach admits and nothing else (`runtime::sampler`).
    let (hole, trimmed) = sampler::hook(ctx, input, events);
    // The buttons egui holds from the passes before, so a release the window hook added after this stage (a button the
    // platform let go, or the end of a move or resize the OS ran) counts as one. A button the system already reports up
    // is let go before this input's events, though the window hook adds its release after them, unless the input has a
    // button event of its own, whose place among the events says when the button went up. A touch contact keeps its
    // primary press until the event that ends the contact, whether or not the input has button events or the system
    // reports its buttons, unless the system or an injected hold keeps the primary button down. A press egui still
    // holds after the contact ends is marked stale, so later passes do not seed it again.
    let mut buttons_held: Vec<egui::PointerButton> =
        ctx.input_for(viewport, |state| raw_input::ALL_BUTTONS.into_iter().filter(|button| state.pointer.button_down(*button)).collect());
    if !events.iter().any(|arrived| matches!(arrived.event, egui::Event::PointerButton { .. })) {
        let let_go = crate::runtime::windows::let_go_before_input(ctx, viewport, &buttons_held);
        buttons_held.retain(|button| !let_go.contains(button));
    }
    let touch_end = crate::runtime::windows::let_go_at_touch_end(ctx, viewport, events);
    // A native modal or a modal layer in another viewport blocks this one (app-modal, 15.5).
    if overlay::modal_elsewhere(ctx, viewport) {
        let pointer = ctx.input_for(viewport, |state| state.pointer.latest_pos()).or_else(|| {
            let at = crate::runtime::windows::pointer_of_turn(ctx, input, events.iter().map(|arrived| &arrived.event))?;
            // Where another window of the app, the dialog's say, lies in front of this one, that window has the pointer.
            (!crate::runtime::windows::WindowHost::of(ctx).covered_at(viewport, at)).then_some(at)
        });
        // A release reads the pointer and the keys pressed as they are after the modal closes: the events it drops
        // still move the pointer and let keys go.
        let os = crate::runtime::windows::os_of(ctx);
        with(ctx, viewport, |stage| {
            seed_alt_buttons(&mut stage.alt, &buttons_held);
            for (place, arrived) in events.iter().enumerate() {
                follow_alt_buttons(&mut stage.alt, &arrived.event, touch_end == Some(place));
                if let egui::Event::PointerMoved(at) | egui::Event::PointerButton { pos: at, .. } = arrived.event {
                    stage.pointer = Some(at);
                }
                let mut read = raw_input::key_event(&arrived.event, os, &input.latin_layout_chars, stage.alt.last.unwrap_or(Mods::NONE));
                place_release(&mut read, &stage.down);
                if matches!(read, KeyEvent::Release { .. }) || matches!(arrived.event, egui::Event::WindowFocused(false)) {
                    note_pressed(&mut stage.pressed, &arrived.event, &read);
                    note_down(&mut stage.down, &read);
                }
                // An Alt hold the modal cut into is no lone Alt. Alt goes up and down here as the platform says, and up
                // with the focus, so the first modifier change after the modal closes reads no stale hold. The last
                // modifiers stay the dispatched ones: the shortcut stage's boundary after the modal reads them.
                if let KeyEvent::RightAlt(down) = read {
                    // Else a key pressed after the modal closes would still count as an AltGr chord.
                    stage.alt.right = down;
                }
                if let KeyEvent::Modifiers(held) = read {
                    stage.alt.down = held.alt;
                    stage.alt.other_key = true;
                }
                note_focus(&mut stage.alt, &arrived.event);
            }
        });
        // The canvas is open in its own window: a place in another window is none of its places.
        let kept = hole.as_ref().filter(|hole| hole.viewport == viewport);
        let picked = sampler::note_window_pick(ctx, viewport, events, kept);
        let mut dropped = raw_input::drop_under_modal(events, kept, pointer);
        if picked {
            // The press is the pick's, not one beside a menu of the modal.
            dropped.buttons.retain(|button| *button != egui::PointerButton::Primary);
        }
        crate::runtime::windows::note_blocked_presses(ctx, viewport, &dropped.buttons);
        // The wheel turn the modal holds here stays marked once it closes.
        if dropped.wheel {
            let now = input.time.unwrap_or_else(|| ctx.input_for(viewport, |state| state.time + f64::from(input.predicted_dt)));
            crate::runtime::wheel::note_held_by_modal(ctx, viewport, now);
        }
        if dropped.press {
            overlay::note_dropped_press(ctx, viewport);
        }
        with(ctx, viewport, |stage| {
            // Carry forward the holds that survived the blocked releases and focus loss, with no presses to route.
            stage.batch = Batch { previous_holds: stage.down.iter().map(|(key, _)| (*key, None)).collect(), ..Batch::default() };
            stage.keyed = false;
            stage.stirred = false;
            stage.releases.clear();
            stage.events.clear();
            stage.key_plain.clear();
            stage.repeats.clear();
            stage.escape_places.clear();
            stage.textless_paste = false;
            stage.fired_before.clone_from(&stage.fired_down);
            stage.hold_ends.clear();
        });
        return (dropped.any || trimmed, Vec::new(), None);
    }
    let os = crate::runtime::windows::os_of(ctx);
    let cmd_hides_releases = os == Os::Mac && crate::runtime::windows::base_shell(ctx).runtime == Runtime::Web;
    let record = focus::record(ctx, viewport);
    let keys = record.keys;
    let menu_bar = record.menu_bar.is_some() && keys.is_none_or(|keys| !focus::takes_letters(&keys));
    let before = events.len();
    let target_canvas = target_canvas(ctx, viewport, &record);
    let canvas = target_canvas.as_ref().map(|stop| stop.keys);
    let lists_edits = |keys: &KeyUse| EditCommands::ALL.iter().any(|command| command.edit().is_some_and(|edit| keys.edits.contains(edit)));
    let edit_chords = if keys.as_ref().or(canvas.as_ref()).is_some_and(lists_edits) { commands::edit_chords(ctx) } else { Arc::default() };
    let window_shortcuts = commands::window_shortcuts(ctx);
    let typing = focus::typing(ctx, viewport);
    let latin = &input.latin_layout_chars;
    let requested_paste = commands::board::has_pending_paste(ctx, viewport);
    let mut requested_content = None::<commands::ClipContent>;
    // S-L177: an Alt chord's text is withheld only when the press can run its command; a bound command that is
    // disabled (Word's Alt+Shift+- Collapse outside Outline) leaves the text typed (Option+Shift+- is an em dash).
    let bound = |chord: &Chord| commands::runs_now(ctx, viewport, chord);
    let bound_any = |chord: &Chord| commands::binds_now(ctx, viewport, chord);
    let hold_bound = |layout: &Layout, input: &KeyInput| commands::hold_runs_now(ctx, viewport, layout, input);
    let app_bound = |chord: &Chord| commands::app_runs_now(ctx, viewport, chord);
    let press_captured = crate::runtime::pointer::press_captured_in(ctx, viewport) || crate::runtime::drag::running(ctx);
    let tab_in_egui = record.tab_in_egui || focus::tab_has_no_stop(ctx, viewport);
    // A request made between passes moves focus at the next pass's begin hook, before any press of this input is routed.
    // One for the component that has the focus moves nothing, so a held key's claim stays.
    let focus_pending = focus::move_waits_in(ctx, viewport);
    // The canvas the arrows go to, with its key use: the focused stop, or with nothing focused the window's document
    // canvas (`target_canvas`).
    let arrow_canvas = record.focused.zip(keys).or_else(|| target_canvas.as_ref().map(|stop| (stop.id, stop.keys)));
    let canvas_arrow_runs =
        |chord: &Chord| arrow_canvas.as_ref().is_some_and(|(canvas, keys)| route::canvas_arrow_runs(ctx, viewport, *canvas, keys, chord));
    let tab = Chord::plain(Key::Tab);
    let tab_shows_panels = !record.tab_in_egui
        && focus::canvas_empty(ctx, viewport)
        && Env::root_for(ctx, viewport).is_some_and(|env| env.tab_toggles_chrome)
        && window_shortcuts.iter().any(|(key, chord)| matches!(key, WindowShortcut::Chrome(_)) && *chord == tab)
        && commands::runs_now(ctx, viewport, &tab);
    let latest_pointer = ctx.input_for(viewport, |state| state.pointer.latest_pos());
    let (batch, (keyed, visible), later, split) = with(ctx, viewport, |stage| {
        let primary_drag_escape = stage
            .primary_drag_escape
            .take()
            .is_some_and(|owner| press_captured && !record.foreign && [record.focused, record.root].contains(&Some(owner)));
        let claims = stage_claims(&record, target_canvas.as_ref(), stage);
        let edits = |command| !record.host && keys.is_some_and(|keys| keys.edits.contains(command));
        stage.layout.set_latin(input.keyboard_layout_is_latin);
        let strip = Strip {
            os,
            layout: &stage.layout,
            keeps_tab: keys.is_some_and(|keys| keys.keep.keeps_tab()),
            shift_tab_leaves: keys.is_some_and(|keys| keys.shift_tab_leaves),
            pages: record.pages,
            records: keys.is_some_and(|keys| matches!(keys.owner, OwnerClass::Recorder)),
            typed: record.typed,
            typing,
            stop_keys: keys,
            paste_requested: requested_paste,
            nudges: record.nudges,
            canvas_keys: canvas,
            press_captured,
            claims: &claims,
            edits: &edits,
            edit_chords: &edit_chords,
            window_shortcuts: &window_shortcuts,
            menu_bar,
            menu_bar_by_claim: record.menu_bar_by_claim,
            menu_bar_without_alt: record.menu_bar_without_alt,
            bar_focused: record.menu_bar.is_some() && record.focused == record.menu_bar,
            holds_drafts: keys.is_some_and(|keys| keys.holds_drafts),
            quiet_alt: keys.is_some_and(|keys| keys.quiet_alt),
            canvas_space: hole.as_ref().is_some_and(|hole| hole.space || hole.space_pressed),
            foreign: record.foreign,
            tab_in_egui,
            tab_shows_panels,
            host: record.host,
            egui_edits: keys.filter(|_| record.host).or(canvas).map_or(EditSet::NONE, |keys| keys.edits),
            label_selection: record.label_selection,
            alt_claimed: !stage.alt_claims.is_empty(),
            in_menu: record.menu.is_some(),
            alt_code_ended,
            bound: &bound,
            bound_any: &bound_any,
            hold_bound: &hold_bound,
            app_bound: &app_bound,
            canvas_arrow_runs: &canvas_arrow_runs,
            focus_moved: std::cell::Cell::new(focus_pending),
        };
        let mut batch = Batch { previous_holds: stage.down.iter().map(|(key, _)| (*key, None)).collect(), ..Batch::default() };
        let mut keyed = None;
        let mut visible = None;
        // The last press ran a command's single key, so the text that key typed shows no ring. Text after a Cmd or Ctrl
        // chord is AltGr's, which is typing.
        let mut quiet_text = false;
        let mut deferred_text = false;
        let mut later = Vec::new();
        let mut split = None;
        let mut released = false;
        let mut primary_released = false;
        stage.keyed = false;
        stage.stirred = false;
        stage.textless_paste = false;
        stage.fired_before.clone_from(&stage.fired_down);
        stage.hold_ends.clear();
        seed_alt_buttons(&mut stage.alt, &buttons_held);
        let mut place = 0;
        // Where the pointer last was, kept past the pointer leaving the window; each move or button event among the
        // pass's events updates it for a release after it.
        let mut pointer = stage.pointer.or(latest_pointer);
        let ime_presses = std::mem::take(&mut stage.ime_presses);
        let press_next: Vec<bool> = (0..events.len())
            .map(|at| {
                events.get(at + 1).is_some_and(|arrived| {
                    matches!(raw_input::key_event(&arrived.event, os, latin, Mods::NONE), KeyEvent::Press { key, .. }
                        if key.is_letter() || key.is_digit() || key.is_symbol() || key == Key::Space)
                })
            })
            .collect();
        let focus_loss = events.iter().rposition(|arrived| matches!(arrived.event, egui::Event::WindowFocused(false)));
        let focus_gained = events.iter().any(|arrived| matches!(arrived.event, egui::Event::WindowFocused(true)));
        events.retain_mut(|arrived| {
            // Every event the IME engine left counts, as the engine counts them (`ime::take_placed`).
            batch.place = place;
            place += 1;
            let alt_gr = strip.alt_gr_chord(&arrived.event, latin, stage.alt.right);
            let mut read = raw_input::key_event(alt_gr.as_ref().unwrap_or(&arrived.event), os, latin, stage.alt.last.unwrap_or(Mods::NONE));
            if let KeyEvent::Access(request) = &mut read {
                request.1.clone_from(&arrived.reported);
                // A request for a node of a layer that already fades out reaches neither the router nor egui, whose
                // own widget would take the focus on it.
                if stage.nodes.get(&request.node()).or_else(|| stage.last_nodes.get(&request.node())).is_some_and(|node| node.exiting) {
                    return false;
                }
            }
            place_release(&mut read, &stage.down);
            // Sensing commits a release during the pass, after the key stage. Let it finish before a later Escape;
            // otherwise Escape would cancel a gesture that the user had already released.
            let escape_after_release = released
                && matches!(&read, KeyEvent::Press { key, input, .. } if matches!(strip.use_of(*key, input), PressUse::Escape)
                    || (primary_released && primary_drag_escape && *key == Key::Escape && input.mods.is_none()));
            let down: Vec<Key> = stage.down.iter().map(|(key, _)| *key).collect();
            let altgr_press = Strip::alt_gr_press(os, &arrived.event, stage.alt.right);
            let ends = || escape_after_release || strip.ends_pass(ctx, viewport, &batch, (&read, altgr_press), &down);
            if strip.hold_later(ctx, viewport, batch.place, &read, ends, &mut split) {
                later.push(arrived.clone());
                return false;
            }
            // Only now: a press held for a later frame is read again, by the focus of then.
            if let Some(chord) = alt_gr {
                arrived.event = chord;
            }
            if matches!(arrived.event, Event::Key { .. } | Event::PointerMoved(_) | Event::PointerGone | Event::PointerButton { .. }) {
                batch.events.push((batch.place, arrived.event.clone()));
            }
            released |= matches!(arrived.event, egui::Event::PointerButton { pressed: false, .. });
            primary_released |= matches!(arrived.event, egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. });
            if let egui::Event::PointerButton { pressed: true, pos, .. } = arrived.event {
                batch.pointer_presses.push((batch.place, pos));
            }
            // Read from the event the pass applies, so a held-back one is not read twice.
            batch.focus_lost |= matches!(arrived.event, egui::Event::WindowFocused(false));
            if requested_paste && let KeyEvent::Clip { command: EditCommand::Paste, pasted: Some(content), .. } = &read {
                let combined = requested_content.get_or_insert_default();
                combined.text = content.text.clone().or(combined.text.take());
                combined.image = content.image.clone().or(combined.image.take());
                return false;
            }
            stage.keyed |= matches!(read, KeyEvent::Press { .. } | KeyEvent::Text(_) | KeyEvent::Clip { .. });
            stage.stirred |= matches!(arrived.event, egui::Event::Key { repeat: false, .. });
            stage.textless_paste |=
                matches!(&read, KeyEvent::Clip { command: EditCommand::Paste, pasted, .. } if pasted.as_ref().is_none_or(|c| c.text.is_none()));
            let ime_next = ime_presses.contains(&arrived.event);
            let press_next = press_next.get(batch.place).copied().unwrap_or(false);
            let quiet = match &read {
                KeyEvent::Press { key, input, .. } => {
                    let command_mod = input.mods.cmd || input.mods.ctrl;
                    let quiet = !(ime_next && strip.typed || deferred_text && command_mod || strip.shows_ring(*key, input));
                    quiet_text = quiet && !command_mod;
                    quiet
                }
                KeyEvent::Text(text) => {
                    let lone = batch.last_press.is_none() && !press_next;
                    let mods = stage.alt.last.unwrap_or(Mods::NONE);
                    let synthesized = lone && !mods.cmd && !mods.ctrl;
                    quiet_text
                        || press_next
                        || (synthesized
                            && text_key(text).is_some_and(|key| !strip.shows_ring(key, &KeyInput::new(Mods { alt: false, ..mods }).with_typed(key))))
                }
                _ => false,
            };
            // Text before a press leaves the ring decision to that press. A following Cmd or Ctrl chord signals AltGr typing.
            deferred_text = press_next && matches!(&read, KeyEvent::Text(_));
            let by_keys = match &read {
                KeyEvent::PointerPress => Some(false),
                KeyEvent::Access(action) => access_modality(action, &stage.nodes),
                KeyEvent::Press { .. } | KeyEvent::Text(_) => Some(true),
                _ => None,
            };
            if by_keys.is_some() {
                keyed = by_keys;
                if !quiet {
                    visible = by_keys;
                }
            }
            if let egui::Event::PointerMoved(at) | egui::Event::PointerButton { pos: at, .. } = arrived.event {
                pointer = Some(at);
            }
            if let KeyEvent::Release { input } = &read
                && let Some((key, _)) = released_at(&stage.pressed, input).and_then(|at| stage.pressed.get(at).copied())
            {
                batch.releases.push(Released { key, pointer, place: batch.place });
            }
            let repeat = repeats_held(&mut stage.down, &read, cmd_hides_releases);
            if repeat {
                batch.repeats.push(batch.place);
            }
            note_pressed(&mut stage.pressed, &arrived.event, &read);
            count_press(&mut stage.presses, &stage.down, &read);
            note_batch_down(&mut batch, &mut stage.down, &arrived.event, &read, repeat);
            note_fired_up(&mut stage.fired_down, &mut stage.hold_ends, batch.egui_events, &read);
            if batch.focus_lost {
                // The releases of the keys held now go to another window.
                stage.fired_down.clear();
            }
            note_focus(&mut stage.alt, &arrived.event);
            let arrival =
                Arrival { at: arrived.at, ime_next, press_next, focus_lost_next: focus_loss.is_some_and(|loss| loss > batch.place), focus_gained };
            follow_alt_buttons(&mut stage.alt, &arrived.event, touch_end == Some(batch.place));
            let kept = strip.event(&mut batch, &mut stage.alt, &mut stage.consumed, &down, read, arrival);
            quiet_text &= batch.last_press.is_some();
            batch.egui_events += usize::from(kept);
            kept
        });
        stage.pointer = pointer;
        // `leftover_events` places each clip back and ends a fired key's hold among the events egui still holds, so a
        // pass that leaves a clip or ends a hold keeps them (`Batch::passed`).
        if !batch.left_clips.is_empty() || !stage.hold_ends.is_empty() {
            batch.passed = events.iter().map(|arrived| arrived.event.clone()).collect();
        }
        for (physical, mods, text) in std::mem::take(&mut batch.learned) {
            stage.layout.observe(physical, mods, &text);
        }
        (batch, (keyed, visible), later, split)
    });
    if let Some(content) = requested_content {
        commands::board::deliver_requested_paste(ctx, viewport, content);
    }
    if let Some(keyed) = keyed {
        focus::set_modality(ctx, viewport, keyed, visible);
    }
    if batch.refused {
        crate::runtime::frame::refuse(ctx);
    }
    with(ctx, viewport, |stage| {
        stage.releases = batch
            .releases
            .iter()
            .map(|release| {
                (
                    release.key,
                    super::KeyRelease {
                        pointer: release.pointer,
                        escape_before: batch.escapes.iter().any(|escape| !escape.repeat && escape.place < release.place),
                        presses_before: batch.pointer_presses.iter().filter(|(place, _)| *place < release.place).map(|(_, pos)| *pos).collect(),
                    },
                )
            })
            .collect();
        stage.batch = batch;
    });
    (trimmed || events.len() != before || split.is_some(), later, split)
}

/// The chords the key stage takes as claimed (`PressUse::Claimed`).
struct Claims {
    /// The captures', the menu level's and the menu bar's, and the key target's when it is a framework component.
    framework: Vec<Chord>,
    /// The ones the key target declares (`KeyUse::claims`) when it is an app's own egui widget (`Stop::host`): egui
    /// keeps their presses, where the app reads them.
    host: Vec<Chord>,
    /// The chords of the captures that a Tab or pane key earlier in the same input, or a focus request waiting for the
    /// next pass, releases to the control the focus lands on (`claims::capture_unless_tabbed`); the other captures' are
    /// in `framework`.
    unless_tabbed: Vec<Chord>,
}

/// The window's document canvas as the key target of `viewport`'s input: nothing has the focus, neither a framework
/// stop nor an app's own widget or popup (`Strip::canvas`).
fn target_canvas(ctx: &Context, viewport: ViewportId, record: &focus::FocusedRecord) -> Option<focus::Stop> {
    focus::canvas_stop(ctx, viewport).filter(|_| record.keys.is_none() && !record.foreign)
}

/// The claims of the key stage: the focused component's (`focused_claims`) and every capture's. With nothing focused
/// the window's document canvas `canvas` (`target_canvas`) stands for the focused component with the chords it
/// declares, as it does for a fired command (`claims::fire_claimed`).
fn stage_claims(record: &focus::FocusedRecord, canvas: Option<&focus::Stop>, stage: &Stage) -> Claims {
    let (mut framework, mut host) =
        if record.host { (state_claims(record, stage), record.claims.clone()) } else { (focused_claims(record, stage), Vec::new()) };
    let tabbed = |capture: &(Id, Chord)| stage.tab_captures.contains(capture);
    framework.extend(stage.captures.iter().filter(|capture| !tabbed(capture)).map(|(_, chord)| *chord));
    let unless_tabbed = stage.captures.iter().filter(|capture| tabbed(capture)).map(|(_, chord)| *chord).collect();
    if let Some(canvas) = canvas {
        let to = if canvas.host { &mut host } else { &mut framework };
        to.extend_from_slice(canvas.keys.claims);
    }
    Claims { framework, host, unless_tabbed }
}

/// Whether an Alt-code candidate belongs to a claimed chord (`PressUse::Claimed`) or, for the top row, can start
/// a configured hold. The raw-input step leaves that press to the key stage instead of folding it into an Alt code.
pub(crate) fn claims_press<'a>(ctx: &'a Context, input: &RawInput) -> impl Fn(&egui::Event) -> DigitOwner + use<'a> {
    let viewport = input.viewport_id;
    let os = crate::runtime::windows::os_of(ctx);
    let record = focus::record(ctx, viewport);
    let canvas = target_canvas(ctx, viewport, &record);
    let (claims, mut layout) = with(ctx, viewport, |stage| (stage_claims(&record, canvas.as_ref(), stage), stage.layout.clone()));
    layout.set_latin(input.keyboard_layout_is_latin);
    let latin = input.latin_layout_chars.clone();
    // Only a press is read, and it carries its own modifiers.
    move |event: &egui::Event| match raw_input::key_event(event, os, &latin, Mods::NONE) {
        KeyEvent::Press { input: pressed, .. } => {
            let claimed = claims.framework.iter().chain(&claims.host).chain(&claims.unless_tabbed).any(|chord| layout.matches(chord, &pressed, os));
            let top_row = matches!(event, Event::Key { physical_key: Some(key), .. } if Key::from_egui(*key).is_some_and(Key::is_digit));
            if claimed {
                DigitOwner::Chord
            } else if top_row && commands::hold_runs_now(ctx, viewport, &layout, &pressed) {
                DigitOwner::Hold
            } else {
                DigitOwner::Entry
            }
        }
        _ => DigitOwner::Entry,
    }
}

/// Whether an event is a press of a chord that the keymap binds to Undo or Redo. The IME stage asks before the key stage
/// reads the frame: such a press parts the keys after it from a commit before it (`ime::input_hook`).
pub(crate) fn presses_history(ctx: &Context, input: &RawInput) -> impl Fn(&egui::Event) -> bool + use<> {
    let os = crate::runtime::windows::os_of(ctx);
    let chords = commands::edit_chords(ctx);
    let mut layout = with(ctx, input.viewport_id, |stage| stage.layout.clone());
    layout.set_latin(input.keyboard_layout_is_latin);
    let latin = input.latin_layout_chars.clone();
    // Only a press is read, and it carries its own modifiers.
    move |event: &egui::Event| match raw_input::key_event(event, os, &latin, Mods::NONE) {
        KeyEvent::Press { input: pressed, .. } => {
            chords.iter().any(|(command, chord)| matches!(command, EditCommand::Undo | EditCommand::Redo) && layout.matches(chord, &pressed, os))
        }
        _ => false,
    }
}

/// Notes the key presses of `events` that an input method's commit follows, before the IME stage takes the commits out
/// of the input: the key stage reads such a press as typing through the input method (`Press::ime`).
pub(crate) fn note_ime_presses(ctx: &Context, viewport: ViewportId, events: &[Arrived]) {
    let commit = |event: &egui::Event| matches!(event, egui::Event::Ime(egui::ImeEvent::Commit(text)) if !text.is_empty());
    let presses = events
        .windows(2)
        .filter(|pair| matches!(pair[0].event, egui::Event::Key { pressed: true, .. }) && commit(&pair[1].event))
        .map(|pair| pair[0].event.clone())
        .collect();
    with(ctx, viewport, |stage| stage.ime_presses = presses);
}

/// Keeps `pressed` (`Stage::pressed`) at the keys whose first press the hook read and whose release it has not: a
/// repeat adds no key, a release removes its key, and a lost focus removes them all.
fn note_pressed(pressed: &mut Vec<(Key, Option<Key>)>, raw: &egui::Event, event: &KeyEvent) {
    match event {
        KeyEvent::Press { input, repeat: false, .. } => {
            if let Some(key) = input.physical.or(input.typed).filter(|key| !pressed.iter().any(|(held, _)| held == key)) {
                pressed.push((key, input.typed));
            }
        }
        KeyEvent::Release { input } => {
            if let Some(at) = released_at(pressed, input) {
                pressed.remove(at);
            }
        }
        _ if matches!(raw, egui::Event::WindowFocused(false)) => pressed.clear(),
        _ => {}
    }
}

/// Where in `pressed` the press that the release `input` ends is: by its physical key when the release has one, else
/// by its typed key (a web release can carry only that): a press held as that key that typed it, as one with no physical
/// key is, then any press that typed it, then the press at its physical key.
fn released_at(pressed: &[(Key, Option<Key>)], input: &KeyInput) -> Option<usize> {
    match (input.physical, input.typed) {
        (Some(physical), _) => pressed.iter().position(|(held, _)| *held == physical),
        (None, Some(typed)) => pressed
            .iter()
            .position(|press| *press == (typed, Some(typed)))
            .or_else(|| pressed.iter().position(|(_, held_typed)| *held_typed == Some(typed)))
            .or_else(|| pressed.iter().position(|(held, _)| *held == typed)),
        (None, None) => None,
    }
}

/// Gives a release that carries only its typed key the physical key of the press it ends (`released_at`), by the keys
/// `down` before it, so what the key stage keeps by the press's physical key ends with it.
fn place_release(event: &mut KeyEvent, down: &[(Key, KeyInput)]) {
    let KeyEvent::Release { input } = event else { return };
    if input.physical.is_some() {
        return;
    }
    let held: Vec<(Key, Option<Key>)> = down.iter().map(|(key, press)| (*key, press.typed)).collect();
    input.physical = released_at(&held, input).and_then(|at| down.get(at)).and_then(|(_, press)| press.physical);
}

/// Whether the event at `place` among `events` is a key press that auto-repeats; `None` when no key press has that
/// place.
pub(super) fn press_repeat_at(events: &[(usize, egui::Event)], place: usize) -> Option<bool> {
    let (_, event) = events.iter().find(|(at, _)| *at == place)?;
    matches!(event, egui::Event::Key { pressed: true, .. }).then(|| matches!(event, egui::Event::Key { repeat: true, .. }))
}

/// Whether the key of the press `input`, which the platform did not mark a repeat, is held since an earlier press, by
/// the keys `down` before it. A browser on a Mac sends no release of a key while Cmd is held (`cmd_hides_releases`), so
/// there a press with Cmd, or of a key that was down with Cmd, is no repeat: it may be a second tap.
pub(super) fn still_held(down: &[(Key, KeyInput)], input: &KeyInput, cmd_hides_releases: bool) -> bool {
    let key = input.physical.or(input.typed);
    down.iter().any(|(held, pressed)| Some(*held) == key && !(cmd_hides_releases && (input.mods.cmd || pressed.mods.cmd)))
}

/// Whether `event` is a press of a key held since an earlier press ([`still_held`]), by the keys `down` before it. Where
/// Cmd hides releases, the keys down as Cmd goes down may come up unseen, as one pressed with it does, so they are
/// marked as pressed with it. A press that is no repeat takes the earlier press of its key out of `down`, so `note_down`
/// adds the new one and the repeats that follow are read against it.
pub(super) fn repeats_held(down: &mut Vec<(Key, KeyInput)>, event: &KeyEvent, cmd_hides_releases: bool) -> bool {
    match event {
        KeyEvent::Modifiers(held) if cmd_hides_releases && held.cmd => {
            for (_, press) in down {
                press.mods.cmd = true;
            }
            false
        }
        KeyEvent::Press { input, repeat, .. } => {
            let repeats = *repeat || still_held(down, input, cmd_hides_releases);
            if !repeats {
                down.retain(|(held, _)| Some(*held) != input.physical.or(input.typed));
            }
            repeats
        }
        _ => false,
    }
}

/// Records where a key held from an earlier pass ended, before updating the active holds.
fn note_batch_down(batch: &mut Batch, down: &mut Vec<(Key, KeyInput)>, raw: &egui::Event, read: &KeyEvent, repeat: bool) {
    // Right Alt's release leaves other keys down. Losing window focus (read as the same event) releases them all.
    if matches!(raw, egui::Event::Key { physical_key: Some(egui::Key::AltRight), pressed: false, .. }) {
        return;
    }
    let ended = match read {
        KeyEvent::Press { input, .. } if !repeat => input.physical.or(input.typed),
        KeyEvent::Release { input } => input.physical.or(input.typed),
        _ => None,
    };
    for (key, end) in &mut batch.previous_holds {
        if end.is_none() && (Some(*key) == ended || matches!(read, KeyEvent::RightAlt(false))) {
            *end = Some(batch.place);
        }
    }
    note_down(down, read);
}

/// Follows the window's focus: the release of an Alt held as the focus goes reaches another window, and an Alt held
/// until the focus is back began elsewhere.
fn note_focus(alt: &mut AltTrack, event: &egui::Event) {
    if let egui::Event::WindowFocused(focused) = event {
        alt.away = !focused;
        alt.down &= *focused;
    }
}

/// Updates the keys held after `event`: a press adds its key, a release removes it, and the window losing focus
/// (which also reads as the right Alt coming up) forgets them all, since their releases go to another window.
pub(super) fn note_down(down: &mut Vec<(Key, KeyInput)>, event: &KeyEvent) {
    match event {
        KeyEvent::Press { input, .. } => {
            let Some(key) = input.physical.or(input.typed) else { return };
            match down.iter_mut().find(|(held, _)| *held == key) {
                // AltGr pressed while the key is down makes its repeats Ctrl+Alt presses of the key the layout types with it
                // (`Strip::alt_gr_chord`), and its release makes them the plain key's again: the press is the repeat's whole
                // reading, as the key stage matches it. A change of the other modifiers leaves the key as it was pressed.
                Some((_, held)) if (held.mods.cmd, held.mods.alt) != (input.mods.cmd, input.mods.alt) => *held = *input,
                Some((_, held)) => held.mods = input.mods,
                None => down.push((key, *input)),
            }
        }
        KeyEvent::Release { input } => down.retain(|(key, _)| Some(*key) != input.physical.or(input.typed)),
        KeyEvent::RightAlt(false) => down.clear(),
        _ => {}
    }
}

/// Ends the hold of a key a command fired for (`Stage::fired_down`) at any release of the key, whatever has focus, and
/// at a press of it that is no repeat, as the release of the earlier press went to another window: the next release
/// of that key is no command's. A fresh press ends the hold at its place among the pass's events too
/// (`Stage::hold_ends`, `at`), so the events before it stay the command's. What ends the hold is the platform's reading
/// of the press: egui reads a press as a repeat while the viewport still has the key down, which a release in another
/// window leaves it.
fn note_fired_up(fired_down: &mut Vec<Key>, hold_ends: &mut Vec<(Key, usize)>, at: usize, event: &KeyEvent) {
    match event {
        KeyEvent::Press { input, repeat: false, .. } => {
            let Some(key) = input.physical.or(input.typed) else { return };
            if fired_down.contains(&key) {
                hold_ends.push((key, at));
            }
            fired_down.retain(|held| *held != key);
        }
        KeyEvent::Release { input } => fired_down.retain(|key| Some(*key) != input.physical.or(input.typed)),
        _ => {}
    }
}

/// The keys down in the running viewport this pass: the key stage's `down` (withheld presses included), plus each key
/// automation holds there that is not already listed. It gives the same answer on every pass of a frame, and is a
/// guard, never an event.
pub fn held(ctx: &Context) -> Vec<Key> {
    held_keys(ctx).keys().collect()
}

/// The keys down in `viewport`, as [`held`] lists those of the running one; none once the viewport is no longer open. A
/// canvas asks it for a momentary hold that began in another window.
#[doc(hidden)]
pub fn held_in(ctx: &Context, viewport: ViewportId) -> Vec<Key> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keys);
    if !crate::runtime::egui::pass::live_viewports(ctx).contains(&viewport) {
        return Vec::new();
    }
    let mut keys: Vec<Key> = with(ctx, viewport, |stage| stage.down.iter().map(|(key, _)| *key).collect());
    for key in crate::runtime::windows::WindowHost::of(ctx).injected_holds(viewport) {
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys
}

/// Counts the press of a key that was up. Called before `Stage::down` notes the key, so a repeat counts nothing.
fn count_press(presses: &mut HashMap<Key, u64>, down: &[(Key, KeyInput)], read: &KeyEvent) {
    if let KeyEvent::Press { input, .. } = read
        && let Some(key) = input.physical.or(input.typed)
        && !down.iter().any(|(held, _)| *held == key)
    {
        *presses.entry(key).or_default() += 1;
    }
}

/// Which press of `key` holds it down in `viewport`: a number that changes when the key is let go and pressed again, and
/// not with its repeats. `None` while the key is up, or while only automation holds it.
#[doc(hidden)]
pub fn press_in(ctx: &Context, viewport: ViewportId, key: Key) -> Option<u64> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keys);
    with(ctx, viewport, |stage| stage.down.iter().any(|(held, _)| *held == key).then(|| stage.presses.get(&key).copied().unwrap_or(0)))
}

/// The keys down in the running viewport this pass, as [`held`] lists them, with what a held chord is matched against:
/// each key's press, the modifiers held now, the viewport's keyboard layout and the platform. A guard, never an event.
pub fn held_keys(ctx: &Context) -> HeldKeys {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keys);
    let viewport = crate::runtime::egui::pass::current_viewport(ctx);
    let platform = crate::runtime::windows::os_of(ctx);
    let (mut keys, layout, right_alt) = current(ctx, |stage| (stage.down.clone(), stage.layout.clone(), stage.alt.right));
    for key in crate::runtime::windows::WindowHost::of(ctx).injected_holds(viewport) {
        if !keys.iter().any(|(held, _)| *held == key) {
            // A key automation holds has no press: it stands for itself at its own position.
            keys.push((key, KeyInput::new(Mods::NONE).with_typed(key).with_physical(key)));
        }
    }
    let mods = crate::runtime::pointer::frame(ctx).mods;
    HeldKeys { keys, mods, alt_gr: right_alt && platform == Os::Windows, layout, platform }
}

/// The keys down in one pass and what a held chord is matched against ([`held_keys`]). An app's rebindable hold (a key
/// held to pick a layer, a shifted symbol, a chord with modifiers) asks [`holds`](Self::holds) instead of comparing
/// keys, so the keyboard layout and the platform's modifiers count as they do for a shortcut's press.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeldKeys {
    keys: Vec<(Key, KeyInput)>,
    mods: Mods,
    /// AltGr is down on Windows, which reports no modifier for it: a press read as Ctrl+Alt with it is held so.
    alt_gr: bool,
    layout: Layout,
    platform: Os,
}

impl HeldKeys {
    /// The keys down, each by its physical key, or its typed key when the platform reports no physical key.
    pub fn keys(&self) -> impl Iterator<Item = Key> + '_ {
        self.keys.iter().map(|(key, _)| *key)
    }

    /// Whether `key` is down.
    pub fn contains(&self, key: Key) -> bool {
        self.keys.iter().any(|(held, _)| *held == key)
    }

    /// The modifiers held now.
    pub fn mods(&self) -> Mods {
        self.mods
    }

    /// Whether `chord` is held: a key down, read with the modifiers held now, runs `chord` as the key stage matches a
    /// press (the layout's shifted symbols and positions, Ctrl folded into Command off macOS). The modifiers of `also`
    /// that `chord` lacks may be held too without ending the hold: a hold whose gesture Shift changes (a stroke Shift
    /// snaps) passes `Mods::SHIFT`.
    pub fn holds(&self, chord: &Chord, also: Mods) -> bool {
        let wanted = chord.mods.effective(self.platform);
        let kept = |held: bool, want: bool, tolerated: bool| held && (want || !tolerated);
        self.keys.iter().any(|(_, press)| {
            let ctrl_alt = self.alt_gr && press.mods.cmd && press.mods.alt;
            let now = if ctrl_alt { Mods { cmd: true, alt: true, ..self.mods } } else { self.mods }.effective(self.platform);
            let mut input = *press;
            input.mods = Mods {
                cmd: kept(now.cmd, wanted.cmd, also.cmd),
                ctrl: kept(now.ctrl, wanted.ctrl, also.ctrl),
                alt: kept(now.alt, wanted.alt, also.alt),
                shift: kept(now.shift, wanted.shift, also.shift),
            };
            self.layout.matches(chord, &input, self.platform)
        })
    }
}

/// The keys of `viewport` whose first press the input hook read and whose release it has not (`Stage::pressed`), each as
/// its physical key (or typed key without one) and its typed key.
pub(crate) fn pressed_in(ctx: &Context, viewport: ViewportId) -> Vec<(Key, Option<Key>)> {
    with(ctx, viewport, |stage| stage.pressed.clone())
}

/// The modifiers held in `viewport` after the events its input hook read.
pub(crate) fn mods_in(ctx: &Context, viewport: ViewportId) -> Mods {
    with(ctx, viewport, |stage| stage.alt.last.unwrap_or(Mods::NONE))
}

/// Whether a key ([`pressed_in`]) or a modifier is held in the running pass's viewport.
pub(crate) fn any_held(ctx: &Context) -> bool {
    ctx.input(|input| input.modifiers.any()) || current(ctx, |stage| !stage.pressed.is_empty())
}

/// The key state the tracked input `Keys` compares: keys down, a key arrival and a textless paste.
pub(crate) fn keys_state(ctx: &Context) -> (Vec<Key>, bool, bool) {
    current(ctx, |stage| (stage.down.iter().map(|(key, _)| *key).collect(), stage.keyed, stage.textless_paste))
}

/// Counts an input of `viewport` whose `events` hold one sent to the focus: a key, text, IME, clipboard or AccessKit
/// action event, or the window losing the focus, which ends a composition (`Input::Sent`). Read before any stage takes
/// events, so the IME's and the ones a shortcut takes count.
pub(crate) fn count_sent(ctx: &Context, viewport: ViewportId, events: &[Arrived]) {
    let sent = events.iter().any(|arrived| {
        matches!(
            arrived.event,
            egui::Event::Key { .. }
                | egui::Event::Text(_)
                | egui::Event::Ime(_)
                | egui::Event::Copy
                | egui::Event::Cut
                | egui::Event::Paste(_)
                | egui::Event::PasteImage(_)
                | egui::Event::MiddleClickPaste { .. }
                | egui::Event::AccessKitActionRequest(_)
                | egui::Event::WindowFocused(false)
        )
    });
    if sent {
        with(ctx, viewport, |stage| stage.sent += 1);
    }
}

/// How many inputs of the running viewport held an event sent to the focus: its value moves with each one.
pub(crate) fn sent(ctx: &Context) -> u64 {
    current(ctx, |stage| stage.sent)
}

/// Whether the running viewport's input hook read a key press, typed text or a clipboard event in this pass, the ones
/// the key stage took from egui's input included: an app that redraws state after input asks this, not egui's events.
pub fn keyed(ctx: &Context) -> bool {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keys);
    current(ctx, |stage| stage.keyed)
}

/// Whether a key went down or up in the running viewport's pass, repeats aside: a press the key stage took from egui
/// (a claimed chord, the canvas's Space) and its release count, so a held pointer reads the change.
pub(crate) fn stirred(ctx: &Context) -> bool {
    current(ctx, |stage| stage.stirred)
}

/// Whether the running viewport's input hook read a paste with no text in this pass: the paste chord came while the
/// clipboard held no text (a picture, a PDF, copied files), so the platform sent no text to paste. A focused text
/// field takes the event, so an app asks this, not egui's events.
pub fn textless_paste(ctx: &Context) -> bool {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keys);
    current(ctx, |stage| stage.textless_paste)
}

/// Takes the Tab and F6 moves the input hook recorded, for the focus service's begin hook. The pass's root env is
/// installed by now, so a bare Tab that passes the chrome gate and has a chrome command bound to it becomes that
/// command's toggle for the running viewport; one the keymap binds to another enabled command instead (an app command
/// the chrome command yielded the chord to) is that command's press, which the routing hook after this one hands the
/// dispatcher; any other Tab moves focus. A repeat of a toggling or firing press is dropped: it neither acts again nor
/// moves focus.
pub(crate) fn take_nav(ctx: &Context) -> NavKeys {
    let (mut nav, tabs) = current(ctx, |stage| {
        let mut nav = std::mem::take(&mut stage.batch.nav);
        nav.panes.append(&mut stage.fired_panes);
        nav.windows.append(&mut stage.fired_windows);
        (nav, std::mem::take(&mut stage.batch.tabs))
    });
    if tabs.is_empty() {
        return nav;
    }
    let viewport = crate::runtime::egui::pass::current_viewport(ctx);
    let layout = layout_of(ctx);
    let fires = |input: &KeyInput| layout.candidates(input).iter().any(|chord| commands::runs_now(ctx, viewport, chord));
    for press in tabs {
        // The gate reads the focus of before this pass: after a Tab that moves it, the next Tab of the pass moves on.
        let gate = nav.tabs.is_empty() && tab_toggles_now(ctx, press.input.mods.shift);
        match gate.then(|| chrome_toggle_of(ctx, &press.input)).flatten() {
            Some(toggle) if !press.repeat => request_chrome_toggle(ctx, viewport, toggle),
            Some(_) => {}
            None if gate && fires(&press.input) => {
                if !press.repeat {
                    let TabPress { input, at, place, .. } = press;
                    let shortcut = Shortcut { input, phase: FirePhase::Press, press: None, canvas: false, alt_command: false, at, place };
                    current(ctx, |stage| stage.batch.shortcuts.push(shortcut));
                }
            }
            None => nav.tabs.push(!press.input.mods.shift),
        }
    }
    nav
}

/// Queues what a menu, palette or automation fire of `command` asks of `viewport`: a pane move, or the menu bar's
/// focus, in its next pass. A key fire moved already in the key stage.
pub(crate) fn queue_nav(ctx: &Context, viewport: ViewportId, command: NavCommand) {
    with(ctx, viewport, |stage| match command {
        NavCommand::NextPane => stage.fired_panes.push(true),
        NavCommand::PreviousPane => stage.fired_panes.push(false),
        NavCommand::FocusMenuBar => stage.fired_menu = true,
    });
    crate::runtime::egui::repaint::request_of(ctx, viewport);
}

/// Queues a move of the window cycle in `viewport`'s next pass: to the next (or, not `forward`, the previous) window or
/// pane, a window a pane holds behind its shown one included (`focus::pane_windows`).
pub(crate) fn queue_window_cycle(ctx: &Context, viewport: ViewportId, forward: bool) {
    with(ctx, viewport, |stage| stage.fired_windows.push(forward));
    crate::runtime::egui::repaint::request_of(ctx, viewport);
}

/// The menu-bar keys of the pass (spec 9.7).
pub(crate) fn take_menu_keys(ctx: &Context) -> Vec<MenuKey> {
    current(ctx, |stage| std::mem::take(&mut stage.menu))
}
