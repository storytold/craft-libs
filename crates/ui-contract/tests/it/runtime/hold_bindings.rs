//! `Fired::from_hold`: an app tells the command a key's hold binding fired from the key's other bindings, whatever ends
//! the key's wait.

use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, CommandKind, FirePhase, Platform, Scope};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Key, Modifiers};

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

/// The command, phase and `from_hold` of what L fires, in order: L goes down, its wait ends by `end` after `down` seconds,
/// and L goes up. L taps one tool command and holds another.
fn fired(end: End, down: f64) -> Vec<(String, FirePhase, bool)> {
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
    fired.into_iter().filter(|fired| fired.command.id != OTHER).map(|fired| (fired.command.id, fired.phase, fired.from_hold)).collect()
}

/// Past the delay the hold binding fires, marked, and the release of its tool command is marked too, whether the
/// deadline, the release, another key or a modifier change ended the wait.
#[trial]
fn a_hold_binding_marks_its_press_and_release_whatever_ends_the_wait() {
    for end in [End::Deadline, End::Release, End::OtherKey, End::Modifier] {
        let expected = [(HOLD.to_owned(), FirePhase::Press, true), (HOLD.to_owned(), FirePhase::Release, true)];
        assert_eq!(fired(end, DELAY * 2.0), expected, "ended by {end:?}");
    }
}

/// Before the delay the key's ordinary binding fires, unmarked, also when a modifier change fires it without a place
/// among the pass's events, as a deadline fires a hold.
#[trial]
fn a_tap_that_settles_a_wait_is_not_marked() {
    for end in [End::Release, End::OtherKey, End::Modifier] {
        let expected = [(TAP.to_owned(), FirePhase::Press, false), (TAP.to_owned(), FirePhase::Release, false)];
        assert_eq!(fired(end, DELAY / 3.0), expected, "ended by {end:?}");
    }
}
