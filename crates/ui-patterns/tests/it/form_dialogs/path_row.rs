//! A path row keeps its Browse button whole: the text field takes only the room the button leaves. A picked-only path
//! browses on a click and takes no typing.

use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{PathEntry, PathRow};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The path a picked-only row opens with.
const OUTPUT: &str = "/exports/brick";

/// Guards a picked-only path turning back into a typed one, or its field press doing nothing: a click on the field
/// asks to browse, as production's output folder did, and typing leaves the path alone.
#[trial]
fn a_picked_only_path_browses_on_a_click_and_takes_no_typing() {
    let path = Rc::new(RefCell::new(OUTPUT.to_owned()));
    let browsed = Rc::new(Cell::new(false));
    let (kept, asked) = (path.clone(), browsed.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = kept.borrow().clone();
        let shown = PathRow::new("Output directory", Bind::bound(&mut current)).entry(PathEntry::Picked).show(ui);
        *kept.borrow_mut() = current;
        asked.set(asked.get() || shown.browse);
    });
    fixture.room(vec2(360.0, 120.0)).settle();
    let field = fixture.by_label("Output directory").expect("the path field");
    fixture.click(&field).settle();
    assert!(browsed.get(), "a click on the path asks to browse");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("typed").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*path.borrow(), OUTPUT, "typing leaves a picked-only path alone");
}

/// The row alone in a column `width` wide, over a long path.
fn row_in(width: f32) -> Fixture {
    let mut fixture = Fixture::new(|ui| {
        let mut path = "/Users/someone/Documents/exports/a/folder/with/a/long/name".to_owned();
        let _ = PathRow::new("Export to:", Bind::bound(&mut path)).show(ui);
    });
    fixture.room(vec2(width, 120.0));
    fixture.settle();
    fixture
}

#[trial]
fn browse_shows_its_whole_label_inside_a_narrow_column() {
    for width in [360.0, 260.0, 200.0] {
        let fixture = row_in(width);
        let label = fixture.texts().iter().find(|run| run.text == "Browse…").cloned();
        let label = label
            .unwrap_or_else(|| panic!("{width}: Browse… is painted: {:?}", fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>()));
        assert!(!label.elided, "{width}: the Browse label is not cut");
        let button = fixture.by_label("Browse…").expect("the Browse button");
        assert!(button.rect.right() <= width + 0.5, "{width}: the button {:?} ends inside the column of width {width}", button.rect);
        assert!(
            label.rect.left() >= button.rect.left() - 0.5 && label.rect.right() <= button.rect.right() + 0.5,
            "{width}: the label {:?} lies inside the button {:?}",
            label.rect,
            button.rect
        );
        let field = fixture.by_label("Export to:").expect("the path field");
        assert!(field.rect.right() <= button.rect.left(), "{width}: the field {:?} ends before the button {:?}", field.rect, button.rect);
    }
}
