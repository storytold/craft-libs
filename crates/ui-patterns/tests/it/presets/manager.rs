//! `PresetManager`: the host hears of every kind the kind select moves to, also the one that Escape puts back.

use craft_ui::contract::{Bind, Entry, Role};
use craft_ui::patterns::presets::{PresetFns, PresetManager, PresetRow, PresetSource};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use std::cell::Cell;
use std::rc::Rc;

/// One preset per kind, named after it.
fn rows(kind: &u32, _: &Env) -> Vec<PresetRow<u32>> {
    let name = if *kind == 0 { "Soft Round" } else { "Star" };
    vec![PresetRow::item(*kind, name, 0)]
}

#[trial]
fn escape_after_previewing_a_kind_reports_the_kind_it_puts_back() {
    let host = Rc::new(Cell::new(0u32));
    let held = host.clone();
    let mut kind = 0u32;
    let mut open = true;
    let mut fixture = Fixture::new(move |ui| {
        let kinds = [Entry::new(0u32, "Brushes"), Entry::new(1u32, "Shapes")];
        let source = PresetSource::new(held.get(), PresetFns::new(rows));
        let out = PresetManager::new("Preset Manager", &kinds, Bind::bound(&mut kind), &source).opened(Bind::bound(&mut open)).show(ui);
        if let Some(taken) = out.taken.kind {
            held.set(taken);
        }
    });
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().expect("the kind select").rect;
    fixture.click_at(field.center()).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(host.get(), 1, "the host follows the preview");

    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(host.get(), 0, "the host hears that the first kind is back");
    assert!(fixture.by_label("Soft Round").is_some(), "the list shows the first kind's presets");
}
