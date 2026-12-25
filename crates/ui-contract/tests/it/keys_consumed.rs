//! A press the key stage takes from egui takes its release with it, whether the release comes in the same pass or in
//! a later one; the release of a key the stage left alone still reaches egui. A captured press takes the text it
//! typed too, so a focused field types nothing for it.

use craft_keymap::{Chord, Mods};
use craft_ui::runtime::focus::{FocusTarget, KeyUse, request};
use craft_ui::testing::focus::{Stop, key_release, named_id, register_stop, take_claimed, widget};
use craft_ui::testing::input::{key_press, text};
use craft_ui::testing::{Frames, trial};
use egui::{Event, Key, Modifiers, Ui};
use std::cell::Cell;

const CLAIMS: &[Chord] = &[Chord::new(Mods::CMD, craft_keymap::Key::K)];

fn is_release(event: &Event, key: Key) -> bool {
    matches!(event, Event::Key { key: up, pressed: false, .. } if *up == key)
}

/// Runs a pass in which a focused stop claims Cmd+K; `seen` collects whether a release of K reached egui.
fn rig(frames: &mut Frames, seen: &Cell<bool>, claimed: &Cell<bool>) {
    let mut show = |ui: &mut Ui| {
        let id = named_id("canvas");
        widget(ui, id);
        register_stop(ui.ctx(), Stop::new(id, KeyUse::CANVAS.with_claims(CLAIMS)));
        claimed.set(claimed.get() || take_claimed(ui.ctx(), id, CLAIMS[0]));
        seen.set(seen.get() || ui.input(|i| i.events.iter().any(|e| is_release(e, Key::K))));
    };
    frames.idle(2, &mut show);
    request(&frames.ctx, FocusTarget::Id(named_id("canvas")));
    frames.idle(2, &mut show);
    assert!(craft_ui::runtime::keys::focus_holds(&frames.ctx, CLAIMS[0]), "the focused stop names the chord it claims as its own");
    frames.frame(vec![key_press(Key::K, Modifiers::COMMAND)], &mut show);
    assert!(claimed.get(), "the shortcut took the press");
    frames.frame(vec![key_release(Key::K, Modifiers::COMMAND)], &mut show);
}

#[trial]
fn the_key_up_of_a_consumed_press_in_a_later_pass_reaches_no_component() {
    let mut frames = Frames::new();
    let (seen, claimed) = (Cell::new(false), Cell::new(false));
    rig(&mut frames, &seen, &claimed);
    assert!(!seen.get(), "the release of the consumed press was dropped");
}

#[trial]
fn a_claimed_press_takes_its_text_and_leaves_other_typing() {
    use craft_behavior::Input;
    let mut frames = Frames::new();
    let alt_7 = Chord::new(Mods::ALT, craft_keymap::Key::Num7);
    let (claimed, typed) = (Cell::new(false), std::cell::RefCell::new(Vec::<String>::new()));
    let mut show = |ui: &mut Ui| {
        let field = named_id("field");
        widget(ui, field);
        register_stop(ui.ctx(), Stop::new(field, KeyUse::of(Input::Text)));
        let owner = named_id("resample-keys");
        craft_ui::runtime::keys::capture(ui.ctx(), owner, alt_7);
        claimed.set(claimed.get() || take_claimed(ui.ctx(), owner, alt_7));
        ui.input(|i| {
            typed.borrow_mut().extend(i.events.iter().filter_map(|e| match e {
                Event::Text(t) => Some(t.clone()),
                _ => None,
            }))
        });
    };
    frames.idle(2, &mut show);
    request(&frames.ctx, FocusTarget::Id(named_id("field")));
    frames.idle(2, &mut show);
    frames.frame(vec![key_press(Key::Num7, Modifiers::ALT), text("¶"), key_press(Key::A, Modifiers::NONE), text("a")], &mut show);
    assert!(claimed.get(), "the capture took Alt+7");
    assert_eq!(*typed.borrow(), ["a"], "the captured press typed nothing; the next key's text reached the field");
}

/// An app consumes several canvas shortcuts in arrival order, rather than the order of its binding table.
#[trial]
fn an_app_reads_claimed_chords_in_order_without_taking_another_owners_or_excluded_keys() {
    use craft_ui::runtime::keys::{claim, take_first_claimed};
    use craft_ui::testing::measuring_run;

    const THREE: Chord = Chord::new(Mods::ALT, craft_keymap::Key::Num3);
    const FIVE: Chord = Chord::new(Mods::ALT, craft_keymap::Key::Num5);
    const SEVEN: Chord = Chord::new(Mods::ALT, craft_keymap::Key::Num7);
    const NINE: Chord = Chord::new(Mods::ALT, craft_keymap::Key::Num9);
    let mut frames = Frames::new();
    let canvas = named_id("ordered canvas");
    let other = named_id("other owner");
    let read = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        widget(ui, canvas);
        register_stop(ui.ctx(), Stop::new(canvas, KeyUse::CANVAS));
        for chord in [THREE, SEVEN, NINE] {
            claim(ui.ctx(), canvas, chord);
        }
        craft_ui::runtime::keys::capture(ui.ctx(), other, FIVE);
        if read.replace(false) {
            // A measuring pass must leave the real pass's pending input untouched.
            assert_eq!(measuring_run(ui.ctx(), || take_first_claimed(ui.ctx(), canvas, &[THREE, NINE])), None);
            assert_eq!(take_first_claimed(ui.ctx(), other, &[THREE, NINE]), None, "another owner cannot take the canvas's input");
            assert_eq!(take_first_claimed(ui.ctx(), canvas, &[THREE, NINE]), Some(NINE));
            assert_eq!(take_first_claimed(ui.ctx(), canvas, &[THREE, NINE]), Some(THREE));
            assert_eq!(take_first_claimed(ui.ctx(), canvas, &[THREE, NINE]), None, "each press is consumed once");
            assert_eq!(take_first_claimed(ui.ctx(), canvas, &[FIVE]), None);
            assert_eq!(take_first_claimed(ui.ctx(), other, &[FIVE]), Some(FIVE), "the other owner's input remains");
            assert_eq!(take_first_claimed(ui.ctx(), canvas, &[SEVEN]), Some(SEVEN), "an excluded chord remains");
            assert_eq!(take_first_claimed(ui.ctx(), canvas, &[SEVEN]), None);
        }
    };
    frames.idle(2, &mut show);
    request(&frames.ctx, FocusTarget::Id(canvas));
    frames.idle(2, &mut show);
    read.set(true);
    frames.frame(
        vec![
            key_press(Key::Num9, Modifiers::ALT),
            key_release(Key::Num9, Modifiers::ALT),
            key_press(Key::Num3, Modifiers::ALT),
            key_release(Key::Num3, Modifiers::ALT),
            key_press(Key::Num7, Modifiers::ALT),
            key_release(Key::Num7, Modifiers::ALT),
            key_press(Key::Num5, Modifiers::ALT),
            key_release(Key::Num5, Modifiers::ALT),
            Event::ModifiersChanged(Modifiers::NONE),
        ],
        &mut show,
    );
    assert!(!read.get(), "the pass read the real key input");
}

