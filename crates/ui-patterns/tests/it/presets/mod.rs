//! The data and rules of the presets family.

pub(crate) mod browser;
pub(crate) mod hosted_manager_rows;
pub(crate) mod manager;
pub(crate) mod manager_automation;
pub(crate) mod manager_edit_buttons;
pub(crate) mod manager_menu;
pub(crate) mod manager_rows;
pub(crate) mod manager_selection;
pub(crate) mod model;
pub(crate) mod named;
pub(crate) mod picker;

use craft_ui::dialog::DialogHost;
use craft_ui::patterns::presets::HostedPresetManager;
use craft_ui::testing::Fixture;
use std::cell::RefCell;
use std::rc::Rc;

/// Runs `f` on the manager that `host` shows.
fn with<R>(host: &Rc<RefCell<DialogHost>>, f: impl FnOnce(&mut HostedPresetManager<u32>) -> R) -> R {
    f(host.borrow_mut().get_mut::<HostedPresetManager<u32>>().expect("the manager is open"))
}

/// Clicks the control or row labelled `label`.
fn press(fixture: &mut Fixture, label: &str) {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.click(&target).idle(4);
}
