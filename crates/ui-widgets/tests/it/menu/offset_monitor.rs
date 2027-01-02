//! A bar's menu opens under its title on a monitor that is not at the origin of the desktop (#11932).

use craft_host::target::{Backend, Caps, Os, ShellInfo};
use craft_ui::contract::Show as _;
use craft_ui::menu::MenuItem;
use craft_ui::menu::bar::{MenuBar, MenuTitle};
use craft_ui::runtime::InstallSpec;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_ui_test_kit::windows::{Out, Windows};
use egui::{Event, Pos2, Rect, Vec2, ViewportId, ViewportInfo};
use std::sync::Arc;

/// A monitor's corner and size in desktop pixels.
type MonitorArea = ([i32; 2], [u32; 2]);

/// A portrait monitor at the desktop's origin.
const PORTRAIT: MonitorArea = ([0, 0], [450, 800]);
/// The monitor that shows the window, right of the portrait one and lower.
const LANDSCAPE: MonitorArea = ([450, 262], [820, 640]);
/// The size of the test window.
const WINDOW: Vec2 = Vec2::new(800.0, 600.0);

fn frame(windows: &Windows, events: Vec<Event>) -> Out {
    windows.frame(events, vec![], |ui| {
        let file = MenuTitle::new("File", |ui| {
            MenuItem::new("New").show(ui);
        });
        MenuBar::new("Main menu", vec![file]).in_view(true).show(ui);
    })
}

fn text_at(out: &Out, name: &str) -> Option<Pos2> {
    out.shapes.iter().filter(|(id, _)| *id == ViewportId::ROOT).flat_map(|(_, shapes)| shapes).find_map(|shape| match shape {
        egui::Shape::Text(text) if text.galley.text() == name => Some(text.pos),
        _ => None,
    })
}

/// How far the first row of File opens from its title, in a window at `corner` on [`LANDSCAPE`].
fn row_from_title(corner: Pos2, maximized: bool, areas: &[MonitorArea]) -> Vec2 {
    let system = FakeSystem::new();
    system.set_monitor_areas(areas.to_vec());
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::X11).caps(Caps::native(Os::Linux));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(system)));
    windows.root_info(ViewportInfo {
        focused: Some(true),
        maximized: Some(maximized),
        inner_rect: Some(Rect::from_min_size(corner, WINDOW)),
        monitor_size: Some(Vec2::new(LANDSCAPE.1[0] as f32, LANDSCAPE.1[1] as f32)),
        ..ViewportInfo::default()
    });
    (0..4).for_each(|_| drop(frame(&windows, vec![])));
    let title = text_at(&frame(&windows, vec![]), "File").expect("the bar shows File");
    let inside = title + Vec2::splat(4.0);
    frame(&windows, vec![moved(inside)]);
    frame(&windows, vec![press(inside)]);
    frame(&windows, vec![release(inside)]);
    let out = (0..10).map(|_| frame(&windows, vec![])).last().expect("ten frames ran");
    text_at(&out, "New").expect("File is open") - title
}

#[trial]
fn a_menu_opens_under_its_title_on_a_monitor_away_from_the_origin() {
    let at_origin = row_from_title(Pos2::ZERO, false, &[]);
    let told = [PORTRAIT, LANDSCAPE];
    let corner = Pos2::new(460.0, 290.0);
    assert_eq!(row_from_title(corner, false, &told), at_origin, "a window on a monitor whose place the system tells");
    assert_eq!(row_from_title(corner, true, &told), at_origin, "the same window maximized");
    assert_eq!(row_from_title(corner, true, &[]), at_origin, "a maximized window where the system tells no place");
}
