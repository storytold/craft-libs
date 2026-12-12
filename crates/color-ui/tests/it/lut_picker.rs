//! Load 3D LUT… asks the host's file service for a LUT when its row is clicked in the open list.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_color_ui::ui::{LutChoice, LutPicker};
use craft_host::{AppInfo, Host, ScriptedFiles};
use craft_ui::contract::{Bind, Show};
use craft_ui::testing::{Fixture, trial};
use egui::vec2;

/// A mouse click on a row reaches the picker as a set, not a commit: the click must still ask for the file, and
/// leave the choice as it was.
#[trial]
fn clicking_load_3d_lut_asks_for_the_file() {
    let files = Arc::new(ScriptedFiles::held());
    let value = Rc::new(RefCell::new(LutChoice::None));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LutPicker::new(Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    fixture.host(Arc::new(Host::builder(AppInfo { id: "test", name: "Test", version: "1.0" }).files(files.clone()).build()));
    fixture.room(vec2(400.0, 300.0)).settle();
    assert!(files.requests().is_empty(), "nothing is asked before the click");

    let select = fixture.by_label("3D LUT File").expect("the select");
    fixture.click(&select);
    let row = fixture.by_label("Load 3D LUT…").expect("the open list has the Load row");
    fixture.click(&row);
    fixture.settle().idle(2);

    let requests = files.requests();
    assert_eq!(requests.len(), 1, "one click, one request");
    assert_eq!(requests[0].purpose, "lut");
    assert_eq!(*value.borrow(), LutChoice::None, "the choice stays until the app embeds the LUT");
}
