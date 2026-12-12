//! The file actions offered by the Black & White adjustment's preset gear.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_imaging::ui::adjust::{BlackWhiteEditor, BlackWhitePresetAction};
use craft_ui::contract::{PopupKind, Role};
use craft_ui::testing::{Fixture, trial};

fn click(fixture: &mut Fixture, label: &str) {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} control"));
    fixture.click(&target).settle();
}

#[trial]
fn black_white_preset_menu_reports_only_the_action_the_user_picks() {
    use BlackWhitePresetAction::{Delete, Load, Save};

    let actions = Rc::new(RefCell::new(Vec::new()));
    let deletable = Rc::new(Cell::new(false));
    let (seen, active) = (Rc::clone(&actions), Rc::clone(&deletable));
    let mut fixture = Fixture::new(move |ui| {
        if let Some(request) = BlackWhiteEditor::preset_options(ui, active.get()) {
            seen.borrow_mut().push(request);
        }
    });
    fixture.settle();
    let gear = fixture.by_label("Preset Options").expect("the preset options gear");
    assert_eq!(fixture.tree().role_of(gear.node), Some(Role::BUTTON));
    assert_eq!(fixture.tree().has_popup_of(gear.node), Some(PopupKind::Menu));
    assert_eq!(fixture.tree().expanded_of(gear.node), Some(false));
    fixture.click(&gear).settle();
    assert_eq!(fixture.tree().expanded_of(gear.node), Some(true));

    let items = fixture.by_role(Role::MENU_ITEM);
    let labels: Vec<_> = items.iter().filter_map(|item| fixture.tree().name_of(item.node)).collect();
    assert_eq!(labels, ["Save Preset", "Load Preset", "Delete Current Preset"]);
    let delete = fixture.by_label("Delete Current Preset").expect("the disabled Delete action");
    assert!(fixture.tree().is_disabled_key(delete.node));
    fixture.click(&delete).settle();
    assert!(actions.borrow().is_empty());

    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert_eq!(fixture.tree().expanded_of(gear.node), Some(false));
    deletable.set(true);
    for (label, expected) in [("Save Preset", Save), ("Load Preset", Load), ("Delete Current Preset", Delete)] {
        click(&mut fixture, "Preset Options");
        click(&mut fixture, label);
        assert_eq!(actions.borrow().last(), Some(&expected));
        assert_eq!(fixture.tree().expanded_of(gear.node), Some(false));
    }
    assert_eq!(*actions.borrow(), [Save, Load, Delete]);
}
