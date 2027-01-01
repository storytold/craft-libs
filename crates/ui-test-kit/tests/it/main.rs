//! The kit's window driver gives focus, close requests and files to one child of several, gives each child its window
//! facts and tells which window came to the front last.

use craft_host::target::{Caps, Os, ShellInfo};
use craft_ui_contract::runtime::InstallSpec;
use craft_ui_contract::testing::windows::FakeSystem;
use craft_ui_test_kit::windows::Windows;
use egui::{Pos2, Rect, Vec2, ViewportBuilder, ViewportCommand, ViewportId, ViewportInfo, WindowLevel};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

/// What each of three children saw in a frame: (close requested, focused).
fn run(kit: &Windows) -> BTreeMap<&'static str, (bool, bool)> {
    let seen = RefCell::new(BTreeMap::new());
    kit.frame(Vec::new(), Vec::new(), |ui| {
        for name in ["a", "b", "c"] {
            ui.ctx().show_viewport_immediate(ViewportId::from_hash_of(name), ViewportBuilder::default(), |ui, _| {
                let (close, focused) = ui.ctx().input(|i| (i.viewport().close_requested(), i.viewport().focused == Some(true)));
                seen.borrow_mut().insert(name, (close, focused));
            });
        }
    });
    seen.into_inner()
}

/// Opens children from the root as `builders` say and returns the facts each window reports after.
fn open(kit: &Windows, builders: &[(&str, ViewportBuilder)]) -> Vec<ViewportInfo> {
    kit.frame(Vec::new(), Vec::new(), |ui| {
        for (name, builder) in builders {
            ui.ctx().show_viewport_immediate(ViewportId::from_hash_of(name), builder.clone(), |_, _| {});
        }
    });
    builders.iter().map(|(name, _)| kit.facts(ViewportId::from_hash_of(name))).collect()
}

#[test]
fn a_placed_transparent_root_child_keeps_scripted_geometry() {
    let kit = Windows::new();
    let child = ViewportId::from_hash_of("ordinary child");
    let builder = ViewportBuilder::default()
        .with_title("layer 5")
        .with_transparent(true)
        .with_active(false)
        .with_position(Pos2::new(5.0, 6.0))
        .with_inner_size(Vec2::new(70.0, 80.0));
    let given = Rect::from_min_size(Pos2::new(30.0, 40.0), Vec2::new(200.0, 100.0));
    let moved = Rect::from_min_size(Pos2::new(90.0, 60.0), Vec2::new(220.0, 160.0));
    for scripted in [given, moved] {
        kit.child_info(ViewportInfo { inner_rect: Some(scripted), outer_rect: Some(scripted), ..ViewportInfo::default() });
        let seen = RefCell::new(None);
        kit.frame(Vec::new(), Vec::new(), |ui| {
            ui.ctx().show_viewport_immediate(child, builder.clone(), |ui, _| {
                *seen.borrow_mut() = ui.ctx().input(|input| input.viewport().inner_rect);
            });
        });
        assert_eq!(seen.into_inner(), Some(scripted), "the child pass gets the scripted geometry");
        assert_eq!(kit.facts(child).inner_rect, Some(scripted), "the driver has the same scripted geometry");
    }
}

