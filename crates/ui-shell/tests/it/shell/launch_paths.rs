//! The file arguments of a launch.

use craft_ui::shell::app::launch_paths;
use craft_ui::testing::trial;
use std::ffi::OsString;
use std::path::PathBuf;

#[trial]
fn launch_paths_are_the_arguments_that_are_not_options() {
    let args = ["-psn_0_1234", "a.crafttheme", "--flag", "dir/b.json"].map(OsString::from);
    assert_eq!(launch_paths(args), [PathBuf::from("a.crafttheme"), PathBuf::from("dir/b.json")]);
}
