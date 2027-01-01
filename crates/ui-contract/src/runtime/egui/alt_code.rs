//! Alt+numpad code entry, folded into the input events in the raw-input step.
//!
//! Digits typed with Alt as the only modifier held collect into a decimal code; letting go of Alt types the character
//! the code names (`craft_codepage::alt_code_char`: `0233` is é in Windows-1252, `233` is Θ in OEM 437). Entry takes
//! its digits' presses and their own text (Linux sends it with Alt held). Eligible top-row hold shortcuts keep their
//! presses instead. The step runs before the IME and key stages, so every field and the canvas read the result as
//! typed text, and only the first pass of a frame gets the
//! frame's events, so each one is folded once.

use crate::runtime::env::{AltCodeKeys, AltCodePages};
use craft_host::target::Os;
use egui::{Event, Key, Modifiers};

/// A code past seven significant digits names nothing (U+10FFFF is 1114111): the entry stops growing there.
const MAX_DIGITS: usize = 8;

/// Who takes an Alt+digit press when it can reach the key hook.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum DigitOwner {
    Entry,
    Chord,
    Hold,
}

/// Linux can send text alongside an Alt+digit key press. A code owns its text, and a hold owns just the one digit.
#[derive(Clone)]
enum DigitText {
    Entry,
    Hold(char),
}

impl DigitText {
    fn takes(self, text: &str) -> bool {
        match self {
            Self::Entry => true,
            Self::Hold(digit) => text.len() == 1 && text.starts_with(digit),
        }
    }
}

/// The Alt+numpad entry in progress in one viewport.
#[derive(Clone, Default)]
pub(crate) struct AltCodeEntry {
    /// The digits typed while Alt is held.
    code: String,
    /// The owner of each physical digit press, kept until release even if command state changes.
    owners: std::collections::HashMap<Key, DigitOwner>,
    /// A digit of the code came from the top row (its physical key is `Num0`…`Num9`, a keypad digit's is
    /// `Numpad0`…`Numpad9`). Windows composes keypad codes only, so it sends no character of its own for this code.
    top_row: bool,
    /// A digit was typed in this Alt hold, also when the code was then dropped (a focus loss): the Alt release is no
    /// lone Alt, since the key stage never saw the digits.
    digits_typed: bool,
    /// The last digit press's own text, which comes after it, goes to the code or hold.
    digit_text: Option<DigitText>,
    /// What the last code typed, for the character a platform composes itself and sends after it.
    echo: Option<Echo>,
    /// The key of the press that carries the platform's composed character, whose release is left out with it.
    carrier: Option<Key>,
}

/// The character an Alt code typed, kept until the next key or pointer press or a focus loss.
#[derive(Clone)]
struct Echo {
    typed: String,
    /// The code names a byte of the code pages (1–255): the platform's own character for it wins over ours, since it
    /// knows the system's code pages (double-byte ones too) better than the app's locale guess.
    byte_code: bool,
    /// The platform composes this code itself and sends its character after it: Windows, for a code typed on the
    /// keypad.
    native: bool,
    /// The keys egui names the platform's character by, for the press that can carry it on Windows: the key of our
    /// character, and for a code above 255 the key of the character of the byte Windows reduces it to.
    carriers: Vec<Key>,
}

impl Echo {
    /// The echo of `typed`, the character `code` names in `pages`. `native` tells whether the platform composes the
    /// code too.
    fn new(typed: char, code: &str, pages: AltCodePages, native: bool) -> Self {
        let value = code.trim_start_matches('0').parse::<u32>().ok();
        let byte_code = value.is_some_and(|value| value <= 255);
        let mut carriers: Vec<Key> = Key::from_name(&typed.to_string()).into_iter().collect();
        if let Some(value) = value.filter(|value| *value > 255) {
            let byte = value % 256;
            let byte_digits = if code.starts_with('0') { format!("0{byte}") } else { byte.to_string() };
            if let Some(key) = craft_codepage::alt_code_char(&byte_digits, pages.ansi, pages.oem).and_then(|c| Key::from_name(&c.to_string())) {
                carriers.push(key);
            }
        }
        Echo { typed: typed.to_string(), byte_code, native, carriers }
    }
}