#[test]
fn refusing_a_child_removes_its_saved_stacking_and_focus() {
    for previously_open in [false, true] {
        let kit = Windows::new();
        let child = ViewportId::from_hash_of("raised child");
        let ordinary = ViewportId::from_hash_of("ordinary child");
        let window = ViewportBuilder::default().with_title("raised child").with_window_level(WindowLevel::AlwaysOnTop);
        if previously_open {
            open(&kit, &[("ordinary child", ViewportBuilder::default()), ("raised child", window.clone())]);
            kit.focus(child);
            assert!(kit.in_front(child, ordinary));
            assert_eq!(kit.facts(child).focused, Some(true));
        }
        kit.child_info(egui::ViewportInfo { focused: Some(true), ..Default::default() });
        kit.refuse(child);
        let out = kit.frame(Vec::new(), Vec::new(), |ui| {
            ui.ctx().show_viewport_immediate(ordinary, ViewportBuilder::default(), |_, _| {});
            let shown = ui.ctx().try_show_viewport_immediate(child, window.clone(), |_, _| panic!("the child was refused"));
            assert!(shown.is_none(), "the renderer refused the child");
        });
        assert_eq!(kit.refused_attempts(child), 1);
        assert!(out.builders.iter().any(|(id, _)| *id == child), "the request remains in egui's output");
        assert!(!kit.in_front(child, ordinary), "the refused child has no stacking state");
        assert_eq!(kit.facts(child).focused, Some(false), "the refused child holds no focus");
        assert_eq!(kit.facts(ordinary).focused, Some(true), "the other child keeps its scripted focus");
    }
}

/// A frame lists the windows, and the commands one pass sent them, in the order they opened, whatever the order of their
/// ids. A refused window comes last.
#[test]
fn a_frame_lists_its_windows_in_the_order_they_opened() {
    let kit = Windows::new();
    let mut ids = ["a", "b", "c", "d"].map(ViewportId::from_hash_of);
    ids.sort();
    let [refused, last, middle, first] = ids;
    kit.refuse(refused);
    let frame = |windows: &[ViewportId]| {
        kit.frame(Vec::new(), Vec::new(), |ui| {
            for window in windows {
                let _ = ui.ctx().try_show_viewport_immediate(*window, ViewportBuilder::default(), |_, _| {});
            }
            for window in windows.iter().chain([&ViewportId::ROOT]) {
                ui.ctx().send_viewport_cmd_to(*window, ViewportCommand::RequestCut);
            }
        })
    };
    frame(&[first]);
    let out = frame(&[refused, middle, last, first]);
    let opened = [ViewportId::ROOT, first, middle, last, refused];
    assert_eq!(out.builders.iter().map(|(id, _)| *id).collect::<Vec<_>>(), opened);
    let told: Vec<ViewportId> = out.commands.iter().filter(|(_, command)| *command == ViewportCommand::RequestCut).map(|(id, _)| *id).collect();
    assert_eq!(told, opened);
    // A window that closed and opens again comes after those that stayed open.
    frame(&[middle, last]);
    let out = frame(&[first, middle, last]);
    assert_eq!(out.builders.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [ViewportId::ROOT, middle, last, first]);
}

/// Files over a named child reach only that child, though another child's pass runs before its own.
#[test]
fn files_over_a_named_child_reach_only_it() {
    let kit = Windows::new();
    let seen = RefCell::new(BTreeMap::new());
    let hovered = vec![egui::HoveredFile::default()];
    kit.frame_with_files_over(Vec::new(), ViewportId::from_hash_of("b"), hovered, vec!["file.png".to_owned()], |ui| {
        let files = |ui: &egui::Ui| ui.ctx().input(|input| (input.raw.hovered_files.len(), input.raw.dropped_files.len()));
        seen.borrow_mut().insert("root", files(ui));
        for name in ["a", "b", "c"] {
            ui.ctx().show_viewport_immediate(ViewportId::from_hash_of(name), ViewportBuilder::default(), |ui, _| {
                seen.borrow_mut().insert(name, files(ui));
            });
        }
    });
    assert_eq!(seen.into_inner(), BTreeMap::from([("root", (0, 0)), ("a", (0, 0)), ("b", (1, 1)), ("c", (0, 0))]));
}

