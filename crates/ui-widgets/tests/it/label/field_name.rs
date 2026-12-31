//! A field's label names its sole unnamed control, arranged in a row or direct, as it names a
//! standalone labelled field's text input (issue #11915). Controls that keep their own names,
//! several controls, and describing labels keep the group labelled and the controls as they were.

use craft_ui::contract::{Bind, FieldLabelRole, Props as _, Role, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{AltText, AltTextField, NumberField, TextField};

/// Whether the one `role` node's accessible name is "Name", itself or through its `labelled_by` link.
fn named_by_name(fixture: &Fixture, role: Role) -> bool {
    let tree = fixture.tree();
    fixture.by_role(role).first().is_some_and(|target| {
        let key = target.node;
        tree.name_of(key) == Some("Name") || tree.labelled_by_key(key).iter().any(|label| tree.name_of(*label) == Some("Name"))
    })
}

/// Whether `role`'s first node is named "Name" through a `labelled_by` link to a "Name" node, and
/// no other node in the tree is labelled by that same node (the group is not labelled as well).
fn labelled_by_name_only(fixture: &Fixture, role: Role) -> bool {
    let tree = fixture.tree();
    let Some(key) = fixture.by_role(role).first().map(|target| target.node) else { return false };
    let Some(label) = tree.labelled_by_key(key).into_iter().find(|label| tree.name_of(*label) == Some("Name")) else { return false };
    tree.name_of(key) == Some("Name") && tree.keys().iter().filter(|node| tree.labelled_by_key(**node).contains(&label)).count() == 1
}

/// Whether some node in the tree is labelled by a node named `label_text` (the group path).
fn group_labelled_by(fixture: &Fixture, label_text: &str) -> bool {
    let tree = fixture.tree();
    tree.keys().iter().any(|key| tree.labelled_by_key(*key).iter().any(|label| tree.name_of(*label) == Some(label_text)))
}

/// Whether no `role` node is named `label_text` itself or labelled by a node named it.
fn not_named_by(fixture: &Fixture, role: Role, label_text: &str) -> bool {
    let tree = fixture.tree();
    fixture.by_role(role).iter().all(|target| {
        let key = target.node;
        tree.name_of(key) != Some(label_text) && tree.labelled_by_key(key).iter().all(|label| tree.name_of(*label) != Some(label_text))
    })
}

/// Every node's role, name and labelled-by links, for assert messages (no tree-dump API exists).
fn annotated(fixture: &Fixture) -> String {
    let tree = fixture.tree();
    tree.keys()
        .iter()
        .map(|key| format!("{key:?} role={:?} name={:?} by={:?}", tree.role_of(*key), tree.name_of(*key), tree.labelled_by_key(*key)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A labelled text field's inner text input carries its name: standalone by its own label, and in a
/// field by the field's label (the label-scope patch), without labelling the group as well.
#[trial]
fn a_labelled_text_field_names_its_inner_text_input() {
    let mut standalone = Fixture::new(|ui| {
        TextField::new("Name", Bind::given(String::new())).id_salt("name").show(ui);
    });
    standalone.settle();
    assert!(named_by_name(&standalone, Role::TEXT_INPUT), "standalone:\n{}", annotated(&standalone));

    let mut direct = Fixture::new(|ui| {
        Field::new("Name").id_salt("field").show(ui, |ui, _| {
            TextField::new("", Bind::given(String::new())).id_salt("direct").show(ui);
        });
    });
    direct.settle();
    assert!(labelled_by_name_only(&direct, Role::TEXT_INPUT), "direct:\n{}", annotated(&direct));
}

/// A sole text field arranged in a row inside a named field is named by that label, through a
/// `labelled_by` link no other node shares - single-line and multiline alike.
#[trial]
fn an_arranged_text_field_in_a_named_field_carries_the_fields_name() {
    let mut fixture = Fixture::new(|ui| {
        Field::new("Name").id_salt("field").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                TextField::new("", Bind::given(String::new())).id_salt("arranged").show(ui);
            });
        });
    });
    fixture.settle();
    assert!(labelled_by_name_only(&fixture, Role::TEXT_INPUT), "arranged:\n{}", annotated(&fixture));

    // The multiline shape (AltTextField's box) arranged the same way.
    let mut multi = Fixture::new(|ui| {
        Field::new("Name").id_salt("field").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                AltTextField::new("", Bind::given(AltText::new(""))).id_salt("arranged").show(ui);
            });
        });
    });
    multi.settle();
    assert!(labelled_by_name_only(&multi, Role::MULTILINE_TEXT_INPUT), "arranged multiline:\n{}", annotated(&multi));
}

