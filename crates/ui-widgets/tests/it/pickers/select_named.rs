//! A Select that names and describes itself from the value its face shows (`named_by`, `described_by`) keeps that
//! name inside a field and lets no tooltip stand in for a description its value does not have.

use craft_ui::contract::{Bind, Entry, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::form::Field;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Label;
use craft_ui::testing::{Fixture, trial};

const TIP: &str = "Pick the first kind";

/// The accessible name and description of a select over `value`, alone in a field labelled "Group", that names itself
/// "<value> kind" and is described by `TIP` only for 1.
fn select_node(value: u8) -> (Option<String>, Option<String>) {
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Group").show(ui, |ui, _| {
            let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two")];
            Select::new("Kind", Bind::given(value), &entries)
                .tooltip(TIP)
                .named_by(|value: &u8| Label::from(format!("{value} kind")))
                .described_by(|value: &u8| (*value == 1).then(|| Label::from(TIP)))
                .show(ui);
        });
    });
    fixture.settle();
    let node = fixture.by_role(Role::COMBO_BOX).first().expect("the select").node;
    let tree = fixture.tree();
    (tree.name_of(node).map(str::to_owned), tree.description_of(node).map(str::to_owned))
}

#[trial]
fn a_field_label_does_not_replace_the_name_a_select_gives_its_value() {
    let (name, _) = select_node(1);
    assert_eq!(name.as_deref(), Some("1 kind"), "the field label replaced the name the select gives its value");
}

#[trial]
fn a_value_without_text_or_tip_is_not_described_by_the_tooltip() {
    let (_, tipped) = select_node(1);
    assert!(tipped.as_deref().is_some_and(|text| text.contains(TIP)), "the value with a tip is described by it: {tipped:?}");
    // 7 names no entry and the select has no placeholder or unlisted label, so there is no value text either.
    let (_, untipped) = select_node(7);
    assert!(!untipped.as_deref().is_some_and(|text| text.contains(TIP)), "a value with no tip is described by the tooltip: {untipped:?}");
}
