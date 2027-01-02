//! An Escape that a focused control has no use for is the host's: the control lets the keyboard go and the same press
//! is the window's `Cancel`, so an app closes its window or ends its command with one press.

use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _};
use craft_ui::pickers::Select;
use craft_ui::runtime::focus::focused_rec;
use craft_ui::runtime::keys::{Intent, escape_mods, with_window_intents};
use craft_ui::runtime::overlay::open_popups;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use std::cell::Cell;
use std::rc::Rc;

/// When the host reads the window's `Cancel`.
#[derive(Clone, Copy, Debug)]
enum Reads {
    /// Only while no control has the keyboard, as an app does whose own keys wait for a focused widget.
    Unfocused,
    /// Last in every pass, and takes it.
    Always,
    /// Last in every pass, acting on it without taking it.
    Peeks,
}

/// What the host of [`window`] got: how many window `Cancel`s, and whether Shift was held at the last one.
#[derive(Default)]
struct Got {
    cancels: Cell<u32>,
    shift: Cell<Option<bool>>,
}

/// A window of shared controls in a host that notes the window `Cancel`s it gets.
fn window(reads: Reads) -> (Fixture, Rc<Got>) {
    let got = Rc::new(Got::default());
    let seen = Rc::clone(&got);
    let fixture = Fixture::new(move |ui| {
        Button::new("Pick Objects").show(ui);
        Checkbox::new(Bind::given(false)).label("Only layers with objects").show(ui);
        let entries = [Entry::new(0_u8, "Left"), Entry::new(1_u8, "Right")];
        Select::new("Side", Bind::given(0_u8), &entries).show(ui);
        let mut got = false;
        match reads {
            Reads::Unfocused if focused_rec(ui.ctx()).is_some() => {}
            Reads::Unfocused | Reads::Always => got = with_window_intents(ui.ctx(), false, |window| window.take(Intent::Cancel)),
            Reads::Peeks => {
                with_window_intents(ui.ctx(), false, |window| {
                    got = window.untaken(&Intent::Cancel);
                    false
                });
            }
        }
        if got {
            seen.cancels.set(seen.cancels.get() + 1);
            seen.shift.set(escape_mods(ui.ctx()).map(|mods| mods.shift));
        }
    });
    (fixture, got)
}

/// Gives the control named `label` the keyboard.
fn focus(fixture: &mut Fixture, label: &str) {
    fixture.settle();
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("the control {label}"));
    fixture.access(AccessActionKind::Focus, &target).settle();
    assert!(fixture.focused_stop().is_some(), "{label} has the keyboard");
}

/// One Escape on a button, a check box or a closed dropdown reaches the host once, whenever and however the host
/// reads it: a host that was offered the press in its own pass is not offered it again in the next.
#[trial]
fn escape_on_a_control_with_nothing_to_cancel_reaches_the_host_once() {
    for reads in [Reads::Unfocused, Reads::Always, Reads::Peeks] {
        for label in ["Pick Objects", "Only layers with objects", "Side"] {
            let (mut fixture, got) = window(reads);
            focus(&mut fixture, label);
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            assert_eq!(got.cancels.get(), 1, "the host gets the one Escape pressed on {label} ({reads:?})");
            if matches!(reads, Reads::Unfocused) {
                assert_eq!(fixture.focused_stop(), None, "and {label} lets the keyboard go");
            }
        }
    }
}

/// An open dropdown takes the first Escape to close; the host gets the next one.
#[trial]
fn escape_closes_an_open_dropdown_before_it_reaches_the_host() {
    let (mut fixture, got) = window(Reads::Unfocused);
    focus(&mut fixture, "Side");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert!(!open_popups(fixture.ctx()).is_empty(), "Space opens the dropdown");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(open_popups(fixture.ctx()).is_empty(), "the first Escape closes the dropdown");
    assert_eq!(got.cancels.get(), 0, "and does not reach the host");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(got.cancels.get(), 1, "the next Escape is the host's");
}

/// The host still learns which modifiers were held at the Escape a control left to it.
#[trial]
fn the_escape_a_control_leaves_keeps_its_modifiers() {
    for (modifiers, shift) in [(Modifiers::SHIFT, true), (Modifiers::NONE, false)] {
        let (mut fixture, got) = window(Reads::Unfocused);
        focus(&mut fixture, "Pick Objects");
        fixture.key(Key::Escape, modifiers).settle();
        assert_eq!((got.cancels.get(), got.shift.get()), (1, Some(shift)), "Escape with {modifiers:?}");
    }
}
