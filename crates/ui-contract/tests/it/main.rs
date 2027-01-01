//! The integration binary of craft-ui-contract: every test is a registered trial. The package craft-ui-contract-tests
//! builds it.

// The test files name the library as `craft_ui`, as the crates that use it do.
extern crate craft_ui_contract as craft_ui;

pub(crate) mod access;
pub(crate) mod body;
pub(crate) mod canvas;
pub(crate) mod collection;
pub(crate) mod content_inset;
pub(crate) mod contract;
pub(crate) mod drag;
pub(crate) mod egui_surface;
pub(crate) mod fonts;
pub(crate) mod free_layout_selection;
pub(crate) mod icon_ids;
pub(crate) mod keys_consumed;
pub(crate) mod layout;
pub(crate) mod motion;
pub(crate) mod paint;

pub(crate) mod runtime;

pub(crate) mod story_command_subsets;
pub(crate) mod style;
pub(crate) mod text;
pub(crate) mod textures;
pub(crate) mod view_scale;

craft_ui::registry!();

/// The package that compiles this file is not the one whose library trials and suite it runs.
#[craft_ui::testing::trial]
fn the_binary_runs_the_librarys_trials_and_suite() {
    let output = std::process::Command::new(std::env::current_exe().unwrap()).arg("--list").output().unwrap();
    let names = String::from_utf8(output.stdout).unwrap();
    for start in ["contract::memo_view::", "suite::craft_ui_contract::"] {
        assert!(names.lines().any(|name| name.starts_with(start)), "no trial of the library starts with {start}");
    }
}

fn main() {
    craft_ui::testing::run(
        module_path!(),
        // The suite runs over the types and stories of this package's library, not over those of the package of the tests.
        "craft-ui-contract",
        &craft_ui::testing::Registry::of(&[
            register,
            craft_ui::testing::register,
            craft_ui_test_kit::testing::register,
            contract::visited_type::register_fixture,
        ]),
    );
}
