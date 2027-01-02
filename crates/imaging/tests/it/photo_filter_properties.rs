//! Photo Filter in the Properties panel: its captions with a colon, the preset select reaching the row's end, the
//! "%" after the Density field and the swatch's colour picker title; the dialog keeps its own words and look.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_imaging::ui::adjust::{AdjustContext, PhotoFilter, PhotoFilterEditor, PhotoFilterPreset};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, vec2};

/// A colour that is no preset, so the editor opens on Color with its swatch enabled.
fn custom() -> PhotoFilter {
    PhotoFilter::new(Srgba::rgb(0.2, 0.4, 0.6), 25.0, true)
}

/// The editor in `context` over `value`, keeping the title of each colour request it files.
fn rig(context: AdjustContext, value: PhotoFilter) -> (Fixture, Rc<RefCell<Vec<Option<String>>>>) {
    let titles = Rc::new(RefCell::new(Vec::new()));
    let filed = Rc::clone(&titles);
    let held = Rc::new(RefCell::new(value));
    let mut fixture = Fixture::new(move |ui| {
        let out = PhotoFilterEditor::new("Photo Filter", Bind::bound(&mut *held.borrow_mut())).context(context).show(ui);
        if let Some(request) = out.pick_color {
            filed.borrow_mut().push(request.title.map(|title| title.as_str().to_owned()));
        }
    });
    fixture.room(vec2(320.0, 400.0)).settle();
    (fixture, titles)
}

/// Two arrow keys in one pass that leave the closed preset list and come back to its preset keep every digit of the stored
/// color, which the preset's own color rounds.
#[trial]
fn arrow_keys_back_to_the_preset_in_one_pass_keep_the_stored_color() {
    let preset = PhotoFilterPreset::WarmingLba.color();
    let start = PhotoFilter::new(Srgba { r: preset.r - 0.0003, ..preset }, 25.0, true);
    let held = Rc::new(RefCell::new(start));
    let shown = Rc::clone(&held);
    let mut fixture = Fixture::new(move |ui| {
        let _ = PhotoFilterEditor::new("Photo Filter", Bind::bound(&mut *shown.borrow_mut())).context(AdjustContext::properties(false)).show(ui);
    });
    fixture.room(vec2(320.0, 400.0)).settle();
    let list = fixture.by_role(Role::COMBO_BOX)[0];
    fixture.click(&list).key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*held.borrow(), start, "opening and closing the list changes nothing");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_ne!(held.borrow().color, start.color, "an arrow key in the closed list applies the next preset");
    *held.borrow_mut() = start;
    fixture.settle();
    fixture.frame(vec![key_press(Key::ArrowDown, Modifiers::NONE), key_press(Key::ArrowUp, Modifiers::NONE)]).settle();
    assert_eq!(*held.borrow(), start);
}

/// The node of `role` named `name`.
fn control(fixture: &Fixture, role: Role, name: &str) -> Option<Target> {
    fixture.by_role(role).into_iter().find(|part| fixture.tree().name_of(part.node) == Some(name))
}

/// The Properties panel names its radios, its select and its Density field with a colon; the dialog keeps the words
/// without one.
#[trial]
fn properties_captions_end_in_a_colon_and_the_dialog_keeps_its_words() {
    let (panel, _) = rig(AdjustContext::properties(false), PhotoFilter::default());
    let (dialog, _) = rig(AdjustContext::dialog(false), PhotoFilter::default());
    for (role, name) in
        [(Role::RADIO_BUTTON, "Filter:"), (Role::RADIO_BUTTON, "Color:"), (Role::COMBO_BOX, "Filter:"), (Role::SPIN_BUTTON, "Density:")]
    {
        assert!(control(&panel, role, name).is_some(), "the panel's {role:?} is named {name}");
        assert!(control(&dialog, role, name).is_none(), "the dialog's {role:?} is not named {name}");
    }
    for (role, name) in [(Role::RADIO_BUTTON, "Filter"), (Role::COMBO_BOX, "Filter"), (Role::SPIN_BUTTON, "Density")] {
        assert!(control(&dialog, role, name).is_some(), "the dialog's {role:?} keeps the name {name}");
    }
}

