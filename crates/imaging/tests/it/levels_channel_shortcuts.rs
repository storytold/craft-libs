//! The Levels dialog's open Channel list names the key that picks each entry, and that key picks it
//! (storytold/photocraft#25731). The expected keys are the reference application's, as measured in that issue.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_host::target::Os;
use craft_imaging::ui::adjust::{AdjustContext, Levels, LevelsPanel, ToneChannel, ToneChannelCommands, ToneChannels, ToneSpace};
use craft_imaging::ui::histogram::ChannelColor;
use craft_keymap::Overrides;
use craft_ui::contract::{Bind, CommandSet as _, Role};
use craft_ui::runtime::env::{AltCodeKeys, RootEnv};
use craft_ui::style::DataChannel;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};

/// A Levels panel over `channels` in `context`, and the channel it shows.
fn panel(channels: ToneChannels, context: AdjustContext) -> (Fixture, Rc<Cell<usize>>) {
    panel_on(channels, context, Os::Windows)
}

/// `panel` on `os`.
fn panel_on(channels: ToneChannels, context: AdjustContext, os: Os) -> (Fixture, Rc<Cell<usize>>) {
    let levels = RefCell::new(vec![Levels::identity(0.0..=255.0); channels.len()]);
    let shown = Rc::new(Cell::new(usize::MAX));
    let seen = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        let out = LevelsPanel::new("Levels", Bind::bound(&mut *levels.borrow_mut()), channels.clone()).context(context).show(ui);
        seen.set(out.channel);
    });
    // The reference application's key names were measured off macOS. The top-row Alt+digits are the app's shortcuts,
    // not the digits of an Alt code, as an app that binds them sets at its root.
    fixture.os(os).root(RootEnv::default().alt_code_keys(AltCodeKeys::Keypad)).room(Vec2::new(800.0, 600.0));
    fixture.settle();
    (fixture, shown)
}

fn dialog(channels: ToneChannels) -> (Fixture, Rc<Cell<usize>>) {
    panel(channels, AdjustContext::dialog(true))
}

/// The names of the open Channel list's options, in order.
fn options(fixture: &mut Fixture) -> Vec<String> {
    let field = fixture.by_role(Role::COMBO_BOX).into_iter().next().expect("the panel has a Channel select");
    fixture.click(&field).settle();
    let names = fixture.by_role(Role::LIST_BOX_OPTION).iter().filter_map(|option| fixture.tree().name_of(option.node).map(str::to_owned)).collect();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    names
}

