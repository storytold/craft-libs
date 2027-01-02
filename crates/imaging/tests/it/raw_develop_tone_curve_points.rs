//! RAW Develop's point curve in the control column: it takes the 20 points its settings accept, and no more
//! (photocraft#28759).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_host::{AppInfo, Host};
use craft_imaging::raw::RawDevelopSettings;
use craft_imaging::ui::raw_develop::RawDevelopPanel;
use craft_ui::contract::Bind;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};

/// A host whose numbers read as the region `en-US` writes them, so the names of the points ("Point 10 of 19") do not
/// depend on the machine's own region.
fn host() -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("en-US"));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// A rising curve of `count` points, 13 levels apart.
fn rising(count: usize) -> Vec<[f32; 2]> {
    (0..count).map(|i| [(i * 13) as f32; 2]).collect()
}

/// The control column over settings with the point curve `curve`, its Curve section open, and the settings it edits.
fn panel(curve: Vec<[f32; 2]>) -> (Fixture, Rc<RefCell<RawDevelopSettings>>) {
    let settings = Rc::new(RefCell::new(RawDevelopSettings { point_curve: curve, ..Default::default() }));
    let held = Rc::clone(&settings);
    let mut fixture = Fixture::new(move |ui| {
        RawDevelopPanel::new(Bind::bound(&mut *held.borrow_mut())).show(ui);
    });
    // High enough for the Light section and the opened Curve section under it.
    fixture.host(host()).room(vec2(420.0, 1200.0)).settle();
    let tree = fixture.tree();
    let section = fixture.by_role(Role::BUTTON).into_iter().find(|part| tree.name_of(part.node) == Some("Curve")).expect("the Curve section");
    fixture.click(&section).settle();
    (fixture, settings)
}

/// Insert pressed with the point named `point` selected: it adds a point halfway to the next one, where the curve
/// has room for it.
fn insert_after(fixture: &mut Fixture, point: &str) {
    let point = fixture.by_label(point).unwrap_or_else(|| panic!("the curve shows {point}"));
    fixture.click(&point).key(Key::Insert, Modifiers::NONE).settle();
}

/// The reference application takes curves of 2 to 20 points and no 21st.
///
/// Over a second in a debug build: the trial runs about thirty passes (the first layout, opening the Curve section and
/// the two inserts), and most of them lay out the whole control column with the curve editor open.
#[trial]
fn the_curve_takes_a_twentieth_point_in_the_window_and_no_twenty_first() {
    let (mut fixture, settings) = panel(rising(19));

    insert_after(&mut fixture, "Point 10 of 19");
    let full = settings.borrow().point_curve.clone();
    assert_eq!(full.len(), 20, "a curve of 19 points takes one more: {full:?}");
    assert_eq!(settings.borrow().validate(), Ok(()), "and the settings accept the curve the window made");

    insert_after(&mut fixture, "Point 2 of 20");
    assert_eq!(settings.borrow().point_curve, full, "a curve of 20 points takes no more");
}
