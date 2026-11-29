//! `StandardPrompt::answer_key`: an app keeps the key its scripts give one footer button.

use craft_ui::contract::Props as _;
use craft_ui::dialog::{DialogHost, PromptChoice, PromptKind, StandardPrompt};
use craft_ui::testing::{Fixture, trial};
use std::cell::RefCell;
use std::rc::Rc;

/// The key scripts press a prompt's answer by: a renamed Proceed must carry the new key alone, and Cancel its own.
#[trial]
fn an_answer_key_renames_only_that_footer_button() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(StandardPrompt::new(PromptKind::TrashVectorMask).automation_key("p").answer_key(PromptChoice::Proceed, "confirm"));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.idle(6);
    let tree = fixture.tree();
    assert_eq!(tree.find_key("p.confirm").len(), 1, "the renamed answer carries its new key");
    assert_eq!(tree.find_key("p.cancel").len(), 1, "the other answer keeps its key");
    assert!(tree.find_key("p.ok").is_empty(), "the renamed answer no longer carries the default key");
}
