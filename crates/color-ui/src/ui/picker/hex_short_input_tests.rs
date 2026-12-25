//! The Full picker's `#` field reads short input as the reference image editor does: two digits pad with zeros, three
//! are the shorthand, and seven hold to `ffffff` with the "Closest value inserted" alert (photocraft#16739).

use craft_ui::testing::trial;

use super::test_rig::Rig;

const HEX: &str = "Hex color";
const TITLE: &str = "Color Picker (Foreground Color)";

#[trial]
fn the_hex_field_pads_short_input_and_holds_seven_digits_with_an_alert() {
    for (typed, want) in [("abc", "#aabbcc"), ("12", "#000012"), ("#ff00ff", "#ff00ff"), ("zzz", "#ff8000"), ("336699", "#336699")] {
        let mut rig = Rig::open("#ff8000");
        rig.type_tab(HEX, typed);
        assert_eq!(rig.color(), want, "{typed}");
        assert_eq!(rig.take_alert(), None, "{typed} shows no alert");
    }
    let mut rig = Rig::open("#ff8000");
    rig.type_tab(HEX, "1234567");
    assert_eq!(rig.color(), "#ffffff", "seven digits insert the closest value");
    let message = "A number between 000000 and ffffff is required. Closest value inserted.";
    assert_eq!(rig.take_alert(), Some((TITLE.to_owned(), message.to_owned())), "and the dialog holds the alert, titled like it");
    assert_eq!(rig.take_alert(), None, "once");
}

/// Enter after seven digits holds them to `ffffff` and gives the alert, but does not confirm in the same press: the
/// dialog stays open over the inserted value, so the host can show the alert; the next Enter answers it.
#[trial]
fn seven_digits_then_enter_keep_the_dialog_open_with_the_alert_and_the_next_enter_answers() {
    let mut rig = Rig::open("#ff8000");
    rig.type_enter(HEX, "1234567");
    assert!(rig.is_open(), "the Enter that inserted the closest value does not close the dialog");
    assert_eq!(rig.answered(), None, "nor answer it");
    assert_eq!(rig.color(), "#ffffff", "it shows the closest value");
    let message = "A number between 000000 and ffffff is required. Closest value inserted.";
    assert_eq!(rig.take_alert(), Some((TITLE.to_owned(), message.to_owned())), "and holds the alert for the host");
    rig.enter();
    assert!(!rig.is_open(), "the next Enter confirms");
    assert_eq!(rig.answered().as_deref(), Some("#ffffff"));
}

/// With no colour yet OK is off, so Enter dismisses the dialog; the Enter that inserts the closest value still keeps it
/// open for the alert, and the next Enter confirms.
#[trial]
fn seven_digits_then_enter_without_a_colour_keep_the_dialog_open_with_the_alert() {
    let mut rig = Rig::open_without_color();
    rig.type_enter(HEX, "1234567");
    assert!(rig.is_open(), "the Enter that inserted the closest value does not dismiss the dialog");
    assert_eq!(rig.answered(), None);
    assert_eq!(rig.color(), "#ffffff");
    assert!(rig.take_alert().is_some(), "the dialog holds the alert for the host");
    rig.enter();
    assert!(!rig.is_open(), "the next Enter confirms");
    assert_eq!(rig.answered().as_deref(), Some("#ffffff"));
}

/// In range, Enter commits the digits and confirms at once.
#[trial]
fn six_digits_then_enter_answer_at_once() {
    let mut rig = Rig::open("#ff8000");
    rig.type_enter(HEX, "336699");
    assert!(!rig.is_open());
    assert_eq!(rig.answered().as_deref(), Some("#336699"));
    assert_eq!(rig.take_alert(), None);
}
