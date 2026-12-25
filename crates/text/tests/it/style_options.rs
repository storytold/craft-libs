//! The style options editor: a row left out of the style takes no input, and its check includes it; the paragraph
//! space fields take negative values.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_text::ui::character::{
    CharacterValues, ParagraphChange, ParagraphValues, StyleAttribute, StyleOptionValues, StyleOptionsChange, TextStyleOptions,
};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

/// The changes the edits carry, in order.
fn changes(edits: &RefCell<Vec<EditEvent<StyleOptionsChange>>>) -> Vec<StyleOptionsChange> {
    edits.borrow().iter().filter_map(|edit| edit.value().cloned()).collect()
}

#[trial]
fn a_row_left_out_of_the_style_takes_no_input_and_its_check_includes_it() {
    let character = CharacterValues { size: Some(12.0), ..Default::default() };
    let values = StyleOptionValues::new("Emphasis", character);
    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = TextStyleOptions::new("Style Options", &values, &[StyleAttribute::Size], &[], &[]).show(ui);
        sink.borrow_mut().extend(out.edits);
    });
    fixture.idle(10);

    let size = fixture.by_label("Font size").expect("the Size field is shown");
    fixture.click(&size).idle(2);
    fixture.type_text("20");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(4);
    assert!(changes(&edits).is_empty(), "a row that is not included takes no input: {:?}", changes(&edits));

    let include = fixture.by_label("Include Font size").expect("the include check is shown");
    fixture.click(&include).idle(4);
    assert_eq!(changes(&edits), vec![StyleOptionsChange::include(StyleAttribute::Size, true)], "the check of a row that is not included includes it");
}

#[trial]
fn space_before_and_after_take_negative_values_down_to_the_indent_limit() {
    let spaces = [(StyleAttribute::SpaceBefore, "Add space before paragraph"), (StyleAttribute::SpaceAfter, "Add space after paragraph")];
    for (attribute, field) in spaces {
        assert_eq!(committed(attribute, field, "-50"), -50.0, "{field} takes a negative value");
        for typed in ["-2000", "2000"] {
            let indent = committed(StyleAttribute::StartIndent, "Indent left margin", typed);
            assert_eq!(committed(attribute, field, typed), indent, "{field} stops {typed} where the indent does");
        }
    }
}

/// The points the paragraph row of `attribute` commits when `typed` is entered in its field, labelled `field`.
fn committed(attribute: StyleAttribute, field: &str, typed: &str) -> f32 {
    let paragraph = ParagraphValues { start_indent: Some(0.0), space_before: Some(0.0), space_after: Some(0.0), ..ParagraphValues::default() };
    let mut values = StyleOptionValues::new("Body", CharacterValues::default());
    values.paragraph = Some(paragraph);
    values.included = vec![attribute];
    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = TextStyleOptions::new("Style Options", &values, &[attribute], &[], &[]).show(ui);
        sink.borrow_mut().extend(out.edits);
    });
    fixture.idle(10);

    let found = fixture.by_label(field).unwrap_or_else(|| panic!("{field} is shown"));
    fixture.click(&found).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).idle(4);
    // Only a commit or a set counts: a proposal can still be cancelled.
    let last = edits.borrow().iter().rev().find_map(|edit| match edit {
        EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(after.clone()),
        _ => None,
    });
    match (attribute, last) {
        (StyleAttribute::StartIndent, Some(StyleOptionsChange::Paragraph(ParagraphChange::StartIndent(points))))
        | (StyleAttribute::SpaceBefore, Some(StyleOptionsChange::Paragraph(ParagraphChange::SpaceBefore(points))))
        | (StyleAttribute::SpaceAfter, Some(StyleOptionsChange::Paragraph(ParagraphChange::SpaceAfter(points)))) => points,
        (_, other) => panic!("{field} commits {typed}: {other:?}"),
    }
}
