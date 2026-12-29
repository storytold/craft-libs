//! The integration binary of craft-menu: every test is a registered trial.

#[cfg(target_os = "macos")]
mod appkit;
pub(crate) mod backstage;
pub(crate) mod bar;
mod custom_content;
mod customize;
mod disabled_reason;
mod driver;
pub(crate) mod from_items;
pub(crate) mod heading;
pub(crate) mod help;
mod key_names;
pub(crate) mod keytips;
pub(crate) mod language;
pub(crate) mod layout;
mod lazy_state;
pub(crate) mod memo;
pub(crate) mod mnemonic;
pub(crate) mod native;
pub(crate) mod ribbon;
pub(crate) mod ribbon_gallery;
mod sample;
pub(crate) mod shortcuts;
mod show_all;
pub(crate) mod theme;
pub(crate) mod title_bar;

craft_ui::registry!();

#[cfg(target_os = "macos")]
const APPKIT_CHILD: &str = "--craft-menu-appkit-child";

/// Run one [`appkit::Case`] in a process of its own: AppKit must own the process main thread, and a process has one
/// menu bar. The parent remains a normal filterable trial.
#[cfg(target_os = "macos")]
fn run_appkit(case: appkit::Case) {
    let status = std::process::Command::new(std::env::current_exe().expect("menu test executable"))
        .args([APPKIT_CHILD, case.arg()])
        .status()
        .expect("start AppKit test process");
    assert!(status.success(), "AppKit test process ({}) exited with {status}", case.arg());
}

#[cfg(target_os = "macos")]
#[craft_ui::testing::trial]
fn mac_appkit() {
    run_appkit(appkit::Case::MenuBar);
}

#[cfg(target_os = "macos")]
#[craft_ui::testing::trial]
fn mac_appkit_closed_menus_with_a_stale_state() {
    run_appkit(appkit::Case::Stale);
    run_appkit(appkit::Case::StaleUpdateWhileOpen);
}

fn main() {
    #[cfg(target_os = "macos")]
    if let [child, case] = std::env::args().skip(1).collect::<Vec<_>>().as_slice()
        && child == APPKIT_CHILD
    {
        return appkit::run(appkit::Case::of(case).expect("an AppKit test case"));
    }
    #[cfg(feature = "suite")]
    let registry = craft_ui::testing::Registry::of(&[register, craft_menu::testing::register]);
    #[cfg(not(feature = "suite"))]
    let registry = craft_ui::testing::Registry::of(&[register]);
    craft_ui::testing::run(module_path!(), env!("CARGO_PKG_NAME"), &registry);
}
