use craft_behavior::PixelSize;
use craft_ui::contract::{Bind, Role};
use craft_ui::patterns::form_dialogs::{DocumentOptions, NewDocumentDialog};
use craft_ui::patterns::presets::{GroupPath, PresetLibrary};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, Pos2, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[trial]
fn secondary_click_keeps_the_selected_preset_and_its_details() {
    after_click(pointer::secondary, None);
}

#[trial]
fn enter_creates_from_the_selected_preset_after_a_secondary_click() {
    after_click(pointer::secondary, Some(Key::Enter));
}

#[trial]
fn enter_creates_from_the_selected_preset_after_a_middle_click() {
    after_click(pointer::middle, Some(Key::Enter));
}

#[trial]
fn delete_removes_the_selected_preset_after_a_secondary_click() {
    after_click(pointer::secondary, Some(Key::Delete));
}

#[trial]
fn shift_down_then_enter_still_creates_from_the_keyboard_lead() {
    after_click(pointer::secondary, Some(Key::ArrowDown));
}

/// A right-click or a middle click on another built-in card keeps the entered size and the picked card.
#[trial]
fn other_buttons_on_a_built_in_card_keep_the_details() {
    for button in [pointer::secondary as fn(Pos2, bool) -> Event, pointer::middle] {
        let options = Rc::new(RefCell::new(DocumentOptions::default()));
        let created = Rc::new(Cell::new(None));
        let (shown, made) = (options.clone(), created.clone());
        let mut tab = "print".to_owned();
        let mut fixture = Fixture::new(move |ui| {
            let dialog = NewDocumentDialog::new(Bind::bound(&mut *shown.borrow_mut())).tab(Bind::bound(&mut tab)).show(ui);
            if let Some(result) = dialog.result {
                made.set(Some(result.options.size));
            }
        });
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
        let center = |fixture: &Fixture, title: &str| fixture.texts().iter().find(|line| line.text == title).expect("the card").rect.center();
        let at = center(&fixture, "Letter");
        fixture.click_at(at).idle(10);
        fixture.advance(1.0).settle();
        let letter = options.borrow().size;
        options.borrow_mut().size = PixelSize::new(321, 123);
        fixture.idle(4);
        let kept = options.borrow().clone();
        let at = center(&fixture, "A4");
        fixture.frame(vec![pointer::moved(at), button(at, true)]);
        fixture.frame(vec![button(at, false)]).idle(10);
        assert_eq!(*options.borrow(), kept);
        fixture.key(Key::Enter, Modifiers::NONE).idle(10);
        assert_eq!(created.get(), Some(letter), "Enter creates from the card picked before");
    }
}

/// Selects the preset First and clicks Other with `button`, which keeps First and its details; then presses `key`.
fn after_click(button: fn(Pos2, bool) -> Event, key: Option<Key>) {
    let mut library = PresetLibrary::new();
    let mut first = DocumentOptions::default();
    first.size = PixelSize::new(300, 200);
    let mut other = first.clone();
    other.size = PixelSize::new(400, 100);
    library.add(&GroupPath::root(), "First", first.clone()).unwrap();
    library.add(&GroupPath::root(), "Other", other.clone()).unwrap();
    let options = Rc::new(RefCell::new(first.clone()));
    let created = Rc::new(RefCell::new(None));
    let made = created.clone();
    let shown = options.clone();
    let mut tab = "saved".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        let dialog =
            NewDocumentDialog::over(Bind::bound(&mut *shown.borrow_mut())).saved(Bind::bound(&mut library)).tab(Bind::bound(&mut tab)).show(ui);
        if let Some(result) = dialog.result {
            *made.borrow_mut() = Some(result.options.size);
        }
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let selected = |fixture: &Fixture, title: &str| {
        let tree = fixture.tree();
        tree.with_role(Role::LIST_ITEM)
            .into_iter()
            .any(|key| tree.name_of(key).is_some_and(|name| name.starts_with(title)) && tree.selected_of(key) == Some(true))
    };
    let first_at = fixture.texts().iter().find(|line| line.text == "First").expect("first preset").rect.center();
    fixture.click_at(first_at).idle(10);
    fixture.advance(1.0).settle();
    assert!(selected(&fixture, "First"));
    let at = fixture.texts().iter().find(|line| line.text == "Other").expect("other preset").rect.center();
    fixture.frame(vec![pointer::moved(at), button(at, true)]);
    fixture.frame(vec![button(at, false)]).idle(10);
    assert_eq!(options.borrow().size, first.size);
    assert!(selected(&fixture, "First"));
    assert!(!selected(&fixture, "Other"));
    assert!(fixture.tree().with_role(Role::MENU).is_empty());
    if key == Some(Key::ArrowDown) {
        fixture.key(Key::ArrowDown, Modifiers::SHIFT).idle(10);
        assert!(selected(&fixture, "First"));
        fixture.key(Key::Enter, Modifiers::NONE).idle(10);
        assert_eq!(*created.borrow(), Some(other.size));
        return;
    }
    if let Some(key) = key {
        fixture.key(key, Modifiers::NONE).idle(10);
        if key == Key::Enter {
            assert_eq!(*created.borrow(), Some(first.size));
        } else {
            assert!(!fixture.texts().iter().any(|line| line.text == "First"));
            assert!(fixture.texts().iter().any(|line| line.text == "Other"));
        }
        return;
    }
    // Keep the primary click outside the double-click interval of the secondary press.
    fixture.advance(1.0).settle();
    fixture.click_at(at).idle(10);
    assert_eq!(options.borrow().size, other.size);
    assert!(selected(&fixture, "Other"));
}
