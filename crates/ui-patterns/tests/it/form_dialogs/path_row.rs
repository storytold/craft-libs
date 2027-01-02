//! A path row keeps its Browse button whole: the text field takes only the room the button leaves. A picked-only path
//! browses on a click and takes no typing.

use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{PathEntry, PathRow};
use craft_ui::runtime::focus::FocusRequest;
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

/// A location row's Open and Browse buttons carry what the host says they do here (production's "Show this folder
/// in the file manager"), so each is hinted with that text; an action given no tooltip stays unhinted.
#[trial]
fn the_hosts_tooltips_hint_the_rows_buttons() {
    use craft_host::PickRequest;
    use craft_ui::patterns::form_dialogs::{PathAction, PathRowLook};
    const OPEN: &str = "Show this folder in the file manager";
    const BROWSE: &str = "Keep the backups in another folder";
    let mut fixture = Fixture::new(|ui| {
        let mut path = "/home/someone/backups".to_owned();
        let _ = PathRow::new("Backups", Bind::bound(&mut path))
            .look(PathRowLook::Location)
            .pick(PickRequest::folder("backups"))
            .actions(vec![PathAction::Open, PathAction::Reset])
            .action_tooltip(PathAction::Open, OPEN)
            .browse_tooltip(BROWSE)
            .automation_key("files.backup")
            .show(ui);
    });
    fixture.room(vec2(600.0, 120.0)).settle();
    let tree = fixture.tree();
    let hint = |key: &str| {
        let node = *tree.find_key(key).first().unwrap_or_else(|| panic!("{key} is shown"));
        tree.hinted(node).then(|| tree.description_of(node).unwrap_or_default().to_owned())
    };
    assert!(hint("files.backup.open").is_some_and(|text| text.contains(OPEN)), "Open is hinted with the host's words");
    assert!(hint("files.backup.browse").is_some_and(|text| text.contains(BROWSE)), "Browse is hinted with the host's words");
    assert!(hint("files.backup.default").is_none(), "an action given no tooltip has none");
}

/// The opt-in UTF-16 budget must not restore the text field's default scalar limit for ordinary paths.
#[trial]
fn ordinary_path_edits_remain_unbounded_without_an_opt_in_budget() {
    use std::cell::RefCell;
    use std::rc::Rc;
    let value = Rc::new(RefCell::new(String::new()));
    let written = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        PathRow::new("Path", Bind::bound(&mut *written.borrow_mut())).show(ui);
    });
    fixture.settle();
    let field = fixture.by_label("Path").expect("path field");
    let path = "x".repeat(300);
    fixture.click(&field).type_text(&path).settle();
    assert_eq!(&*value.borrow(), &path);
}

/// The budget and the upstream text/icon Browse presentation must coexist after a merge.
#[trial]
fn utf16_budget_and_browse_activation_work_with_both_button_looks() {
    use craft_ui::patterns::form_dialogs::BrowseLook;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    for look in [BrowseLook::Text, BrowseLook::Icon] {
        let value = Rc::new(RefCell::new(String::new()));
        let browsed = Rc::new(Cell::new(false));
        let (written, requested) = (Rc::clone(&value), Rc::clone(&browsed));
        let mut fixture = Fixture::new(move |ui| {
            let shown = PathRow::new("Path", Bind::bound(&mut *written.borrow_mut())).max_utf16_units(6).browse_look(look).show(ui);
            if shown.browse {
                requested.set(true);
            }
        });
        fixture.settle();
        let field = fixture.by_label("Path").expect("the path field");
        fixture.click(&field).type_text("😀😀😀Z").settle();
        assert_eq!(&*value.borrow(), "😀😀😀", "the text field keeps its budget with {look:?}");
        let browse = fixture.by_label("Browse…").expect("both Browse looks expose their name");
        fixture.click(&browse).settle();
        assert!(browsed.get(), "Browse still reaches the caller with {look:?}");
        assert_eq!(&*value.borrow(), "😀😀😀");
    }
}

/// A caller that leads the user to a setting puts the keyboard on the row's text field, as on any other control.
#[trial]
fn a_requested_focus_puts_the_keyboard_on_the_path_field() {
    let path = Rc::new(RefCell::new("/exports".to_owned()));
    let kept = path.clone();
    let asked = Cell::new(false);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = kept.borrow().clone();
        let mut row = PathRow::new("Output directory", Bind::bound(&mut current));
        if !asked.replace(true) {
            row = row.request_focus(FocusRequest::Take);
        }
        let _ = row.show(ui);
        *kept.borrow_mut() = current;
    });
    fixture.room(vec2(360.0, 120.0)).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("typed").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*path.borrow(), "typed", "the field has the keyboard");
}