/// Folds Alt+numpad entry out of `events` and into text events, decoding with `pages`; `keys` names the digits that
/// start or extend a code, and any other digit ends the code under way like any other key. `os` is the platform the events
/// come from: on Windows (a browser on Windows too) the platform composes a keypad code itself and sends its character
/// after the Alt release. Returns whether an Alt release in `events` ended a hold in which digits were typed (a code,
/// or one a focus loss dropped), so the key stage does not take it for a lone Alt. The caller does not call it on macOS, where Option+digit types its own characters.
///
/// `claimed` tells whether the key stage takes a press as a chord the key target claims (the focused component, or with
/// nothing focused the window's document canvas), a capture holds, or a configured hold uses on the top row. An
/// Alt+digit that belongs to a shortcut ends the entry like any other key. With `AltCodeKeys::Keypad` a keypad digit
/// starts or extends a code even when a chord claims it or a capture holds it, and only the top-row digits stay the
/// owner's. The original physical press chooses the owner; repeats retain it until release or focus loss.
pub(crate) fn fold(
    entry: &mut AltCodeEntry,
    events: &mut Vec<Event>,
    pages: AltCodePages,
    keys: AltCodeKeys,
    os: Os,
    claimed: &dyn Fn(&Event) -> DigitOwner,
) -> bool {
    let composes = os == Os::Windows;
    let mut ended = false;
    let mut out = Vec::with_capacity(events.len() + 1);
    for event in events.drain(..) {
        match &event {
            // On Windows the composed character can come on a press of its own after the Alt release, with no
            // physical key and the key egui names the character by (`\` is `Key::Backslash`). It is no key the user
            // pressed: the press and its release are left out, and the text that follows meets the echo. A press of
            // another key with no physical key (one egui does not map, such as a JIS key) is the user's, and so is any
            // such press after a top-row code, which Windows does not compose.
            Event::Key { key, physical_key: None, pressed: true, repeat: false, .. }
                if entry.echo.as_ref().is_some_and(|echo| echo.native && echo.carriers.contains(key)) =>
            {
                entry.carrier = Some(*key);
                continue;
            }
            Event::Key { key, physical_key: None, pressed: false, .. } if entry.carrier == Some(*key) => {
                entry.carrier = None;
                continue;
            }
            Event::Key { key, physical_key, pressed: true, repeat, modifiers, .. } => {
                entry.digit_text = None;
                entry.echo = None;
                // A carrier whose release never came (the platform dropped it with the held physical key's) does not
                // take the release of a key pressed after it.
                if !*repeat {
                    entry.carrier = None;
                }
                // Under `Keypad` a claimed chord or a capture keeps only the top-row digits, which start no code there.
                let code_digit = digit(*key).filter(|_| alt_only(modifiers));
                let starts_code = code_digit.is_some() && starts(keys, *physical_key);
                let identity = physical_key.unwrap_or(*key);
                let selected =
                    || if code_digit.is_some() && (keys != AltCodeKeys::Keypad || !starts_code) { claimed(&event) } else { DigitOwner::Entry };
                let owner = if *repeat {
                    entry.owners.get(&identity).copied().unwrap_or_else(selected)
                } else {
                    let owner = selected();
                    if code_digit.is_some() {
                        entry.owners.insert(identity, owner);
                    }
                    owner
                };
                match code_digit {
                    Some(d) if starts_code && owner == DigitOwner::Entry => {
                        // A held digit's auto-repeat adds nothing, as on Windows.
                        if !*repeat && entry.code.len() < MAX_DIGITS {
                            entry.code.push(d);
                        }
                        entry.top_row |= physical_key.is_some_and(|physical| digit(physical).is_some());
                        entry.digits_typed = true;
                        entry.digit_text = Some(DigitText::Entry);
                        continue;
                    }
                    // Another key (Alt itself, a letter, a digit with Ctrl or Shift) ends the entry unfinished.
                    digit => {
                        entry.digit_text = digit.filter(|_| owner == DigitOwner::Hold).map(DigitText::Hold);
                        entry.code.clear();
                        entry.top_row = false;
                        // A new Alt hold starts clean: a release that went to another window ended the last one.
                        if matches!(key, Key::AltLeft | Key::AltRight) && !*repeat {
                            entry.digits_typed = false;
                            entry.owners.clear();
                        }
                    }
                }
            }
            Event::Key { key, physical_key, pressed: false, .. } => {
                entry.owners.remove(&physical_key.unwrap_or(*key));
            }
            Event::Text(text) if entry.digit_text.take().is_some_and(|digit| digit.takes(text)) => continue,
            Event::Text(text) => {
                if let Some(echo) = entry.echo.take() {
                    if echo.typed == *text {
                        // The platform composed the same character: it is typed once.
                        continue;
                    }
                    if echo.native {
                        // On Windows the text after a keypad code is the platform's character for it. For a code up to 255
                        // it replaces ours, which was typed just before with no key or click since; above 255 ours
                        // stays (Windows reduces the code to a byte, Word types the Unicode character).
                        if echo.byte_code && text.chars().count() == 1 {
                            // A whole Backspace tap: its release ends it before the text, so the key stage reads the
                            // text as typed on its own and not as the text of a press the keymap binds.
                            for pressed in [true, false] {
                                out.push(Event::Key { key: Key::Backspace, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
                            }
                            out.push(event);
                        }
                        continue;
                    }
                    // Linux and the BSDs compose nothing, nor Windows a top-row code: a different text is what was
                    // typed next.
                }
            }
            Event::PointerButton { pressed: true, .. } => entry.echo = None,
            // Alt going down with no code under way starts a new hold, whose digits are its own.
            Event::ModifiersChanged(modifiers) if modifiers.alt && entry.code.is_empty() => entry.digits_typed = false,
            // Focus in another window ends a code unfinished: Alt's release goes there.
            Event::WindowFocused(false) => {
                entry.code.clear();
                entry.top_row = false;
                entry.digit_text = None;
                entry.echo = None;
                entry.carrier = None;
                entry.owners.clear();
            }
            _ => {}
        }
        let released = alt_released(&event);
        out.push(event);
        let mut top_row = false;
        if released {
            entry.owners.clear();
            ended |= std::mem::take(&mut entry.digits_typed);
            top_row = std::mem::take(&mut entry.top_row);
            // Text after Alt goes up belongs to the platform's composed character or to the next input.
            entry.digit_text = None;
        }
        if released && !entry.code.is_empty() {
            let code = std::mem::take(&mut entry.code);
            let native = composes && !top_row;
            if let Some(c) = craft_codepage::alt_code_char(&code, pages.ansi, pages.oem) {
                entry.echo = Some(Echo::new(c, &code, pages, native));
                out.push(Event::Text(c.to_string()));
            }
        }
    }
    *events = out;
    ended
}

/// Whether an Alt release in `events` ends the Alt hold whose digits the host took out of the input
/// (`input::alt_code_digits_taken`); `held` tells whether there is one and is cleared at its release. A focus loss
/// before the release clears it too, since the release then goes to another window.
pub(crate) fn host_hold_ended(held: &mut bool, events: &[Event]) -> bool {
    if !*held {
        return false;
    }
    for event in events {
        if matches!(event, Event::WindowFocused(false)) {
            *held = false;
            return false;
        }
        if alt_released(event) {
            *held = false;
            return true;
        }
    }
    false
}

/// Whether a digit press whose physical key is `physical` starts or extends a code under `keys`: with
/// `AltCodeKeys::Keypad`, only a press whose physical key is a keypad digit does.
fn starts(keys: AltCodeKeys, physical: Option<Key>) -> bool {
    match keys {
        AltCodeKeys::AllDigits => true,
        AltCodeKeys::Keypad => physical.is_some_and(|physical| {
            matches!(
                physical,
                Key::Numpad0
                    | Key::Numpad1
                    | Key::Numpad2
                    | Key::Numpad3
                    | Key::Numpad4
                    | Key::Numpad5
                    | Key::Numpad6
                    | Key::Numpad7
                    | Key::Numpad8
                    | Key::Numpad9
            )
        }),
    }
}

/// The digit `key` adds to a code. egui's logical key is the same for keypad and top-row digits (`Key::Num0`…`Num9`),
/// so the top-row digits compose codes too unless the app keeps codes to the keypad (`starts`); with Alt alone held
/// they type nothing else.
fn digit(key: Key) -> Option<char> {
    let n = match key {
        Key::Num0 => 0,
        Key::Num1 => 1,
        Key::Num2 => 2,
        Key::Num3 => 3,
        Key::Num4 => 4,
        Key::Num5 => 5,
        Key::Num6 => 6,
        Key::Num7 => 7,
        Key::Num8 => 8,
        Key::Num9 => 9,
        _ => return None,
    };
    char::from_digit(n, 10)
}

/// Alt is the only modifier held: the one a code's digits are typed with. AltGr reads as Ctrl+Alt on Windows, so its
/// digits are no code.
fn alt_only(modifiers: &Modifiers) -> bool {
    modifiers.alt && !modifiers.ctrl && !modifiers.shift && !modifiers.command && !modifiers.mac_cmd
}

/// Whether `event` lets go of Alt: its key's release, or held modifiers without it.
fn alt_released(event: &Event) -> bool {
    match event {
        Event::Key { key: Key::AltLeft | Key::AltRight, pressed: false, .. } => true,
        Event::ModifiersChanged(modifiers) => !modifiers.alt,
        _ => false,
    }
}

#[cfg(feature = "suite")]
pub(crate) mod ownership_tests {
    use super::{AltCodeEntry, AltCodeKeys, AltCodePages, DigitOwner, Event, Key, Modifiers, Os, fold};
    use crate::testing::trial;

    fn press(repeat: bool) -> Event {
        Event::Key { key: Key::Num1, physical_key: Some(Key::Num1), pressed: true, repeat, modifiers: Modifiers::ALT }
    }

    fn fold_as(entry: &mut AltCodeEntry, events: &mut Vec<Event>, owner: DigitOwner) {
        fold(entry, events, AltCodePages::new(1252, 437), AltCodeKeys::AllDigits, Os::Linux, &|_| owner);
    }

    #[trial]
    fn alt_digit_repeats_keep_the_original_owner_until_release() {
        for (first, changed) in [(DigitOwner::Entry, DigitOwner::Hold), (DigitOwner::Hold, DigitOwner::Entry), (DigitOwner::Chord, DigitOwner::Hold)]
        {
            let mut entry = AltCodeEntry::default();
            let mut events = vec![press(false), Event::Text("1".into())];
            fold_as(&mut entry, &mut events, first);
            let mut events = vec![press(true), Event::Text("1".into())];
            fold_as(&mut entry, &mut events, changed);
            assert_eq!(events.is_empty(), first == DigitOwner::Entry, "only entry consumes the key");
            assert_eq!(events.iter().any(|e| matches!(e, Event::Text(_))), first == DigitOwner::Chord, "entry and hold consume digit text");
            let mut release = press(false);
            if let Event::Key { pressed, .. } = &mut release {
                *pressed = false;
            }
            fold_as(&mut entry, &mut vec![release], changed);
            let mut released = vec![Event::ModifiersChanged(Modifiers::NONE)];
            fold_as(&mut entry, &mut released, changed);
            assert_eq!(released.contains(&Event::Text("☺".into())), first == DigitOwner::Entry, "the original entry still composes its character");
            let mut fresh = vec![press(false), Event::Text("1".into())];
            fold_as(&mut entry, &mut fresh, changed);
            assert_eq!(fresh.is_empty(), changed == DigitOwner::Entry, "a new press chooses its current owner");
        }
    }

    #[trial]
    fn alt_digit_without_physical_identity_keeps_its_owner() {
        let mut entry = AltCodeEntry::default();
        let logical = |repeat| Event::Key { key: Key::Num1, physical_key: None, pressed: true, repeat, modifiers: Modifiers::ALT };
        fold_as(&mut entry, &mut vec![logical(false)], DigitOwner::Entry);
        let mut repeated = vec![logical(true), Event::Text("1".into())];
        fold_as(&mut entry, &mut repeated, DigitOwner::Hold);
        assert!(repeated.is_empty(), "an unmapped physical key still keeps entry ownership");
        let mut released = vec![Event::ModifiersChanged(Modifiers::NONE)];
        fold_as(&mut entry, &mut released, DigitOwner::Hold);
        assert!(released.contains(&Event::Text("☺".into())), "the code still composes after the repeat");
    }

    #[trial]
    fn alt_digit_owners_distinguish_keypad_and_top_row() {
        let mut entry = AltCodeEntry::default();
        let keypad = |repeat| Event::Key { key: Key::Num1, physical_key: Some(Key::Numpad1), pressed: true, repeat, modifiers: Modifiers::ALT };
        fold_as(&mut entry, &mut vec![press(false)], DigitOwner::Hold);
        fold_as(&mut entry, &mut vec![keypad(false)], DigitOwner::Entry);
        let mut top = vec![press(true), Event::Text("1".into())];
        fold_as(&mut entry, &mut top, DigitOwner::Entry);
        assert_eq!(top, [press(true)], "the held top-row key keeps only its key event");
        let mut pad = vec![keypad(true), Event::Text("1".into())];
        fold_as(&mut entry, &mut pad, DigitOwner::Hold);
        assert!(pad.is_empty(), "the keypad repeat remains entry-owned");
    }

    #[trial]
    fn alt_digit_ownership_ends_on_release_or_focus_loss() {
        let release = Event::Key { key: Key::Num1, physical_key: Some(Key::Num1), pressed: false, repeat: false, modifiers: Modifiers::ALT };
        let alt = Event::Key { key: Key::AltLeft, physical_key: Some(Key::AltLeft), pressed: true, repeat: false, modifiers: Modifiers::ALT };
        for end in [release, alt, Event::ModifiersChanged(Modifiers::NONE), Event::WindowFocused(false)] {
            let mut entry = AltCodeEntry::default();
            fold_as(&mut entry, &mut vec![press(false)], DigitOwner::Hold);
            fold_as(&mut entry, &mut vec![end], DigitOwner::Hold);
            let mut events = vec![press(true), Event::Text("1".into())];
            fold_as(&mut entry, &mut events, DigitOwner::Entry);
            assert!(events.is_empty(), "a missing original press uses current eligibility after reset");
        }
    }
}