/// Arranged controls that already have a name, keep their name by fiat, or share the field with
/// another arranged control are not named by the field label: the group stays labelled by it.
#[trial]
fn arranged_controls_with_names_or_siblings_are_not_named_by_the_field_label() {
    // A number field named for itself keeps "Angle"; the field's group is labelled by "Turn".
    let mut named = Fixture::new(|ui| {
        Field::new("Turn").id_salt("field").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                let mut value = Some(90.0);
                NumberField::new("Angle", Bind::bound(&mut value)).id_salt("angle").show(ui);
            });
        });
    });
    named.settle();
    let tree = named.tree();
    let keys = tree.keys();
    let angle = keys.iter().find(|key| tree.name_of(**key) == Some("Angle")).expect("the number field is named Angle");
    assert!(
        tree.labelled_by_key(*angle).iter().all(|label| tree.name_of(*label) != Some("Turn")),
        "the Angle field is not labelled by Turn:\n{}",
        annotated(&named)
    );
    assert!(group_labelled_by(&named, "Turn"), "the group is labelled by Turn:\n{}", annotated(&named));

    // An unnamed field that keeps its name by fiat stays unnamed; the group is labelled instead.
    let mut kept = Fixture::new(|ui| {
        Field::new("Name").id_salt("field").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                TextField::new("", Bind::given(String::new())).keeps_name(true).id_salt("kept").show(ui);
            });
        });
    });
    kept.settle();
    assert!(not_named_by(&kept, Role::TEXT_INPUT, "Name"), "kept:\n{}", annotated(&kept));
    assert!(group_labelled_by(&kept, "Name"), "kept:\n{}", annotated(&kept));

    // Two arranged text fields: neither takes the label; the group does.
    let mut pair = Fixture::new(|ui| {
        Field::new("Name").id_salt("field").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                TextField::new("", Bind::given(String::new())).id_salt("first").show(ui);
                TextField::new("", Bind::given(String::new())).id_salt("second").show(ui);
            });
        });
    });
    pair.settle();
    assert!(not_named_by(&pair, Role::TEXT_INPUT, "Name"), "pair:\n{}", annotated(&pair));
    assert!(group_labelled_by(&pair, "Name"), "pair:\n{}", annotated(&pair));
}

/// A describing label over an arranged sole control describes the group, not the control: the
/// control stays unnamed by it. A naming label's detail line joins the arranged control's
/// description, as it does a direct control's, and no group carries the field's name meanwhile.
#[trial]
fn a_describes_label_over_an_arranged_control_leaves_the_control_unnamed() {
    let mut fixture = Fixture::new(|ui| {
        Field::new("Name").side(SideLabel::new().role(FieldLabelRole::Describes)).id_salt("field").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                TextField::new("", Bind::given(String::new())).id_salt("arranged").show(ui);
            });
        });
    });
    fixture.settle();
    assert!(not_named_by(&fixture, Role::TEXT_INPUT, "Name"), "describes:\n{}", annotated(&fixture));
    assert!(group_labelled_by(&fixture, "Name"), "describes:\n{}", annotated(&fixture));

    let mut detailed = Fixture::new(|ui| {
        Field::new("Name").side(SideLabel::new().detail("Two words")).id_salt("field").show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                TextField::new("", Bind::given(String::new())).id_salt("arranged").show(ui);
            });
        });
    });
    detailed.settle();
    let tree = detailed.tree();
    let input = detailed.by_role(Role::TEXT_INPUT).first().expect("the arranged field").node;
    assert!(tree.description_of(input).is_some_and(|text| text.contains("Two words")), "the detail is on the control:\n{}", annotated(&detailed));
    assert!(
        detailed.by_role(Role::GROUP).iter().all(|group| tree.name_of(group.node) != Some("Name")),
        "no group carries the field's name:\n{}",
        annotated(&detailed)
    );
}
