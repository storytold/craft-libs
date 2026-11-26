//! A footer bar's buttons are Tab stops of their own: Tab moves between them and the arrows leave the focus where it is.

use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::sections::{DialogRole, FooterAction, FooterBar, FooterButton};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

/// Which of `labels` holds the focus.
fn focused<'a>(fixture: &Fixture, labels: &[&'a str]) -> Option<&'a str> {
    let focused = craft_ui::testing::access::focused_key(fixture.tree());
    labels.iter().copied().find(|label| fixture.by_label(label).is_some_and(|target| target.node == focused))
}

#[trial]
fn each_footer_button_is_its_own_tab_stop() {
    let mut fixture = Fixture::new(|ui| {
        Stack::new().show(ui, |ui, _| {
            Button::new("Before").show(ui);
            let _ =
                FooterBar::buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)]).show_footer(ui);
        });
    });
    fixture.idle(4);
    let labels = ["Before", "OK", "Cancel"];
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    assert_eq!(focused(&fixture, &labels), Some("Before"), "Tab reaches the first button");
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    let first = focused(&fixture, &labels).filter(|label| *label != "Before").expect("Tab reaches a footer button");
    fixture.key(Key::ArrowRight, Modifiers::NONE).idle(2);
    assert_eq!(focused(&fixture, &labels), Some(first), "the arrows do not move between footer buttons");
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    let second = focused(&fixture, &labels).expect("Tab stays among the labelled stops");
    assert!(second != first && second != "Before", "Tab moves to the other footer button");
}

#[trial]
fn a_keyed_footer_bars_actions_report_keys_under_its_key() {
    for keyed in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let bar = FooterBar::actions([
                FooterAction::new(craft_behavior::IconId::new("plus"), "New").key("new"),
                FooterAction::new(craft_behavior::IconId::new("trash"), "Delete"),
            ]);
            let bar = if keyed { bar.automation_key("library") } else { bar };
            bar.show_footer(ui);
        });
        fixture.settle();
        let new = fixture.by_label("New").expect("action");
        let delete = fixture.by_label("Delete").expect("unkeyed action");
        assert_eq!(fixture.tree().find_key("library.new"), if keyed { vec![new.node] } else { vec![] });
        assert!(!fixture.tree().find_key("library.delete").contains(&delete.node));
    }
}

#[trial]
fn a_dialog_footers_buttons_report_keys_under_the_dialog_key() {
    for keyed in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let dialog = craft_ui::dialog::Dialog::new("Options")
                .opened(Bind::given(true))
                .buttons([
                    FooterButton::new("OK", DialogRole::Accept).key("ok"),
                    FooterButton::new("Extra", DialogRole::Other).key(String::from("extra")),
                    FooterButton::new("Cancel", DialogRole::Cancel),
                ]);
            let dialog = if keyed { dialog.automation_key("options") } else { dialog };
            dialog.show(ui, |_, _| {});
        });
        fixture.settle();
        for (part, label) in [("ok", "OK"), ("extra", "Extra")] {
            let button = fixture.by_label(label).expect("footer button");
            assert_eq!(fixture.tree().find_key(&format!("options.{part}")), if keyed { vec![button.node] } else { vec![] });
        }
        assert!(fixture.tree().find_key("options.cancel").is_empty());
        assert_eq!(fixture.tree().find_key("options").len(), usize::from(keyed));
    }
}
