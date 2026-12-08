//! A foldable `GroupBox`: its header's disclosure folds and unfolds the body.

use craft_ui::contract::{Role, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::sections::GroupBox;
use craft_ui::testing::{Fixture, trial};

const INSIDE: &str = "Spread across the tile";

/// A foldable box that starts closed shows its header alone and says it is collapsed; a click on its disclosure
/// shows the body and says it is expanded.
#[trial]
fn a_foldable_group_box_starts_as_asked_and_its_disclosure_unfolds_it() {
    let mut fixture = Fixture::new(|ui| {
        GroupBox::new("Scatter", None).foldable(false).show(ui, |ui, _| {
            Text::new(INSIDE).show(ui);
        });
    });
    fixture.settle();
    let shows_body = |fixture: &Fixture| fixture.texts().iter().any(|run| run.text == INSIDE);
    let disclosure = |fixture: &Fixture, open: bool| {
        [Role::BUTTON, Role::HEADING]
            .into_iter()
            .flat_map(|role| fixture.by_role(role))
            .find(|target| fixture.tree().expanded_of(target.node) == Some(open))
    };
    assert!(fixture.texts().iter().any(|run| run.text == "Scatter"), "the header shows");
    assert!(!shows_body(&fixture), "a box that starts closed hides its body");
    let closed = disclosure(&fixture, false).expect("the header's disclosure says it is collapsed");
    fixture.click(&closed).settle();
    assert!(shows_body(&fixture), "the disclosure unfolds the body");
    assert!(disclosure(&fixture, true).is_some(), "and says it is expanded");
}
