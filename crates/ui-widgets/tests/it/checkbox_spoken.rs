//! A check box whose visible label stands twice in one panel is spoken with what tells it apart.

use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::{Fixture, trial};

#[trial]
fn a_spoken_name_stands_for_the_label_and_the_label_is_still_shown() {
    let mut fixture = Fixture::new(|ui| {
        Checkbox::new(Bind::given(true)).label("Same").spoken("Same: width").automation_key("width").show(ui);
        Checkbox::new(Bind::given(true)).label("Same").automation_key("rate").show(ui);
    });
    fixture.settle();
    let tree = fixture.tree();
    let name = |key: &str| tree.name_of(tree.find_key(key)[0]).map(str::to_owned);
    assert_eq!(name("width").as_deref(), Some("Same: width"));
    assert_eq!(name("rate").as_deref(), Some("Same"));
    assert_eq!(fixture.texts().iter().filter(|run| run.text == "Same").count(), 2, "{:?}", fixture.texts());
}