/// The window that came above the ordinary ones last is in front, and one that leaves their level is behind. One that comes
/// back to it is in front of the others, and windows raised by one pass's output have no order; on macOS each takes the
/// place it had there, and the focus brings one in front.
#[test]
fn the_window_raised_last_is_in_front() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let kit = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        let mac = os == Os::Mac;
        let top = || ViewportBuilder::default().with_always_on_top();
        let (a, b) = (ViewportId::from_hash_of("a"), ViewportId::from_hash_of("b"));
        let raise = |commands: &[(ViewportId, ViewportCommand)]| {
            kit.frame(Vec::new(), Vec::new(), |ui| {
                for (name, builder) in [("a", top()), ("b", top())] {
                    ui.ctx().show_viewport_immediate(ViewportId::from_hash_of(name), builder, |_, _| {});
                }
                for (window, command) in commands {
                    ui.ctx().send_viewport_cmd_to(*window, command.clone());
                }
            });
            (kit.in_front(a, b), kit.in_front(b, a))
        };
        let set_level = |window, level| (window, ViewportCommand::WindowLevel(level));
        let normal = |window| set_level(window, WindowLevel::Normal);
        let topmost = |window| set_level(window, WindowLevel::AlwaysOnTop);
        assert_eq!(raise(&[]), (false, true), "{os:?}: b opened last");
        assert!(!kit.in_front(b, ViewportId::from_hash_of("absent")), "{os:?}: an absent window has no stack order");
        assert_eq!(raise(&[topmost(a)]), (false, true), "{os:?}: repeating the current level keeps the order");
        assert_eq!(raise(&[(a, ViewportCommand::Visible(true))]), (false, true), "{os:?}: repeating current visibility keeps the order");
        assert_eq!(raise(&[normal(a), topmost(a)]), (!mac, mac), "{os:?}: a left and rejoined the level");
        assert_eq!(raise(&[normal(a)]), (false, true), "{os:?}: a left the level");
        assert_eq!(raise(&[topmost(a), normal(b), topmost(b)]), (false, mac), "{os:?}: one output raises both");
        kit.focus(a);
        assert_eq!(raise(&[]), (true, false), "{os:?}: a has the focus");
    }
}

#[test]
fn showing_a_normal_window_leaves_it_behind_a_topmost_window() {
    let kit = Windows::new();
    let (palette, child) = (ViewportId::from_hash_of("palette"), ViewportId::from_hash_of("child"));
    let frame = |command: Option<ViewportCommand>| {
        kit.frame(Vec::new(), Vec::new(), |ui| {
            ui.ctx().show_viewport_immediate(palette, ViewportBuilder::default().with_always_on_top(), |_, _| {});
            ui.ctx().show_viewport_immediate(child, ViewportBuilder::default().with_visible(false), |_, _| {});
            if let Some(command) = command.clone() {
                ui.ctx().send_viewport_cmd_to(child, command);
            }
        });
    };
    frame(None);
    frame(Some(ViewportCommand::Visible(true)));
    assert!(kit.in_front(palette, child), "the visible normal child stays behind the palette");
    frame(Some(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop)));
    assert!(kit.in_front(child, palette), "the child was already visible when it rose to the palette's level");
}

/// Two ordinary windows stand in the order they came in, and the focus or a trip through the topmost level brings one in
/// front. Of two windows sent to the bottom, the one sent last is behind.
#[test]
fn windows_at_one_level_stand_in_the_order_they_came_in() {
    let kit = Windows::new();
    let (a, b) = (ViewportId::from_hash_of("a"), ViewportId::from_hash_of("b"));
    let order = |commands: &[(ViewportId, WindowLevel)]| {
        kit.frame(Vec::new(), Vec::new(), |ui| {
            for window in [a, b] {
                ui.ctx().show_viewport_immediate(window, ViewportBuilder::default(), |_, _| {});
            }
            for (window, level) in commands {
                ui.ctx().send_viewport_cmd_to(*window, ViewportCommand::WindowLevel(*level));
            }
        });
        (kit.in_front(a, b), kit.in_front(b, a))
    };
    assert_eq!(order(&[]), (false, true), "b opened last");
    assert_eq!(order(&[(a, WindowLevel::AlwaysOnTop), (a, WindowLevel::Normal)]), (true, false), "a came back from the topmost level");
    kit.focus(b);
    assert_eq!(order(&[]), (false, true), "b has the focus");
    order(&[(a, WindowLevel::AlwaysOnBottom)]);
    assert_eq!(order(&[(b, WindowLevel::AlwaysOnBottom)]), (true, false), "b went to the bottom last");
    kit.focus(b);
    assert_eq!(order(&[]), (false, true), "b has the focus at the bottom level");
}

