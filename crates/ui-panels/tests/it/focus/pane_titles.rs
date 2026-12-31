//! The title F6 announces as it enters a floating group that shows in an OS window of its own.

use craft_host::target::{Backend, Caps, Os, ShellInfo};
use craft_ui::buttons::Button;
use craft_ui::contract::Show as _;
use craft_ui::docking::FloatingGroup;
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::frame::take_output;
use craft_ui::runtime::windows::{WindowHost, WindowSpec};
use craft_ui::testing::input::key_press;
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_ui_test_kit::windows::Windows;
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2, ViewportId, ViewportInfo};
use std::cell::Cell;
use std::sync::Arc;

/// The windows of an app on a desktop that places its windows, with a palette window beside the main one.
fn desktop() -> Windows {
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::X11).caps(Caps::native(Os::Linux));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let main = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)));
    windows.root_info(ViewportInfo { focused: Some(false), inner_rect: main, ..ViewportInfo::default() });
    let palette = Some(Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(300.0, 240.0)));
    windows.child_info(ViewportInfo { focused: Some(true), inner_rect: palette, outer_rect: palette, ..ViewportInfo::default() });
    windows
}

/// What F6 announces in the window that `show` sets, which is not the main one.
fn f6_says(windows: &Windows, window: &Cell<ViewportId>, mut show: impl FnMut(&mut Ui)) -> Vec<String> {
    for _ in 0..4 {
        windows.frame(vec![], vec![], &mut show);
    }
    assert_ne!(window.get(), ViewportId::ROOT, "the group shows in a window of its own");
    windows.focus(window.get());
    windows.frame(vec![], vec![], &mut show);
    take_output(&windows.ctx);
    windows.send(window.get(), vec![key_press(Key::F6, Modifiers::NONE)]);
    windows.frame(vec![], vec![], &mut show);
    take_output(&windows.ctx).announcements
}

fn rect() -> Rect {
    Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(300.0, 240.0))
}

#[trial]
fn f6_announces_the_title_of_a_floating_group_in_an_os_window() {
    let windows = desktop();
    let window = Cell::new(ViewportId::ROOT);
    let said = f6_says(&windows, &window, |ui| {
        FloatingGroup::new("Native Tools", rect()).native(WindowSpec::tool()).show_group(ui, |ui, _| {
            window.set(WindowHost::of(ui.ctx()).current());
            Button::new("Native").show(ui);
        });
    });
    assert_eq!(said, ["Native Tools"]);
}

/// A layer opened in a palette window shows in a popup window of its own.
#[trial]
fn f6_announces_the_title_of_a_floating_group_opened_in_a_palette_window() {
    let windows = desktop();
    let (palette, window) = (Cell::new(ViewportId::ROOT), Cell::new(ViewportId::ROOT));
    let said = f6_says(&windows, &window, |ui| {
        FloatingGroup::new("Native Tools", rect()).native(WindowSpec::tool()).show_group(ui, |ui, _| {
            palette.set(WindowHost::of(ui.ctx()).current());
            Button::new("Native").show(ui);
            FloatingGroup::new("Inner Tools", rect()).show_group(ui, |ui, _| {
                window.set(WindowHost::of(ui.ctx()).current());
                Button::new("Inner").show(ui);
            });
        });
    });
    assert_ne!(window.get(), palette.get(), "the inner group has a window of its own");
    assert_eq!(said, ["Inner Tools"]);
}