/// A plain capture (a window move mode's arrows) still receives every repeat press: only a
/// fresh-only capture drops them.
#[trial]
fn a_plain_capture_still_receives_repeat_presses() {
    let mut frames = Frames::new();
    let arrow = Chord::new(Mods::NONE, craft_keymap::Key::Right);
    let count = Cell::new(0usize);
    let mut show = |ui: &mut Ui| {
        let owner = named_id("move-mode");
        craft_ui::runtime::keys::capture(ui.ctx(), owner, arrow);
        while take_claimed(ui.ctx(), owner, arrow) {
            count.set(count.get() + 1);
        }
    };
    frames.idle(2, &mut show);
    let press = |repeat| Event::Key { key: Key::ArrowRight, physical_key: Some(Key::ArrowRight), pressed: true, repeat, modifiers: Modifiers::NONE };
    frames.frame(vec![press(false)], &mut show);
    assert_eq!(count.get(), 1, "the fresh press reaches the capture");
    frames.frame(vec![press(true)], &mut show);
    assert_eq!(count.get(), 2, "the first repeat reaches a plain capture");
    frames.frame(vec![press(true)], &mut show);
    assert_eq!(count.get(), 3, "the second repeat reaches a plain capture");
}

/// The captures and flags `a_capture_ends_when_its_dialog_closes_or_a_modal_opens_over_it`
/// drives pass by pass: a fresh-only capture in a dialog, the surviving owners beside it,
/// and the covering dialog's own capture. Split out of the trial so each part stays
/// readable (and under the cognitive-complexity limit) without changing any assertion.
struct CaptureEnds {
    live: Cell<bool>,
    end: Cell<u8>,
    claimed: Cell<bool>,
    others_live: Cell<bool>,
    others_claimed: [Cell<bool>; 4],
    modal_live: Cell<bool>,
    modal_claimed: Cell<bool>,
    modal_same_chord: Cell<bool>,
    modal_f8: Cell<bool>,
    modal_read: Cell<bool>,
    second_live: Cell<bool>,
    second_claimed: Cell<bool>,
    plain_reregister: Cell<bool>,
}

impl CaptureEnds {
    fn new() -> Self {
        Self {
            live: Cell::new(true),
            end: Cell::new(0),
            claimed: Cell::new(false),
            others_live: Cell::new(true),
            others_claimed: [Cell::new(false), Cell::new(false), Cell::new(false), Cell::new(false)],
            modal_live: Cell::new(false),
            modal_claimed: Cell::new(false),
            modal_same_chord: Cell::new(false),
            modal_f8: Cell::new(false),
            modal_read: Cell::new(true),
            second_live: Cell::new(false),
            second_claimed: Cell::new(false),
            plain_reregister: Cell::new(false),
        }
    }