#[test]
fn changing_a_hidden_windows_level_does_not_raise_it_until_it_shows() {
    let kit = Windows::new();
    let (palette, child) = (ViewportId::from_hash_of("palette"), ViewportId::from_hash_of("child"));
    let frame = |command: Option<ViewportCommand>| {
        kit.frame(Vec::new(), Vec::new(), |ui| {
            ui.ctx().show_viewport_immediate(palette, ViewportBuilder::default().with_always_on_top(), |_, _| {});
            ui.ctx().show_viewport_immediate(child, ViewportBuilder::default().with_visible(false), |_, _| {});
            if let Some(command) = command.clone() {
                ui.ctx().send_viewport_cmd_to(child, command);
            }
        });
    };
    frame(Some(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop)));
    assert!(kit.in_front(palette, child), "the topmost child is still hidden");
    frame(Some(ViewportCommand::Visible(true)));
    assert!(kit.in_front(child, palette), "the now visible topmost child came to the front");
    frame(Some(ViewportCommand::Visible(false)));
    assert!(kit.in_front(palette, child), "hiding the child removes it from the stack");
}

#[test]
fn one_of_three_children_gets_the_close_and_the_focus() {
    let kit = Windows::new();
    let (a, b, c) = (ViewportId::from_hash_of("a"), ViewportId::from_hash_of("b"), ViewportId::from_hash_of("c"));
    run(&kit);
    kit.focus(b);
    kit.close(b);
    let seen = run(&kit);
    assert!(seen["b"].0 && !seen["a"].0 && !seen["c"].0, "only b is asked to close");
    assert!(seen["b"].1 && !seen["a"].1 && !seen["c"].1, "only b is focused");
    assert!(!run(&kit)["b"].0, "a close request comes once");
    kit.focus(c);
    let seen = run(&kit);
    assert!(seen["c"].1 && !seen["b"].1 && !seen["a"].1);
    assert_eq!(kit.facts(a).focused, Some(false));
    let scale = kit.facts(a).native_pixels_per_point;
    kit.child_info(ViewportInfo { native_pixels_per_point: Some(3.0), ..ViewportInfo::default() });
    assert_ne!(kit.facts(a).native_pixels_per_point, scale, "the shared facts still reach a child after a focus");
    assert_eq!(kit.facts(c).focused, Some(true), "and the focus outlasts them");
}

/// Facts given to a nested child before it opens are the ones it reports from then on, not those of its builder.
#[test]
fn facts_given_before_a_nested_child_opens_stay_its_own() {
    let kit = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Linux).caps(Caps::native(Os::Linux)), Arc::new(FakeSystem::new())));
    let (parent, nested) = (ViewportId::from_hash_of("parent"), ViewportId::from_hash_of("nested"));
    let given = Rect::from_min_size(Pos2::new(30.0, 40.0), Vec2::new(200.0, 100.0));
    kit.own_info(nested, ViewportInfo { inner_rect: Some(given), outer_rect: Some(given), ..ViewportInfo::default() });
    for frame in 0..3 {
        kit.frame(Vec::new(), Vec::new(), |ui| {
            ui.ctx().show_viewport_immediate(parent, ViewportBuilder::default(), |ui, _| {
                let builder = ViewportBuilder::default().with_position(Pos2::new(5.0, 6.0)).with_inner_size(Vec2::new(70.0, 80.0));
                ui.ctx().show_viewport_immediate(nested, builder, |_, _| {});
            });
        });
        let read = [(); 2].map(|()| kit.facts(nested).inner_rect);
        assert_eq!(read, [Some(given); 2], "frame {frame}");
    }
}