/// A colour mode: its name, its channels, and each channel's name with the digit of its measured Alt key.
type Mode = (&'static str, ToneChannels, &'static [(&'static str, u8)]);

/// The digit key of `digit`.
fn digit_key(digit: u8) -> Key {
    match digit {
        2 => Key::Num2,
        3 => Key::Num3,
        4 => Key::Num4,
        5 => Key::Num5,
        _ => Key::Num6,
    }
}

/// Every colour mode's list shows the measured key after each channel's name, and pressing that key shows that channel.
#[trial]
fn each_channel_names_the_measured_key_and_that_key_picks_it() {
    let modes: [Mode; 4] = [
        ("RGB", ToneChannels::of(ToneSpace::Rgb, false), &[("RGB", 2), ("Red", 3), ("Green", 4), ("Blue", 5)]),
        ("Grayscale", ToneChannels::of(ToneSpace::Rgb, true), &[("Gray", 3)]),
        ("CMYK", ToneChannels::of(ToneSpace::Cmyk, false), &[("CMYK", 2), ("Cyan", 3), ("Magenta", 4), ("Yellow", 5), ("Black", 6)]),
        ("Lab", ToneChannels::of(ToneSpace::Lab, false), &[("Lightness", 3), ("a", 4), ("b", 5)]),
    ];
    for (mode, channels, measured) in modes {
        let (mut fixture, shown) = dialog(channels);
        let expected: Vec<String> = measured.iter().map(|(name, digit)| format!("{name}, Alt+{digit}")).collect();
        assert_eq!(options(&mut fixture), expected, "{mode}: each option reads its channel and then its key");
        // Last to first, so each press moves the shown channel.
        for (at, (name, digit)) in measured.iter().enumerate().rev() {
            fixture.key(digit_key(*digit), Modifiers::ALT).settle();
            assert_eq!(shown.get(), at, "{mode}: Alt+{digit} shows {name}");
        }
    }
}

/// Lab has no composite, so the composite's key is consumed and the shown channel stays.
#[trial]
fn the_composite_key_picks_nothing_in_a_list_without_a_composite() {
    let (mut fixture, shown) = dialog(ToneChannels::of(ToneSpace::Lab, false));
    fixture.key(Key::Num5, Modifiers::ALT).settle();
    fixture.key(Key::Num2, Modifiers::ALT).settle();
    assert_eq!(shown.get(), 2, "Alt+5 shows b, the third entry, and Alt+2 leaves it shown");
}

/// The text is the command's binding: a rebound command shows its new key, and that key picks the entry.
#[trial]
fn a_rebound_key_shows_its_new_binding() {
    let (mut fixture, shown) = dialog(ToneChannels::of(ToneSpace::Rgb, false));
    let mut rebound = Overrides::default();
    rebound.insert(ToneChannelCommands::Channel2.id(), vec!["Alt+9".to_owned()]);
    fixture.overrides(Arc::new(rebound)).settle();
    let names = options(&mut fixture);
    assert_eq!(names[1], "Red, Alt+9", "Red reads its new key: {names:?}");
    assert_eq!(names[2], "Green, Alt+4", "the others keep theirs: {names:?}");
    fixture.key(Key::Num9, Modifiers::ALT).settle();
    assert_eq!(shown.get(), 1, "Alt+9 shows Red");
}

/// Properties has no channel keys, so its list names none; a list the host isolated keeps its keys by position.
#[trial]
fn only_a_dialog_names_keys_and_an_isolated_list_keeps_them_by_position() {
    let (mut fixture, _) = panel(ToneChannels::of(ToneSpace::Rgb, false), AdjustContext::properties(true));
    assert_eq!(options(&mut fixture), ["RGB", "Red", "Green", "Blue"], "Properties shows the names alone");

    let combined = ToneChannel::named("Red+Green", ChannelColor::Channel(DataChannel::Luma));
    let (mut fixture, shown) = dialog(ToneChannels::listed(vec![combined, ToneChannel::Red, ToneChannel::Green]));
    assert_eq!(options(&mut fixture), ["Red+Green, Alt+2", "Red, Alt+3", "Green, Alt+4"]);
    fixture.key(Key::Num4, Modifiers::ALT).settle();
    assert_eq!(shown.get(), 2, "Alt+4 shows the third entry");
}

/// On macOS the list shows the modifier glyph and a screen reader hears its name, as a `Kbd` names a chord.
#[trial]
fn on_macos_an_option_reads_the_spoken_modifier_while_the_row_shows_its_glyph() {
    let (mut fixture, _) = panel_on(ToneChannels::of(ToneSpace::Rgb, false), AdjustContext::dialog(true), Os::Mac);
    let field = fixture.by_role(Role::COMBO_BOX).into_iter().next().expect("the panel has a Channel select");
    fixture.click(&field).settle();
    let names: Vec<String> =
        fixture.by_role(Role::LIST_BOX_OPTION).iter().filter_map(|option| fixture.tree().name_of(option.node).map(str::to_owned)).collect();
    assert_eq!(names.get(1).map(String::as_str), Some("Red, Option+3"), "Red's option names the key spoken: {names:?}");
    let shown: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).filter(|text| text.ends_with('3')).collect();
    assert!(shown.iter().any(|text| text.contains('⌥')), "the row shows the macOS glyph: {shown:?}");
}