    fn show(&self, ui: &mut Ui) {
        let chord = |key| Chord::new(Mods::NONE, key);
        let owner = named_id("preview-shortcut");
        let dialog = named_id("dialog");
        if self.live.get() {
            craft_ui::runtime::overlay::stack_place(ui, 0, dialog, dialog, |ui| {
                craft_ui::runtime::keys::capture_fresh(ui.ctx(), owner, chord(craft_keymap::Key::F5));
                if self.plain_reregister.get() {
                    // The same owner and chord, registered again as a plain capture.
                    craft_ui::runtime::keys::capture(ui.ctx(), owner, chord(craft_keymap::Key::F5));
                }
            });
        }
        if self.others_live.get() {
            // A plain hold outside any dialog (a window move mode), a fresh-only capture in another
            // dialog, a deliberate holdover inside the closing dialog (a footer's held Enter), and
            // an ordinary plain capture inside it (a sampling Escape).
            craft_ui::runtime::keys::capture(ui.ctx(), named_id("move-mode"), chord(craft_keymap::Key::F6));
            let other = named_id("other-dialog");
            craft_ui::runtime::overlay::stack_place(ui, 1, other, other, |ui| {
                craft_ui::runtime::keys::capture_fresh(ui.ctx(), named_id("other-shortcut"), chord(craft_keymap::Key::F7));
            });
            craft_ui::runtime::overlay::stack_place(ui, 0, dialog, dialog, |ui| {
                craft_ui::runtime::keys::capture_holdover(ui.ctx(), named_id("footer-hold"), chord(craft_keymap::Key::F8));
                craft_ui::runtime::keys::capture(ui.ctx(), named_id("sampling-escape"), chord(craft_keymap::Key::F10));
            });
        }
        match self.end.replace(0) {
            1 => craft_ui::runtime::overlay::end_stack_dialog(ui.ctx(), dialog),
            2 => craft_ui::runtime::overlay::hold_for_new_modal(ui.ctx()),
            // A dialog that took the top, opened without a `Context`: the host ends the captures
            // beneath it in the first pass it shows, after this pass already claimed the press.
            3 => craft_ui::runtime::overlay::hold_for_top_dialog(ui.ctx(), named_id("modal-dialog"), true, &[], &[]),
            // The same, modeless: the covered dialog's capture still ends, a live owner outside
            // any dialog keeps its press.
            4 => craft_ui::runtime::overlay::hold_for_top_dialog(ui.ctx(), named_id("modal-dialog"), false, &[], &[]),
            // The same modal hold, with a modeless dialog above the covering dialog: a press
            // returned for the covering dialog waits while that dialog above it closes.
            5 => craft_ui::runtime::overlay::hold_for_top_dialog(ui.ctx(), named_id("modal-dialog"), true, &[named_id("other-dialog")], &[]),
            6 => craft_ui::runtime::overlay::end_stack_dialog(ui.ctx(), named_id("other-dialog")),
            _ => {}
        }
        if self.modal_live.get() {
            // The covering dialog registers its own capture from its first show, after the
            // hold, under its own dialog as the host shows it.
            let key = if self.modal_f8.get() {
                craft_keymap::Key::F8
            } else if self.modal_same_chord.get() {
                craft_keymap::Key::F5
            } else {
                craft_keymap::Key::F9
            };
            let covering = named_id("modal-dialog");
            craft_ui::runtime::overlay::stack_place(ui, 1, covering, covering, |ui| {
                craft_ui::runtime::keys::capture_fresh(ui.ctx(), named_id("modal-shortcut"), chord(key));
            });
        }
        if self.second_live.get() {
            // A second, plain capture of the same chord, registered after the covering dialog's.
            craft_ui::runtime::keys::capture(ui.ctx(), named_id("second-shortcut"), chord(craft_keymap::Key::F5));
        }
        self.claimed.set(self.claimed.get() || take_claimed(ui.ctx(), owner, chord(craft_keymap::Key::F5)));
        for (at, (name, key)) in [
            ("move-mode", craft_keymap::Key::F6),
            ("other-shortcut", craft_keymap::Key::F7),
            ("footer-hold", craft_keymap::Key::F8),
            ("sampling-escape", craft_keymap::Key::F10),
        ]
        .into_iter()
        .enumerate()
        {
            self.others_claimed[at].set(self.others_claimed[at].get() || take_claimed(ui.ctx(), named_id(name), chord(key)));
        }
        if self.modal_read.get() {
            self.modal_claimed.set(
                self.modal_claimed.get()
                    || take_claimed(ui.ctx(), named_id("modal-shortcut"), chord(craft_keymap::Key::F9))
                    || take_claimed(ui.ctx(), named_id("modal-shortcut"), chord(craft_keymap::Key::F5))
                    || take_claimed(ui.ctx(), named_id("modal-shortcut"), chord(craft_keymap::Key::F8)),
            );
        }
        self.second_claimed.set(self.second_claimed.get() || take_claimed(ui.ctx(), named_id("second-shortcut"), chord(craft_keymap::Key::F5)));
    }
    fn press(&self, frames: &mut Frames, key: Key) {
        frames.frame(vec![key_press(key, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        frames.frame(vec![key_release(key, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
    }

    fn close_renew_and_modal_open(&self, frames: &mut Frames) {
        frames.idle(2, &mut |ui: &mut Ui| self.show(ui));
        self.press(frames, Key::F5);
        assert!(self.claimed.get(), "the live capture takes the press");
        self.claimed.set(false);
        self.end.set(1);
        frames.idle(1, &mut |ui: &mut Ui| self.show(ui));
        self.live.set(false);
        self.others_live.set(false);
        // One frame: the captures a pass begins with are that pass's, renewed or not.
        frames.frame([Key::F5, Key::F6, Key::F7, Key::F8, Key::F10].map(|key| key_press(key, Modifiers::NONE)).into(), &mut |ui: &mut Ui| {
            self.show(ui)
        });
        frames.frame([Key::F5, Key::F6, Key::F7, Key::F8, Key::F10].map(|key| key_release(key, Modifiers::NONE)).into(), &mut |ui: &mut Ui| {
            self.show(ui)
        });
        assert!(!self.claimed.get(), "after the dialog closes, no press is claimed for its capture");
        for claimed in &self.others_claimed[..3] {
            assert!(claimed.get(), "a live capture, and a deliberate holdover, keep their press after the close");
        }
        assert!(!self.others_claimed[3].get(), "after the dialog closes, no press is claimed for its ordinary plain capture either");
        self.live.set(true);
        frames.idle(2, &mut |ui: &mut Ui| self.show(ui));
        self.press(frames, Key::F5);
        assert!(self.claimed.get(), "a renewed capture takes the press again");
        self.claimed.set(false);
        self.others_live.set(true);
        self.others_claimed[0].set(false);
        frames.idle(2, &mut |ui: &mut Ui| self.show(ui));
        self.end.set(2);
        self.modal_live.set(true);
        frames.idle(1, &mut |ui: &mut Ui| self.show(ui));
        self.live.set(false);
        self.others_live.set(false);
        frames.frame([Key::F5, Key::F6, Key::F9].map(|key| key_press(key, Modifiers::NONE)).into(), &mut |ui: &mut Ui| self.show(ui));
        frames.frame([Key::F5, Key::F6, Key::F9].map(|key| key_release(key, Modifiers::NONE)).into(), &mut |ui: &mut Ui| self.show(ui));
        assert!(!self.claimed.get(), "after a modal opens over it, no press is claimed for the capture beneath");
        assert!(!self.others_claimed[0].get(), "after a modal opens over it, no press is claimed for a plain hold beneath either");
        assert!(self.modal_claimed.get(), "the modal's own capture, registered after it opened, takes the press");
    }

    fn covered_pass_returns_the_press(&self, frames: &mut Frames) {
        // A modal opened without a `Context` shows in the pass that already claimed the press for
        // the covered dialog: the host returns that press, and the covering dialog's own capture
        // of the same chord takes it in the next pass, with no idle frames between.
        self.claimed.set(false);
        self.modal_claimed.set(false);
        self.modal_live.set(false);
        self.live.set(true);
        self.others_live.set(true);
        frames.idle(2, &mut |ui: &mut Ui| self.show(ui));
        self.end.set(3);
        self.modal_live.set(true);
        self.modal_same_chord.set(true);
        frames.frame(vec![key_press(Key::F5, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        assert!(!self.claimed.get(), "the first covered pass claims no press for the covered dialog");
        self.live.set(false);
        self.others_live.set(false);
        frames.idle(1, &mut |ui: &mut Ui| self.show(ui));
        frames.frame(vec![key_release(Key::F5, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        assert!(!self.claimed.get(), "the returned press is not claimed for the covered dialog");
        assert!(self.modal_claimed.get(), "the covering dialog's capture takes the returned press");
        // A modeless dialog covering the capturer retains nothing either: the first covered pass
        // returns the covered dialog's press for the covering dialog's own capture, and a live
        // owner outside any dialog keeps its press in that same pass.
        self.claimed.set(false);
        self.modal_claimed.set(false);
        self.others_claimed[0].set(false);
        self.modal_live.set(false);
        self.live.set(true);
        self.others_live.set(true);
        frames.idle(2, &mut |ui: &mut Ui| self.show(ui));
        self.end.set(4);
        self.modal_live.set(true);
        frames.frame([Key::F5, Key::F6].map(|key| key_press(key, Modifiers::NONE)).into(), &mut |ui: &mut Ui| self.show(ui));
        assert!(!self.claimed.get(), "the first modeless-covered pass claims no press for the covered dialog");
        assert!(self.others_claimed[0].get(), "a modeless cover leaves a live owner outside any dialog its press");
        self.live.set(false);
        self.others_live.set(false);
        frames.idle(1, &mut |ui: &mut Ui| self.show(ui));
        frames.frame([Key::F5, Key::F6].map(|key| key_release(key, Modifiers::NONE)).into(), &mut |ui: &mut Ui| self.show(ui));
        assert!(self.modal_claimed.get(), "the modeless covering dialog's capture takes the returned press");
    }

    fn returned_repeat_and_no_rereturn(&self, frames: &mut Frames) {
        // A returned repeat goes only to the first capture of its chord: the covering dialog's
        // fresh-only capture withholds it, so it is dropped, not passed to a later plain capture.
        self.claimed.set(false);
        self.modal_claimed.set(false);
        self.second_claimed.set(false);
        self.modal_live.set(false);
        self.second_live.set(false);
        self.live.set(true);
        self.plain_reregister.set(true);
        frames.idle(2, &mut |ui: &mut Ui| self.show(ui));
        self.press(frames, Key::F5);
        assert!(self.claimed.get(), "the plain capture beneath takes the fresh press");
        self.claimed.set(false);
        self.end.set(3);
        self.modal_live.set(true);
        self.second_live.set(true);
        let repeat = Event::Key { key: Key::F5, physical_key: Some(Key::F5), pressed: true, repeat: true, modifiers: Modifiers::NONE };
        frames.frame(vec![repeat], &mut |ui: &mut Ui| self.show(ui));
        assert!(!self.claimed.get(), "the first covered pass claims no repeat for the covered dialog");
        self.live.set(false);
        frames.idle(1, &mut |ui: &mut Ui| self.show(ui));
        frames.frame(vec![key_release(Key::F5, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        assert!(!self.modal_claimed.get(), "the covering fresh-only capture withholds the returned repeat");
        assert!(!self.second_claimed.get(), "the returned repeat is not passed to a later plain capture");
        // A returned press is never returned again: delivered to the covering capture and left
        // unread, a second top change does not hand it to yet another capturer passes later.
        self.claimed.set(false);
        self.modal_claimed.set(false);
        self.second_claimed.set(false);
        self.modal_live.set(false);
        self.second_live.set(false);
        self.plain_reregister.set(false);
        self.live.set(true);
        frames.idle(2, &mut |ui: &mut Ui| self.show(ui));
        self.end.set(3);
        self.modal_live.set(true);
        self.modal_read.set(false);
        frames.frame(vec![key_press(Key::F5, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        assert!(!self.claimed.get(), "the first covered pass claims no press for the covered dialog");
        self.live.set(false);
        frames.idle(1, &mut |ui: &mut Ui| self.show(ui));
        self.modal_live.set(false);
        self.end.set(3);
        self.second_live.set(true);
        frames.idle(1, &mut |ui: &mut Ui| self.show(ui));
        self.modal_read.set(true);
        frames.idle(1, &mut |ui: &mut Ui| self.show(ui));
        frames.frame(vec![key_release(Key::F5, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        assert!(!self.second_claimed.get(), "an unread returned press is not returned again at a second top change");
        self.modal_live.set(false);
        self.second_live.set(false);
    }

    fn late_registration_holdover_and_reregister(&self, frames: &mut Frames) {
        // The covering dialog's capture registers only in the pass after the hold, as its access
        // keys do (they wait until it is the top modal of the last pass), while the covered
        // dialog renews its capture after the hold, as a sampling row's Escape does: the returned
        // press waits for the covering capture and is delivered as it registers, and the renewal
        // beneath never takes it back.
        self.claimed.set(false);
        self.modal_claimed.set(false);
        self.modal_live.set(false);
        self.live.set(true);
        self.others_live.set(false);
        self.plain_reregister.set(false);
        frames.idle(2, &mut |ui: &mut Ui| self.show(ui));
        self.end.set(3);
        frames.frame(vec![key_press(Key::F5, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        assert!(!self.claimed.get(), "the first covered pass claims no press for the covered dialog");
        self.modal_live.set(true);
        frames.idle(1, &mut |ui: &mut Ui| self.show(ui));
        frames.frame(vec![key_release(Key::F5, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        assert!(self.modal_claimed.get(), "a covering capture registering a pass late still takes the returned press");
        assert!(!self.claimed.get(), "the covered dialog's renewal after the hold does not take the returned press back");
        self.modal_live.set(false);
        self.live.set(false);
        // A holdover beneath a cover is returned like an ordinary capture: the covered dialog's
        // footer neither registers nor reads its held letter while covered (only a close keeps
        // the holdover's one frame), so the covering dialog's own capture of the chord takes
        // the press instead of it expiring unread.
        self.claimed.set(false);
        self.modal_claimed.set(false);
        self.others_claimed[2].set(false);
        self.modal_live.set(false);
        self.modal_f8.set(false);
        self.live.set(false);
        self.others_live.set(true);
        frames.idle(2, &mut |ui: &mut Ui| self.show(ui));
        self.end.set(3);
        self.modal_live.set(true);
        self.modal_f8.set(true);
        frames.frame(vec![key_press(Key::F8, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        assert!(!self.others_claimed[2].get(), "a holdover beneath a cover claims no press for the covered footer");
        self.others_live.set(false);
        frames.idle(1, &mut |ui: &mut Ui| self.show(ui));
        frames.frame(vec![key_release(Key::F8, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        assert!(self.modal_claimed.get(), "the covering dialog's capture takes the returned holdover press");
        self.modal_live.set(false);
        self.modal_f8.set(false);
        // A returned press still waiting for the covering dialog's late-registering capture
        // survives a dialog above the covering one closing: only the covering dialog closing
        // drops it.
        self.claimed.set(false);
        self.modal_claimed.set(false);
        self.modal_live.set(false);
        self.live.set(true);
        self.others_live.set(false);
        frames.idle(2, &mut |ui: &mut Ui| self.show(ui));
        self.end.set(5);
        frames.frame(vec![key_press(Key::F5, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        assert!(!self.claimed.get(), "the first covered pass claims no press for the covered dialog");
        self.live.set(false);
        self.end.set(6);
        self.modal_live.set(true);
        self.modal_same_chord.set(true);
        frames.idle(1, &mut |ui: &mut Ui| self.show(ui));
        frames.frame(vec![key_release(Key::F5, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        assert!(self.modal_claimed.get(), "closing a dialog above the covering one drops no waiting returned press");
        assert!(!self.claimed.get(), "the waiting returned press is not claimed for the covered dialog");
        self.modal_live.set(false);
        // Re-registering the same owner and chord as a plain capture changes its kind: a repeat
        // the fresh-only capture withheld is now delivered.
        self.modal_live.set(false);
        self.live.set(true);
        frames.idle(2, &mut |ui: &mut Ui| self.show(ui));
        self.press(frames, Key::F5);
        assert!(self.claimed.get(), "the renewed fresh-only capture takes the press");
        self.claimed.set(false);
        self.plain_reregister.set(true);
        frames.idle(1, &mut |ui: &mut Ui| self.show(ui));
        let repeat = Event::Key { key: Key::F5, physical_key: Some(Key::F5), pressed: true, repeat: true, modifiers: Modifiers::NONE };
        frames.frame(vec![repeat], &mut |ui: &mut Ui| self.show(ui));
        frames.frame(vec![key_release(Key::F5, Modifiers::NONE)], &mut |ui: &mut Ui| self.show(ui));
        assert!(self.claimed.get(), "re-registered as plain, the capture takes the repeat");
    }
}

/// A capture does not outlive its dialog: closing the dialog, or opening a dialog over the
/// capturer, ends it, so the next press is not claimed for an owner that will not read it. Only
/// the ended dialog's captures end, fresh-only and plain alike: a live owner outside it, one in
/// another dialog, and a deliberate holdover inside it (a footer's held Enter) keep theirs, as
/// does a capture the covering dialog itself registers after it opens. A dialog that took the
/// top without a `Context` at open, modal or modeless, returns the press its first pass claimed
/// beneath it, for the covering dialog's own capture, even when that capture registers only
/// in the pass after the hold, as access keys do, even when a dialog above the covering one
/// closes while it waits, and a renewal beneath the cover never takes
/// it back; a modeless cover leaves a live owner outside any dialog its press, and a
/// holdover beneath a cover is returned like an ordinary capture, since the dialog is
/// covered, not closed. A returned
/// repeat goes only to the first capture of its chord
/// (dropped when that capture is fresh-only, never passed to a later plain capture), and a
/// returned press is never returned again. The owner renews the capture in the pass after the
/// change if it still wants the chord, and re-registering it as the other kind changes how it
/// behaves.
#[trial]
fn a_capture_ends_when_its_dialog_closes_or_a_modal_opens_over_it() {
    let mut frames = Frames::new();
    let rig = CaptureEnds::new();
    rig.close_renew_and_modal_open(&mut frames);
    rig.covered_pass_returns_the_press(&mut frames);
    rig.returned_repeat_and_no_rereturn(&mut frames);
    rig.late_registration_holdover_and_reregister(&mut frames);
}

/// The first-pass fallback reads a key held from an earlier pass as a repeat, however the
/// platform marked the press: Alt+P held before a dialog first shows does not count as
/// fresh in its first pass, and a held Alt+A repeat is dropped rather than left in egui's
/// input. A fresh press after a release counts again, Alt+Shift+P is not Alt+P, and a
/// press a capture already claimed is never counted twice.
#[trial]
fn a_key_held_before_the_first_pass_is_a_repeat_for_the_fallback() {
    let mut frames = Frames::new();
    let alt_p = Chord::new(Mods::ALT, craft_keymap::Key::P);
    let alt_a = Chord::new(Mods::ALT, craft_keymap::Key::A);
    // 0: read nothing, as before the dialog shows. 1: take unclaimed Alt+P. 2: drop
    // unclaimed Alt+A repeats and record whether an A press stayed in egui's input.
    // 3: capture Alt+P fresh-only and read it claimed, then take unclaimed Alt+P.
    let (mode, taken, claimed, a_stayed) = (Cell::new(0u8), Cell::new(0usize), Cell::new(false), Cell::new(false));
    let mut show = |ui: &mut Ui| match mode.get() {
        1 => taken.set(craft_ui::runtime::keys::take_unclaimed_presses(ui.ctx(), alt_p)),
        2 => {
            craft_ui::runtime::keys::drop_unclaimed_repeats(ui.ctx(), &[alt_a]);
            a_stayed.set(ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { key: Key::A, pressed: true, .. }))));
        }
        3 => {
            let owner = named_id("preview-shortcut");
            craft_ui::runtime::keys::capture_fresh(ui.ctx(), owner, alt_p);
            claimed.set(take_claimed(ui.ctx(), owner, alt_p));
            taken.set(craft_ui::runtime::keys::take_unclaimed_presses(ui.ctx(), alt_p));
        }
        _ => {}
    };
    let press = |key: Key, modifiers: Modifiers| Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers };
    let release = |key: Key, modifiers: Modifiers| Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers };
    frames.idle(2, &mut show);
    // Alt+P goes down before the dialog first shows and stays held; the next press event
    // for it, marked no repeat, is the held key's, not a fresh press.
    frames.frame(vec![press(Key::P, Modifiers::ALT)], &mut show);
    mode.set(1);
    frames.frame(vec![press(Key::P, Modifiers::ALT)], &mut show);
    assert_eq!(taken.get(), 0, "Alt+P held from an earlier pass counts as a repeat in the first pass");
    // A release and a fresh press in one pass count fresh again.
    frames.frame(vec![release(Key::P, Modifiers::ALT), press(Key::P, Modifiers::ALT)], &mut show);
    assert_eq!(taken.get(), 1, "a fresh Alt+P after a release counts again");
    // Alt+Shift+P is not Alt+P, held or fresh.
    frames.frame(vec![release(Key::P, Modifiers::ALT), press(Key::P, Modifiers::ALT | Modifiers::SHIFT)], &mut show);
    assert_eq!(taken.get(), 0, "Alt+Shift+P is not taken as Alt+P");
    frames.frame(vec![release(Key::P, Modifiers::ALT | Modifiers::SHIFT)], &mut show);
    // Once the capture holds, its press is claimed and never counted unclaimed too.
    mode.set(3);
    frames.idle(1, &mut show);
    frames.frame(vec![press(Key::P, Modifiers::ALT)], &mut show);
    assert!(claimed.get(), "the capture takes the fresh Alt+P");
    assert_eq!(taken.get(), 0, "a claimed Alt+P is not counted unclaimed as well");
    frames.frame(vec![release(Key::P, Modifiers::ALT)], &mut show);
    // The access-key side: a held Alt+A press event is a repeat and is dropped, while a
    // fresh one after a release stays.
    mode.set(0);
    frames.frame(vec![press(Key::A, Modifiers::ALT)], &mut show);
    mode.set(2);
    frames.frame(vec![press(Key::A, Modifiers::ALT)], &mut show);
    assert!(!a_stayed.get(), "Alt+A held from an earlier pass is dropped as a repeat");
    frames.frame(vec![release(Key::A, Modifiers::ALT), press(Key::A, Modifiers::ALT)], &mut show);
    assert!(a_stayed.get(), "a fresh Alt+A after a release stays in egui's input");
    frames.frame(vec![release(Key::A, Modifiers::ALT)], &mut show);
    // Physical and typed identities stay apart: a held key at the P position typing L
    // does not make a fresh press at the R position typing P a repeat.
    mode.set(0);
    let remapped =
        |key: Key, physical: Key| Event::Key { key, physical_key: Some(physical), pressed: true, repeat: false, modifiers: Modifiers::ALT };
    frames.frame(vec![remapped(Key::L, Key::P)], &mut show);
    mode.set(1);
    frames.frame(vec![remapped(Key::P, Key::R)], &mut show);
    assert_eq!(taken.get(), 1, "a fresh Alt+P on a remapped layout is no repeat of the held P position");
    frames.frame(
        vec![
            Event::Key { key: Key::P, physical_key: Some(Key::R), pressed: false, repeat: false, modifiers: Modifiers::ALT },
            Event::Key { key: Key::L, physical_key: Some(Key::P), pressed: false, repeat: false, modifiers: Modifiers::ALT },
        ],
        &mut show,
    );
    // Losing focus forgets the held key: its release went to another window, so the
    // press after focus returns in the same pass is fresh.
    mode.set(0);
    frames.frame(vec![press(Key::P, Modifiers::ALT)], &mut show);
    mode.set(1);
    frames.frame(vec![Event::WindowFocused(false), Event::WindowFocused(true), press(Key::P, Modifiers::ALT)], &mut show);
    assert_eq!(taken.get(), 1, "Alt+P after a focus loss counts fresh, its release having gone elsewhere");
    frames.frame(vec![release(Key::P, Modifiers::ALT)], &mut show);
}

/// A returned press keeps its own identity and recipient: a batch delivered as captures
/// register in sorted order is read in arrival order; a repeat left after its fresh press
/// was read returns as a repeat; a waiting press expires when its recipient is covered,
/// and a successor under an eligible dialog's id inherits nothing; a footer's holdover
/// never answers a question with the previous dialog's shortcut; and an outside press
/// held under a modal that closes during its show goes back to its owner unread.
#[trial]
fn a_returned_press_keeps_its_identity_recipient_and_owner() {
    use craft_ui::runtime::keys::{capture, capture_fresh, capture_holdover, take_first_claimed};
    use craft_ui::runtime::overlay::{end_stack_dialog, hold_for_top_dialog, hold_outside_for_modal, publish_outside_hold, stack_place};
    let press = |key: Key| key_press(key, Modifiers::NONE);
    let release = |key: Key| key_release(key, Modifiers::NONE);
    let chord = |key| Chord::new(Mods::NONE, key);
    // Arrival order: Alt+B then Alt+A beneath, returned for the covering dialog, whose
    // access keys register sorted (A before B) a pass late.
    {
        let mut frames = Frames::new();
        let (stage, got) = (Cell::new(0u8), std::cell::RefCell::new(Vec::new()));
        let alt = |key| Chord::new(Mods::ALT, key);
        let mut show = |ui: &mut Ui| match stage.get() {
            0 => {
                let beneath = named_id("beneath");
                stack_place(ui, 0, beneath, beneath, |ui| {
                    capture_fresh(ui.ctx(), named_id("rows"), alt(craft_keymap::Key::A));
                    capture_fresh(ui.ctx(), named_id("rows"), alt(craft_keymap::Key::B));
                });
            }
            1 => hold_for_top_dialog(ui.ctx(), named_id("covering"), true, &[], &[]),
            _ => {
                let covering = named_id("covering");
                stack_place(ui, 1, covering, covering, |ui| {
                    capture_fresh(ui.ctx(), named_id("covering-rows"), alt(craft_keymap::Key::A));
                    capture_fresh(ui.ctx(), named_id("covering-rows"), alt(craft_keymap::Key::B));
                    while let Some(chord) =
                        take_first_claimed(ui.ctx(), named_id("covering-rows"), &[alt(craft_keymap::Key::A), alt(craft_keymap::Key::B)])
                    {
                        got.borrow_mut().push(chord);
                    }
                });
            }
        };
        frames.idle(2, &mut show);
        stage.set(1);
        frames.frame(
            vec![
                key_press(Key::B, Modifiers::ALT),
                key_release(Key::B, Modifiers::ALT),
                key_press(Key::A, Modifiers::ALT),
                key_release(Key::A, Modifiers::ALT),
            ],
            &mut show,
        );
        stage.set(2);
        frames.idle(1, &mut show);
        assert_eq!(
            *got.borrow(),
            [alt(craft_keymap::Key::B), alt(craft_keymap::Key::A)],
            "a returned batch is read in arrival order, not sorted order"
        );
    }
    // The remaining press's own metadata: a plain capture's fresh press is read, its
    // repeat returned; the covering fresh-only capture withholds the repeat.
    {
        let mut frames = Frames::new();
        let (stage, covering_taken) = (Cell::new(0u8), Cell::new(false));
        let mut show = |ui: &mut Ui| match stage.get() {
            0 => {
                let beneath = named_id("beneath");
                stack_place(ui, 0, beneath, beneath, |ui| capture(ui.ctx(), named_id("plain"), chord(craft_keymap::Key::F5)));
            }
            1 => {
                let beneath = named_id("beneath");
                stack_place(ui, 0, beneath, beneath, |ui| capture(ui.ctx(), named_id("plain"), chord(craft_keymap::Key::F5)));
                assert!(take_claimed(ui.ctx(), named_id("plain"), chord(craft_keymap::Key::F5)), "the fresh press is read first");
                hold_for_top_dialog(ui.ctx(), named_id("covering"), true, &[], &[]);
            }
            _ => {
                let covering = named_id("covering");
                stack_place(ui, 1, covering, covering, |ui| {
                    capture_fresh(ui.ctx(), named_id("covering-shortcut"), chord(craft_keymap::Key::F5));
                    covering_taken.set(covering_taken.get() || take_claimed(ui.ctx(), named_id("covering-shortcut"), chord(craft_keymap::Key::F5)));
                });
            }
        };
        frames.idle(2, &mut show);
        stage.set(1);
        let repeat = Event::Key { key: Key::F5, physical_key: Some(Key::F5), pressed: true, repeat: true, modifiers: Modifiers::NONE };
        frames.frame(vec![press(Key::F5), repeat], &mut show);
        stage.set(2);
        frames.idle(1, &mut show);
        frames.frame(vec![release(Key::F5)], &mut show);
        assert!(!covering_taken.get(), "the returned repeat is withheld as a repeat, not delivered as the fresh press read before it");
    }
    // Covered recipient and successor: a press waiting for one dialog expires when
    // another covers it, and an eligible dialog closing leaves its id no inheritance.
    for successor in [false, true] {
        let mut frames = Frames::new();
        let (stage, first_taken, second_taken) = (Cell::new(0u8), Cell::new(false), Cell::new(false));
        let mut show = |ui: &mut Ui| match stage.get() {
            0 => {
                let beneath = named_id("beneath");
                stack_place(ui, 0, beneath, beneath, |ui| capture_fresh(ui.ctx(), named_id("beneath-shortcut"), chord(craft_keymap::Key::F5)));
            }
            1 => {
                if successor {
                    hold_for_top_dialog(ui.ctx(), named_id("covering"), true, &[named_id("above")], &[]);
                } else {
                    hold_for_top_dialog(ui.ctx(), named_id("covering"), true, &[], &[]);
                }
            }
            _ => {
                if successor {
                    end_stack_dialog(ui.ctx(), named_id("above"));
                    let above = named_id("above");
                    stack_place(ui, 2, above, above, |ui| {
                        capture_fresh(ui.ctx(), named_id("successor-shortcut"), chord(craft_keymap::Key::F5));
                        first_taken.set(first_taken.get() || take_claimed(ui.ctx(), named_id("successor-shortcut"), chord(craft_keymap::Key::F5)));
                    });
                    let covering = named_id("covering");
                    stack_place(ui, 1, covering, covering, |ui| {
                        capture_fresh(ui.ctx(), named_id("covering-shortcut"), chord(craft_keymap::Key::F5));
                        second_taken.set(second_taken.get() || take_claimed(ui.ctx(), named_id("covering-shortcut"), chord(craft_keymap::Key::F5)));
                    });
                } else {
                    hold_for_top_dialog(ui.ctx(), named_id("second-cover"), true, &[], &[]);
                    let covering = named_id("covering");
                    stack_place(ui, 1, covering, covering, |ui| {
                        capture_fresh(ui.ctx(), named_id("covering-shortcut"), chord(craft_keymap::Key::F5));
                        first_taken.set(first_taken.get() || take_claimed(ui.ctx(), named_id("covering-shortcut"), chord(craft_keymap::Key::F5)));
                    });
                    let second = named_id("second-cover");
                    stack_place(ui, 2, second, second, |ui| {
                        capture_fresh(ui.ctx(), named_id("second-shortcut"), chord(craft_keymap::Key::F5));
                        second_taken.set(second_taken.get() || take_claimed(ui.ctx(), named_id("second-shortcut"), chord(craft_keymap::Key::F5)));
                    });
                }
            }
        };
        frames.idle(2, &mut show);
        stage.set(1);
        frames.frame(vec![press(Key::F5)], &mut show);
        stage.set(2);
        frames.idle(1, &mut show);
        frames.frame(vec![release(Key::F5)], &mut show);
        if successor {
            assert!(!first_taken.get(), "a successor opening under the eligible dialog's id inherits no pending key");
            assert!(second_taken.get(), "the covering dialog still takes its returned press");
        } else {
            assert!(!first_taken.get(), "a waiting press expires when its recipient is covered");
            assert!(!second_taken.get(), "an expired waiting press is not returned again for the new top");
        }
    }
    // A footer's holdover answers nothing with the previous dialog's press, and takes
    // a fresh press for its own question.
    {
        let mut frames = Frames::new();
        let (stage, footer_taken) = (Cell::new(0u8), Cell::new(false));
        let mut show = |ui: &mut Ui| match stage.get() {
            0 => {
                let beneath = named_id("beneath");
                stack_place(ui, 0, beneath, beneath, |ui| capture_fresh(ui.ctx(), named_id("beneath-shortcut"), chord(craft_keymap::Key::F5)));
            }
            1 => hold_for_top_dialog(ui.ctx(), named_id("covering"), true, &[], &[]),
            _ => {
                let covering = named_id("covering");
                stack_place(ui, 1, covering, covering, |ui| {
                    capture_holdover(ui.ctx(), named_id("footer"), chord(craft_keymap::Key::F5));
                    footer_taken.set(footer_taken.get() || take_claimed(ui.ctx(), named_id("footer"), chord(craft_keymap::Key::F5)));
                });
            }
        };
        frames.idle(2, &mut show);
        stage.set(1);
        frames.frame(vec![press(Key::F5)], &mut show);
        stage.set(2);
        frames.idle(1, &mut show);
        frames.frame(vec![release(Key::F5)], &mut show);
        assert!(!footer_taken.get(), "a confirmation does not answer itself with the previous dialog's shortcut");
        frames.frame(vec![press(Key::F5)], &mut show);
        assert!(footer_taken.get(), "a fresh press for the question itself still answers it");
        frames.frame(vec![release(Key::F5)], &mut show);
    }
    // An outside press held under an established modal that closes during its show
    // goes back to its owner, reading after the host in that same pass.
    {
        let mut frames = Frames::new();
        let (stage, outside_taken) = (Cell::new(0u8), Cell::new(false));
        let mut show = |ui: &mut Ui| match stage.get() {
            0 => {
                capture(ui.ctx(), named_id("move-mode"), chord(craft_keymap::Key::F6));
                publish_outside_hold(ui.ctx(), Some(named_id("modal")));
            }
            _ => {
                capture(ui.ctx(), named_id("move-mode"), chord(craft_keymap::Key::F6));
                assert!(
                    !take_claimed(ui.ctx(), named_id("move-mode"), chord(craft_keymap::Key::F6)),
                    "the held press is not readable before the host"
                );
                hold_outside_for_modal(ui.ctx(), named_id("modal"), &[]);
                end_stack_dialog(ui.ctx(), named_id("modal"));
                outside_taken.set(take_claimed(ui.ctx(), named_id("move-mode"), chord(craft_keymap::Key::F6)));
            }
        };
        frames.idle(2, &mut show);
        stage.set(1);
        frames.frame(vec![press(Key::F6)], &mut show);
        assert!(outside_taken.get(), "the unread outside press returns to its owner when the modal closes during its show");
        frames.frame(vec![release(Key::F6)], &mut show);
    }
}
