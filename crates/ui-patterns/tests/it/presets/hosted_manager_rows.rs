//! `HostedPresetManager::rows`: the host's rows bring their pictures to the manager's list, until names replace them.

use craft_ui::contract::Entry;
use craft_ui::dialog::{DialogHost, StackDialog};
use craft_ui::list::ThumbAspect;
use craft_ui::patterns::presets::{HostedPresetManager, PresetRow};
use craft_ui::primitives::FacePaint;
use craft_ui::testing::{Fixture, trial};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[trial]
fn the_hosts_rows_paint_their_pictures_until_names_replace_them() {
    let painted = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&painted);
    let face = FacePaint::new(1, move |_, _| {
        count.fetch_add(1, Ordering::Relaxed);
    });
    let mut manager = HostedPresetManager::new("Preset Manager", vec![Entry::new(1_u32, "Tools")], 1);
    manager.rows(vec![PresetRow::item(0, "Wide Crop", 0).preview_face(ThumbAspect::SQUARE, face), PresetRow::item(1, "Soft Pen", 0)]);
    assert_eq!(manager.json_fields().expect("the fields")["rows"], serde_json::json!(["Wide Crop", "Soft Pen"]));

    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(manager);
    let running = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| running.borrow_mut().run(ui));
    fixture.room(egui::vec2(900.0, 700.0)).idle(4);
    assert!(fixture.by_label("Wide Crop").is_some() && fixture.by_label("Soft Pen").is_some(), "both presets are listed");
    assert!(painted.load(Ordering::Relaxed) > 0, "the row paints the host's picture");

    host.borrow_mut().get_mut::<HostedPresetManager<u32>>().expect("the manager is open").names(vec!["Cone".to_owned()]);
    fixture.idle(4);
    assert!(fixture.by_label("Cone").is_some() && fixture.by_label("Wide Crop").is_none(), "names replace the rows");
}
