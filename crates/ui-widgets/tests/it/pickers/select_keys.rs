//! A Select's option rows follow the one entry-key rule menu rows follow: a whole key names the row as it is, and an
//! entry key sits under the select's own key.

use craft_ui::contract::{Bind, Entry, Props as _, Role, Show as _};
use craft_ui::pickers::Select;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

/// Scripts and tests pick an option by its key, so an option with a whole key must carry exactly that key and its
/// sibling with an entry key must stay under the select.
#[trial]
fn an_option_with_a_whole_key_is_keyed_so_and_the_others_under_the_select() {
    let mut fixture = Fixture::new(|ui| {
        let entries = [Entry::new(1u8, "One").full_key("x.option.1"), Entry::new(2u8, "Two").key("2")];
        Select::new("Pick", Bind::given(1u8), &entries).automation_key("pick").show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(!fixture.by_role(Role::LIST_BOX).is_empty(), "Alt+Down opens the list");
    let tree = fixture.tree();
    assert_eq!(tree.find_key("x.option.1").len(), 1, "the option with a whole key carries it as it is");
    assert!(tree.find_key("pick.x.option.1").is_empty(), "a whole key takes no select key before it");
    assert_eq!(tree.find_key("pick.2").len(), 1, "the option with an entry key sits under the select's key");
}