/// In the panel the preset select reaches further along its row than the dialog's content-wide select, in the same
/// room.
#[trial]
fn the_properties_preset_select_reaches_the_rows_end() {
    let (panel, _) = rig(AdjustContext::properties(false), PhotoFilter::default());
    let (dialog, _) = rig(AdjustContext::dialog(false), PhotoFilter::default());
    let panel_select = control(&panel, Role::COMBO_BOX, "Filter:").expect("the panel's preset select");
    let dialog_select = control(&dialog, Role::COMBO_BOX, "Filter").expect("the dialog's preset select");
    assert!(panel_select.rect.max.x > dialog_select.rect.max.x, "the panel's select ends further along the row");
}

/// In the panel "%" stands after the Density field and not inside it; the dialog writes it inside the field.
#[trial]
fn the_properties_density_writes_its_percent_after_the_field() {
    let (panel, _) = rig(AdjustContext::properties(false), PhotoFilter::default());
    let field = control(&panel, Role::SPIN_BUTTON, "Density:").expect("the panel's Density field");
    let texts = panel.texts();
    assert!(
        !texts.iter().any(|run| field.rect.contains(run.rect.center()) && run.text.contains('%')),
        "the panel's Density field draws no percent sign"
    );
    assert!(
        texts.iter().any(|run| run.text == "%"
            && run.rect.min.x >= field.rect.max.x
            && run.rect.center().y > field.rect.min.y
            && run.rect.center().y < field.rect.max.y),
        "the percent sign stands after the field, on its line"
    );

    let (dialog, _) = rig(AdjustContext::dialog(false), PhotoFilter::default());
    let field = control(&dialog, Role::SPIN_BUTTON, "Density").expect("the dialog's Density field");
    assert!(
        dialog.texts().iter().any(|run| field.rect.contains(run.rect.center()) && run.text.contains('%')),
        "the dialog's Density field keeps its percent sign inside"
    );
}

/// The panel's swatch asks for a colour picker titled "Photo Filter Color"; the dialog's keeps "Filter Color".
#[trial]
fn the_properties_swatch_titles_its_color_picker_after_the_adjustment() {
    for (context, title) in [(AdjustContext::properties(false), "Photo Filter Color"), (AdjustContext::dialog(false), "Filter Color")] {
        let (mut fixture, titles) = rig(context, custom());
        let swatch = fixture.by_label(title).unwrap_or_else(|| panic!("the swatch named {title}"));
        fixture.click(&swatch).settle();
        assert_eq!(titles.borrow().last().cloned().flatten().as_deref(), Some(title), "the colour picker is titled {title}");
    }
}

/// A Density edit is named "Density" in both contexts, whatever the caption reads, and the panel's field reports its
/// percent with the value as the dialog's does.
#[trial]
fn a_properties_density_edit_keeps_the_shared_name_and_the_field_reports_its_percent() {
    let mut reported = Vec::new();
    for (context, caption) in [(AdjustContext::properties(false), "Density:"), (AdjustContext::dialog(false), "Density")] {
        let names = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&names);
        let held = Rc::new(RefCell::new(PhotoFilter::default()));
        let mut fixture = Fixture::new(move |ui| {
            let out = PhotoFilterEditor::new("Photo Filter", Bind::bound(&mut *held.borrow_mut())).context(context).show(ui);
            for event in &out.edit.events {
                if let EditEvent::Begin { label, .. } | EditEvent::Set { label, .. } = event {
                    seen.borrow_mut().push(label.to_string());
                }
            }
        });
        fixture.room(vec2(320.0, 400.0)).settle();
        let field = control(&fixture, Role::SPIN_BUTTON, caption).expect("the Density field");
        reported.push(fixture.tree().value_of(field.node).map(str::to_owned));
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("40").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*names.borrow(), ["Density"], "the edit of the field captioned {caption} is named Density");
    }
    assert_eq!(reported[0], reported[1], "the panel's field reports the value and unit the dialog's does");
}
