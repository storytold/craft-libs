//! The style options editor: a row left out of the style takes no input, and its check includes it; as the page of a
//! dialog it leaves the title and the close button to the dialog, and keeps the Enter that ends an edit.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_text::ui::character::{CharacterChange, CharacterValues, StyleAttribute, StyleOptionValues, StyleOptionsChange, TextStyleOptions};
use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::FormDialog;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberEnter;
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

/// The value of [`dialog`]: a style's name and size.
#[derive(Clone, Debug, Default, PartialEq)]
struct Style {
    name: String,
    size: f32,
}

/// A dialog around the editor, shown as its page or with the editor's own title row; how often its OK answered, and the
/// style it holds.
fn dialog(page: bool) -> (Fixture, Rc<RefCell<(u32, Style)>>) {
    let state = Rc::new(RefCell::new((0, Style { name: "Emphasis".into(), size: 12.0 })));
    let held = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (oks, style) = &mut *held.borrow_mut();
        let mut opened = true;
        let shown = FormDialog::new("Style", Bind::bound(style)).opened(Bind::bound(&mut opened)).show(ui, |ui, _, style| {
            let character = CharacterValues { size: Some(style.size), ..Default::default() };
            let mut values = StyleOptionValues::new(style.name.clone(), character);
            values.included = vec![StyleAttribute::Size];
            let editor = TextStyleOptions::new("Style Options", &values, &[StyleAttribute::Size], &[], &[]);
            let out = if page { editor.page("Basic Character Formats") } else { editor }.show(ui);
            for change in out.edits.iter().filter_map(EditEvent::value).cloned().collect::<Vec<_>>() {
                match change {
                    StyleOptionsChange::Rename(name) => style.name = name,
                    StyleOptionsChange::Character(CharacterChange::Size(size)) => style.size = size,
                    _ => {}
                }
            }
            true
        });
        *oks += u32::from(shown.accepted.is_some());
    });
    fixture.idle(10);
    (fixture, state)
}

#[trial]
fn on_a_dialog_page_the_enter_that_ends_an_edit_stays_in_its_field() {
    for (field, typed) in [("Font size", "20"), ("Style name", "Strong")] {
        let (mut fixture, state) = dialog(true);
        let target = fixture.by_label(field).expect(field);
        fixture.click(&target).idle(2);
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).idle(4);
        assert_eq!(state.borrow().0, 0, "{field}: the first Enter only commits");
        let style = state.borrow().1.clone();
        let committed = match field {
            "Style name" => style.name == typed,
            _ => style.size == 20.0,
        };
        assert!(committed, "{field}: the first Enter commits: {style:?}");
        fixture.key(Key::Enter, Modifiers::NONE).idle(4);
        assert_eq!(state.borrow().0, 1, "{field}: the second Enter is OK");
    }
}

#[trial]
fn a_dialog_page_keeps_every_enter_in_a_number_field_of_an_app_that_asks_for_it() {
    let (mut fixture, state) = dialog(true);
    fixture.root_value(NumberEnter::Commits).idle(2);
    let size = fixture.by_label("Font size").expect("Font size");
    fixture.click(&size).idle(2);
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert_eq!(state.borrow().0, 0, "an Enter with no edit under way stays in the field too");
}

#[trial]
fn on_a_dialog_page_the_field_stands_right_beside_its_check() {
    let gap = |page| {
        let (fixture, _) = dialog(page);
        let rect = |label| fixture.by_label(label).expect(label).rect;
        rect("Font size").left() - rect("Include Font size").right()
    };
    let (page, own) = (gap(true), gap(false));
    assert!(page >= 0.0, "the check does not cover the field: {page}");
    assert!(page < own, "and the field has the room between them: {page}, {own} without a page");
}

#[trial]
fn a_dialog_page_names_itself_and_has_no_close_button_of_its_own() {
    let closes = |page| {
        let (fixture, _) = dialog(page);
        let heading = fixture.texts().iter().any(|text| text.text.contains("Basic Character Formats"));
        let tree = fixture.tree();
        let closes = tree.keys().into_iter().filter(|node| tree.name_of(*node) == Some("Close")).count();
        (heading, closes)
    };
    let (own, page) = (closes(false), closes(true));
    assert!(page.0 && !own.0, "only a page has the heading");
    assert_eq!(page.1 + 1, own.1, "a page has no close button beside the dialog's");
}
