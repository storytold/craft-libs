//! `runtime::windows`: the input hook per viewport, window info per viewport, the press release after an OS resize
//! (H4), the raise of a modal's window and the keyboard it takes from a window it blocks, the mount of a full-window
//! container (in a window of its own, or in a full-screen or Wayland-maximized main window), the size of a
//! content-sized window, the app id of child windows, a palette's level under a modal and its visibility while the main
//! window is minimized, injected keys across a focus loss, non-finite injected points, a repeated injected press, the
//! window that has the keys, a wheel with no known pointer, what a layer in a popup window keeps while it is open, that
//! it closes after its timeout, the placement of a minimized window, the placement in zoom-1 points through changes of
//! zoom and starts and without a position, the root frame decided again, a held close, `act`, a hosted window's
//! Control-click and window-input policy, and the shown windows under a desktop point.

use craft_behavior::placement::Placement;
use craft_behavior::{Cursor, CursorIcon, PointerButton, Sense};
use craft_host::target::{Backend, Caps, Os, ShellInfo, WindowChrome, WindowInfo, WindowKind};
use craft_keymap::{Key, Mods};
use craft_ui::contract::overlay::Dismiss;
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Container, ContainerProps, Cx, Mount, Overlay, Props as _, Role, Scroll, Show as _, ShowContainer as _,
};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::env::{RootEnv, Scale};
use craft_ui::runtime::focus::FocusPolicy;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::runtime::windows::{WindowHost, WindowLevel, WindowSpec};
use craft_ui::style::StyleCx;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{moved, press, release, wheel};
use craft_ui::testing::windows::{FakeSystem, NoWindows};
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use craft_ui_test_kit::windows::{FilesOver, Out, Windows};
use craft_window::policy::{Decision, Desktop, DesktopKind, Frame, MacInset, Runtime, TitleBarPref};
use craft_window::restore::Store;
use egui::{Event, Pos2, Rect, Response, UserAttentionType, Vec2, ViewportBuilder, ViewportCommand, ViewportEvent, ViewportId, ViewportInfo};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

fn child() -> ViewportId {
    ViewportId::from_hash_of("child")
}

/// A modal layer with a fixed body.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Modal {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Modal {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ModalStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Modal {}

/// H4: where the OS resizes undecorated windows, such a window never gets the button release, so the input hook
/// releases the press when the window's size changes under it. A decorated window keeps its press through the same
/// size change, and so does an undecorated window on a platform that delivers the release itself. A plain Alt tap
/// after a released press is a tap, and one during a kept press is not.
#[trial]
fn a_press_is_released_after_an_os_resize_of_an_undecorated_window() {
    use craft_ui::runtime::keys::{claim_alt_tap, take_alt_tap};
    use craft_ui::testing::focus::named_id;

    let cases =
        [(Os::Windows, WindowChrome::Integrated, true), (Os::Windows, WindowChrome::Native, false), (Os::Linux, WindowChrome::Integrated, false)];
    for (os, chrome, released) in cases {
        let shell = ShellInfo::default().os(os).caps(Caps::native(os)).window(WindowInfo::new(WindowKind::Main).chrome(chrome));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(NoWindows)));
        let down = Cell::new(false);
        let taps = Cell::new(0);
        let tool = named_id("resize Alt tool");
        let sized =
            |width: f32| ViewportInfo { inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 600.0))), ..ViewportInfo::default() };
        let frame = |events: Vec<Event>| {
            windows.frame(events, vec![], |ui| {
                down.set(ui.ctx().input(|input| input.pointer.any_down()));
                taps.set(taps.get() + usize::from(take_alt_tap(ui.ctx(), tool)));
                claim_alt_tap(ui.ctx(), tool);
            });
        };
        windows.root_info(sized(800.0));
        frame(vec![]);
        frame(vec![moved(Pos2::new(20.0, 20.0))]);
        frame(vec![press(Pos2::new(20.0, 20.0))]);
        assert!(down.get(), "the press is down");
        windows.root_info(sized(812.0));
        frame(vec![]);
        frame(vec![]);
        assert_eq!(!down.get(), released, "{os:?} {chrome:?}: the press after the OS resize");
        frame(vec![Event::ModifiersChanged(egui::Modifiers::ALT)]);
        frame(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
        frame(vec![]);
        assert_eq!(taps.get() > 0, released, "{os:?} {chrome:?}: only a released press permits the next plain Alt tap");
    }
}

/// A move or resize handed to the OS releases its press even without a button snapshot, so the next plain Alt is a tap.
#[trial]
fn an_alt_after_an_os_move_or_resize_handoff_is_a_tap() {
    use craft_ui::runtime::keys::{claim_alt_tap, take_alt_tap};
    use craft_ui::runtime::windows::{ResizeEdge, WindowAction, act};
    use craft_ui::testing::focus::named_id;

    for action in [WindowAction::StartMove, WindowAction::StartResize(ResizeEdge::Right)] {
        let shell = ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(NoWindows)));
        let tool = named_id("handoff Alt tool");
        let taps = Cell::new(0);
        let next = RefCell::new(None);
        let frame = |events| {
            windows.frame(events, vec![], |ui| {
                taps.set(taps.get() + usize::from(take_alt_tap(ui.ctx(), tool)));
                claim_alt_tap(ui.ctx(), tool);
                if let Some(action) = next.take() {
                    assert!(act(ui.ctx(), ViewportId::ROOT, action), "the move or resize is handed to the OS");
                }
            });
        };
        frame(vec![]);
        let at = Pos2::new(20.0, 20.0);
        next.replace(Some(action.clone()));
        frame(vec![moved(at), press(at)]);
        frame(vec![]);
        frame(vec![Event::ModifiersChanged(egui::Modifiers::ALT)]);
        frame(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
        frame(vec![]);
        assert_eq!(taps.get(), 1, "{action:?}: the handoff release leaves no drag for Alt");
    }
}

/// An OS resize of an undecorated window whose pass also carries the platform's own primary release adds no second
/// release.
#[trial]
fn an_os_resize_with_a_native_release_adds_no_release() {
    let os = Os::Windows;
    let shell = ShellInfo::default().os(os).caps(Caps::native(os)).window(WindowInfo::new(WindowKind::Main).chrome(WindowChrome::Integrated));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(NoWindows)));
    let releases = Cell::new(0);
    let sized = |width: f32| ViewportInfo { inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 600.0))), ..ViewportInfo::default() };
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            releases.set(ui.ctx().input(|input| {
                input
                    .events
                    .iter()
                    .filter(|event| matches!(event, Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. }))
                    .count()
            }));
        });
    };
    windows.root_info(sized(800.0));
    frame(vec![]);
    frame(vec![moved(Pos2::new(20.0, 20.0))]);
    frame(vec![press(Pos2::new(20.0, 20.0))]);
    windows.root_info(sized(812.0));
    frame(vec![release(Pos2::new(20.0, 20.0))]);
    assert_eq!(releases.get(), 1, "the pass carries the platform's release alone");
}

/// #1518: after the user switches back to a window, the platform sends no pointer move until the mouse moves, so the
/// first wheel turn found no pointer and scrolled nothing. The pass that receives the wheel gets a move to the system
/// pointer, mapped into the window, before it; a rerun pass of that frame gets neither again, and the next wheel, with
/// the pointer known, gets no move.
#[trial]
fn a_wheel_after_the_window_regains_focus_lands_under_the_system_pointer() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let window_at = Pos2::new(100.0, 50.0);
    windows.root_info(ViewportInfo { inner_rect: Some(Rect::from_min_size(window_at, Vec2::new(800.0, 600.0))), ..ViewportInfo::default() });
    // Each pass: the pointer moves its input carries, and whether it carries the wheel.
    let passes: RefCell<Vec<(Vec<Pos2>, bool)>> = RefCell::default();
    let frame = |events: Vec<Event>, rerun: bool| {
        passes.borrow_mut().clear();
        let first = Cell::new(rerun);
        windows.frame(events, vec![], |ui| {
            if first.take() {
                craft_ui::runtime::frame::discard_pass(ui.ctx(), "test");
            }
            let seen = ui.ctx().input(|input| {
                let moves: Vec<Pos2> =
                    input.events.iter().filter_map(|event| if let Event::PointerMoved(at) = event { Some(*at) } else { None }).collect();
                (moves, input.events.iter().any(|event| matches!(event, Event::MouseWheel { .. })))
            });
            passes.borrow_mut().push(seen);
        });
    };
    for _ in 0..2 {
        frame(vec![], false);
    }
    let under = Pos2::new(200.0, 200.0);
    let desktop = window_at + under.to_vec2();
    system.set_pointer(Some([desktop.x, desktop.y]));

    frame(vec![wheel(-30.0)], true);
    {
        let passes = passes.borrow();
        assert_eq!(passes.len(), 2, "the wheel's frame reruns");
        assert_eq!(passes[0], (vec![under], true), "the wheel's pass moves the pointer to the system pointer first");
        assert_eq!(passes[1], (Vec::new(), false), "the rerun pass carries neither the move nor the wheel again");
    }
    frame(vec![wheel(-30.0)], false);
    assert_eq!(passes.borrow()[0], (Vec::new(), true), "with the pointer known, the next wheel gets no move");
}

/// Production saved the minimized window's size and later restored the window at egui's 64 pt floor: Windows reports
/// a minimized window as 0 × 0 far off screen. The placement store keeps where the window was last shown while it is
/// minimized, and records again once it is shown.
#[trial]
fn a_minimized_window_keeps_its_last_shown_placement() {
    let store = Arc::new(Mutex::new(Store::in_memory()));
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())).placement(store.clone()));
    let shown = |min: Pos2, size: Vec2| ViewportInfo {
        inner_rect: Some(Rect::from_min_size(min, size)),
        outer_rect: Some(Rect::from_min_size(min, size)),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    };
    let saved = || store.lock().unwrap().get(craft_window::restore::MAIN).map(|placement| (placement.normal.size, placement.normal.pos));
    let frames = |count: usize| {
        for _ in 0..count {
            windows.frame(vec![], vec![], |_| {});
        }
    };
    windows.root_info(shown(Pos2::new(120.0, 80.0), Vec2::new(900.0, 700.0)));
    frames(2);
    assert_eq!(saved(), Some(([900.0, 700.0], [120.0, 80.0])), "the shown window's placement is kept");

    windows.root_info(ViewportInfo { minimized: Some(true), ..shown(Pos2::new(-32000.0, -32000.0), Vec2::ZERO) });
    frames(2);
    assert_eq!(saved(), Some(([900.0, 700.0], [120.0, 80.0])), "the minimized window keeps its last shown placement");

    windows.root_info(shown(Pos2::new(200.0, 100.0), Vec2::new(1000.0, 720.0)));
    frames(2);
    assert_eq!(saved(), Some(([1000.0, 720.0], [200.0, 100.0])), "shown again, the window records its placement");
}

/// The `main` entry of `store`.
fn main_entry(store: &Mutex<Store>) -> Option<Placement> {
    store.lock().unwrap().get(craft_window::restore::MAIN)
}

/// The store keeps sizes in points at zoom 1 and positions in physical pixels, while egui reports a window in points
/// at the interface zoom, measured before each frame at the zoom then in force: in the frame of a change of zoom, at
/// the zoom before. A 1200 × 900 window at (300, 150) on a 1× display stays recorded as that at every frame, through
/// changes of the interface zoom within a start and across starts, each opening the window at its saved placement at
/// zoom 1 (as eframe creates the root window before the app's zoom applies) and setting the zoom in its first frame.
#[trial]
fn the_window_placement_is_recorded_at_zoom_1_through_changes_of_zoom_and_starts() {
    let store = Arc::new(Mutex::new(Store::in_memory()));
    let expected = ([1200.0, 900.0], Some([300, 150]));
    let recorded = || main_entry(&store).map(|placement| (placement.normal.size, placement.position_px));
    for zooms in [[1.5, 1.5, 1.5, 1.0, 1.0, 2.0, 2.0], [1.25; 7], [2.0, 2.0, 0.75, 0.75, 0.75, 1.5, 1.5]] {
        let window = main_entry(&store).map_or(Rect::from_min_size(Pos2::new(300.0, 150.0), Vec2::new(1200.0, 900.0)), |saved| {
            Rect::from_min_size(Pos2::from(saved.position().expect("a saved corner")), Vec2::from(saved.normal.size))
        });
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())).placement(store.clone()));
        let mut measured_at = 1.0;
        for zoom in zooms {
            windows.root_env(RootEnv::default().scale(Scale::new(zoom)));
            let at = window / measured_at;
            windows.root_info(ViewportInfo {
                inner_rect: Some(at),
                outer_rect: Some(at),
                native_pixels_per_point: Some(1.0),
                ..ViewportInfo::default()
            });
            windows.frame(vec![], vec![], |_| {});
            measured_at = zoom;
            if let Some(recorded) = recorded() {
                assert_eq!(recorded, expected, "{zooms:?}, at zoom {zoom}");
            }
        }
        assert_eq!(recorded(), Some(expected), "after the start at {zooms:?}");
    }
}

/// The dock model keeps its native windows' placements in egui points (`WindowHost::placement`), while the store
/// keeps an app window's at zoom 1: at zoom 1.5 a window reporting 800 × 600 points at (200, 100) is that to the host
/// and 1200 × 900 at (300, 150) in the store.
#[trial]
fn the_hosts_placement_stays_in_egui_points_while_the_store_keeps_zoom_1() {
    let store = Arc::new(Mutex::new(Store::in_memory()));
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())).placement(store.clone()));
    windows.root_env(RootEnv::default().scale(Scale::new(1.5)));
    let at = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(800.0, 600.0));
    windows.root_info(ViewportInfo { inner_rect: Some(at), outer_rect: Some(at), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() });
    (0..3).for_each(|_| drop(windows.frame(vec![], vec![], |_| {})));
    let hosted = WindowHost::of(&windows.ctx).placement(ViewportId::ROOT, None).expect("the host's placement");
    assert_eq!((hosted.normal.size, hosted.normal.pos), ([800.0, 600.0], [200.0, 100.0]), "egui points to the dock model");
    let stored = main_entry(&store).expect("the recorded placement");
    assert_eq!((stored.normal.size, stored.position_px), ([1200.0, 900.0], Some([300, 150])), "zoom-1 points in the store");
}

/// The store keeps a window's placement in points at zoom 1, and a window with a saved key (a dialog, section or
/// document window) opens once the interface zoom applies, in egui points at that zoom: at zoom 1.5 a window saved at
/// 1200 × 900 at (300, 150) opens at 800 × 600 points at (200, 100), and reporting itself there, it is recorded as it
/// was saved.
#[trial]
fn a_window_with_a_saved_key_comes_back_as_saved_at_any_interface_zoom() {
    use craft_ui::contract::SaveKey;
    use craft_ui::contract::overlay::OverlayFit;
    const KEY: &str = "craft_ui_tests.document";
    let mut saved = Placement::new([1200.0, 900.0], 1.0);
    saved.position_px = Some([300, 150]);
    let store = Arc::new(Mutex::new(Store::in_memory()));
    store.lock().unwrap().set(KEY, &saved);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())).placement(store.clone()));
    windows.root_env(RootEnv::default().scale(Scale::new(1.5)));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            let overlay = Overlay::floating().resizable(true).fit(OverlayFit::Resizable);
            let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::document())).save(SaveKey::new(KEY));
            Palette { common: Common::new(), props }.label("Document").id_salt("Document").show(ui, |_, _| {});
        })
    };
    let first = frame();
    let (_, builder) = builder_titled(&first, "Document");
    let opened = Rect::from_min_size(builder.position.unwrap_or_default(), builder.inner_size.unwrap_or_default());
    // The window reports itself where it opened, in egui points at the zoom in force.
    windows.child_info(ViewportInfo {
        inner_rect: Some(opened),
        outer_rect: Some(opened),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    });
    (0..3).for_each(|_| drop(frame()));
    let kept = store.lock().unwrap().get(KEY).map(|placement| (placement.normal.size, placement.position_px));
    let expected = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(800.0, 600.0));
    assert_eq!((opened, kept), (expected, Some((saved.normal.size, saved.position_px))), "opened in points at zoom 1.5, recorded as saved");
}

/// A window with a saved key opens no smaller than its minimum and otherwise as saved, at any interface zoom: the
/// minimum is in egui points and the store keeps points at zoom 1. With a 400 × 300 point minimum, a window saved at
/// 300 × 250 opens as saved at zoom 0.5 (600 × 500 points), and one saved at 600 × 500 opens no smaller than the
/// minimum at zoom 2, where it would be 300 × 250 points.
#[trial]
fn a_window_with_a_saved_key_opens_no_smaller_than_its_minimum_at_any_interface_zoom() {
    use craft_ui::contract::SaveKey;
    use craft_ui::contract::overlay::OverlayFit;
    const KEY: &str = "craft_ui_tests.document";
    let min = Vec2::new(400.0, 300.0);
    let opened_at = |zoom: f32, saved: [f32; 2]| {
        let store = Arc::new(Mutex::new(Store::in_memory()));
        store.lock().unwrap().set(KEY, &Placement::new(saved, 1.0));
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())).placement(store));
        windows.root_env(RootEnv::default().scale(Scale::new(zoom)));
        let first = windows.frame(vec![], vec![], |ui| {
            let overlay = Overlay::floating().resizable(true).fit(OverlayFit::Resizable).min_size(min);
            let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::document())).save(SaveKey::new(KEY));
            Palette { common: Common::new(), props }.label("Document").id_salt("Document").show(ui, |_, _| {});
        });
        builder_titled(&first, "Document").1.inner_size.expect("the size the window opens at")
    };
    let saved = [300.0, 250.0];
    assert_eq!(opened_at(0.5, saved), Vec2::from(saved) / 0.5, "above the minimum at zoom 0.5: as saved");
    let size = opened_at(2.0, [600.0, 500.0]);
    assert!(size.x >= min.x && size.y >= min.y, "under the minimum at zoom 2: no smaller than it, but {size:?}");
}

/// A window with a saved key that was closed maximized opens maximized, at its saved normal size, so restoring it
/// brings that size back (storytold/wordcraft#10153). Shown maximized, at a larger size, until it closes, the store
/// keeps the smaller normal size and the maximized state for the next start. Once open, its builder no longer asks
/// for the state: the user's later restore stands.
#[trial]
fn a_window_with_a_saved_key_closed_maximized_opens_maximized_over_its_normal_size() {
    use craft_ui::contract::SaveKey;
    use craft_ui::contract::overlay::OverlayFit;
    const KEY: &str = "craft_ui_tests.document";
    let mut saved = Placement::new([900.0, 700.0], 1.0);
    saved.position_px = Some([120, 80]);
    saved.maximized = true;
    let store = Arc::new(Mutex::new(Store::in_memory()));
    store.lock().unwrap().set(KEY, &saved);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())).placement(store.clone()));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            let overlay = Overlay::floating().resizable(true).fit(OverlayFit::Resizable);
            let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::document())).save(SaveKey::new(KEY));
            Palette { common: Common::new(), props }.label("Document").id_salt("Document").show(ui, |_, _| {});
        })
    };
    // From its first pass to its close the window reports itself maximized, larger than its normal size.
    let screen = Rect::from_min_size(Pos2::new(-8.0, -8.0), Vec2::from(saved.normal.size) * 2.0);
    windows.child_info(ViewportInfo {
        inner_rect: Some(screen),
        outer_rect: Some(screen),
        native_pixels_per_point: Some(1.0),
        maximized: Some(true),
        ..ViewportInfo::default()
    });
    let first = frame();
    let (_, builder) = builder_titled(&first, "Document");
    assert_eq!(builder.maximized, Some(true), "the window opens maximized");
    let normal = builder.inner_size.expect("the normal size it opens over");
    assert_eq!(normal, Vec2::from(saved.normal.size), "over its saved normal size");
    for pass in 1..4 {
        let out = frame();
        assert_ne!(builder_titled(&out, "Document").1.maximized, Some(true), "pass {pass}: the open window is not asked again");
    }
    let kept = store.lock().unwrap().get(KEY).expect("the recorded placement");
    assert!(kept.maximized, "recorded maximized");
    assert_eq!(kept.normal.size, saved.normal.size, "the normal size is kept, not the maximized one");
}

/// On native Wayland egui reports no window rect, as the platform tells no position: the window's size (its content
/// rect, in points at zoom 1) and its state are still recorded, with no position, and a maximized window keeps the
/// normal size. The first frame at the app's zoom records nothing: egui rescales its content rect from the one before,
/// which in a first frame is a placeholder 10000 points square.
#[trial]
fn a_window_without_a_position_records_its_size_and_state() {
    let store = Arc::new(Mutex::new(Store::in_memory()));
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::Wayland);
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())).placement(store.clone()));
    windows.root_env(RootEnv::default().scale(Scale::new(1.5)));
    let recorded = || main_entry(&store).map(|saved| (saved.normal.size, saved.position_px, saved.maximized));
    // The kit's root window is 800 × 600 points, here at zoom 1.5.
    for (maximized, expected) in [(false, ([1200.0, 900.0], None, false)), (true, ([1200.0, 900.0], None, true))] {
        windows.root_info(ViewportInfo { native_pixels_per_point: Some(1.0), maximized: Some(maximized), ..ViewportInfo::default() });
        for frame in 0..3 {
            windows.frame(vec![], vec![], |_| {});
            assert!(recorded().is_none_or(|(size, _, _)| size == expected.0), "frame {frame}: {:?}", recorded());
        }
        assert_eq!(recorded(), Some(expected), "maximized: {maximized}");
    }
}

/// On native Wayland a child window with a saved key reports no rect either. It opens at its saved size, and once its
/// own pass has run it counts as open: its builder carries the saved size no more, which its recorded size follows and
/// egui would send to the window as a command at each change.
#[trial]
fn a_window_without_a_position_takes_its_saved_size_only_to_open() {
    use craft_ui::contract::SaveKey;
    use craft_ui::contract::overlay::OverlayFit;
    const KEY: &str = "craft_ui_tests.document";
    let store = Arc::new(Mutex::new(Store::in_memory()));
    store.lock().unwrap().set(KEY, &Placement::new([700.0, 500.0], 1.0));
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::Wayland);
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())).placement(store));
    windows.child_info(ViewportInfo { native_pixels_per_point: Some(1.0), ..ViewportInfo::default() });
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            let overlay = Overlay::floating().resizable(true).fit(OverlayFit::Resizable);
            let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::document())).save(SaveKey::new(KEY));
            Palette { common: Common::new(), props }.label("Document").id_salt("Document").show(ui, |_, _| {});
        })
    };
    let first = frame();
    assert_eq!(builder_titled(&first, "Document").1.inner_size, Some(Vec2::new(700.0, 500.0)), "opens at the saved size");
    for pass in 1..4 {
        let out = frame();
        assert_eq!(builder_titled(&out, "Document").1.inner_size, None, "pass {pass}: the open window's builder carries no size");
    }
}

/// On native Wayland a window its caller places still takes a new size once open, though it reports no rect: the size
/// goes out as a command, and no position does.
#[trial]
fn a_placed_window_without_a_position_takes_a_new_size_once_open() {
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::Wayland);
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    windows.child_info(ViewportInfo { native_pixels_per_point: Some(1.0), ..ViewportInfo::default() });
    let placed = std::cell::Cell::new(Rect::from_min_size(Pos2::new(40.0, 30.0), Vec2::new(300.0, 200.0)));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            let overlay = Overlay::floating().placed(placed.get());
            let props = ContainerProps::new().mount(Mount::viewport_with(overlay, WindowSpec::tool()));
            Palette { common: Common::new(), props }.label("Placed").id_salt("Placed").show(ui, |_, _| {});
        })
    };
    let first = frame();
    let (id, _) = builder_titled(&first, "Placed");
    (0..3).for_each(|_| drop(frame()));
    placed.set(Rect::from_min_size(Pos2::new(90.0, 60.0), Vec2::new(360.0, 240.0)));
    let sent: Vec<ViewportCommand> = (0..2).flat_map(|_| frame().commands).filter(|(window, _)| *window == id).map(|(_, command)| command).collect();
    assert!(sent.contains(&ViewportCommand::InnerSize(Vec2::new(360.0, 240.0))), "the new size goes out: {sent:?}");
    assert!(!sent.iter().any(|command| matches!(command, ViewportCommand::OuterPosition(_))), "no position goes out: {sent:?}");
}

/// A window the platform reports no scale for takes the scale of the monitor under its corner, found from its rects at
/// zoom 1. At zoom 2 a window at (600, 100) points is at (1200, 200) at zoom 1, on the first of two monitors at scale 1,
/// and is recorded there at scale 1, not on the scale-2 monitor that starts at 1920 pixels.
#[trial]
fn a_window_without_its_own_scale_is_recorded_on_the_monitor_under_it_at_any_interface_zoom() {
    use craft_behavior::{Monitor, MonitorKey};
    let system = Arc::new(FakeSystem::new());
    let first = Monitor::new(MonitorKey::new("first", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
    let second = Monitor::new(MonitorKey::new("second", [2880, 1800]), [1920, 0], [2880, 1800], 2.0);
    system.set_monitors(vec![first.clone(), second]);
    let store = Arc::new(Mutex::new(Store::in_memory()));
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system).placement(store.clone()));
    windows.root_env(RootEnv::default().scale(Scale::new(2.0)));
    let at = Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(400.0, 300.0));
    windows.root_info(ViewportInfo { inner_rect: Some(at), outer_rect: Some(at), ..ViewportInfo::default() });
    (0..3).for_each(|_| drop(windows.frame(vec![], vec![], |_| {})));
    let stored = main_entry(&store).expect("the recorded placement");
    assert_eq!(
        (stored.scale, stored.position_px, stored.monitor),
        (first.scale, Some([1200, 200]), Some(first.key)),
        "recorded on the monitor under the corner at zoom 1"
    );
}

/// photocraft#20682: the placement store's file write syncs the file to the disk, which held the UI thread 10-400 ms
/// once a second while the window was being resized. The write runs on a thread of its own: a changed placement reaches
/// the file, and the store learns that it did, without a pass waiting for the disk.
#[trial]
fn a_changed_placement_reaches_its_file_off_the_pass() {
    let dir = std::env::temp_dir().join(format!("craft-placement-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join(craft_window::restore::FILE_NAME);
    let store = Arc::new(Mutex::new(Store::at(&path)));
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())).placement(store.clone()));
    let (min, size) = (Pos2::new(120.0, 80.0), Vec2::new(900.0, 700.0));
    windows.root_info(ViewportInfo {
        inner_rect: Some(Rect::from_min_size(min, size)),
        outer_rect: Some(Rect::from_min_size(min, size)),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    });
    let frames = |count: usize| {
        for _ in 0..count {
            windows.frame(vec![], vec![], |_| {});
        }
    };
    // The store writes at most once a second: before that, the change waits in the store.
    frames(30);
    assert!(store.lock().unwrap().is_dirty(), "the shown window's placement is recorded and waits for its write");
    assert!(!path.exists(), "the file is not written before the write interval has passed");
    // Past the interval the write starts on its thread; the frames go on meanwhile.
    frames(40);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !path.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let written = Store::at(&path).get(craft_window::restore::MAIN).map(|placement| placement.normal.size);
    assert_eq!(written, Some([900.0, 700.0]), "the placement reached the file");
    // Once the write is done, a pass end learns of it: the store is no longer dirty.
    while store.lock().unwrap().is_dirty() && std::time::Instant::now() < deadline {
        frames(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!store.lock().unwrap().is_dirty(), "the store knows its change reached the disk");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The process ending cuts a placement write thread off, and a change the write interval holds back has no write yet:
/// the app's exit hook brings the file up to date, so the next start restores the window where it was left.
#[trial]
fn the_exit_hook_writes_the_last_placement() {
    let dir = std::env::temp_dir().join(format!("craft-placement-exit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join(craft_window::restore::FILE_NAME);
    let store = Arc::new(Mutex::new(Store::at(&path)));
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())).placement(store.clone()));
    let sized = |width: f32| {
        let rect = Rect::from_min_size(Pos2::new(120.0, 80.0), Vec2::new(width, 700.0));
        windows.root_info(ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            native_pixels_per_point: Some(1.0),
            ..ViewportInfo::default()
        });
    };
    let frames = |count: usize| {
        for _ in 0..count {
            windows.frame(vec![], vec![], |_| {});
        }
    };
    let written = || Store::at(&path).get(craft_window::restore::MAIN).map(|placement| placement.normal.size[0]);
    // A change inside the write interval: no write has started.
    sized(900.0);
    frames(30);
    craft_ui::runtime::windows::finish_placement_writes(&windows.ctx);
    assert_eq!(written(), Some(900.0), "the held-back placement reached the file");
    assert!(!store.lock().unwrap().is_dirty(), "the store knows it did");
    // A change while the frames' write of an earlier one may still run.
    sized(1000.0);
    frames(61);
    sized(1100.0);
    frames(1);
    craft_ui::runtime::windows::finish_placement_writes(&windows.ctx);
    assert_eq!(written(), Some(1100.0), "the last placement reached the file, after the write in flight");
    assert!(!store.lock().unwrap().is_dirty(), "the store knows it did");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An idle app runs no pass on its own, so a placement that has to wait for the write interval (or for the write in
/// flight) would stay unsaved until the next input, and an exit before it would lose it: the app asks for the pass that
/// writes it, and once the write has started, for the pass that learns how it ended. Through the interval, the write
/// and past it, every frame that ends with the placement unsaved has asked for a pass. A store with no file has nothing
/// to write and asks for no such pass.
#[trial]
fn an_unsaved_placement_asks_for_the_pass_that_writes_it() {
    let dir = std::env::temp_dir().join(format!("craft-placement-idle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let second = std::time::Duration::from_secs(1);
    let frames = |store: Store, count: usize| {
        let store = Arc::new(Mutex::new(store));
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())).placement(store.clone()));
        let (min, size) = (Pos2::new(120.0, 80.0), Vec2::new(900.0, 700.0));
        windows.root_info(ViewportInfo {
            inner_rect: Some(Rect::from_min_size(min, size)),
            outer_rect: Some(Rect::from_min_size(min, size)),
            native_pixels_per_point: Some(1.0),
            ..ViewportInfo::default()
        });
        let mut asked = std::time::Duration::MAX;
        for frame in 0..count {
            asked = windows.frame(vec![], vec![], |_| {}).root_repaint;
            let unsaved = store.lock().unwrap().path().is_some() && store.lock().unwrap().is_dirty();
            assert!(!unsaved || asked <= second, "frame {frame} ends with the placement unsaved and asks for no pass (next pass in {asked:?})");
        }
        asked
    };
    // 90 frames run past the write interval, so the pass that starts the write is among them.
    frames(Store::at(&dir.join(craft_window::restore::FILE_NAME)), 90);
    assert!(frames(Store::in_memory(), 30) > second, "a store with no file asks for no pass to write it");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The user's "Use system title bar" setting changes the open main window at once: `set_root_frame` sends the window
/// the decorations command of the change once, `frame()` follows, an unchanged decision sends nothing, and a change to
/// the inset frame, which no command can apply to an open window, is refused and keeps the frame.
#[trial]
fn the_root_frame_changes_at_once_when_the_app_decides_again() {
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let decided = |pref| craft_window::policy::decide(Os::Linux, Runtime::Native, Backend::X11, &desktop, WindowKind::Main, pref, None);
    let native = decided(TitleBarPref::System);
    let integrated = decided(TitleBarPref::Integrated);
    assert!(native.frame == Frame::Native && matches!(integrated.frame, Frame::Integrated(_)), "the trial's two decisions");
    let inset = Decision { frame: Frame::Inset(MacInset::default()), ..integrated.clone() };

    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())).frame(native.clone()));
    let host = WindowHost::of(&windows.ctx);
    // One frame in which the app decides `decision` once, as on a change of the setting: whether the host took it, and
    // the decorations commands the main window got.
    let decide = |decision: Decision| {
        let pending = RefCell::new(Some(decision));
        let taken = Cell::new(None);
        let out = windows.frame(vec![], vec![], |ui| {
            if let Some(decision) = pending.borrow_mut().take() {
                taken.set(Some(WindowHost::of(ui.ctx()).set_root_frame(decision)));
            }
        });
        let sent: Vec<ViewportCommand> = out
            .commands
            .into_iter()
            .filter(|(id, command)| *id == ViewportId::ROOT && matches!(command, ViewportCommand::Decorations(_)))
            .map(|(_, command)| command)
            .collect();
        (taken.get().expect("the frame ran"), sent)
    };
    for _ in 0..2 {
        windows.frame(vec![], vec![], |_| {});
    }
    assert_eq!(host.frame(), Frame::Native, "the installed decision");

    assert_eq!(decide(integrated.clone()), (true, vec![ViewportCommand::Decorations(false)]), "the app's bar turns the OS frame off");
    assert_eq!(host.frame(), integrated.frame, "the frame follows at once");
    assert_eq!(decide(integrated.clone()), (true, Vec::new()), "the decision in force sends nothing");
    assert_eq!(decide(inset), (false, Vec::new()), "the inset frame cannot reach an open window");
    assert_eq!(host.frame(), integrated.frame, "a refused decision keeps the frame");
    assert_eq!(decide(native), (true, vec![ViewportCommand::Decorations(true)]), "the system's bar turns the OS frame back on");
    assert_eq!(host.frame(), Frame::Native);
}

/// L-37: the app holds the main window's close to ask about unsaved changes, and the question must reach the user: the
/// held close keeps the window open and brings it forward from behind the user's other windows, restoring it first;
/// on Wayland, where no client may focus a window, it asks for attention. A frame with no close request sends nothing.
#[trial]
fn a_held_close_brings_the_root_window_forward() {
    let attention = ViewportCommand::RequestUserAttention(UserAttentionType::Informational);
    for (backend, raise) in [(Backend::X11, ViewportCommand::Focus), (Backend::Wayland, attention.clone())] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().backend(backend), Arc::new(FakeSystem::new())));
        let behind = |events: Vec<ViewportEvent>| ViewportInfo { focused: Some(false), events, ..ViewportInfo::default() };
        let held = Cell::new(0);
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                if craft_ui::runtime::windows::root_close_requested(ui.ctx()) {
                    craft_ui::runtime::windows::hold_close(ui.ctx());
                    held.set(held.get() + 1);
                }
            })
        };
        windows.root_info(behind(Vec::new()));
        for _ in 0..2 {
            frame();
        }
        windows.root_info(behind(vec![ViewportEvent::Close]));
        let out = frame();
        let sent: Vec<&ViewportCommand> = out.commands.iter().filter(|(id, _)| *id == ViewportId::ROOT).map(|(_, command)| command).collect();
        assert_eq!(held.get(), 1, "{backend:?}: the app held the close once");
        assert!(sent.contains(&&ViewportCommand::CancelClose), "{backend:?}: the window stays open: {sent:?}");
        let at = |wanted: &ViewportCommand| sent.iter().position(|command| *command == wanted);
        let (restored, raised) = (at(&ViewportCommand::Minimized(false)), at(&raise));
        assert!(
            matches!((restored, raised), (Some(restored), Some(raised)) if restored < raised),
            "{backend:?}: the window is restored, then brought forward: {sent:?}"
        );
        let other = if backend == Backend::Wayland { ViewportCommand::Focus } else { attention.clone() };
        assert_eq!(at(&other), None, "{backend:?}: one way of bringing it forward: {sent:?}");

        windows.root_info(behind(Vec::new()));
        let out = frame();
        assert!(
            !out.commands.iter().any(|(id, command)| *id == ViewportId::ROOT && (*command == raise || *command == ViewportCommand::Minimized(false))),
            "{backend:?}: with no close request nothing is raised"
        );
    }
}

/// A window that moves reports its inner size again, in points from its physical pixels: at a fractional scale the
/// same size can come back a float step off (290.4 as 290.40002). That is no OS resize, so the press stays down: a
/// release there ended every move of a floating panel on Windows a few points into the drag.
#[trial]
fn a_press_survives_a_size_that_differs_only_by_float_rounding() {
    let shell = ShellInfo::default()
        .os(Os::Windows)
        .caps(Caps::native(Os::Windows))
        .window(WindowInfo::new(WindowKind::Main).chrome(WindowChrome::Integrated));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(NoWindows)));
    let down = Cell::new(false);
    let sized = |width: f32| ViewportInfo { inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 600.0))), ..ViewportInfo::default() };
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| down.set(ui.ctx().input(|input| input.pointer.any_down())));
    };
    windows.root_info(sized(800.0));
    frame(vec![]);
    frame(vec![moved(Pos2::new(20.0, 20.0))]);
    frame(vec![press(Pos2::new(20.0, 20.0))]);
    assert!(down.get(), "the press is down");
    windows.root_info(sized(800.0 + 800.0 * f32::EPSILON));
    frame(vec![]);
    frame(vec![]);
    assert!(down.get(), "a float step of size is no resize: the press stays down");
}

/// One frame of `windows` with the `Modal` open in the child viewport.
fn modal_frame(windows: &Windows) -> Out {
    windows.frame(vec![], vec![], |ui| {
        ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            Modal { common: Common::new(), props }.id_salt("modal").show(cui, |_, _| {});
        });
    })
}

/// Whether `out` raised the child's window: restored it from the Dock or taskbar, then focused it (or, on Wayland,
/// asked for attention).
fn raised_child(out: &Out) -> bool {
    out.commands.iter().any(|(id, command)| *id == child() && *command == ViewportCommand::Minimized(false))
}

/// A modal in one window blocks the others: the pointer over them shows the blocked cursor, and a close request on
/// them is refused and raises the modal's window. A minimized window ignores focus, so the raise restores it first;
/// a Wayland compositor lets no client focus a window, so there the raise asks for attention.
#[trial]
fn an_app_modal_in_one_window_blocks_the_cursor_and_the_close_of_the_others() {
    let attention = ViewportCommand::RequestUserAttention(UserAttentionType::Informational);
    for (backend, focus) in [(Backend::X11, ViewportCommand::Focus), (Backend::Wayland, attention.clone())] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().backend(backend), Arc::new(FakeSystem::new())));
        for _ in 0..4 {
            modal_frame(&windows);
        }
        let blocked = Some(Cursor::System(CursorIcon::NotAllowed));
        assert_eq!(craft_ui::runtime::cursor::current(&windows.ctx), blocked, "{backend:?}: the root window is blocked");

        windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], ..ViewportInfo::default() });
        let out = modal_frame(&windows);
        craft_ui::runtime::windows::logic(&windows.ctx);
        let out_after = modal_frame(&windows);
        let sent: Vec<_> = out.commands.iter().chain(&out_after.commands).collect();
        assert!(sent.contains(&&(ViewportId::ROOT, ViewportCommand::CancelClose)), "{backend:?}: the close is refused: {sent:?}");
        let at = |wanted: &ViewportCommand| sent.iter().position(|(id, command)| *id == child() && command == wanted);
        let (restored, raised) = (at(&ViewportCommand::Minimized(false)), at(&focus));
        assert!(raised.is_some(), "{backend:?}: the modal's window is raised: {sent:?}");
        assert!(
            matches!((restored, raised), (Some(restored), Some(raised)) if restored < raised),
            "{backend:?}: the window is restored before it is raised: {sent:?}"
        );
        let other = if backend == Backend::Wayland { ViewportCommand::Focus } else { attention.clone() };
        assert_eq!(at(&other), None, "{backend:?}: one way of raising: {sent:?}");
    }
}

/// An eyedropper in an app-modal window arms a window pick: the press the modal drops in another window reaches none
/// of that window's controls, the pick reads where it landed, once, and the window shows the crosshair, not the
/// blocked cursor. Unarmed, the dropped press is no pick.
#[trial]
fn a_window_pick_armed_in_an_app_modal_keeps_the_press_another_window_drops() {
    use craft_ui::runtime::sampler::{arm_window_pick, take_window_pick};
    use craft_ui::testing::Frames;
    let dialog = ViewportId::from_hash_of("window_pick_dialog");
    let at = Pos2::new(10.0, 10.0);
    for armed in [false, true] {
        let mut frames = Frames::new();
        let clicked = Cell::new(false);
        let frame = |frames: &mut Frames, events: Vec<Event>| {
            frames.frame_in_viewport(dialog, Vec::new(), |ui| {
                if armed {
                    arm_window_pick(ui.ctx());
                }
            });
            frames.frame(events, |ui| {
                let button = ui.button("Under the press");
                assert!(button.rect.contains(at), "the press lands on the button");
                clicked.set(clicked.get() | button.clicked());
            });
        };
        frame(&mut frames, Vec::new());
        frames.app_modal(Some(dialog));
        for events in [vec![], vec![moved(at)], vec![press(at)], vec![release(at)], vec![]] {
            frame(&mut frames, events);
        }
        assert!(!clicked.get(), "armed {armed}: the press reaches nothing in the blocked window");
        let cursor = if armed { CursorIcon::Crosshair } else { CursorIcon::NotAllowed };
        assert_eq!(craft_ui::runtime::cursor::current(&frames.ctx), Some(Cursor::System(cursor)), "armed {armed}: the cursor");
        let mut picked = None;
        frames.frame_in_viewport(dialog, Vec::new(), |ui| {
            let measured = craft_ui::runtime::measure::run(ui.ctx(), || take_window_pick(ui.ctx()));
            assert_eq!(measured, None, "armed {armed}: a measuring pass does not take the pick");
            picked = picked.or(take_window_pick(ui.ctx()));
        });
        assert_eq!(picked, armed.then_some((ViewportId::ROOT, at)), "armed {armed}: the pick is where the press landed");
        assert_eq!(take_window_pick(&frames.ctx), None, "armed {armed}: a pick is taken once");
    }
}

/// Window facts with the focus as given, at a place the window system tells.
fn focus(on: bool) -> ViewportInfo {
    ViewportInfo { focused: Some(on), inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::splat(300.0))), ..ViewportInfo::default() }
}

fn on_x11() -> Windows {
    Windows::with(InstallSpec::new(ShellInfo::default().backend(Backend::X11), Arc::new(FakeSystem::new())))
}

/// How many focus requests `out` sent to `viewport`.
fn focus_requests(out: &Out, viewport: ViewportId) -> usize {
    out.commands.iter().filter(|(id, command)| *id == viewport && *command == ViewportCommand::Focus).count()
}

/// Frames that last longer than a modal's window waits before it takes the keyboard.
const PAST_THE_WAIT: usize = 40;

/// The app's own modal that opens while a window it blocks has the keyboard (a command typed in a floated panel opens
/// the save prompt in the main window) gets the keys it needs: its window takes the OS focus from the blocked one,
/// once, and the wait before it wakes an idle app. Nothing is sent when no blocked window has the focus by then (an OS
/// dialog that opened with the modal took it, or the modal's window has it) or the modal closed meanwhile.
#[trial]
fn an_app_modal_takes_the_keyboard_from_a_window_it_blocks() {
    // The frames after the modal opens in which the main window, which shows it, got a focus request, with the main
    // window and a child window focused as given and `before` run before each frame.
    let requests = |root: bool, float: bool, before: &dyn Fn(&Windows, usize)| -> Vec<usize> {
        let windows = on_x11();
        windows.root_info(focus(root));
        windows.child_info(focus(float));
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("float", Some(WindowSpec::tool())).show(ui, |_, _| {});
            })
        };
        for _ in 0..4 {
            frame();
        }
        windows.app_modal(Some(ViewportId::ROOT));
        (0..PAST_THE_WAIT)
            .flat_map(|at| {
                before(&windows, at);
                vec![at; focus_requests(&frame(), ViewportId::ROOT)]
            })
            .collect()
    };
    let none: [usize; 0] = [];
    let sent = requests(false, true, &|_, _| {});
    let &[handed] = sent.as_slice() else { panic!("the main window takes the keyboard from the float once: {sent:?}") };
    assert!(handed > 1, "not before an OS dialog that opens with the modal could take it: frame {handed}");
    let closes = |windows: &Windows, at| {
        if at == handed {
            windows.app_modal(None);
        }
    };
    assert_eq!(requests(false, true, &closes), none, "the modal closed meanwhile");
    let os_dialog = |windows: &Windows, at| {
        if at == 1 {
            windows.child_info(focus(false));
        }
    };
    assert_eq!(requests(false, true, &os_dialog), none, "an OS dialog took the focus");
    assert_eq!(requests(false, false, &|_, _| {}), none, "no window of the app has the focus");
    assert_eq!(requests(true, false, &|_, _| {}), none, "the modal's window has the focus");

    let woken = Arc::new(Mutex::new(false));
    let settled = |windows: &Windows, at| {
        if at == 2 {
            let woken = woken.clone();
            windows.ctx.set_request_repaint_callback(move |info| *woken.lock().unwrap() |= !info.delay.is_zero());
        }
    };
    requests(false, true, &settled);
    assert!(*woken.lock().unwrap(), "an idle app wakes for the hand-over");
}

/// A framework modal in a window of its own takes the keyboard from the main window it blocks.
#[trial]
fn a_framework_modal_takes_the_keyboard_from_the_window_it_blocks() {
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(false));
    let sent: usize = (0..PAST_THE_WAIT).map(|_| focus_requests(&modal_frame(&windows), child())).sum();
    assert_eq!(sent, 1, "once");
}

/// A menu's layer hung from a place near its window's corner: opened in a palette it shows in a popup window.
fn menu_layer() -> ContainerProps {
    use craft_behavior::overlay::{Align, Side};
    use craft_ui::contract::overlay::{Anchor, Place};
    let anchor = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::splat(10.0));
    ContainerProps::new().mount(Mount::Layer(Overlay::menu().place(Place::anchored(Anchor::Rect(anchor), Side::Below, Align::Start))))
}

/// The popup window `out` shows beside the main window and `palette`.
fn popup_window(out: &Out, palette: ViewportId) -> Option<ViewportId> {
    out.builders.iter().map(|(id, _)| *id).find(|id| ![ViewportId::ROOT, palette].contains(id))
}

/// A popup window opened from the window that shows the app's modal keeps the keyboard.
#[trial]
fn a_popup_window_of_the_modals_window_keeps_the_keyboard() {
    let windows = on_x11();
    windows.root_info(focus(false));
    windows.child_info(focus(true));
    let open = Cell::new(false);
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                if open.get() {
                    Modal { common: Common::new(), props: menu_layer() }.id_salt("popup").show(ui, |_, _| {});
                }
            });
        })
    };
    let palette = builder_titled(&frame(), "tool").0;
    windows.app_modal(Some(palette));
    open.set(true);
    frame();
    windows.child_info(focus(false));
    let outs: Vec<Out> = (0..PAST_THE_WAIT).map(|_| frame()).collect();
    let popup = outs.last().and_then(|out| popup_window(out, palette)).expect("the layer opened in the palette shows in a popup window");
    assert_eq!(windows.facts(popup).focused, Some(true), "the popup window has the keyboard");
    assert_eq!(outs.iter().map(|out| focus_requests(out, palette)).sum::<usize>(), 0, "the modal's window leaves it there");
}

/// A popup window opened in a palette's first frames stays open while the palette's window has the focus: the
/// palette counts among the app's windows from the frame it opened in, before the main window's input lists it, so
/// the app is not away.
#[trial]
fn a_popup_window_opened_with_its_palette_stays_open() {
    let windows = on_x11();
    windows.root_info(focus(false));
    windows.child_info(focus(true));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                Modal { common: Common::new(), props: menu_layer() }.id_salt("popup").show(ui, |_, _| {});
            });
        })
    };
    let outs: Vec<Out> = (0..4).map(|_| frame()).collect();
    let palette = builder_titled(&outs[0], "tool").0;
    assert!(popup_window(&outs[3], palette).is_some(), "the layer opened with its palette still shows in its popup window");
}

/// A document window at the palette level (a floating document kept above the main window) is as large as a document
/// view: a layer opened in it stays in it, as at the normal level, and opens no popup window.
#[trial]
fn a_layer_opened_in_a_palette_level_document_window_stays_in_it() {
    let windows = on_x11();
    windows.root_info(focus(false));
    windows.child_info(focus(true));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document().level(WindowLevel::Palette))).show(ui, |ui, _| {
                Modal { common: Common::new(), props: menu_layer() }.id_salt("popup").show(ui, |_, _| {});
            });
        })
    };
    let outs: Vec<Out> = (0..4).map(|_| frame()).collect();
    let document = builder_titled(&outs[0], "document").0;
    assert!(outs.iter().all(|out| popup_window(out, document).is_none()), "the layer shows in the document window, not in a popup window");
}

/// A popup window opened in a palette stays inside the work area of the palette's monitor at interface zoom 2, where a
/// scale-1 monitor 1080 pixels high is 540 of the palette's points high: a menu too tall to fit below its opener there
/// opens where it fits.
#[trial]
fn a_popup_window_stays_on_its_palettes_monitor_at_interface_zoom_2() {
    use craft_behavior::{Monitor, MonitorKey};
    use craft_ui::runtime::env::{RootEnv, Scale};
    let system = Arc::new(FakeSystem::new());
    system.set_monitors(vec![Monitor::new(MonitorKey::new("screen", [1920, 1080]), [0, 0], [1920, 1080], 1.0)]);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().backend(Backend::X11), system));
    windows.root_env(RootEnv::new().scale(Scale::new(2.0)));
    windows.root_info(focus(false));
    let placed = Rect::from_min_size(Pos2::new(400.0, 400.0), Vec2::new(300.0, 100.0));
    windows.child_info(ViewportInfo {
        focused: Some(true),
        inner_rect: Some(placed),
        outer_rect: Some(placed),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    });
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                Modal { common: Common::new(), props: menu_layer() }.id_salt("popup").show(ui, |ui, _| {
                    ui.allocate_space(Vec2::new(120.0, 200.0));
                });
            });
        })
    };
    let outs: Vec<Out> = (0..6).map(|_| frame()).collect();
    let palette = builder_titled(&outs[0], "tool").0;
    let popup = outs.iter().find_map(|out| popup_window(out, palette)).expect("the menu shows in a popup window");
    let built = outs.iter().flat_map(|out| out.builders.iter()).filter(|(id, _)| *id == popup).map(|(_, builder)| builder);
    let placed = built.filter_map(|builder| builder.position.zip(builder.inner_size)).next_back();
    let Some((corner, size)) = placed else { panic!("the popup window was placed") };
    let work = Rect::from_min_size(Pos2::ZERO, Vec2::new(960.0, 540.0));
    assert!(work.contains_rect(Rect::from_min_size(corner, size)), "the popup at {corner:?} of {size:?} lies on the monitor's {work:?}");
}

/// A popup a host's dialog shows in a palette, outside any layer's body, shows in a popup window and is still a child
/// of the layer the dialog was opened from: it is in that layer's family, so a press in its window leaves the opener
/// open.
#[trial]
fn a_hosted_popup_in_a_palette_is_a_child_of_its_opener() {
    use craft_behavior::overlay::{Align, Side};
    use craft_ui::contract::overlay::{Anchor, Place};
    use craft_ui::runtime::overlay;
    let windows = on_x11();
    windows.root_info(focus(false));
    windows.child_info(focus(true));
    let opener = Cell::new(None);
    let hosted = Cell::new(None);
    let family = Cell::new(false);
    let parent = Cell::new(None);
    let closed = RefCell::new(Vec::new());
    let hosted_anchor = Rect::from_min_size(Pos2::new(60.0, 20.0), Vec2::splat(10.0));
    let hosted_layer =
        || ContainerProps::new().mount(Mount::Layer(Overlay::menu().place(Place::anchored(Anchor::Rect(hosted_anchor), Side::Below, Align::Start))));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                if let (Some(opener), Some(hosted)) = (opener.get(), hosted.get()) {
                    family.set(overlay::family(ui.ctx(), opener).contains(&hosted));
                    parent.set(overlay::entry(ui.ctx(), hosted).and_then(|entry| entry.parent));
                }
                Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("opener").show(ui, |ui, _| {
                    opener.set(overlay::drawing_parent(ui.ctx()));
                });
                let (dialog, scope) = (egui::Id::unique("hosted dialog"), egui::Id::unique("hosted dialog scope"));
                overlay::stack_place_from(ui, 0, dialog, scope, opener.get(), |ui| {
                    Modal { common: Common::new(), props: hosted_layer() }.id_salt("hosted").show(ui, |ui, _| {
                        hosted.set(overlay::drawing_parent(ui.ctx()));
                    });
                });
            });
        })
    };
    let outs: Vec<Out> = (0..4).map(|_| frame()).collect();
    let palette = builder_titled(&outs[0], "tool").0;
    let shown = outs[3].builders.iter().filter(|(id, _)| ![ViewportId::ROOT, palette].contains(id)).count();
    assert_eq!(shown, 2, "the opener and the hosted popup each show in a popup window");
    assert!(opener.get().is_some() && hosted.get().is_some(), "both layers ran their bodies");
    assert_eq!(parent.get(), opener.get(), "the hosted popup's parent is the layer its dialog was opened from");
    assert!(family.get(), "the hosted popup is in its opener's family");
    let shows = |out: &Out, window: ViewportId| out.builders.iter().any(|(id, _)| *id == window);
    let Some(hosted_id) = hosted.get() else { panic!("the hosted popup ran its body") };
    let hosted_window = ViewportId::from_hash_of(hosted_id);
    assert!(shows(&outs[3], hosted_window), "the hosted popup shows in its own window");
    let inside = Pos2::new(5.0, 5.0);
    windows.send(hosted_window, vec![moved(inside), press(inside), release(inside)]);
    frame();
    let out = frame();
    assert_eq!(*closed.borrow(), [], "a press in the hosted popup's window leaves its opener open");
    assert!(shows(&out, hosted_window), "the hosted popup stays open");
}

/// Opens a menu layer in a palette's popup window, then runs `frames` frames in which no window of the app has the
/// focus, as on macOS between the palette's window giving up the focus and the new popup window taking it. When the
/// layer still shows, the popup window then takes the focus for a while. Returns whether the layer shows at the end and
/// the reasons it closed.
fn open_popup_with_no_window_focused(frames: usize) -> (bool, Vec<CloseReason>) {
    let windows = on_x11();
    windows.root_info(focus(false));
    windows.child_info(focus(true));
    let (open, closed) = (Cell::new(false), RefCell::new(Vec::new()));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                if open.get() {
                    Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("popup").show(ui, |_, _| {});
                }
            });
        })
    };
    let palette = builder_titled(&frame(), "tool").0;
    // The palette's window keeps the focus through the frame the popup window opens in.
    windows.focus(palette);
    open.set(true);
    let popup = popup_window(&frame(), palette).expect("the layer opened in the palette shows in a popup window");
    windows.focus(ViewportId::from_hash_of("between windows"));
    let mut out = frame();
    for _ in 1..frames {
        out = frame();
    }
    if popup_window(&out, palette).is_some() {
        windows.focus(popup);
        for _ in 0..PAST_THE_WAIT {
            out = frame();
        }
    }
    let shown = popup_window(&out, palette).is_some();
    (shown, closed.take())
}

/// A popup window that takes the focus as it opens stays open through the frames in which neither its opener nor
/// itself has the focus yet, and stays open once it has it.
#[trial]
fn a_popup_window_stays_open_while_the_focus_moves_to_it() {
    let (shown, closed) = open_popup_with_no_window_focused(2);
    assert_eq!(closed, [], "no rule closed the layer while the focus moved to its window");
    assert!(shown, "the layer still shows in its popup window once that window has the focus");
}

/// A popup window that opened while the focus left the app closes once the wait for the focus to reach it is over.
#[trial]
fn a_popup_window_closes_when_the_focus_never_reaches_it() {
    let (shown, closed) = open_popup_with_no_window_focused(PAST_THE_WAIT);
    assert!(!shown, "the layer closed");
    assert_eq!(closed.first(), Some(&CloseReason::Outside), "the app being away closed it");
}

/// A layer in a popup window keeps the scroll that a focus move below its view gave it while it is open, and starts at
/// the top when it opens again.
#[trial]
fn a_layer_in_a_popup_window_keeps_its_scroll_until_it_closes() {
    use craft_ui::runtime::focus::{FocusTarget, request};
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(true));
    let (open, reveal, top) = (Cell::new(false), Cell::new(false), Cell::new(0.0));
    let (tall, last) = (RefCell::new(Seen::default()), RefCell::new(Seen::default()));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                if open.get() {
                    let props = menu_layer().scroll(Scroll::vertical());
                    Modal { common: Common::new(), props }.id_salt("popup").show(ui, |ui, _| {
                        if !craft_ui::testing::is_measuring(ui.ctx()) {
                            top.set(ui.next_widget_position().y);
                        }
                        Probe::new(&tall).id_salt("tall").size(Vec2::new(100.0, 2000.0)).show(ui);
                        Probe::new(&last).id_salt("last").show(ui);
                        if let Some(id) = last.borrow().id.filter(|_| reveal.take()) {
                            request(ui.ctx(), FocusTarget::Id(id));
                        }
                    });
                }
            });
        })
    };
    let settled = || {
        let mut out = frame();
        for _ in 1..PAST_THE_WAIT {
            out = frame();
        }
        out
    };
    let palette = builder_titled(&frame(), "tool").0;
    open.set(true);
    assert!(popup_window(&settled(), palette).is_some(), "the layer opened in the palette shows in a popup window");
    let start = top.get();
    reveal.set(true);
    settled();
    let scrolled = top.get();
    assert!(scrolled < start - 1.0, "the layer stays scrolled: its content starts at {scrolled}, {start} unscrolled");
    open.set(false);
    assert_eq!(popup_window(&settled(), palette), None, "the layer closed");
    open.set(true);
    settled();
    assert!((top.get() - start).abs() < 0.5, "opened again, it starts at the top: {} after {scrolled}, {start} unscrolled", top.get());
}

/// A layer mounted from the trial's `props`, with the caller's open state when it has one, adding how it closed to
/// `closed`.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Sheet<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    open: Option<Bind<'a, bool>>,
    closed: &'a RefCell<Vec<CloseReason>>,
}

impl Component for Sheet<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: SheetStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Sheet<'_> {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        self.open.as_mut().map(Bind::reborrow)
    }

    fn closed(&mut self, why: CloseReason) {
        self.closed.borrow_mut().push(why);
    }
}

/// A layer shown in a popup window of a palette window closes after its timeout with no input at all: the timeout
/// counts from the pass the layer appeared, and its body runs in the popup's pass, which stamps its appearance in that
/// window's record, while its host decides the window in the palette's pass, where the opener's record never held it.
#[trial]
fn a_layer_in_a_popup_window_closes_after_its_timeout() {
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(true));
    // A menu that closes by itself a quarter second after it appears: fifteen frames at the kit's sixty a second.
    const TIMEOUT: f32 = 0.25;
    let overlay = Overlay::menu().dismiss(Dismiss::new().timeout(Some(TIMEOUT)));
    let (open, closed) = (Cell::new(false), RefCell::new(Vec::new()));
    let frame = || {
        let mut is_open = open.get();
        let out = windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                let props = ContainerProps::new().mount(Mount::Layer(overlay.clone()));
                Sheet { common: Common::new(), props, open: Some(Bind::bound(&mut is_open)), closed: &closed }.id_salt("sheet").show(ui, |_, _| {});
            });
        });
        open.set(is_open);
        out
    };
    let palette = builder_titled(&frame(), "tool").0;
    open.set(true);
    let mut out = frame();
    for _ in 0..2 {
        out = frame();
    }
    assert!(popup_window(&out, palette).is_some(), "the layer opened in the palette shows in a popup window");
    assert!(open.get(), "the layer is open early in its timeout: {:?}", closed.borrow());
    assert_eq!(*closed.borrow(), [], "early in its timeout, nothing closed the layer");
    // Well past a quarter second of frames, with no input at all.
    for _ in 0..30 {
        out = frame();
    }
    assert!(!open.get(), "the layer closed after its timeout with no input: {:?}", closed.borrow());
    assert_eq!(*closed.borrow(), [CloseReason::Timeout], "the timeout closed it, and no other rule did");
    assert_eq!(popup_window(&out, palette), None, "its popup window closed with it");
}

/// A popup that a press in another window of the app opened stays open, also when its opener runs a second pass of the
/// frame it opens in, and a later press there closes it.
#[trial]
fn a_popup_window_stays_after_the_press_in_another_window_that_opened_it() {
    let windows = on_x11();
    windows.root_info(focus(true));
    windows.child_info(focus(true));
    let (open, again, closed) = (Cell::new(false), Cell::new(false), RefCell::new(Vec::new()));
    let frame = |root: Vec<Event>| {
        windows.frame(root, vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                if open.get() {
                    Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("popup").show(ui, |_, _| {});
                    if again.take() {
                        craft_ui::runtime::frame::discard_pass(ui.ctx(), "test");
                    }
                }
            });
        })
    };
    let at = Pos2::new(250.0, 250.0);
    frame(vec![]);
    let out = frame(vec![moved(at)]);
    let palette = builder_titled(&out, "tool").0;
    frame(vec![press(at), release(at)]);
    open.set(true);
    again.set(true);
    let mut out = frame(vec![]);
    for _ in 0..4 {
        out = frame(vec![]);
    }
    assert!(!again.get() && popup_window(&out, palette).is_some(), "the popup opened, its opener's pass repeated");
    assert_eq!(*closed.borrow(), [], "the press that opened it leaves it open");
    frame(vec![press(at), release(at)]);
    frame(vec![]);
    assert_eq!(closed.borrow().first(), Some(&CloseReason::Outside), "a later press in the main window closes it");
}

/// A scroll region in the body of a tool window takes the wheel over it: the body is the base of the window's own
/// viewport, not a layer above it.
#[trial]
fn a_scroll_region_in_a_tool_window_takes_the_wheel() {
    use craft_behavior::WheelTaker;
    use craft_ui::testing::wheel::{register, take};
    let windows = Windows::new();
    let view = egui::Id::unique("tool_window_view");
    let taken = Cell::new(None);
    let frame = |child: Vec<Event>| {
        windows.frame(vec![], child, |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                register(ui.ctx(), WheelTaker::new(view, Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0))).vertical(true).scrolls(true));
                if let Some(scroll) = take(ui.ctx(), view) {
                    taken.set(Some(scroll));
                }
            });
        })
    };
    for _ in 0..4 {
        frame(vec![moved(Pos2::new(20.0, 20.0))]);
    }
    frame(vec![wheel(-30.0)]);
    assert!(taken.get().is_some(), "the region in the tool window takes the wheel");
}

/// A window that a modal in another window blocks takes no wheel, as it takes no press or key: what is under the
/// pointer there does not scroll.
#[trial]
fn a_window_an_app_modal_in_another_window_blocks_takes_no_wheel() {
    use craft_behavior::WheelTaker;
    use craft_ui::testing::wheel::{register, take};
    for open in [false, true] {
        let windows = Windows::new();
        let view = egui::Id::unique("view");
        let taken = Cell::new(None);
        let frame = |events: Vec<Event>| {
            windows.frame(events, vec![], |ui| {
                register(ui.ctx(), WheelTaker::new(view, Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0))).vertical(true).scrolls(true));
                if let Some(scroll) = take(ui.ctx(), view) {
                    taken.set(Some(scroll));
                }
                if open {
                    ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                        let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                        Modal { common: Common::new(), props }.id_salt("modal").show(cui, |_, _| {});
                    });
                }
            })
        };
        for _ in 0..4 {
            frame(vec![moved(Pos2::new(200.0, 200.0))]);
        }
        frame(vec![wheel(-30.0)]);
        assert_eq!(taken.get().is_some(), !open, "modal open {open}: the view's share {:?}", taken.get());
    }
}

#[trial]
fn wheel_over_a_modal_never_reaches_a_view_under_it_during_a_drag() {
    use craft_behavior::WheelTaker;
    use craft_ui::testing::wheel::{register, take};
    let windows = Windows::new();
    let view = egui::Id::unique("dragging view");
    let modal_view = egui::Id::unique("modal view");
    let taken = Cell::new(None);
    let modal_taken = Cell::new(None);
    let open = Cell::new(false);
    let scrolls = Cell::new(false);
    let modal_rect = Cell::new(Rect::NOTHING);
    let seen = RefCell::new(Seen::default());
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            Probe::new(&seen).size(Vec2::splat(800.0)).sense(Sense::DRAG).show(ui);
            register(ui.ctx(), WheelTaker::new(view, Rect::from_min_size(Pos2::ZERO, Vec2::splat(800.0))).vertical(true).scrolls(true));
            if let Some(scroll) = take(ui.ctx(), view) {
                taken.set(Some(scroll));
            }
            if open.get() {
                let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                let modal = Modal { common: Common::new(), props }.id_salt("modal").show(ui, |ui, _| {
                    if scrolls.get() {
                        register(ui.ctx(), WheelTaker::new(modal_view, modal_rect.get()).vertical(true).scrolls(true));
                        if let Some(scroll) = take(ui.ctx(), modal_view) {
                            modal_taken.set(Some(scroll));
                        }
                    }
                });
                modal_rect.set(modal.output.rect);
            }
        })
    };
    let at = Pos2::new(30.0, 30.0);
    for _ in 0..4 {
        frame(vec![moved(at)]);
    }
    frame(vec![press(at)]);
    frame(vec![moved(Pos2::new(100.0, 30.0))]);
    assert!(windows.ctx.dragged_id().is_some(), "the drag is held before the modal opens");
    open.set(true);
    for _ in 0..4 {
        frame(vec![]);
    }
    let over_modal = modal_rect.get().center();
    frame(vec![moved(over_modal)]);
    frame(vec![wheel(-30.0)]);
    assert!(taken.get().is_none(), "wheel over the modal reached the view underneath: {:?}", taken.get());
    scrolls.set(true);
    for _ in 0..3 {
        frame(vec![]);
    }
    frame(vec![wheel(-30.0)]);
    assert!(modal_taken.get().is_some(), "the modal's own scroll region takes the wheel");
    assert!(taken.get().is_none(), "the background stays still when the modal scrolls");
}

/// A window that closes leaves the next frame's input, as an integration drops it, so the modal it showed in its last
/// pass blocks no other window: the root window's close request then reaches the app in that frame.
#[trial]
fn a_closed_windows_modal_no_longer_blocks_the_root_close() {
    let windows = Windows::new();
    modal_frame(&windows);
    windows.frame(vec![], vec![], |_| {});
    windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], ..ViewportInfo::default() });
    let (listed, asked) = (Cell::new(true), Cell::new(false));
    windows.frame(vec![], vec![], |ui| {
        listed.set(ui.ctx().input(|input| input.raw.viewports.contains_key(&child())));
        asked.set(craft_ui::runtime::windows::root_close_requested(ui.ctx()));
    });
    assert!(!listed.get(), "the closed window is gone from the input");
    assert!(asked.get(), "the closed window's modal refuses no close");
}

/// L-17: the user clicking the main window while a modal in another window blocks it brings the modal's window
/// forward with it, in the pass the main window gains focus; a pass without a focus change sends nothing.
#[trial]
fn a_blocking_modal_is_raised_when_the_main_window_gains_focus() {
    let windows = Windows::new();
    let focus = |on| ViewportInfo { focused: Some(on), ..ViewportInfo::default() };
    windows.root_info(focus(false));
    for _ in 0..4 {
        modal_frame(&windows);
    }
    assert!(!raised_child(&modal_frame(&windows)), "the main window stays unfocused: nothing is raised");
    windows.root_info(focus(true));
    assert!(raised_child(&modal_frame(&windows)), "the main window gained focus: the modal's window is raised");
    assert!(!raised_child(&modal_frame(&windows)), "the main window keeps focus: nothing more is raised");

    // A full-window dialog in a window of its own (the Camera Raw form) is raised the same way.
    let windows = Windows::new();
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::full_window("Workspace").show(ui, |_, _| {});
        })
    };
    windows.root_info(focus(false));
    let mut out = None;
    for _ in 0..4 {
        out = Some(frame());
    }
    let (dialog, _) = builder_titled(&out.expect("the frames ran"), "Workspace");
    let raised = |out: &Out| out.commands.iter().any(|(id, command)| *id == dialog && *command == ViewportCommand::Minimized(false));
    assert!(!raised(&frame()), "the main window stays unfocused: the dialog's window is not raised");
    windows.root_info(focus(true));
    assert!(raised(&frame()), "the main window gained focus: the dialog's window is raised");
}

/// A modal window that opens over a modal in another window comes first in the app's modal stack: the screen picker's
/// capture windows, one per monitor and all opened in one frame, take the click and the Escape that end the pick and
/// block none of each other, while the window of the Color Picker under them stays blocked until they close.
#[trial]
fn modal_windows_opened_over_a_modal_in_another_window_take_input_and_block_it() {
    let windows = Windows::new();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
    windows.child_info(ViewportInfo { inner_rect: Some(screen), focused: Some(true), ..ViewportInfo::default() });
    let titles = ["monitor 1", "monitor 2"];
    let seen = [RefCell::new(Seen::default()), RefCell::new(Seen::default())];
    let closed = RefCell::new(Vec::new());
    // The capture windows shown, in show order. The trial's renderer hands the child events to the first child pass of
    // the frame, so the order picks the window a click goes to.
    let frame = |shown: &[usize], root: Vec<Event>, child: Vec<Event>| {
        windows.frame(root, child, |ui| {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            Modal { common: Common::new(), props }.id_salt("color picker").show(ui, |_, _| {});
            for &at in shown {
                Capture::new(titles[at], screen, &closed).show(ui, |ui, _| {
                    Probe::new(&seen[at]).size(Vec2::splat(120.0)).sense(Sense::CLICK).show(ui);
                });
            }
        })
    };
    let (both, flipped) = ([0, 1], [1, 0]);
    let blocked = Some(Cursor::System(CursorIcon::NotAllowed));
    for _ in 0..3 {
        frame(&[], vec![], vec![]);
    }
    let mut out = frame(&both, vec![], vec![]);
    for _ in 0..3 {
        out = frame(&both, vec![], vec![]);
    }
    let captures = titles.map(|title| builder_titled(&out, title).0);

    let at = Pos2::new(50.0, 50.0);
    for order in [both, flipped] {
        frame(&order, vec![], vec![moved(at)]);
        frame(&order, vec![], vec![press(at)]);
        frame(&order, vec![], vec![release(at)]);
        frame(&order, vec![], vec![]);
    }
    let clicks: Vec<u32> = seen.iter().map(|seen| seen.borrow().activations).collect();
    assert_eq!(clicks, [1, 1], "a click reaches each capture window");

    assert_eq!(craft_ui::runtime::cursor::current(&windows.ctx), blocked, "the Color Picker's window is blocked");
    let mut sent = frame(&both, vec![moved(at), press(at)], vec![]).commands;
    sent.extend(frame(&both, vec![release(at)], vec![]).commands);
    assert!(
        sent.iter().any(|(id, command)| captures.contains(id) && *command == ViewportCommand::Focus),
        "a press in the Color Picker's window raises a capture window: {sent:?}"
    );

    frame(&both, vec![], vec![key_press(egui::Key::Escape, egui::Modifiers::NONE)]);
    frame(&both, vec![], vec![]);
    assert_eq!(*closed.borrow(), [CloseReason::Escape], "Escape closes the capture window, which ends the pick");
    for _ in 0..3 {
        frame(&[], vec![], vec![]);
    }
    assert_ne!(craft_ui::runtime::cursor::current(&windows.ctx), blocked, "the pick ended: the Color Picker's window takes input again");
}

/// A modal container in an OS window of its own over `over`, as the screen picker's capture windows mount, that adds
/// how it closed to `closed`.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Capture<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    closed: &'a RefCell<Vec<CloseReason>>,
}

impl<'a> Capture<'a> {
    fn new(title: &'static str, over: Rect, closed: &'a RefCell<Vec<CloseReason>>) -> Self {
        let mount = Mount::viewport_with(Overlay::modal().placed(over), WindowSpec::dialog().level(WindowLevel::AlwaysOnTop).taskbar(false));
        Capture { common: Common::new(), props: ContainerProps::new().mount(mount), closed }.label(title).id_salt(title)
    }
}

impl Component for Capture<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: CaptureStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Capture<'_> {
    fn closed(&mut self, why: CloseReason) {
        self.closed.borrow_mut().push(why);
    }
}

/// A container mounted in an OS viewport that opens as `spec`, with a body the trial gives it.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Palette {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Palette {
    fn new(title: &'static str, spec: Option<WindowSpec>) -> Self {
        let overlay = Overlay::floating();
        let mount = match spec {
            Some(spec) => Mount::viewport_with(overlay, spec),
            None => Mount::viewport(overlay),
        };
        Palette { common: Common::new(), props: ContainerProps::new().mount(mount) }.label(title).id_salt(title)
    }

    /// A tool window that may not be given less than `least`.
    fn at_least(title: &'static str, least: Vec2) -> Self {
        let mount = Mount::viewport_with(Overlay::floating().min_size(least), WindowSpec::tool());
        Palette { common: Common::new(), props: ContainerProps::new().mount(mount) }.label(title).id_salt(title)
    }

    /// A full-window container in a dialog window of its own, as a workspace that opens its own window mounts.
    fn full_window(title: &'static str) -> Self {
        let mount = Mount::viewport_with(Overlay::full_window(FocusPolicy::DIALOG), WindowSpec::dialog());
        Palette { common: Common::new(), props: ContainerProps::new().mount(mount) }.label(title).id_salt(title)
    }

    /// A container that covers the main window, as a workspace without a window of its own mounts.
    fn covering(title: &'static str) -> Self {
        Palette { common: Common::new(), props: ContainerProps::new().mount(Mount::FullWindow) }.label(title).id_salt(title)
    }

    /// A floating panel in a layer of the main window.
    fn floating(title: &'static str) -> Self {
        Palette { common: Common::new(), props: ContainerProps::new().mount(Mount::Layer(Overlay::floating())) }.label(title).id_salt(title)
    }
}

impl Component for Palette {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PaletteStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Palette {}

fn builder_titled<'a>(out: &'a craft_ui_test_kit::windows::Out, title: &str) -> (ViewportId, &'a ViewportBuilder) {
    let (id, builder) = out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some(title)).expect("the window asked to open");
    (*id, builder)
}

/// A palette stays above the app's windows while one of them has focus. Each frame's activity is decided once
/// every window has reported its focus in its own pass, and the palette's window is built with it in the next frame.
/// Focus moving from the main window to the palette's never drops the palette, though the main window's input still
/// lists the palette's window as unfocused in that frame; focus leaving every window drops it in the next frame, and
/// focus coming back raises it in the next frame again.
#[trial]
fn a_palette_drops_its_level_while_the_app_is_inactive() {
    let windows = Windows::new();
    let focus = |on| ViewportInfo { focused: Some(on), ..ViewportInfo::default() };
    // One frame in which the main window reports `main` and the palette's window, in its own pass, `palette`. Like an
    // integration, the kit lists the palette's window in the main window's input as it reported in its last pass.
    let frame = |main: bool, palette: bool| {
        windows.root_info(focus(main));
        let out = windows.frame(vec![], vec![], |ui| {
            windows.child_info(focus(palette));
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
        });
        builder_titled(&out, "tool").1.window_level
    };
    let on_top = Some(egui::WindowLevel::AlwaysOnTop);
    assert_eq!(frame(true, false), on_top, "the main window has focus");
    for _ in 0..2 {
        assert_eq!(frame(false, true), on_top, "focus moved to the palette's window: the app stays active in every frame");
    }
    // Focus leaves the palette's window, which the main window's input still lists as focused. Windows puts an
    // inactive app's palette at the bottom, since `Normal` there stands in front of other apps' windows.
    let inactive = Some(if cfg!(windows) { egui::WindowLevel::AlwaysOnBottom } else { egui::WindowLevel::Normal });
    frame(false, false);
    assert_eq!(frame(false, false), inactive, "the frame after focus left every window");
    frame(true, false);
    assert_eq!(frame(true, false), on_top, "the frame after the main window took focus again");
}

/// A palette stands as an ordinary window while an app-modal layer in the main window blocks it, so the modal is never
/// behind a palette: the frame after the modal opens builds the palette's window at the ordinary level, a later frame
/// raises the main window above it once, by its level (egui ignores `Focus` for a window that has focus), and the
/// palette stands above the app's windows again once the modal closes.
#[trial]
fn a_palette_stands_behind_the_window_that_holds_a_modal() {
    let windows = Windows::new();
    windows.root_info(ViewportInfo { focused: Some(true), ..ViewportInfo::default() });
    let frame = |modal: bool| {
        let out = windows.frame(vec![], vec![], |ui| {
            windows.child_info(ViewportInfo { focused: Some(false), ..ViewportInfo::default() });
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            if modal {
                let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                Modal { common: Common::new(), props }.id_salt("save prompt").show(ui, |_, _| {});
            }
        });
        let raise: Vec<ViewportCommand> = out
            .commands
            .iter()
            .filter(|(id, command)| *id == ViewportId::ROOT && matches!(command, ViewportCommand::WindowLevel(_) | ViewportCommand::Focus))
            .map(|(_, command)| command.clone())
            .collect();
        (builder_titled(&out, "tool").1.window_level, raise)
    };
    let (on_top, normal) = (Some(egui::WindowLevel::AlwaysOnTop), Some(egui::WindowLevel::Normal));
    assert_eq!(frame(false), (on_top, vec![]), "no modal: the palette stands above the main window");
    let frames: Vec<_> = (0..4).map(|_| frame(true)).collect();
    assert_eq!(frames.last().map(|(level, _)| *level), Some(normal), "the modal open: the palette is an ordinary window");
    let raises: Vec<usize> = frames.iter().enumerate().filter(|(_, (_, raise))| !raise.is_empty()).map(|(at, _)| at).collect();
    let lowered = frames.iter().position(|(level, _)| *level == normal);
    assert_eq!(raises.len(), 1, "the main window is raised once: {frames:?}");
    assert!(lowered.is_some_and(|lowered| raises[0] > lowered), "the raise follows the frame that lowered the palette: {frames:?}");
    let level = |level| ViewportCommand::WindowLevel(level);
    assert_eq!(
        frames[raises[0]].1,
        vec![level(egui::WindowLevel::AlwaysOnTop), level(egui::WindowLevel::Normal)],
        "the raise stands the main window above every window and back, without focus"
    );
    frame(false);
    assert_eq!(frame(false), (on_top, vec![]), "the modal closed: the palette stands above again");
}

/// A palette's window is hidden while the main window is minimized and shown again at its place when the main window
/// is restored, on Windows and Linux; a document window stays. On macOS a minimized main window leaves the app active,
/// and its palettes stay.
#[trial]
fn palettes_hide_while_the_main_window_is_minimized() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())));
        let frame = |minimized: bool| {
            windows.root_info(ViewportInfo { minimized: Some(minimized), ..ViewportInfo::default() });
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
                Palette::new("doc", Some(WindowSpec::document())).show(ui, |_, _| {});
            })
        };
        let first = frame(false);
        let (tool, doc) = (builder_titled(&first, "tool").0, builder_titled(&first, "doc").0);
        frame(false);
        let commands = |minimized: bool| -> Vec<(ViewportId, ViewportCommand)> { (0..3).flat_map(|_| frame(minimized).commands).collect() };
        let sent = |commands: &[(ViewportId, ViewportCommand)], to: ViewportId| -> Vec<ViewportCommand> {
            commands.iter().filter(|(id, _)| *id == to).map(|(_, command)| command.clone()).collect()
        };
        let (minimized, restored) = (commands(true), commands(false));
        let hides = os != Os::Mac;
        let visible = |on: bool| if hides { vec![ViewportCommand::Visible(on)] } else { vec![] };
        let (tool_minimized, doc_minimized) = (sent(&minimized, tool), sent(&minimized, doc));
        let (tool_restored, doc_restored) = (sent(&restored, tool), sent(&restored, doc));
        assert_eq!(tool_minimized, visible(false), "{os:?}: the main window minimized: the palette is hidden, and nothing else is sent");
        assert_eq!(tool_restored, visible(true), "{os:?}: the main window restored: the palette is shown where it was");
        assert_eq!((doc_minimized, doc_restored), (vec![], vec![]), "{os:?}: a document window is left as it is");
    }
}

/// Windows activates a palette window it shows again after the main window is restored: the main window, which has the
/// focus as it is restored, gets the focus back once. A palette the user focuses later, or without a restore, keeps it.
#[trial]
fn a_palette_shown_again_after_a_restore_gives_the_focus_back_to_the_main_window() {
    let focus_to_root = |out: &Out| out.commands.iter().filter(|(id, command)| *id == ViewportId::ROOT && *command == ViewportCommand::Focus).count();
    // A main window minimized and restored with one palette open; returns the windows, a frame and the palette.
    let restored = || {
        let windows =
            Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), Arc::new(FakeSystem::new())));
        let frame = |windows: &Windows, minimized: bool, root_focused: bool| {
            windows.root_info(ViewportInfo { minimized: Some(minimized), focused: Some(root_focused), ..ViewportInfo::default() });
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            })
        };
        let first = frame(&windows, false, true);
        let tool = builder_titled(&first, "tool").0;
        for _ in 0..3 {
            assert_eq!(focus_to_root(&frame(&windows, false, true)), 0, "the palette open beside the focused main window");
        }
        for _ in 0..3 {
            frame(&windows, true, false);
        }
        let shown = (0..3).any(|_| frame(&windows, false, true).commands.contains(&(tool, ViewportCommand::Visible(true))));
        assert!(shown, "the main window restored: the palette is shown again");
        (windows, frame, tool)
    };

    let (windows, frame, tool) = restored();
    windows.focus(tool);
    let back: usize = (0..4).map(|_| focus_to_root(&frame(&windows, false, false))).sum();
    assert_eq!(back, 1, "the shown palette took the focus: the main window gets it back once");

    let (windows, frame, tool) = restored();
    for _ in 0..40 {
        assert_eq!(focus_to_root(&frame(&windows, false, true)), 0, "the main window keeps the focus");
    }
    windows.focus(tool);
    let back: usize = (0..4).map(|_| focus_to_root(&frame(&windows, false, false))).sum();
    assert_eq!(back, 0, "a palette the user focuses well after the restore keeps the focus");

    // The main window is minimized again: in the frame that reports it, and in the frame that hides the palette, the
    // palette reporting the focus gives none back, which would restore the main window.
    let restores = |out: &Out| {
        focus_to_root(out)
            + out.commands.iter().filter(|(id, command)| *id == ViewportId::ROOT && *command == ViewportCommand::Minimized(false)).count()
    };
    for late in [false, true] {
        let (windows, frame, tool) = restored();
        let mut back = 0;
        if late {
            back += restores(&frame(&windows, true, false));
        }
        windows.focus(tool);
        back += (0..4).map(|_| restores(&frame(&windows, true, false))).sum::<usize>();
        assert_eq!(back, 0, "the main window minimized again as the palette took the focus: the palette gives none back (late: {late})");
    }

    let (windows, frame, tool) = restored();
    windows.focus(tool);
    assert_eq!(focus_to_root(&frame(&windows, false, false)), 1, "the shown palette took the focus: the main window gets it back");
    // The palette gives the focus up before the main window reports it: the app is not away, and the palette stays on top.
    windows.focus(ViewportId::from_hash_of("no window"));
    for _ in 0..3 {
        let level = builder_titled(&frame(&windows, false, false), "tool").1.window_level;
        assert_eq!(level, Some(egui::WindowLevel::AlwaysOnTop), "the focus is on its way to the main window");
    }

    // Ctrl+F6 moves the focus to the shown palette before it takes the focus: the user's move stands.
    let (windows, _, tool) = restored();
    windows.root_info(ViewportInfo { minimized: Some(false), focused: Some(true), ..ViewportInfo::default() });
    let ctrl_f6 = craft_ui::testing::input::key_press(egui::Key::F6, egui::Modifiers::CTRL);
    craft_ui::runtime::frame::take_output(&windows.ctx);
    let cycled = windows.frame(vec![ctrl_f6], vec![], |ui| {
        Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
    });
    // The app takes the frame's output before the next frame, which acts on the fired Ctrl+F6.
    craft_ui::runtime::frame::take_output(&windows.ctx);
    let next = frame(&windows, false, true);
    assert!([cycled, next].iter().any(|out| out.commands.contains(&(tool, ViewportCommand::Focus))), "Ctrl+F6 focuses the palette");
    windows.focus(tool);
    let back: usize = (0..4).map(|_| focus_to_root(&frame(&windows, false, false))).sum();
    assert_eq!(back, 0, "a palette the user focused with Ctrl+F6 keeps the focus");
}

/// Two palettes shown again after a restore: the one that takes the focus gives it back once, the other gives none
/// back when it takes the focus later, and a third window that takes the focus ends the wait for the main window.
#[trial]
fn a_third_window_taking_the_focus_ends_the_focus_return() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), Arc::new(FakeSystem::new())));
    let frame = |minimized: bool, root_focused: bool| {
        windows.root_info(ViewportInfo { minimized: Some(minimized), focused: Some(root_focused), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            Palette::new("other", Some(WindowSpec::tool())).show(ui, |_, _| {});
        })
    };
    let focus_to_root = |out: &Out| out.commands.iter().filter(|(id, command)| *id == ViewportId::ROOT && *command == ViewportCommand::Focus).count();
    let first = frame(false, true);
    let tool = builder_titled(&first, "tool").0;
    let other = builder_titled(&first, "other").0;
    for _ in 0..3 {
        frame(false, true);
    }
    for _ in 0..3 {
        frame(true, false);
    }
    let shown = (0..3).any(|_| frame(false, true).commands.contains(&(tool, ViewportCommand::Visible(true))));
    assert!(shown, "the main window restored: the palettes are shown again");
    windows.focus(tool);
    assert_eq!(focus_to_root(&frame(false, false)), 1, "the shown palette took the focus: the main window gets it back");
    windows.focus(other);
    let back: usize = (0..3).map(|_| focus_to_root(&frame(false, false))).sum();
    assert_eq!(back, 0, "the other palette took the focus from the first: it gives none back");
    windows.focus(ViewportId::from_hash_of("no window"));
    for _ in 0..2 {
        frame(false, false);
    }
    let away = builder_titled(&frame(false, false), "tool").1.window_level;
    assert_ne!(away, Some(egui::WindowLevel::AlwaysOnTop), "a third window took the focus: none is on its way to the main window");
}

/// On Wayland a palette shown again does not ask for the user's attention for the main window.
#[trial]
fn a_palette_shown_again_on_wayland_asks_no_attention_for_the_main_window() {
    let windows = Windows::with(InstallSpec::new(
        ShellInfo::default().os(Os::Linux).backend(Backend::Wayland).caps(Caps::native(Os::Linux)),
        Arc::new(FakeSystem::new()),
    ));
    let frame = |minimized: bool, root_focused: bool| {
        windows.root_info(ViewportInfo { minimized: Some(minimized), focused: Some(root_focused), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
        })
    };
    let first = frame(false, true);
    let tool = builder_titled(&first, "tool").0;
    for _ in 0..3 {
        frame(false, true);
    }
    for _ in 0..3 {
        frame(true, false);
    }
    let shown = (0..3).any(|_| frame(false, true).commands.contains(&(tool, ViewportCommand::Visible(true))));
    assert!(shown, "the main window restored: the palette is shown again");
    windows.focus(tool);
    let to_root: usize = (0..4)
        .map(|_| {
            frame(false, false)
                .commands
                .iter()
                .filter(|(id, command)| {
                    *id == ViewportId::ROOT && matches!(command, ViewportCommand::Focus | ViewportCommand::RequestUserAttention(_))
                })
                .count()
        })
        .sum();
    assert_eq!(to_root, 0, "the main window gets no attention request");
}

/// The root's input can list a child window passes behind the child's own pass (wordcraft#8838). A palette whose own
/// pass already saw another palette lose the focus does not read that palette's stale listing as a third window that
/// took the focus: the shown palette still gives the focus back to the main window.
#[trial]
fn a_stale_listing_of_another_palette_does_not_end_the_focus_return() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), Arc::new(FakeSystem::new())));
    let frame = |minimized: bool, root_focused: bool| {
        windows.root_info(ViewportInfo { minimized: Some(minimized), focused: Some(root_focused), ..ViewportInfo::default() });
        windows.frame(vec![], vec![], |ui| {
            // The other palette's pass runs first, so the shown palette's pass reads its own facts.
            Palette::new("other", Some(WindowSpec::tool())).show(ui, |_, _| {});
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
        })
    };
    let focus_to_root = |out: &Out| out.commands.iter().filter(|(id, command)| *id == ViewportId::ROOT && *command == ViewportCommand::Focus).count();
    let tool = builder_titled(&frame(false, true), "tool").0;
    for _ in 0..3 {
        frame(false, true);
    }
    for _ in 0..3 {
        frame(true, false);
    }
    let shown = (0..3).any(|_| frame(false, true).commands.contains(&(tool, ViewportCommand::Visible(true))));
    assert!(shown, "the main window restored: the palettes are shown again");
    // The root's input still lists every child as focused.
    windows.child_listed(Some(ViewportInfo { focused: Some(true), minimized: Some(false), ..ViewportInfo::default() }));
    windows.focus(tool);
    let back: usize = (0..4).map(|_| focus_to_root(&frame(false, false))).sum();
    assert_eq!(back, 1, "the shown palette took the focus: the main window gets it back once");
}

/// A palette in a windowless root, opened before a document window, shown again after the documents are restored.
/// Returns the windows, the frame, the document window and the palette.
fn windowless_palette_restored() -> (Windows, impl Fn(&Windows) -> Out, ViewportId, ViewportId) {
    let windows = Windows::with(
        InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), Arc::new(FakeSystem::new())).windowless_root(),
    );
    let frame = |windows: &Windows| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            Palette::new("doc", Some(WindowSpec::document())).show(ui, |_, _| {});
        })
    };
    let restored = ViewportInfo { minimized: Some(false), ..ViewportInfo::default() };
    windows.child_info(restored.clone());
    let first = frame(&windows);
    let (tool, doc) = (builder_titled(&first, "tool").0, builder_titled(&first, "doc").0);
    windows.focus(doc);
    for _ in 0..3 {
        frame(&windows);
    }
    windows.child_info(ViewportInfo { minimized: Some(true), ..ViewportInfo::default() });
    windows.focus(ViewportId::from_hash_of("no window"));
    for _ in 0..3 {
        frame(&windows);
    }
    windows.child_info(restored);
    let shown = (0..3).any(|_| frame(&windows).commands.contains(&(tool, ViewportCommand::Visible(true))));
    assert!(shown, "the document restored: the palette is shown again");
    (windows, frame, doc, tool)
}

/// A windowless root's focus goes back to the document window that had it last, which is resolved when the palette is
/// shown again: once the palette has the focus, the root's owner is the palette itself.
#[trial]
fn a_palette_shown_again_in_a_windowless_root_gives_the_focus_back_to_the_document() {
    let (windows, frame, doc, tool) = windowless_palette_restored();
    windows.focus(tool);
    let out: Vec<Out> = (0..4).map(|_| frame(&windows)).collect();
    let to = |viewport: ViewportId| {
        out.iter().flat_map(|out| &out.commands).filter(|(id, command)| *id == viewport && *command == ViewportCommand::Focus).count()
    };
    assert_eq!(to(doc), 1, "the shown palette took the focus: the document window gets it back once");
    assert_eq!(to(tool), 0, "the palette is not focused again");
}

/// The document window is minimized again in the frame its palette takes the focus, while the root's input still lists
/// it as restored. The palette's pass runs before the document window's: the document window's own pass decides, and
/// it is not given the focus, which would restore it.
#[trial]
fn a_document_minimized_before_its_pass_gets_no_focus_back() {
    let (windows, frame, doc, tool) = windowless_palette_restored();
    windows.child_listed(Some(ViewportInfo { minimized: Some(false), focused: Some(false), ..ViewportInfo::default() }));
    windows.child_info(ViewportInfo { minimized: Some(true), ..ViewportInfo::default() });
    windows.focus(tool);
    let restores: usize = (0..4)
        .map(|_| {
            frame(&windows)
                .commands
                .iter()
                .filter(|(id, command)| *id == doc && matches!(command, ViewportCommand::Focus | ViewportCommand::Minimized(false)))
                .count()
        })
        .sum();
    assert_eq!(restores, 0, "the document window minimized again gets no focus");
}

/// A tool window asks for the Windows tool-window style, and a document window, a tool window with a taskbar entry
/// and a tool window whose spec turns into a document window's do not.
#[trial]
fn tool_windows_ask_for_the_windows_tool_window_style() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), Arc::new(FakeSystem::new())));
    let frame = |document: bool| {
        windows.frame(vec![], vec![], |ui| {
            let spec = if document { WindowSpec::document() } else { WindowSpec::tool() };
            Palette::new("tool", Some(spec)).show(ui, |_, _| {});
            Palette::new("listed", Some(WindowSpec::tool().taskbar(true))).show(ui, |_, _| {});
            Palette::new("doc", Some(WindowSpec::document())).show(ui, |_, _| {});
        })
    };
    let first = frame(false);
    assert_eq!(builder_titled(&first, "tool").1.tool_window, Some(true), "a tool window has the style");
    assert_eq!(builder_titled(&first, "listed").1.tool_window, Some(false), "a tool window with a taskbar entry does not");
    assert_eq!(builder_titled(&first, "doc").1.tool_window, Some(false), "a document window does not");
    frame(false);
    let turned = frame(true);
    assert_eq!(builder_titled(&turned, "tool").1.tool_window, Some(false), "the window turned into a document window drops the style");
}

/// A full-window container mounted in its own window opens a resizable OS window titled as the container where
/// viewports are available, and covers the main window's content where they are not.
#[trial]
fn a_full_window_viewport_fills_the_main_window_without_viewports_and_opens_its_own_with_them() {
    let windows = Windows::new();
    let mut out = None;
    for _ in 0..4 {
        out = Some(windows.frame(vec![], vec![], |ui| {
            Palette::full_window("Workspace").show(ui, |_, _| {});
        }));
    }
    let out = out.expect("the frames ran");
    let (_, builder) = builder_titled(&out, "Workspace");
    assert_eq!(builder.resizable, Some(true), "the user sizes the workspace's window");

    let without = ShellInfo::default().caps(Caps::native(Os::Linux).difference(Caps::VIEWPORTS));
    let windows = Windows::with(InstallSpec::new(without, Arc::new(FakeSystem::new())));
    let content = Cell::new(Rect::NOTHING);
    let mut out = None;
    for _ in 0..4 {
        out = Some(windows.frame(vec![], vec![], |ui| {
            content.set(ui.ctx().content_rect());
            Palette::full_window("Workspace").show(ui, |_, _| {});
        }));
    }
    let out = out.expect("the frames ran");
    assert!(out.builders.iter().all(|(_, builder)| builder.title.as_deref() != Some("Workspace")), "no OS window opens");
    let (_, tree) = out.trees.iter().rfind(|(id, _)| *id == ViewportId::ROOT).expect("the root's tree");
    let shown = tree.keys().into_iter().find(|key| tree.role_of(*key) == Some(Role::GROUP) && tree.name_of(*key) == Some("Workspace"));
    assert_eq!(shown.and_then(|key| tree.bounds_of(key)), Some(content.get()), "the workspace covers the main window");
}

/// FW3: a viewport mount opened from a full-screen window, or from a maximized one on Wayland, shows in that window
/// instead of a window of its own: a window opened over it would cover it, the compositor would send it no frames, and
/// the dialog drawn inside them would freeze. A main window that goes full screen under an open dialog takes the dialog
/// in, and the dialog stays open.
#[trial]
fn a_viewport_mount_stays_in_a_full_screen_or_wayland_maximized_window() {
    let state =
        |fullscreen: bool, maximized: bool| ViewportInfo { fullscreen: Some(fullscreen), maximized: Some(maximized), ..ViewportInfo::default() };
    let frame = |windows: &Windows| {
        windows.frame(vec![], vec![], |ui| {
            Palette::full_window("Workspace").show(ui, |_, _| {});
        })
    };
    let own_window = |out: &Out| out.builders.iter().any(|(_, builder)| builder.title.as_deref() == Some("Workspace"));
    let in_root = |out: &Out| {
        out.trees.iter().rfind(|(id, _)| *id == ViewportId::ROOT).is_some_and(|(_, tree)| {
            tree.keys().into_iter().any(|key| tree.role_of(key) == Some(Role::GROUP) && tree.name_of(key) == Some("Workspace"))
        })
    };
    let cases = [
        (Backend::X11, false, false, true),
        (Backend::X11, true, false, false),
        (Backend::X11, false, true, true),
        (Backend::Wayland, false, false, true),
        (Backend::Wayland, true, false, false),
        (Backend::Wayland, false, true, false),
    ];
    for (backend, fullscreen, maximized, own) in cases {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().backend(backend), Arc::new(FakeSystem::new())));
        windows.root_info(state(fullscreen, maximized));
        let mut out = None;
        for _ in 0..4 {
            out = Some(frame(&windows));
        }
        let out = out.expect("the frames ran");
        let case = format!("{backend:?}, full screen {fullscreen}, maximized {maximized}");
        assert_eq!(own_window(&out), own, "{case}: a window of its own");
        assert_eq!(in_root(&out), !own, "{case}: shown in the main window");
    }

    let windows = Windows::with(InstallSpec::new(ShellInfo::default().backend(Backend::X11), Arc::new(FakeSystem::new())));
    for _ in 0..4 {
        frame(&windows);
    }
    assert!(own_window(&frame(&windows)), "a normal main window: the dialog opens its own window");
    windows.root_info(state(true, false));
    let mut out = None;
    for _ in 0..4 {
        out = Some(frame(&windows));
    }
    let out = out.expect("the frames ran");
    assert!(!own_window(&out) && in_root(&out), "the main window went full screen: the dialog shows in it and is still open");
}

/// A viewport mount whose spec opens over a full-screen window (a presenter's window beside its show) keeps a window
/// of its own from a full-screen, or on Wayland maximized, main window, where a mount without it shows in that window.
#[trial]
fn a_viewport_mount_that_opens_over_full_screen_keeps_its_own_window() {
    let frame = |windows: &Windows| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("Presenter", Some(WindowSpec::tool().over_full_screen(true))).show(ui, |_, _| {});
            Palette::new("Tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
        })
    };
    let own_window = |out: &Out, title: &str| out.builders.iter().any(|(_, builder)| builder.title.as_deref() == Some(title));
    for (backend, fullscreen, maximized) in [(Backend::X11, true, false), (Backend::Wayland, true, false), (Backend::Wayland, false, true)] {
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().backend(backend), Arc::new(FakeSystem::new())));
        windows.root_info(ViewportInfo { fullscreen: Some(fullscreen), maximized: Some(maximized), ..ViewportInfo::default() });
        let mut out = None;
        for _ in 0..4 {
            out = Some(frame(&windows));
        }
        let out = out.expect("the frames ran");
        let case = format!("{backend:?}, full screen {fullscreen}, maximized {maximized}");
        assert!(own_window(&out, "Presenter"), "{case}: the window that opens over full screen has its own");
        assert!(!own_window(&out, "Tool"), "{case}: another mount shows in the main window");
    }
}

/// A container whose header the OS title bar stands for, recording whether its header ran.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Titled {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    header: Rc<Cell<bool>>,
}

impl Component for Titled {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: TitledStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Titled {
    fn header(&mut self, _: &mut egui::Ui, _: &mut craft_ui::contract::BodyCx<'_>) {
        self.header.set(true);
    }
}

/// A header the OS title bar stands for is left out in an OS window of its own whose frame the OS draws, and kept in
/// a window the app frames and in the layer that stands in for the window over a full-screen main window.
#[trial]
fn the_os_title_bar_stands_for_a_header_only_in_an_os_framed_window() {
    let header_ran = |windows: &Windows, chrome: WindowChrome| {
        let ran = Rc::new(Cell::new(false));
        for _ in 0..3 {
            ran.set(false);
            windows.frame(vec![], vec![], |ui| {
                let mount = Mount::viewport_with(Overlay::floating(), WindowSpec::document().chrome(chrome));
                let props = ContainerProps::new().mount(mount).header(craft_ui::contract::HeaderRegion::new().os_title(true));
                Titled { common: Common::new(), props, header: Rc::clone(&ran) }.label("Second").id_salt("second").show(ui, |_, _| {});
            });
        }
        ran.get()
    };
    assert!(!header_ran(&Windows::new(), WindowChrome::Native), "the OS title bar stands for the header");
    assert!(header_ran(&Windows::new(), WindowChrome::Integrated), "a window the app frames keeps the header");
    let layer = Windows::new();
    layer.root_info(ViewportInfo { fullscreen: Some(true), ..ViewportInfo::default() });
    assert!(header_ran(&layer, WindowChrome::Native), "the layer keeps the header");
}

/// A window sized by its content sends no size before it has reported its place, so it never opens at what its body
/// took in room the OS has not given; once it has reported, it takes its content's size.
#[trial]
fn a_content_sized_window_takes_its_content_size_once_it_reported_its_place() {
    const CONTENT: Vec2 = Vec2::new(200.0, 100.0);
    const GIVEN: Vec2 = Vec2::new(400.0, 300.0);
    let windows = Windows::new();
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                ui.allocate_exact_size(CONTENT, egui::Sense::hover());
            });
        })
    };
    let sizes = |out: &Out| -> Vec<Vec2> {
        let sent = out.commands.iter().filter(|(id, _)| *id != ViewportId::ROOT);
        sent.filter_map(|(_, command)| match command {
            ViewportCommand::InnerSize(size) => Some(*size),
            _ => None,
        })
        .collect()
    };

    let first = frame();
    let opened = first.builders.iter().filter(|(_, builder)| builder.title.as_deref() == Some("tool"));
    assert!(opened.clone().count() > 0, "the window asked to open");
    assert!(opened.clone().all(|(_, builder)| builder.inner_size.is_none()), "the window opens with no size of its own");
    assert_eq!(sizes(&first), Vec::<Vec2>::new(), "no size goes out before the window reports its place");

    let given = Rect::from_min_size(Pos2::new(100.0, 100.0), GIVEN);
    let reported = ViewportInfo { inner_rect: Some(given), outer_rect: Some(given), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() };
    windows.child_info(reported);
    let sent: Vec<Vec2> = (0..3).flat_map(|_| sizes(&frame())).collect();
    let taken = sent.last().copied().expect("the window takes a size once it reported its place");
    assert!(
        taken.x >= CONTENT.x && taken.y >= CONTENT.y && taken.x < GIVEN.x && taken.y < GIVEN.y,
        "the window takes its content's size, not the room the OS gave it: {taken:?}"
    );
}

/// photocraft#16595: a full-window container in a window of its own keeps the size the window has. Its body takes
/// less than the window (side panels, header and footer are no part of it), and the window was sent that size each
/// frame, so it shrank until it was a pixel wide.
#[trial]
fn a_full_window_viewport_keeps_its_window_size() {
    const GIVEN: Vec2 = Vec2::new(1000.0, 700.0);
    let windows = Windows::new();
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::full_window("Workspace").show(ui, |ui, _| {
                ui.allocate_exact_size(Vec2::new(300.0, 200.0), egui::Sense::hover());
            });
        })
    };
    let (dialog, _) = builder_titled(&frame(), "Workspace");
    let report = |size: Vec2| {
        let rect = Rect::from_min_size(Pos2::new(100.0, 100.0), size);
        windows.child_info(ViewportInfo {
            inner_rect: Some(rect),
            outer_rect: Some(rect),
            native_pixels_per_point: Some(1.0),
            ..ViewportInfo::default()
        });
    };
    let sizes_sent = || -> Vec<Vec2> {
        (0..6)
            .flat_map(|_| frame().commands)
            .filter_map(|(id, command)| match command {
                ViewportCommand::InnerSize(size) if id == dialog => Some(size),
                _ => None,
            })
            .collect()
    };
    report(GIVEN);
    assert_eq!(sizes_sent(), Vec::<Vec2>::new(), "the workspace's window keeps the size it has");
    report(Vec2::new(1200.0, 820.0));
    assert_eq!(sizes_sent(), Vec::<Vec2>::new(), "a size the user gives the window is kept too");
}

/// Placing a minimized window below its smallest inner size restores it and lowers that size to the placed one, so the
/// window takes the place it is given.
#[trial]
fn placing_a_minimized_window_below_its_minimum_restores_it_at_the_placed_size() {
    const PLACED: Rect = Rect { min: Pos2::new(10.0, 20.0), max: Pos2::new(50.0, 50.0) };
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::at_least("tool", Vec2::new(200.0, 150.0)).show(ui, |_, _| {});
        })
    };
    let first = frame();
    let (id, _) = builder_titled(&first, "tool");
    let given = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(400.0, 300.0));
    windows.child_info(ViewportInfo {
        inner_rect: Some(given),
        outer_rect: Some(given),
        native_pixels_per_point: Some(1.0),
        minimized: Some(true),
        ..ViewportInfo::default()
    });
    frame();
    frame();
    assert!(WindowHost::of(&windows.ctx).set_outer(id, PLACED), "the commands went out");
    let sent: Vec<ViewportCommand> = frame().commands.into_iter().filter(|(window, _)| *window == id).map(|(_, command)| command).collect();
    assert!(sent.contains(&ViewportCommand::Minimized(false)), "the window is restored: {sent:?}");
    assert!(sent.contains(&ViewportCommand::InnerSize(PLACED.size())), "the window takes the placed size: {sent:?}");
    let lowered = sent.iter().find_map(|command| match command {
        ViewportCommand::MinInnerSize(size) => Some(*size),
        _ => None,
    });
    let lowered = lowered.expect("the minimum went below the placed size");
    assert!(lowered.x <= PLACED.width() && lowered.y <= PLACED.height(), "the minimum fits the placed size: {lowered:?}");
}

/// On a desktop of two monitors at different scales, a window whose corner lies on the second reports the second as
/// its monitor, and, with no scale of its own from the platform, takes that monitor's scale: one rule finds both.
#[trial]
fn a_window_on_the_second_of_two_monitors_reports_that_monitor_and_its_scale() {
    use craft_behavior::{Monitor, MonitorKey};
    let system = Arc::new(FakeSystem::new());
    let first = Monitor::new(MonitorKey::new("first", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
    let second = Monitor::new(MonitorKey::new("second", [2880, 1800]), [1920, 0], [2880, 1800], 2.0);
    system.set_monitors(vec![first, second.clone()]);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
        })
    };
    let (id, _) = builder_titled(&frame(), "tool");
    // 2000 points is past the first monitor at its scale of 1 and, at 4000 pixels, inside the second at its scale of 2.
    let placed = Rect::from_min_size(Pos2::new(2000.0, 100.0), Vec2::new(400.0, 300.0));
    windows.child_info(ViewportInfo { inner_rect: Some(placed), outer_rect: Some(placed), ..ViewportInfo::default() });
    frame();
    frame();
    let host = WindowHost::of(&windows.ctx);
    assert_eq!(host.monitor_of(id).map(|monitor| monitor.key), Some(second.key), "the window is on the second monitor");
    assert_eq!(host.facts(id).and_then(|facts| facts.scale), Some(second.scale), "the window takes the second monitor's scale");
}

/// The monitor a window with a reported scale lies on, on a desktop of two monitors at different scales. On Windows a
/// window's points are its physical pixels over its own scale: a window at pixel 2200 on a scale-2 monitor right of a
/// scale-1 one reports its corner at 1100 points, and is on the second monitor, though 1100 at the first monitor's
/// scale lies inside the first. On macOS a window's points are desktop points and each monitor's pixel area is its
/// points at its own scale: a scale-1 window at 1500 points, right of a scale-2 monitor 1440 points wide, is on the
/// second monitor, though 1500 at the window's scale lies inside the first monitor's pixels. At interface zoom 2 a
/// window's points are halved again: a window at pixel 2200 on the scale-2 monitor reports 550 points.
#[trial]
fn a_window_with_its_own_scale_reports_the_monitor_under_it_on_a_mixed_scale_desktop() {
    use craft_behavior::{Monitor, MonitorKey};
    use craft_ui::runtime::env::{RootEnv, Scale};
    let monitor_at = |os: Os, monitors: Vec<Monitor>, corner: Pos2, scale: f32, zoom: f32| {
        let system = Arc::new(FakeSystem::new());
        system.set_monitors(monitors);
        let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), system));
        windows.root_env(RootEnv::new().scale(Scale::new(zoom)));
        let frame = || {
            windows.frame(vec![], vec![], |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            })
        };
        let (id, _) = builder_titled(&frame(), "tool");
        let placed = Rect::from_min_size(corner, Vec2::new(300.0, 200.0));
        windows.child_info(ViewportInfo {
            inner_rect: Some(placed),
            outer_rect: Some(placed),
            native_pixels_per_point: Some(scale),
            ..ViewportInfo::default()
        });
        frame();
        frame();
        WindowHost::of(&windows.ctx).monitor_of(id).map(|monitor| monitor.key.name)
    };
    let first = Monitor::new(MonitorKey::new("first", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
    let second = Monitor::new(MonitorKey::new("second", [3840, 2160]), [1920, 0], [3840, 2160], 2.0);
    let found = monitor_at(Os::Windows, vec![first.clone(), second.clone()], Pos2::new(1100.0, 50.0), 2.0, 1.0);
    assert_eq!(found.as_deref(), Some("second"), "Windows: the window is on the second monitor");
    let found = monitor_at(Os::Windows, vec![first, second], Pos2::new(550.0, 25.0), 2.0, 2.0);
    assert_eq!(found.as_deref(), Some("second"), "Windows at zoom 2: the window is on the second monitor");
    let first = Monitor::new(MonitorKey::new("first", [2880, 1800]), [0, 0], [2880, 1800], 2.0);
    let second = Monitor::new(MonitorKey::new("second", [1920, 1080]), [1440, 0], [1920, 1080], 1.0);
    let found = monitor_at(Os::Mac, vec![first, second], Pos2::new(1500.0, 50.0), 1.0, 1.0);
    assert_eq!(found.as_deref(), Some("second"), "macOS: the window is on the second monitor");
    let first = Monitor::new(MonitorKey::new("first", [3840, 2160]), [0, 0], [3840, 2160], 2.0);
    let second = Monitor::new(MonitorKey::new("second", [1920, 1080]), [3840, 0], [1920, 1080], 1.0);
    let found = monitor_at(Os::Windows, vec![first, second], Pos2::new(3840.0, 50.0), 1.0, 1.0);
    assert_eq!(found.as_deref(), Some("second"), "Windows: a window at the seam is on the monitor it starts");
    let first = Monitor::new(MonitorKey::new("first", [1920, 1080]), [0, 0], [1920, 1080], 1.25);
    let second = Monitor::new(MonitorKey::new("second", [1920, 1080]), [1920, 0], [1920, 1080], 1.25);
    let corner = Pos2::new(1920.0 / (1.25 * 0.9), 50.0);
    let found = monitor_at(Os::Windows, vec![first, second], corner, 1.25, 0.9);
    assert_eq!(found.as_deref(), Some("second"), "Windows at scale 1.25 and zoom 0.9: a window at the seam is on the monitor it starts");
}

/// The monitor of the main window asked in its own pass while the interface zoom changes from 1 to 2. The window's
/// corner at pixel 1100 on the first of two scale-1 monitors is listed at 1100 points in the input measured before the
/// pass applies the new zoom, and at 550 points after.
#[trial]
fn the_main_windows_monitor_across_a_zoom_change_stays_the_monitor_under_it() {
    use craft_behavior::{Monitor, MonitorKey};
    use craft_ui::runtime::env::{RootEnv, Scale};
    let system = Arc::new(FakeSystem::new());
    let first = Monitor::new(MonitorKey::new("first", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
    let second = Monitor::new(MonitorKey::new("second", [1920, 1080]), [1920, 0], [1920, 1080], 1.0);
    system.set_monitors(vec![first, second]);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), system));
    let placed_at = |x: f32| {
        let placed = Rect::from_min_size(Pos2::new(x, 50.0), Vec2::new(600.0, 400.0));
        ViewportInfo { inner_rect: Some(placed), outer_rect: Some(placed), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() }
    };
    let seen = std::cell::RefCell::new(Vec::new());
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            let found = WindowHost::of(ui.ctx()).monitor_of(egui::ViewportId::ROOT).map(|monitor| monitor.key.name);
            seen.borrow_mut().push((ui.ctx().zoom_factor(), found));
        })
    };
    windows.root_info(placed_at(1100.0));
    frame();
    frame();
    windows.root_env(RootEnv::new().scale(Scale::new(2.0)));
    frame();
    windows.root_info(placed_at(550.0));
    frame();
    frame();
    let seen = seen.into_inner();
    assert!(seen.iter().any(|(zoom, _)| *zoom == 2.0), "the interface zoom became 2: {seen:?}");
    assert!(seen.iter().all(|(_, found)| found.as_deref() == Some("first")), "the main window stays on the first monitor: {seen:?}");
}

/// A dialog opened from a main window at interface zoom 2 is placed on the owner's monitor. The owner at pixel 2000 on
/// the second of two scale-1 monitors reports 1000 points, and that monitor spans points 960 to 1920 at zoom 2.
#[trial]
fn a_dialog_opened_at_interface_zoom_2_is_placed_on_its_owners_monitor() {
    use craft_behavior::{Monitor, MonitorKey};
    use craft_ui::runtime::env::{RootEnv, Scale};
    let system = Arc::new(FakeSystem::new());
    let first = Monitor::new(MonitorKey::new("first", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
    let second = Monitor::new(MonitorKey::new("second", [1920, 1080]), [1920, 0], [1920, 1080], 1.0);
    system.set_monitors(vec![first, second]);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().backend(Backend::X11), system));
    windows.root_env(RootEnv::new().scale(Scale::new(2.0)));
    let owner = Rect::from_min_size(Pos2::new(1000.0, 50.0), Vec2::new(200.0, 150.0));
    windows.root_info(ViewportInfo {
        inner_rect: Some(owner),
        outer_rect: Some(owner),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    });
    // The dialog opens once the zoom has applied, so the input measures the owner at zoom 2.
    let show = std::cell::Cell::new(false);
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            if show.get() {
                let mount = Mount::viewport_with(
                    Overlay::floating().fit(craft_ui::contract::overlay::OverlayFit::Resizable).size(Vec2::new(100.0, 80.0)),
                    WindowSpec::dialog(),
                );
                Palette { common: Common::new(), props: ContainerProps::new().mount(mount) }.label("dialog").id_salt("dialog").show(ui, |_, _| {});
            }
        })
    };
    frame();
    frame();
    show.set(true);
    let outs: Vec<Out> = (0..4).map(|_| frame()).collect();
    let dialog = builder_titled(&outs[0], "dialog").0;
    let placed = outs.iter().flat_map(|out| out.builders.iter()).filter(|(id, _)| *id == dialog).filter_map(|(_, builder)| builder.position).next();
    let Some(corner) = placed else { panic!("the dialog was placed") };
    assert!((960.0..1920.0).contains(&corner.x), "the dialog at {corner:?} lies on the second monitor's points 960 to 1920");
}

/// A dialog that first opens in the pass that changes the interface zoom from 1 to 2 is placed on its owner's monitor.
/// That pass's input lists the owner at pixel 2000 on the second of two scale-1 monitors as 2000 points, measured at
/// zoom 1, and the dialog is placed in points at zoom 2, where that monitor spans points 960 to 1920.
#[trial]
fn a_dialog_opened_as_the_interface_zoom_changes_is_placed_on_its_owners_monitor() {
    use craft_behavior::{Monitor, MonitorKey};
    use craft_ui::runtime::env::{RootEnv, Scale};
    let system = Arc::new(FakeSystem::new());
    let first = Monitor::new(MonitorKey::new("first", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
    let second = Monitor::new(MonitorKey::new("second", [1920, 1080]), [1920, 0], [1920, 1080], 1.0);
    system.set_monitors(vec![first, second]);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().backend(Backend::X11), system));
    let owner = Rect::from_min_size(Pos2::new(2000.0, 100.0), Vec2::new(400.0, 300.0));
    windows.root_info(ViewportInfo {
        inner_rect: Some(owner),
        outer_rect: Some(owner),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    });
    let show = std::cell::Cell::new(false);
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            if show.get() {
                let mount = Mount::viewport_with(
                    Overlay::floating().fit(craft_ui::contract::overlay::OverlayFit::Resizable).size(Vec2::new(100.0, 80.0)),
                    WindowSpec::dialog(),
                );
                Palette { common: Common::new(), props: ContainerProps::new().mount(mount) }.label("dialog").id_salt("dialog").show(ui, |_, _| {});
            }
        })
    };
    frame();
    frame();
    windows.root_env(RootEnv::new().scale(Scale::new(2.0)));
    show.set(true);
    let out = frame();
    let (_, builder) = builder_titled(&out, "dialog");
    let Some(corner) = builder.position else { panic!("the dialog was placed") };
    // At zoom 2 the owner spans points 1000 to 1200 across and 50 to 200 down.
    let center = corner + Vec2::new(50.0, 40.0);
    let owner_now = Rect::from_min_max(Pos2::new(1000.0, 50.0), Pos2::new(1200.0, 200.0));
    assert!(owner_now.contains(center), "the dialog centered at {center:?} lies over its owner's {owner_now:?}");
}

/// The monitor of a palette asked from the main window's pass while the interface zoom changes from 1 to 2. The
/// palette's corner at pixel 1100 on the first of two scale-1 monitors reports 1100 points at zoom 1 and 550 at zoom 2.
/// Until the palette's own pass records the new rect, its last rect is still in points at zoom 1, and the lookup keeps
/// the first monitor.
#[trial]
fn a_palettes_monitor_asked_across_a_zoom_change_stays_the_monitor_under_it() {
    use craft_behavior::{Monitor, MonitorKey};
    use craft_ui::runtime::env::{RootEnv, Scale};
    let system = Arc::new(FakeSystem::new());
    let first = Monitor::new(MonitorKey::new("first", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
    let second = Monitor::new(MonitorKey::new("second", [1920, 1080]), [1920, 0], [1920, 1080], 1.0);
    system.set_monitors(vec![first, second]);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default().os(Os::Windows).caps(Caps::native(Os::Windows)), system));
    let placed_at = |x: f32| {
        let placed = Rect::from_min_size(Pos2::new(x, 50.0), Vec2::new(300.0, 200.0));
        ViewportInfo { inner_rect: Some(placed), outer_rect: Some(placed), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() }
    };
    let palette = std::cell::Cell::new(None);
    let seen = std::cell::RefCell::new(Vec::new());
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            if let Some(id) = palette.get() {
                let found = WindowHost::of(ui.ctx()).monitor_of(id).map(|monitor| monitor.key.name);
                seen.borrow_mut().push((ui.ctx().zoom_factor(), found));
            }
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
        })
    };
    palette.set(Some(builder_titled(&frame(), "tool").0));
    windows.child_info(placed_at(1100.0));
    frame();
    frame();
    windows.root_env(RootEnv::new().scale(Scale::new(2.0)));
    windows.child_info(placed_at(550.0));
    for _ in 0..4 {
        frame();
    }
    let seen = seen.into_inner();
    assert!(seen.iter().any(|(zoom, _)| *zoom == 2.0), "the interface zoom became 2: {seen:?}");
    let reported: Vec<_> = seen.iter().filter_map(|(_, found)| found.clone()).collect();
    assert!(!reported.is_empty() && reported.iter().all(|name| name == "first"), "the palette stays on the first monitor: {seen:?}");
}

/// A palette's window over the main window is the window under a point inside it while it is shown. While the app's
/// state hides it (under the main window's modal) or the window is minimized, the main window is the one under that
/// point, and the palette's window is not listed.
#[trial]
fn a_hidden_or_minimized_window_is_under_no_point() {
    let windows = Windows::new();
    let main = Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0));
    let placed = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(300.0, 200.0));
    windows.root_info(ViewportInfo { inner_rect: Some(main), outer_rect: Some(main), ..ViewportInfo::default() });
    let frame = |modal: bool| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                ui.allocate_exact_size(placed.size(), egui::Sense::hover());
            });
            if modal {
                let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
            }
        })
    };
    let (id, _) = builder_titled(&frame(false), "tool");
    windows.child_info(ViewportInfo { inner_rect: Some(placed), outer_rect: Some(placed), ..ViewportInfo::default() });
    let host = WindowHost::of(&windows.ctx);
    let under = |modal: bool| {
        for _ in 0..3 {
            frame(modal);
        }
        let point = windows.facts(id).outer_rect.map_or(placed.center(), |rect| rect.center());
        (host.viewport_at(point), host.viewports_at(point).contains(&id))
    };
    assert_eq!(under(false), (Some(id), true), "the shown palette is under its own center");
    let shown = windows.facts(id);
    assert!(
        shown.outer_rect.is_some_and(|rect| rect.width() > 0.0 && rect.height() > 0.0 && main.contains_rect(rect)),
        "the palette lies over the main window: {shown:?}"
    );
    assert_eq!(under(true), (Some(ViewportId::ROOT), false), "the palette hidden under the modal: the main window is under the point");
    assert_eq!(under(false), (Some(id), true), "the modal closed: the palette is under the point again");
    windows.child_info(ViewportInfo { minimized: Some(true), ..windows.facts(id) });
    assert_eq!(under(false), (Some(ViewportId::ROOT), false), "the palette minimized: the main window is under the point");
}

/// The OS windows the runtime opens carry the app id the app installed, as its main window does: docks and Wayland
/// compositors find the app's icon and rules by it.
#[trial]
fn a_viewport_opened_through_a_mount_carries_the_installed_app_id() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())).app_id("org.example.Craft"));
    let out = windows.frame(vec![], vec![], |ui| {
        Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
    });
    assert_eq!(builder_titled(&out, "tool").1.app_id.as_deref(), Some("org.example.Craft"), "the child window carries the app id");

    let windows = Windows::new();
    let out = windows.frame(vec![], vec![], |ui| {
        Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
    });
    assert_eq!(builder_titled(&out, "tool").1.app_id, None, "without an app id the window carries none");
}

/// fx.F20: a key and a modifier injected as held are let go when the window loses focus, as the platform lets its
/// own go. Otherwise the next injected input, written against the stale state, would not announce its own Shift.
#[trial]
fn a_window_focus_loss_releases_injected_held_keys() {
    let windows = Windows::new();
    let host = WindowHost::of(&windows.ctx);
    let held = Cell::new((false, false));
    let shift_click = Cell::new(false);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            ui.ctx().input(|input| {
                held.set((input.key_down(egui::Key::A), input.modifiers.shift));
                if input.pointer.primary_pressed() && input.modifiers.shift {
                    shift_click.set(true);
                }
            });
        });
    };
    frame(vec![]);
    host.inject_key(ViewportId::ROOT, Key::A, Mods::SHIFT, true);
    for _ in 0..4 {
        frame(vec![]);
    }
    assert_eq!(held.get(), (true, true), "the injected key and Shift are held");

    frame(vec![Event::WindowFocused(false)]);
    frame(vec![Event::WindowFocused(true)]);
    host.inject_click(ViewportId::ROOT, Pos2::new(40.0, 40.0), PointerButton::Primary, 1, Mods::SHIFT, false);
    for _ in 0..8 {
        frame(vec![]);
    }
    assert!(shift_click.get(), "the click after the focus loss holds its own Shift");
    assert_eq!(held.get(), (false, false), "nothing stays held after the click");
}

/// A withdrawal after a step whose pass ran keeps the rest of that step's request (a key press's own release, when the
/// press opened a dialog that changed the document), drops the click at a point queued behind it, whose point now
/// means another place, and keeps the key queued behind that, which goes to the focus current when it runs.
#[trial]
fn a_withdrawal_drops_the_point_aimed_requests_behind_the_one_whose_step_ran() {
    let windows = Windows::new();
    let host = WindowHost::of(&windows.ctx);
    let (a_down, b_pressed, clicked) = (Cell::new(false), Cell::new(false), Cell::new(false));
    let frame = || {
        windows.frame(vec![], vec![], |ui| {
            ui.ctx().input(|input| {
                a_down.set(input.key_down(egui::Key::A));
                b_pressed.set(b_pressed.get() || input.key_pressed(egui::Key::B));
                clicked.set(clicked.get() || input.pointer.primary_pressed());
            });
        });
    };
    frame();
    host.inject_key(ViewportId::ROOT, Key::A, Mods::NONE, false);
    host.inject_click(ViewportId::ROOT, Pos2::new(40.0, 40.0), PointerButton::Primary, 1, Mods::NONE, false);
    host.inject_key(ViewportId::ROOT, Key::B, Mods::NONE, false);
    frame();
    assert!(a_down.get(), "the press of A ran");
    host.withdraw_injected(ViewportId::ROOT);
    for _ in 0..8 {
        frame();
    }
    assert!(!a_down.get(), "A's own release still came");
    assert!(!clicked.get(), "the click at a point behind it was dropped");
    assert!(b_pressed.get(), "the key behind the click still ran");
    assert!(host.take_injected_withdrawn(), "the dropped click counts as withdrawn");
    assert!(host.injected_idle());
}

/// Injected input with a NaN or infinite point queues nothing, as a window never reports one, and a release at such a
/// point still lets the held button go.
#[trial]
fn non_finite_injected_points_queue_nothing_and_a_release_there_lets_go() {
    use craft_ui::runtime::windows::InjectedPointer;

    let windows = Windows::new();
    let host = WindowHost::of(&windows.ctx);
    let presses = Cell::new(0);
    let down = Cell::new(false);
    let frames = |count| {
        for _ in 0..count {
            windows.frame(vec![], vec![], |ui| {
                ui.ctx().input(|input| {
                    presses.set(presses.get() + u32::from(input.pointer.primary_pressed()));
                    down.set(input.pointer.primary_down());
                });
            });
        }
    };
    frames(1);
    let nan = Pos2::new(f32::NAN, 10.0);
    host.inject_click(ViewportId::ROOT, nan, PointerButton::Primary, 1, Mods::NONE, false);
    host.inject_move(ViewportId::ROOT, Pos2::new(f32::INFINITY, 0.0), Mods::NONE, 0.0);
    host.inject_wheel(ViewportId::ROOT, Pos2::new(20.0, 20.0), Vec2::new(0.0, f32::NAN), egui::MouseWheelUnit::Point, Mods::NONE);
    host.inject_pointer(ViewportId::ROOT, InjectedPointer::down(PointerButton::Primary, nan, Mods::NONE, None));
    frames(6);
    assert_eq!(presses.get(), 0, "no non-finite press reaches egui");
    assert!(!down.get(), "nothing is held");

    host.inject_click(ViewportId::ROOT, Pos2::new(40.0, 40.0), PointerButton::Primary, 1, Mods::NONE, true);
    frames(4);
    assert!(down.get(), "the finite press is held");
    host.inject_pointer(ViewportId::ROOT, InjectedPointer::up(nan, Mods::NONE));
    frames(4);
    assert!(!down.get(), "a release at a non-finite point lets the button go");
    assert_eq!(presses.get(), 1);
}

/// An injected press of a button injected input holds already queues nothing, as a window never sends one: the
/// pointer stays where the first press went down, and one release lets the button go. A modal that opens during a
/// drag on a canvas sees no second press, and the drag keeps its moves and its release.
#[trial]
fn a_press_of_a_held_injected_button_queues_nothing() {
    use craft_ui::runtime::windows::InjectedPointer;

    let windows = Windows::new();
    let host = WindowHost::of(&windows.ctx);
    let presses = Cell::new(0);
    let down = Cell::new(false);
    let latest = Cell::new(None);
    let frames = |count| {
        for _ in 0..count {
            windows.frame(vec![], vec![], |ui| {
                ui.ctx().input(|input| {
                    presses.set(presses.get() + u32::from(input.pointer.primary_pressed()));
                    down.set(input.pointer.primary_down());
                    latest.set(input.pointer.latest_pos());
                });
            });
        }
    };
    frames(1);
    let (first, second) = (Pos2::new(40.0, 40.0), Pos2::new(90.0, 60.0));
    host.inject_pointer(ViewportId::ROOT, InjectedPointer::down(PointerButton::Primary, first, Mods::NONE, None));
    frames(4);
    assert!(down.get(), "the first press is held");
    host.inject_pointer(ViewportId::ROOT, InjectedPointer::down(PointerButton::Primary, second, Mods::NONE, None));
    frames(4);
    assert_eq!(presses.get(), 1, "the repeated press reaches nothing");
    assert_eq!(latest.get(), Some(first), "nor moves the pointer");
    host.inject_pointer(ViewportId::ROOT, InjectedPointer::up(second, Mods::NONE));
    frames(4);
    assert!(!down.get(), "one release lets the button go");
    assert_eq!(presses.get(), 1);
}

/// The window the platform reports focused has the keys: `typing` reads its text field, and a key equivalent queued
/// for it reaches that field, not the main window. With no window reported focused, the main window has them.
#[trial]
fn the_focused_window_has_the_keys_and_its_text_field_types() {
    use craft_behavior::{EditCommand, Input, Intent};
    use craft_ui::runtime::focus::{FocusTarget, KeyUse};
    use craft_ui::runtime::keys::intents_of;
    use craft_ui::runtime::windows::KeyEquivalent;
    use craft_ui::testing::focus::{Stop, named_id, register_stop, widget};

    let windows = Windows::new();
    let host = WindowHost::of(&windows.ctx);
    let field = named_id("child_field");
    let focus_field = Cell::new(false);
    let copied = Cell::new((false, false));
    let frame = || {
        copied.set((false, false));
        windows.frame(vec![], vec![], |ui| {
            let copy = Intent::Edit(EditCommand::Copy);
            let root_copy = intents_of(ui.ctx(), None, false).take(copy.clone());
            ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                let ctx = cui.ctx().clone();
                widget(cui, field);
                register_stop(&ctx, Stop::new(field, KeyUse::of(Input::Text)));
                if focus_field.take() {
                    craft_ui::runtime::focus::request(&ctx, FocusTarget::Id(field));
                }
                copied.set((root_copy, intents_of(&ctx, Some(field), false).take(copy.clone())));
            });
        });
    };
    let focused = |on| ViewportInfo { focused: Some(on), ..ViewportInfo::default() };
    windows.root_info(focused(false));
    windows.child_info(focused(true));
    for _ in 0..2 {
        frame();
    }
    assert_eq!(host.key_window(), child(), "the focused child window has the keys");
    assert!(!host.typing(), "nothing is focused in it yet");
    focus_field.set(true);
    for _ in 0..3 {
        frame();
    }
    assert!(host.typing(), "the child's text field has the keys");

    host.key_equivalent(host.key_window(), KeyEquivalent::Copy);
    frame();
    assert_eq!(copied.get(), (false, true), "the key equivalent reaches the child's field only");

    windows.root_info(focused(true));
    windows.child_info(focused(false));
    frame();
    assert_eq!(host.key_window(), ViewportId::ROOT, "focus back on the main window gives it the keys");
    assert!(!host.typing(), "the main window has no text field");

    windows.root_info(ViewportInfo::default());
    windows.child_info(ViewportInfo::default());
    frame();
    assert_eq!(host.key_window(), ViewportId::ROOT, "with no window reported focused, the main window has the keys");
}

/// A floating panel opened from the body of a full-window container lies above the container, in its family's tier,
/// and takes a click.
#[trial]
fn a_floating_panel_opened_from_a_full_window_container_takes_input() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        Palette::covering("Workspace").show(ui, |ui, _| {
            Palette::floating("Scope").show(ui, |ui, _| {
                Probe::new(&shown).show(ui);
            });
        });
    });
    fixture.settle();
    let probe = fixture.by_label("Probe").expect("the panel's probe is in the access tree");
    fixture.click(&probe).idle(2);
    assert_eq!(seen.borrow().activations, 1, "the click reaches the panel above the full-window container");
}

/// A button the platform reports up while egui holds it (the window never got the release) is let go once, at the
/// pointer's last position so no click results. Nothing is released while the platform reports the button down, while
/// injected input holds it, or while the platform tells nothing.
#[trial]
fn a_button_the_platform_reports_up_is_released_once() {
    use craft_ui::runtime::windows::InjectedPointer;
    use craft_ui::testing::windows::HeldButtons;

    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let host = WindowHost::of(&windows.ctx);
    let secondary = egui::PointerButton::Secondary;
    let down = Cell::new(false);
    let clicked = Cell::new(false);
    let releases = RefCell::new(Vec::new());
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            ui.ctx().input(|input| {
                down.set(input.pointer.button_down(secondary));
                clicked.set(clicked.get() || input.pointer.button_clicked(secondary));
                releases.borrow_mut().extend(input.raw.events.iter().filter_map(|event| match event {
                    Event::PointerButton { pos, pressed: false, .. } => Some(*pos),
                    _ => None,
                }));
            });
        });
    };
    let at = Pos2::new(20.0, 20.0);
    frame(vec![]);
    frame(vec![moved(at)]);
    system.set_buttons_held(Some(HeldButtons::SECONDARY));
    frame(vec![Event::PointerButton { pos: at, button: secondary, pressed: true, modifiers: egui::Modifiers::NONE }]);
    assert!(down.get(), "the press is down");

    frame(vec![moved(Pos2::new(60.0, 20.0))]);
    assert!(down.get() && releases.borrow().is_empty(), "the system reports the button down: nothing is released");
    system.set_buttons_held(None);
    frame(vec![moved(Pos2::new(80.0, 20.0))]);
    assert!(down.get() && releases.borrow().is_empty(), "the platform tells nothing: nothing is released");

    system.set_buttons_held(Some(HeldButtons::NONE));
    let away = Pos2::new(120.0, 20.0);
    frame(vec![moved(away)]);
    frame(vec![moved(Pos2::new(140.0, 20.0))]);
    assert!(!down.get(), "the system reports the button up: egui lets it go");
    assert_eq!(*releases.borrow(), [away], "one release, at the pointer's position in the frame");
    assert!(!clicked.get(), "a release away from the press is no click");

    host.inject_pointer(ViewportId::ROOT, InjectedPointer::down(PointerButton::Secondary, at, Mods::NONE, None));
    for _ in 0..4 {
        frame(vec![]);
    }
    assert!(down.get(), "the injected press is held");
    for _ in 0..3 {
        frame(vec![moved(Pos2::new(160.0, 20.0))]);
    }
    assert!(down.get(), "an injected hold between steps is no lost button");
}

/// A key the platform reports up while egui and the key stage hold it (the window never receives its release, as when
/// an input method takes it) is let go once, after a down read and two up reads in a row. Nothing is let go while the
/// platform reports the key down, tells nothing, or gives no down read since its press, nor when the late release
/// arrives after the first read. Idle polling requests a delayed pass while the key stays down.
#[trial]
fn a_key_the_platform_reports_up_is_released_once() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let space = egui::Key::Space;
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    // Each frame returns the delay of the root window's next pass.
    let frame = |events: Vec<Event>| {
        windows
            .frame(events, vec![], |ui| {
                held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
                ui.ctx().input(|input| {
                    down.set(input.key_down(space));
                    let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key, pressed: false, .. } if *key == space));
                    releases.set(releases.get() + released.count());
                });
            })
            .root_repaint
    };
    let poll = std::time::Duration::from_millis(100);
    let press_space = || key_press(space, egui::Modifiers::NONE);
    frame(vec![]);

    system.set_keys_held(Some(&[]));
    frame(vec![press_space()]);
    for _ in 0..4 {
        frame(vec![]);
    }
    assert!(down.get() && held.get(), "the platform never told the key down: its key state is not trusted");
    assert!(system.key_reads() > 0, "the held key was read");

    // egui asks for a pass right after input of its own; the idle passes after it show the poll.
    let idle = || {
        let mut delay = std::time::Duration::ZERO;
        for _ in 0..3 {
            delay = frame(vec![]);
        }
        delay
    };
    frame(vec![craft_ui::testing::focus::key_release(space, egui::Modifiers::NONE)]);
    assert!(idle() > poll, "no key is held: no pass is polled");
    system.set_keys_held(Some(&["Space"]));
    frame(vec![press_space()]);
    let delay = idle();
    assert!(delay > std::time::Duration::ZERO, "polling waits before the next pass");
    assert!(delay <= poll, "while a key is held, a pass is polled, so the key is read in an idle window");
    for _ in 0..3 {
        frame(vec![moved(Pos2::new(20.0, 20.0))]);
    }
    assert!(down.get() && held.get(), "the platform reports the key down: nothing is let go");
    let before = releases.get();

    system.set_keys_held(None);
    let delay = idle();
    assert!(down.get() && held.get(), "the platform tells nothing: nothing is let go");
    assert!(delay > poll, "the platform tells nothing: no pass is polled");

    system.set_keys_held(Some(&["Space"]));
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    assert!(down.get() && held.get(), "one read up is not enough: the release may be on its way");
    frame(vec![]);
    assert!(!down.get() && !held.get(), "a second read up lets the key go in egui and in the key stage");
    for _ in 0..3 {
        frame(vec![]);
    }
    assert_eq!(releases.get(), before + 1, "the key is let go once");

    system.set_keys_held(Some(&["Space"]));
    frame(vec![press_space()]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![craft_ui::testing::focus::key_release(space, egui::Modifiers::NONE)]);
    for _ in 0..3 {
        frame(vec![]);
    }
    assert!(!down.get() && !held.get());
    assert_eq!(releases.get(), before + 2, "a release that arrives after the first read up is the only one");

    // A release and a new press in one input: the new press is followed from itself, and the platform has not told it
    // down, so its key state does not let it go.
    system.set_keys_held(Some(&["Space"]));
    frame(vec![press_space()]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![craft_ui::testing::focus::key_release(space, egui::Modifiers::NONE), press_space()]);
    for _ in 0..4 {
        frame(vec![]);
    }
    assert!(down.get() && held.get(), "a press in the input starts the reads over");
}

/// Dropped window input keeps a live key hold despite repeated platform up reads and adds no release to egui.
#[trial]
fn dropped_window_input_adds_no_synthetic_key_release() {
    use craft_ui::runtime::frame::WindowInput;

    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Space));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Space, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![key_press(egui::Key::Space, egui::Modifiers::NONE)]);
    frame(vec![]);
    assert!(down.get() && held.get(), "live input holds Space before the policy changes");

    windows.window_input(WindowInput::Dropped);
    system.set_keys_held(Some(&[]));
    let before = system.key_reads();
    for _ in 0..4 {
        frame(vec![]);
        assert!(down.get() && held.get(), "platform up reads keep Space held while OS input is dropped");
        assert_eq!(releases.get(), 0, "no synthetic release reaches egui while OS input is dropped");
    }
    assert!(system.key_reads() >= before + 4, "the platform reports the held key up in each frame");
}

/// A down read between up reads restarts the release count without a key event. Only consecutive up reads end the
/// hold in egui and the key stage.
#[trial]
fn a_down_read_restarts_the_consecutive_up_read_count() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Space));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Space, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![key_press(egui::Key::Space, egui::Modifiers::NONE)]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    assert!(down.get() && held.get(), "the first up read keeps Space held");
    system.set_keys_held(Some(&["Space"]));
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    assert!(down.get() && held.get(), "the second up read follows a down read and starts a new count");
    assert_eq!(releases.get(), 0, "separated up reads add no release");
    frame(vec![]);
    assert!(!down.get() && !held.get(), "two consecutive up reads clear both holds");
    assert_eq!(releases.get(), 1, "consecutive up reads add one release");
}

/// A held key the platform does not answer for stops the idle polls. An answer for that same hold resumes polling
/// with a delayed pass, without a release or a new press.
#[trial]
fn a_key_the_platform_does_not_answer_for_is_not_polled() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let held = Cell::new(false);
    let frame = |events| windows.frame(events, vec![], |ui| held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::A))).root_repaint;
    let idle = || {
        let mut delay = std::time::Duration::ZERO;
        for _ in 0..4 {
            delay = frame(vec![]);
        }
        delay
    };
    let poll = std::time::Duration::from_millis(100);
    frame(vec![]);
    system.set_keys_held(None);
    frame(vec![key_press(egui::Key::A, egui::Modifiers::NONE)]);
    assert!(idle() > poll, "an unanswered key does not poll forever");
    assert!(held.get(), "A stays held without an answer");
    system.set_keys_held(Some(&["A"]));
    let delay = idle();
    assert!(delay > std::time::Duration::ZERO, "resumed polling waits before the next pass");
    assert!(delay <= poll, "an answer for the existing A hold resumes polling");
    assert!(held.get(), "A stays held when its answer changes");
}

/// A focus loss on the second up read lets the key stage end its hold without a synthetic release. After focus
/// returns, the key's release reaches egui, as no released record is left to drop it.
#[trial]
fn a_focus_loss_on_the_release_threshold_adds_no_synthetic_release() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Space, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![key_press(egui::Key::Space, egui::Modifiers::NONE)]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    assert!(held.get(), "the first up read keeps the key held");
    frame(vec![Event::WindowFocused(false)]);
    assert!(!held.get(), "focus loss ends the key stage's hold");
    assert_eq!(releases.get(), 0, "focus loss on the second up read adds no synthetic release");
    frame(vec![Event::WindowFocused(true)]);
    frame(vec![craft_ui::testing::focus::key_release(egui::Key::Space, egui::Modifiers::NONE)]);
    assert_eq!(releases.get(), 1, "the key's release after focus returns reaches egui: no released record drops it");
}

/// A focus loss buffered behind pointer presses on the second up read ends the hold in order, without a synthetic
/// release before the presses or a released record that drops a later real release.
#[trial]
fn a_buffered_focus_loss_on_the_release_threshold_adds_no_synthetic_release() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let presses = Cell::new(0);
    let losses = Cell::new(0);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                for event in &input.raw.events {
                    match event {
                        Event::PointerButton { pressed: true, .. } => presses.set(presses.get() + 1),
                        Event::Key { key: egui::Key::Space, pressed: false, .. } => releases.set(releases.get() + 1),
                        Event::WindowFocused(false) => {
                            losses.set(losses.get() + 1);
                            assert_eq!(presses.get(), 3, "all pointer presses precede the focus loss");
                        }
                        _ => {}
                    }
                }
            });
        });
    };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![key_press(egui::Key::Space, egui::Modifiers::NONE)]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    let at = Pos2::new(20.0, 20.0);
    frame(vec![press(at), release(at), press(at), release(at), press(at), release(at), Event::WindowFocused(false)]);
    for _ in 0..3 {
        assert!(held.get(), "the hold waits for the buffered focus loss");
        assert_eq!(losses.get(), 0, "the focus loss still waits behind pointer presses");
        assert_eq!(releases.get(), 0, "no synthetic release precedes the buffered focus loss");
        frame(vec![]);
    }
    assert!(!held.get(), "the buffered focus loss ends the hold");
    assert_eq!(losses.get(), 1);
    assert_eq!(releases.get(), 0, "focus loss adds no synthetic release");
    frame(vec![Event::WindowFocused(true)]);
    frame(vec![craft_ui::testing::focus::key_release(egui::Key::Space, egui::Modifiers::NONE)]);
    assert_eq!(releases.get(), 1, "no synthetic release record drops the later real release");
}

/// An unanswered read clears a held key's down history. Later up reads keep it held in egui and the key stage until
/// a fresh down read makes consecutive up reads trustworthy again.
#[trial]
fn an_unanswered_key_read_requires_a_fresh_down_read_before_release() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::A));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::A));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::A, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    frame(vec![]);
    system.set_keys_held(Some(&["A"]));
    frame(vec![key_press(egui::Key::A, egui::Modifiers::NONE)]);
    frame(vec![]);
    system.set_keys_held(None);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    for _ in 0..4 {
        frame(vec![]);
        assert!(down.get() && held.get(), "up reads after an unanswered read keep A held without a fresh down read");
    }
    assert_eq!(releases.get(), 0, "the earlier down read no longer permits a synthetic release");

    system.set_keys_held(Some(&["A"]));
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    assert!(down.get() && held.get(), "one up read after the fresh down read keeps A held");
    frame(vec![]);
    assert!(!down.get() && !held.get(), "the second up read releases A in egui and the key stage");
    assert_eq!(releases.get(), 1, "the fresh down read permits one synthetic release");
}

/// Native auto-repeats with no repeat flag keep the held key's down read, so a lost release ends the hold after
/// two up reads in egui and the key stage, with one release event.
#[trial]
fn native_repeats_keep_the_down_read_for_a_lost_key_release() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Space));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Space, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    let press =
        || Event::Key { key: egui::Key::Space, physical_key: Some(egui::Key::Space), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![press()]);
    for _ in 0..3 {
        frame(vec![press()]);
        assert!(down.get() && held.get(), "native repeats keep Space held");
    }
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    assert!(down.get() && held.get(), "one up read leaves time for the real release");
    assert_eq!(releases.get(), 0);
    frame(vec![]);
    assert!(!down.get() && !held.get(), "the second up read ends the hold despite native repeats");
    frame(vec![]);
    assert_eq!(releases.get(), 1, "the lost release adds one release event");
}

/// A native press with no repeat flag after a synthetic release is a stale repeat while the platform reports the
/// key up. Neither the press nor its following text reaches egui, and the released record stays in place.
#[trial]
fn a_native_repeat_after_a_synthetic_release_keeps_the_key_up() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new(false);
    let presses = Cell::new(0);
    let releases = Cell::new(0);
    let texts = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Space));
                for event in &input.raw.events {
                    match event {
                        Event::Key { key: egui::Key::Space, pressed: true, .. } => presses.set(presses.get() + 1),
                        Event::Key { key: egui::Key::Space, pressed: false, .. } => releases.set(releases.get() + 1),
                        Event::Text(_) => texts.set(texts.get() + 1),
                        _ => {}
                    }
                }
            });
        });
    };
    let press =
        || Event::Key { key: egui::Key::Space, physical_key: Some(egui::Key::Space), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![press()]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![]);
    assert!(!down.get() && !held.get(), "the synthetic release ends the first hold");
    assert_eq!(releases.get(), 1);
    for _ in 0..2 {
        frame(vec![press(), Event::Text(" ".into())]);
        assert!(!down.get() && !held.get(), "a stale native repeat keeps Space up in both stages");
        assert_eq!(presses.get(), 1, "only the original press reaches egui");
        assert_eq!(texts.get(), 0, "text immediately after the stale repeat is dropped");
    }
    frame(vec![craft_ui::testing::focus::key_release(egui::Key::Space, egui::Modifiers::NONE)]);
    assert_eq!(releases.get(), 1, "the released record still drops the late real release");
}

/// A complete tap after a synthetic release keeps its press, text and release when the platform reports the key up.
/// Space ends the frame released in egui and the key stage.
#[trial]
fn a_complete_tap_after_a_synthetic_release_keeps_its_events_when_the_platform_reports_up() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new(false);
    let presses = Cell::new(0);
    let releases = Cell::new(0);
    let texts = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Space));
                for event in &input.raw.events {
                    match event {
                        Event::Key { key: egui::Key::Space, pressed: true, .. } => presses.set(presses.get() + 1),
                        Event::Key { key: egui::Key::Space, pressed: false, .. } => releases.set(releases.get() + 1),
                        Event::Text(text) if text == " " => texts.set(texts.get() + 1),
                        _ => {}
                    }
                }
            });
        });
    };
    let press =
        || Event::Key { key: egui::Key::Space, physical_key: Some(egui::Key::Space), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![press()]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![]);
    assert!(!down.get() && !held.get(), "the synthetic release ends the first hold");
    assert_eq!(presses.get(), 1);
    assert_eq!(releases.get(), 1);
    assert_eq!(texts.get(), 0);

    frame(vec![press(), Event::Text(" ".into()), craft_ui::testing::focus::key_release(egui::Key::Space, egui::Modifiers::NONE)]);
    assert_eq!(presses.get(), 2, "the tap's press reaches egui");
    assert_eq!(texts.get(), 1, "the tap's text reaches egui");
    assert_eq!(releases.get(), 2, "the tap's release reaches egui");
    assert!(!down.get() && !held.get(), "the tap leaves Space up in egui and the key stage");
}

/// A focus loss before a late release keeps a stale press and its text out of egui after a synthetic release.
#[trial]
fn a_focus_loss_before_a_late_release_drops_a_stale_press_and_its_text_after_a_synthetic_release() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let presses = Cell::new(0);
    let releases = Cell::new(0);
    let texts = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            ui.ctx().input(|input| {
                for event in &input.raw.events {
                    match event {
                        Event::Key { key: egui::Key::Space, pressed: true, .. } => presses.set(presses.get() + 1),
                        Event::Key { key: egui::Key::Space, pressed: false, .. } => releases.set(releases.get() + 1),
                        Event::Text(text) if text == " " => texts.set(texts.get() + 1),
                        _ => {}
                    }
                }
            });
        });
    };
    let press =
        || Event::Key { key: egui::Key::Space, physical_key: Some(egui::Key::Space), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![press()]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![]);
    assert_eq!(presses.get(), 1);
    assert_eq!(releases.get(), 1, "the synthetic release ends the first hold");
    assert_eq!(texts.get(), 0);

    frame(vec![
        press(),
        Event::Text(" ".into()),
        Event::WindowFocused(false),
        craft_ui::testing::focus::key_release(egui::Key::Space, egui::Modifiers::NONE),
    ]);
    assert_eq!(presses.get(), 1, "the stale press before focus loss does not reach egui");
    assert_eq!(texts.get(), 0, "the text after the stale press does not reach egui");
}

/// A press marked as a repeat after a synthetic release starts a new hold when the platform reports it down.
/// The key stage holds Space and its real release reaches egui once.
#[trial]
fn a_repeat_flag_after_a_synthetic_release_starts_a_hold_with_a_current_down_read() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Space));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Space, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    let press =
        |repeat| Event::Key { key: egui::Key::Space, physical_key: Some(egui::Key::Space), pressed: true, repeat, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![press(false)]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![]);
    assert!(!down.get() && !held.get(), "the first hold has a synthetic release");
    assert_eq!(releases.get(), 1);

    system.set_keys_held(Some(&["Space"]));
    frame(vec![press(true)]);
    assert!(down.get() && held.get(), "the current down read admits a new hold despite the repeat flag");
    system.set_keys_held(Some(&[]));
    frame(vec![craft_ui::testing::focus::key_release(egui::Key::Space, egui::Modifiers::NONE)]);
    assert!(!down.get() && !held.get(), "the real release ends the admitted hold in both stages");
    frame(vec![]);
    assert_eq!(releases.get(), 2, "the admitted hold's real release reaches egui once");
}

/// A tap marked as a repeat after a synthetic release is a new press in the key stage when its release follows.
/// Its press and release reach egui, and Space ends released in egui and the key stage.
#[trial]
fn a_repeat_flag_after_a_synthetic_release_keeps_a_complete_tap() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new(false);
    let repeat = Cell::new(None);
    let presses = Cell::new(0);
    let releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            repeat.set(craft_ui::runtime::keys::key_repeat_at(ui.ctx(), 0));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Space));
                for event in &input.raw.events {
                    match event {
                        Event::Key { key: egui::Key::Space, pressed: true, .. } => presses.set(presses.get() + 1),
                        Event::Key { key: egui::Key::Space, pressed: false, .. } => releases.set(releases.get() + 1),
                        _ => {}
                    }
                }
            });
        });
    };
    let press =
        |repeat| Event::Key { key: egui::Key::Space, physical_key: Some(egui::Key::Space), pressed: true, repeat, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![press(false)]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![]);
    assert!(!down.get() && !held.get(), "the first hold has a synthetic release");
    assert_eq!(releases.get(), 1);

    frame(vec![press(true), craft_ui::testing::focus::key_release(egui::Key::Space, egui::Modifiers::NONE)]);
    assert_eq!(repeat.get(), Some(false), "the key stage reads the admitted tap as a new press");
    assert_eq!(presses.get(), 2, "the admitted tap's press reaches egui");
    assert_eq!(releases.get(), 2, "the admitted tap's release reaches egui");
    assert!(!down.get() && !held.get(), "the tap ends released in both stages");
}

/// A current platform down read admits a native press after a synthetic release in the same frame. The new hold's
/// lost release ends after two up reads, using the down read from its press frame.
#[trial]
fn a_native_press_after_a_synthetic_release_starts_a_new_hold_when_the_platform_reports_down() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Space));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Space, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    let press =
        || Event::Key { key: egui::Key::Space, physical_key: Some(egui::Key::Space), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![press()]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![]);
    assert!(!down.get() && !held.get(), "the first hold has a synthetic release");
    assert_eq!(releases.get(), 1);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![press()]);
    assert!(down.get() && held.get(), "this frame's platform down read admits a new hold");
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    assert!(down.get() && held.get(), "the new hold stays down after one up read");
    assert_eq!(releases.get(), 1);
    frame(vec![]);
    assert!(!down.get() && !held.get(), "the new hold ends after its second up read");
    frame(vec![]);
    assert_eq!(releases.get(), 2, "each lost release adds one release event");
}

/// A repeat press after a synthetic release reaches neither egui nor the key stage, and only its immediately following
/// text event is dropped. A kept press keeps its text, and the real release adds no second release. A new press with
/// a current platform down read and a focus loss each end the record, so a later hold keeps its real release.
#[trial]
fn a_key_the_platform_reports_up_before_its_real_release_is_released_once() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let releases = Cell::new(0);
    let down = Cell::new(false);
    let held = Cell::new(false);
    let texts = Cell::new(0);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Space));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Space, pressed: false, .. }));
                releases.set(releases.get() + released.count());
                texts.set(texts.get() + input.raw.events.iter().filter(|event| matches!(event, Event::Text(_))).count());
            });
        });
    };
    let press = || key_press(egui::Key::Space, egui::Modifiers::NONE);
    let release = || craft_ui::testing::focus::key_release(egui::Key::Space, egui::Modifiers::NONE);
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![press()]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![]);
    assert!(!down.get() && !held.get(), "the synthetic release ends the hold in egui and in the key stage");
    assert_eq!(releases.get(), 1);
    let repeat = || craft_ui::testing::input::key_repeat(egui::Key::Space, egui::Modifiers::NONE);
    frame(vec![repeat(), Event::Text(" ".into())]);
    assert!(!down.get() && !held.get(), "a repeat press keeps the released key up");
    assert_eq!(releases.get(), 1);
    assert_eq!(texts.get(), 0, "the text immediately after the dropped repeat does not reach egui");
    frame(vec![repeat(), Event::Text(" ".into()), Event::Text("later".into())]);
    assert_eq!(texts.get(), 1, "only one text event after the dropped repeat is removed");
    frame(vec![repeat(), moved(Pos2::new(20.0, 20.0)), Event::Text("separate".into())]);
    assert_eq!(texts.get(), 2, "an intervening event keeps the later text");
    frame(vec![release()]);
    frame(vec![]);
    assert!(!down.get() && !held.get(), "the real release leaves egui and the key stage released");
    assert_eq!(releases.get(), 1, "the OS release after the synthetic release is dropped");

    system.set_keys_held(Some(&["Space"]));
    frame(vec![press(), Event::Text(" ".into())]);
    assert_eq!(texts.get(), 3, "text after a kept first press reaches egui");
    frame(vec![repeat(), Event::Text(" ".into())]);
    assert_eq!(texts.get(), 4, "text after a kept repeat press reaches egui");
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![]);
    assert_eq!(releases.get(), 2);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![press()]);
    frame(vec![release()]);
    assert_eq!(releases.get(), 3, "a new press with a platform down read ends the synthetic release record");

    system.set_keys_held(Some(&["Space"]));
    frame(vec![press()]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![]);
    assert_eq!(releases.get(), 4);
    frame(vec![Event::WindowFocused(false)]);
    frame(vec![release()]);
    assert_eq!(releases.get(), 5, "a focus loss ends the synthetic release record");
}

/// A typed-only press clears a remapped key's synthetic release record when the platform reports its held identity
/// down, so the new hold keeps its repeat presses and its real release.
#[trial]
fn a_typed_only_first_press_after_a_synthetic_release_keeps_its_release() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let repeats = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Z));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Z));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Z, pressed: false, .. }));
                releases.set(releases.get() + released.count());
                let repeated = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Z, repeat: true, .. }));
                repeats.set(repeats.get() + repeated.count());
            });
        });
    };
    let key = |physical, pressed| Event::Key { key: egui::Key::Z, physical_key: physical, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    let repeat = Event::Key { key: egui::Key::Z, physical_key: None, pressed: true, repeat: true, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["Y"]));
    frame(vec![key(Some(egui::Key::Y), true)]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![]);
    assert!(!down.get(), "the remapped hold has a synthetic release");
    assert_eq!(releases.get(), 1);

    system.set_keys_held(Some(&["Y"]));
    frame(vec![key(None, true)]);
    assert!(down.get() && held.get(), "the typed-only press starts a new hold when its released record reads down");
    frame(vec![repeat]);
    assert_eq!(repeats.get(), 1, "the new hold's repeat press reaches egui");
    frame(vec![key(None, false)]);
    for _ in 0..3 {
        frame(vec![]);
    }
    assert!(!down.get() && !held.get(), "the new hold keeps its real release");
    assert_eq!(releases.get(), 2, "the synthetic release and the new hold's real release each arrive once");
}

/// A typed-only release matches a live hold's typed key before a released record's physical key. The released
/// record stays until its own late release arrives, which adds no second release.
#[trial]
fn a_typed_only_release_prefers_a_live_typed_key_to_a_released_physical_key() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let (y_down, z_down) = (Cell::new(false), Cell::new(false));
    let releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            ui.ctx().input(|input| {
                y_down.set(input.key_down(egui::Key::Y));
                z_down.set(input.key_down(egui::Key::Z));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    let modifiers = egui::Modifiers::NONE;
    let key = |key, physical, pressed| Event::Key { key, physical_key: physical, pressed, repeat: false, modifiers };
    frame(vec![]);
    system.set_keys_held(Some(&["Y", "Z"]));
    frame(vec![key(egui::Key::Z, Some(egui::Key::Y), true)]);
    frame(vec![key(egui::Key::Y, Some(egui::Key::Z), true)]);
    frame(vec![]);
    assert!(y_down.get() && z_down.get());
    system.set_keys_held(Some(&["Z"]));
    frame(vec![]);
    frame(vec![]);
    assert!(y_down.get() && !z_down.get(), "only the physical Y hold has a synthetic release");
    assert_eq!(releases.get(), 1);

    frame(vec![key(egui::Key::Y, None, false)]);
    assert!(!y_down.get(), "the typed-only Y release reaches the live hold");
    assert_eq!(releases.get(), 2, "the live hold's release is kept");
    frame(vec![key(egui::Key::Z, None, false)]);
    for _ in 0..3 {
        frame(vec![]);
    }
    assert_eq!(releases.get(), 2, "the late release of the synthetic hold is dropped");
}

/// Two physical holds each consume their typed-only release in one input. Only the final logical release reaches
/// egui; the platform's up reads add no synthetic release when both real releases arrive together.
#[trial]
fn two_typed_only_releases_end_separate_live_holds_of_the_same_typed_key() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new((false, false));
    let releases = Cell::new(0);
    let logical_releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            releases
                .set(releases.get() + [Key::A, Key::B].into_iter().filter(|key| craft_ui::runtime::keys::release(ui.ctx(), *key).is_some()).count());
            let keys = craft_ui::runtime::keys::held(ui.ctx());
            held.set((keys.contains(&Key::A), keys.contains(&Key::B)));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::X));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::X, pressed: false, .. }));
                logical_releases.set(logical_releases.get() + released.count());
            });
        });
    };
    let key = |physical, pressed| Event::Key { key: egui::Key::X, physical_key: physical, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["A", "B"]));
    frame(vec![key(Some(egui::Key::A), true)]);
    frame(vec![key(Some(egui::Key::B), true)]);
    frame(vec![]);
    assert!(down.get() && held.get().0 && held.get().1, "both presses type X and leave live physical holds");

    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![key(None, false), key(None, false)]);
    assert_eq!(releases.get(), 2, "both real releases reach the key stage without a third synthetic release");
    assert!(!down.get() && !held.get().0 && !held.get().1, "both typed-only releases end their physical holds");
    for _ in 0..3 {
        frame(vec![]);
    }
    assert_eq!(releases.get(), 2, "later frames add no release");
    assert_eq!(logical_releases.get(), 1, "egui sees only the final logical release");
}

/// Two physical keys that type the same key: once a live hold's release arrives, a typed-only release later in the same
/// input belongs to the synthetically released hold and is dropped.
#[trial]
fn a_kept_release_ends_its_live_hold_for_a_later_typed_only_release() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let releases = Cell::new(0);
    let logical_releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            releases
                .set(releases.get() + [Key::A, Key::B].into_iter().filter(|key| craft_ui::runtime::keys::release(ui.ctx(), *key).is_some()).count());
            ui.ctx().input(|input| {
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::X, pressed: false, .. }));
                logical_releases.set(logical_releases.get() + released.count());
            });
        });
    };
    let key = |physical, pressed| Event::Key { key: egui::Key::X, physical_key: physical, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["A", "B"]));
    frame(vec![key(Some(egui::Key::A), true)]);
    frame(vec![key(Some(egui::Key::B), true)]);
    frame(vec![]);
    system.set_keys_held(Some(&["B"]));
    frame(vec![]);
    frame(vec![]);
    assert_eq!(releases.get(), 1, "the physical A hold has a synthetic release");
    assert_eq!(logical_releases.get(), 0, "B still owns the logical key");

    frame(vec![key(Some(egui::Key::B), false), key(None, false)]);
    for _ in 0..3 {
        frame(vec![]);
    }
    assert_eq!(releases.get(), 2, "the physical B release is kept and the late typed-only release of A is dropped");
    assert_eq!(logical_releases.get(), 1, "egui sees only the final logical release");
}

/// A tap of a synthetically released key keeps its typed-only release after another physical hold's release.
/// The lookahead consumes the other hold before matching the tap's release, even when both holds type X.
#[trial]
fn a_tap_after_a_synthetic_release_consumes_intervening_releases_in_its_lookahead() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let held = Cell::new((false, false));
    let down = Cell::new(false);
    let presses = Cell::new(0);
    let releases = Cell::new(0);
    let logical_releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            releases
                .set(releases.get() + [Key::A, Key::B].into_iter().filter(|key| craft_ui::runtime::keys::release(ui.ctx(), *key).is_some()).count());
            let keys = craft_ui::runtime::keys::held(ui.ctx());
            held.set((keys.contains(&Key::A), keys.contains(&Key::B)));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::X));
                for event in &input.raw.events {
                    match event {
                        Event::Key { key: egui::Key::X, pressed: true, .. } => presses.set(presses.get() + 1),
                        Event::Key { key: egui::Key::X, pressed: false, .. } => logical_releases.set(logical_releases.get() + 1),
                        _ => {}
                    }
                }
            });
        });
    };
    let key = |physical, pressed| Event::Key { key: egui::Key::X, physical_key: physical, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["A", "B"]));
    frame(vec![key(Some(egui::Key::A), true)]);
    frame(vec![key(Some(egui::Key::B), true)]);
    frame(vec![]);
    system.set_keys_held(Some(&["B"]));
    frame(vec![]);
    frame(vec![]);
    assert!(!held.get().0 && held.get().1, "A has a synthetic release while B stays live");
    assert_eq!(releases.get(), 1);
    assert_eq!(logical_releases.get(), 0, "B still owns X");

    frame(vec![key(Some(egui::Key::A), true), key(Some(egui::Key::B), false), key(None, false)]);
    assert_eq!(logical_releases.get(), 1, "the completed tap ends the final logical hold");
    assert_eq!(presses.get(), 3, "A's tap keeps its press after the synthetic release");
    assert_eq!(releases.get(), 3, "B's physical release and A's typed-only release both reach the key stage");
    assert!(!down.get() && !held.get().0 && !held.get().1, "both holds end in egui and the key stage");
}

/// A typed-only repeat of two physical keys that type the same key belongs to the live hold, even after the other
/// hold has a synthetic release. The live repeat keeps its text, and the released hold's physical repeat loses it.
#[trial]
fn a_typed_only_repeat_prefers_a_live_hold_to_a_released_hold_with_the_same_typed_key() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let releases = Cell::new(0);
    let logical_releases = Cell::new(0);
    let repeats = Cell::new(0);
    let texts = Cell::new(0);
    let held = Cell::new(false);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            releases
                .set(releases.get() + [Key::A, Key::B].into_iter().filter(|key| craft_ui::runtime::keys::release(ui.ctx(), *key).is_some()).count());
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::B));
            ui.ctx().input(|input| {
                for event in &input.raw.events {
                    match event {
                        Event::Key { key: egui::Key::X, pressed: false, .. } => logical_releases.set(logical_releases.get() + 1),
                        Event::Key { key: egui::Key::X, pressed: true, repeat: true, .. } => repeats.set(repeats.get() + 1),
                        Event::Text(_) => texts.set(texts.get() + 1),
                        _ => {}
                    }
                }
            });
        });
    };
    let key = |physical, repeat| Event::Key { key: egui::Key::X, physical_key: physical, pressed: true, repeat, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["A", "B"]));
    frame(vec![key(Some(egui::Key::A), false)]);
    frame(vec![key(Some(egui::Key::B), false)]);
    frame(vec![]);
    system.set_keys_held(Some(&["B"]));
    frame(vec![]);
    frame(vec![]);
    assert_eq!(releases.get(), 1, "the physical A hold has a synthetic release");
    assert!(held.get(), "the physical B hold stays live");
    assert_eq!(repeats.get(), 1, "the second physical press shares an already held logical key");
    repeats.set(0);

    frame(vec![key(Some(egui::Key::A), true), Event::Text("x".into()), key(None, true), Event::Text("x".into())]);
    assert_eq!(repeats.get(), 1, "only the typed-only repeat of the live B hold reaches egui");
    assert_eq!(texts.get(), 1, "only text after the kept repeat reaches egui");
    assert!(held.get(), "the typed-only repeat keeps B held");
    assert_eq!(logical_releases.get(), 0, "B still owns X after the repeat");
}

/// A first press adds its live hold before a typed-only release in the same input, so that release reaches egui
/// despite a synthetically released physical key that types the same key.
#[trial]
fn a_first_press_adds_its_live_hold_for_a_later_typed_only_release() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::X));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::X, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    let key = |physical, pressed| Event::Key { key: egui::Key::X, physical_key: physical, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["A"]));
    frame(vec![key(Some(egui::Key::A), true)]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![]);
    assert_eq!(releases.get(), 1, "the physical A hold has a synthetic release");

    frame(vec![key(Some(egui::Key::B), true), key(None, false)]);
    assert_eq!(releases.get(), 2, "the typed-only release of the new physical B hold reaches egui");
    assert!(!down.get(), "the typed-only release ends the new hold in egui");
}

/// Fresh holds in a release lookahead take typed-only releases before a released physical fallback.
/// Consuming the fresh hold permits a subsequent release to finish a tap; focus loss stops the lookahead.
#[trial]
fn fresh_holds_in_release_lookahead_keep_stale_presses_out() {
    for (tap, focus_loss, buffered) in [(false, false, false), (true, false, false), (false, true, false), (false, false, true)] {
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
        let held = Cell::new((false, false));
        let down = Cell::new((false, false));
        let texts = RefCell::new(Vec::new());
        let presses = Cell::new(0);
        let frame = |events: Vec<Event>| {
            windows.frame(events, vec![], |ui| {
                let keys = craft_ui::runtime::keys::held(ui.ctx());
                held.set((keys.contains(&Key::Y), keys.contains(&Key::Z)));
                ui.ctx().input(|input| {
                    down.set((input.key_down(egui::Key::Y), input.key_down(egui::Key::Z)));
                    for event in &input.raw.events {
                        match event {
                            Event::Text(text) => texts.borrow_mut().push(text.clone()),
                            Event::Key { physical_key: Some(egui::Key::Y), pressed: true, .. } => presses.set(presses.get() + 1),
                            _ => {}
                        }
                    }
                });
            });
        };
        let key = |key, physical_key, pressed| Event::Key { key, physical_key, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(vec![]);
        system.set_keys_held(Some(&["Y"]));
        frame(vec![key(egui::Key::Z, Some(egui::Key::Y), true)]);
        frame(vec![]);
        system.set_keys_held(Some(&[]));
        frame(vec![]);
        frame(vec![]);
        assert_eq!(held.get(), (false, false));
        let mut events = vec![
            key(egui::Key::Z, Some(egui::Key::Y), true),
            Event::Text("z".into()),
            key(egui::Key::Y, Some(egui::Key::Z), true),
            Event::Text("y".into()),
            key(egui::Key::Y, None, false),
        ];
        if buffered {
            let at = Pos2::new(20.0, 20.0);
            events.splice(2..2, [press(at), release(at), press(at), release(at)]);
        }
        if focus_loss {
            events.push(Event::WindowFocused(false));
        }
        if tap || focus_loss {
            events.push(key(egui::Key::Z, None, false));
        }
        frame(events);
        if buffered {
            for _ in 0..3 {
                frame(vec![]);
            }
        }
        assert_eq!(presses.get(), if tap { 2 } else { 1 }, "tap={tap}, focus_loss={focus_loss}, buffered={buffered}");
        assert_eq!(*texts.borrow(), if tap { vec!["z", "y"] } else { vec!["y"] });
        assert_eq!(held.get(), (false, false), "every admitted hold ends in the same input");
        assert_eq!(down.get(), (false, false), "both typed keys end released in egui");
    }
}

/// A fresh remapped hold takes its typed-only release without postponing the original hold's missed release.
/// Releasing the fresh hold first also leaves a later typed release with the original hold.
#[trial]
fn fresh_holds_in_pending_releases_leave_missed_releases_recoverable() {
    for (release_original, buffered) in [(false, false), (true, false), (false, true), (true, true)] {
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
        let held = Cell::new((false, false));
        let down = Cell::new((false, false));
        let releases = Cell::new(0);
        let frame = |events: Vec<Event>| {
            windows.frame(events, vec![], |ui| {
                let keys = craft_ui::runtime::keys::held(ui.ctx());
                held.set((keys.contains(&Key::Y), keys.contains(&Key::Z)));
                ui.ctx().input(|input| {
                    down.set((input.key_down(egui::Key::Y), input.key_down(egui::Key::Z)));
                    releases.set(releases.get() + input.raw.events.iter().filter(|event| matches!(event, Event::Key { pressed: false, .. })).count());
                    assert!(!input.key_down(egui::Key::Z) || held.get().0);
                });
            });
        };
        let key = |key, physical_key, pressed| Event::Key { key, physical_key, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(vec![]);
        system.set_keys_held(Some(&["Y"]));
        frame(vec![key(egui::Key::Z, Some(egui::Key::Y), true)]);
        frame(vec![]);
        system.set_keys_held(Some(&[]));
        frame(vec![]);
        let mut events = vec![key(egui::Key::Y, Some(egui::Key::Z), true), key(egui::Key::Y, None, false)];
        if release_original {
            events.push(key(egui::Key::Z, None, false));
        }
        if buffered {
            let at = Pos2::new(20.0, 20.0);
            events.splice(0..0, [press(at), release(at), press(at), release(at)]);
        }
        frame(events);
        assert_eq!(held.get(), (release_original && buffered, false), "only an original hold with a buffered real release waits");
        if buffered {
            for _ in 0..3 {
                frame(vec![]);
            }
        }
        assert_eq!(held.get(), (false, false), "release_original={release_original}, buffered={buffered}");
        assert_eq!(down.get(), (false, false), "both typed keys end released in egui");
        assert_eq!(releases.get(), 2, "each hold receives exactly one release");
        frame(vec![]);
        assert_eq!(held.get(), (false, false));
        assert_eq!(releases.get(), 2);
    }
}

/// Drives physical key recovery while retaining both the key stage's holds and the events egui received.
struct KeyRecovery {
    system: Arc<FakeSystem>,
    windows: Windows,
    held: RefCell<Vec<Key>>,
    seen: RefCell<Vec<Event>>,
    logical_down: Cell<bool>,
}

impl KeyRecovery {
    fn new() -> Self {
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
        let test = Self { system, windows, held: RefCell::new(Vec::new()), seen: RefCell::new(Vec::new()), logical_down: Cell::new(false) };
        test.frame(vec![]);
        test
    }

    fn frame(&self, events: Vec<Event>) {
        self.windows.frame(events, vec![], |ui| {
            *self.held.borrow_mut() = craft_ui::runtime::keys::held(ui.ctx());
            ui.ctx().input(|input| {
                self.logical_down.set(input.key_down(egui::Key::X));
                self.seen.borrow_mut().extend(input.raw.events.iter().cloned());
            });
        });
    }

    fn release_all(&self) {
        self.frame(vec![]);
        self.system.set_keys_held(Some(&[]));
        self.frame(vec![]);
        self.frame(vec![]);
        assert!(self.held.borrow().is_empty(), "setup holds received their synthetic releases");
        self.seen.borrow_mut().clear();
    }
}

fn recovery_key(typed: egui::Key, physical: Option<egui::Key>, pressed: bool, repeat: bool) -> Event {
    Event::Key { key: typed, physical_key: physical, pressed, repeat, modifiers: egui::Modifiers::NONE }
}

/// A typed-only press starts its own identity, so an old physical release cannot complete its tap.
#[trial]
fn a_recovery_tap_uses_the_incoming_press_identity() {
    for (physical, focus_loss) in [(None, false), (Some(egui::Key::Y), false), (None, true)] {
        let test = KeyRecovery::new();
        test.system.set_keys_held(Some(&["Y"]));
        test.frame(vec![recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false)]);
        test.release_all();
        let mut events = vec![recovery_key(egui::Key::Z, None, true, false), Event::Text("z".into())];
        if focus_loss {
            events.push(Event::WindowFocused(false));
        }
        events.push(recovery_key(egui::Key::Z, physical, false, false));
        test.frame(events);
        assert!(test.held.borrow().is_empty(), "the tap or rejected stale press leaves no hold");
        let kept_text = test.seen.borrow().iter().any(|event| matches!(event, Event::Text(_)));
        assert_eq!(kept_text, physical.is_none() && !focus_loss, "only a matching release before focus loss admits the tap");
    }
}

/// A remapped recovery tap ends the incoming typed identity, never the old typed identity.
#[trial]
fn a_recovery_remapped_tap_ends_the_hold_it_creates() {
    for ending in ["old", "new", "physical", "focus"] {
        for repeat in [false, true] {
            let test = KeyRecovery::new();
            test.system.set_keys_held(Some(&["Y"]));
            test.frame(vec![recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false)]);
            test.release_all();
            let mut events = vec![recovery_key(egui::Key::X, Some(egui::Key::Y), true, repeat), Event::Text("x".into())];
            if ending == "focus" {
                events.push(Event::WindowFocused(false));
            }
            events.push(match ending {
                "old" => recovery_key(egui::Key::Z, None, false, false),
                "physical" => recovery_key(egui::Key::X, Some(egui::Key::Y), false, false),
                _ => recovery_key(egui::Key::X, None, false, false),
            });
            test.frame(events);
            assert!(test.held.borrow().is_empty(), "{ending}/{repeat}: no tap leaves a hold");
            assert_eq!(test.seen.borrow().iter().any(|event| matches!(event, Event::Text(_))), matches!(ending, "new" | "physical"));
        }
    }
}

/// Even a later physical release cannot justify stealing an earlier release owed to a live hold.
#[trial]
fn a_recovery_remapped_tap_does_not_take_another_holds_release() {
    for own_release in [false, true] {
        let test = KeyRecovery::new();
        test.system.set_keys_held(Some(&["X"]));
        test.frame(vec![recovery_key(egui::Key::X, Some(egui::Key::X), true, false)]);
        test.release_all();
        test.system.set_keys_held(Some(&["Y"]));
        test.frame(vec![recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false)]);
        let mut events = vec![
            recovery_key(egui::Key::Y, Some(egui::Key::X), true, false),
            Event::Text("stale".into()),
            recovery_key(egui::Key::Y, None, false, false),
        ];
        if own_release {
            events.push(recovery_key(egui::Key::Y, Some(egui::Key::X), false, false));
        }
        test.frame(events);
        assert!(test.held.borrow().is_empty(), "the release still ends the original Y hold");
        assert!(!test.seen.borrow().iter().any(|event| matches!(event, Event::Text(_))), "the remapped press cannot claim Y's release");
    }
}

/// Changing only a recovered hold's physical identity must not borrow another record's release.
#[trial]
fn recovery_typed_press_does_not_steal_a_physical_release() {
    for ending in ["typed", "other", "both", "focus"] {
        let test = KeyRecovery::new();
        test.system.set_keys_held(Some(&["Y", "Z"]));
        test.frame(vec![recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false), recovery_key(egui::Key::X, Some(egui::Key::Z), true, false)]);
        test.release_all();
        let mut events = vec![recovery_key(egui::Key::Z, None, true, false), Event::Text("z".into())];
        if ending == "focus" {
            events.push(Event::WindowFocused(false));
        }
        if ending != "typed" {
            events.push(recovery_key(egui::Key::X, Some(egui::Key::Z), false, false));
        }
        if matches!(ending, "typed" | "both") {
            events.push(recovery_key(egui::Key::Z, None, false, false));
        }
        test.frame(events);
        assert!(test.held.borrow().is_empty(), "{ending}: no stale press starts a hold");
        assert_eq!(test.seen.borrow().iter().any(|event| matches!(event, Event::Text(_))), ending == "typed");
        test.seen.borrow_mut().clear();
        test.frame(vec![recovery_key(egui::Key::X, Some(egui::Key::Z), false, false)]);
        assert_eq!(
            test.seen.borrow().iter().filter(|event| matches!(event, Event::Key { pressed: false, .. })).count(),
            usize::from(ending != "typed"),
            "the competing record is consumed by its own release"
        );
    }
}

/// A release in a buffered suffix cannot promise ownership when the suffix is replanned with a new down read.
#[trial]
fn recovery_tap_requires_a_release_in_its_delivered_prefix() {
    for buffered in [false, true] {
        for down in [false, true] {
            let test = KeyRecovery::new();
            test.system.set_keys_held(Some(&["Y", "X"]));
            test.frame(vec![
                recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false),
                recovery_key(egui::Key::X, Some(egui::Key::X), true, false),
            ]);
            test.release_all();
            let mut events = vec![recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false), Event::Text("z".into())];
            if buffered {
                let at = Pos2::new(20.0, 20.0);
                events.extend([press(at), release(at), press(at), release(at)]);
            }
            events.extend([recovery_key(egui::Key::Y, Some(egui::Key::X), true, false), recovery_key(egui::Key::Y, None, false, false)]);
            test.frame(events);
            assert!(!test.held.borrow().contains(&Key::Y), "a buffered promise must not start Y's hold");
            if down {
                test.system.set_keys_held(Some(&["X"]));
            }
            for _ in 0..3 {
                test.frame(vec![]);
            }
            assert!(test.held.borrow().is_empty(), "{buffered}/{down}: replanning leaves no stranded hold");
            assert_eq!(test.seen.borrow().iter().any(|event| matches!(event, Event::Text(text) if text == "z")), !buffered);
        }
    }
}

/// A canvas-only hold keeps its shortcut release readable without owning egui's logical Space.
#[trial]
fn recovery_canvas_hold_does_not_suppress_the_final_delivered_release() {
    use craft_ui::contract::Sampler as _;
    use craft_ui_test_kit::contract::Panel;
    for (ending, canvas_first) in [("physical", false), ("typed", false), ("focus", false), ("physical", true), ("typed", true)] {
        let windows = Windows::new();
        let canvas = RefCell::new(Seen::default());
        let open = Cell::new(false);
        let down = Cell::new(false);
        let held = RefCell::new(Vec::new());
        let released = Cell::new(false);
        let frame = |events| {
            windows.frame(events, vec![], |ui| {
                let rect = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(200.0, 180.0));
                let shown =
                    Panel::new().arena(true).sense(Sense::HOVER | Sense::DRAG).seen(&canvas).id_salt("recovery canvas").show_at(ui, rect, |_, _| {});
                if open.get() {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("canvas release modal").show(ui, |_, body| body.keep_view_open(shown.id));
                }
                down.set(ui.ctx().input(|input| input.key_down(egui::Key::Space)));
                *held.borrow_mut() = craft_ui::runtime::keys::held(ui.ctx());
                released.set(craft_ui::runtime::keys::release(ui.ctx(), Key::Space).is_some());
            });
        };
        frame(vec![]);
        frame(vec![recovery_key(egui::Key::Space, Some(egui::Key::A), true, false)]);
        assert!(down.get());
        open.set(true);
        for _ in 0..3 {
            frame(vec![]);
        }
        frame(vec![moved(Pos2::new(180.0, 150.0))]);
        frame(vec![recovery_key(egui::Key::Space, Some(egui::Key::Space), true, false)]);
        assert!(held.borrow().contains(&Key::Space), "the canvas press reaches the key stage");
        if canvas_first {
            frame(vec![recovery_key(egui::Key::Space, Some(egui::Key::Space), false, false)]);
            assert!(released.get(), "the canvas-only release still reaches its shortcut");
            assert!(down.get(), "ending the canvas-only hold must leave the delivered A hold down");
        }
        frame(vec![if ending == "focus" {
            Event::WindowFocused(false)
        } else {
            recovery_key(egui::Key::Space, (ending == "physical").then_some(egui::Key::A), false, false)
        }]);
        assert!(!down.get(), "{ending}: the canvas hold cannot keep egui's Space down");
        if ending != "focus" && !canvas_first {
            assert!(held.borrow().contains(&Key::Space), "the canvas still holds its shortcut");
            frame(vec![recovery_key(egui::Key::Space, Some(egui::Key::Space), false, false)]);
            assert!(released.get(), "the shortcut dispatcher still sees the canvas release");
        }
        assert!(held.borrow().is_empty());
    }
}

/// Physical holds that share a typed key release that logical key only after its final owner ends.
#[trial]
fn recovery_keeps_a_shared_logical_key_down_until_its_final_release() {
    for synthetic in [false, true] {
        for ending in ["release", "focus", "both"] {
            let test = KeyRecovery::new();
            test.system.set_keys_held(Some(&["A", "B"]));
            test.frame(vec![
                recovery_key(egui::Key::X, Some(egui::Key::A), true, false),
                recovery_key(egui::Key::X, Some(egui::Key::B), true, false),
            ]);
            test.frame(vec![]);
            test.seen.borrow_mut().clear();
            if synthetic {
                test.system.set_keys_held(Some(&["B"]));
                test.frame(vec![]);
                test.frame(vec![]);
            } else {
                test.frame(vec![recovery_key(egui::Key::X, Some(egui::Key::A), false, false)]);
            }
            assert_eq!(*test.held.borrow(), vec![Key::B]);
            assert!(test.logical_down.get());
            assert!(!test.seen.borrow().iter().any(|event| matches!(event, Event::Key { pressed: false, .. })));
            let events = match ending {
                "focus" => vec![Event::WindowFocused(false)],
                "both" => {
                    vec![recovery_key(egui::Key::X, Some(egui::Key::A), false, false), recovery_key(egui::Key::X, Some(egui::Key::B), false, false)]
                }
                _ => vec![recovery_key(egui::Key::X, Some(egui::Key::B), false, false)],
            };
            test.frame(events);
            assert!(test.held.borrow().is_empty());
            assert!(!test.logical_down.get());
        }
    }
    let test = KeyRecovery::new();
    test.system.set_keys_held(Some(&["A", "B"]));
    test.frame(vec![recovery_key(egui::Key::X, Some(egui::Key::A), true, false), recovery_key(egui::Key::X, Some(egui::Key::B), true, false)]);
    test.frame(vec![]);
    test.seen.borrow_mut().clear();
    test.system.set_keys_held(Some(&[]));
    test.frame(vec![]);
    test.frame(vec![]);
    assert!(test.held.borrow().is_empty());
    assert!(!test.logical_down.get());
    assert_eq!(test.seen.borrow().iter().filter(|event| matches!(event, Event::Key { pressed: false, .. })).count(), 1);
}

/// A modal still ends each physical hold while egui keeps a shared logical key until release or focus loss.
#[trial]
fn shared_logical_holds_end_individually_under_a_modal() {
    for focus_loss in [false, true] {
        let windows = Windows::new();
        let open = Cell::new(false);
        let down = Cell::new(false);
        let held = RefCell::new(Vec::new());
        let releases = Cell::new(0);
        let frame = |events| {
            windows.frame(events, vec![], |ui| {
                *held.borrow_mut() = craft_ui::runtime::keys::held(ui.ctx());
                ui.ctx().input(|input| {
                    down.set(input.key_down(egui::Key::X));
                    releases.set(releases.get() + input.raw.events.iter().filter(|event| matches!(event, Event::Key { pressed: false, .. })).count());
                });
                if open.get() {
                    ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                        let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                        Modal { common: Common::new(), props }.id_salt("shared key modal").show(cui, |_, _| {});
                    });
                }
            })
        };
        frame(vec![]);
        frame(vec![recovery_key(egui::Key::X, Some(egui::Key::A), true, false), recovery_key(egui::Key::X, Some(egui::Key::B), true, false)]);
        open.set(true);
        for _ in 0..3 {
            frame(vec![]);
        }
        frame(vec![recovery_key(egui::Key::X, Some(egui::Key::A), false, false)]);
        assert_eq!(*held.borrow(), vec![Key::B]);
        assert!(down.get());
        assert_eq!(releases.get(), 0);
        frame(if focus_loss { vec![Event::WindowFocused(false)] } else { vec![recovery_key(egui::Key::X, Some(egui::Key::B), false, false)] });
        assert!(held.borrow().is_empty());
        assert!(!down.get());
        assert_eq!(releases.get(), usize::from(!focus_loss));
    }
}

/// A withheld press does not own egui's logical key when another physical key types it.
#[trial]
fn a_consumed_hold_does_not_keep_an_egui_logical_key_down() {
    let windows = Windows::new();
    let down = Cell::new(false);
    let capture = Cell::new(true);
    let held = RefCell::new(Vec::new());
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            if capture.get() {
                craft_ui::runtime::keys::capture(ui.ctx(), craft_ui::testing::focus::named_id("consume A"), craft_keymap::Chord::plain(Key::X));
            }
            down.set(ui.ctx().input(|input| input.key_down(egui::Key::X)));
            *held.borrow_mut() = craft_ui::runtime::keys::held(ui.ctx());
        })
    };
    frame(vec![]);
    frame(vec![recovery_key(egui::Key::X, Some(egui::Key::A), true, false)]);
    assert!(!down.get(), "the captured press never reaches egui");
    capture.set(false);
    frame(vec![]);
    frame(vec![recovery_key(egui::Key::X, Some(egui::Key::B), true, false)]);
    assert!(down.get());
    frame(vec![recovery_key(egui::Key::X, Some(egui::Key::B), false, false)]);
    assert!(held.borrow().contains(&Key::A), "the key stage still holds the captured key");
    assert!(!down.get(), "the final press delivered to egui has ended");
    frame(vec![Event::WindowFocused(false)]);
    assert!(held.borrow().is_empty());
}

/// A typed-only release consumes its captured physical owner before another hold of the same logical key.
#[trial]
fn a_typed_only_release_of_a_consumed_hold_preserves_the_other_logical_owner() {
    consumed_release_preserves_the_other_owner(false);
}

/// Modal release handling uses the same consumed physical identity as normal input.
#[trial]
fn a_typed_only_release_of_a_consumed_hold_under_a_modal_preserves_the_other_logical_owner() {
    consumed_release_preserves_the_other_owner(true);
}

fn consumed_release_preserves_the_other_owner(modal: bool) {
    let windows = Windows::new();
    let capture = Cell::new(true);
    let open = Cell::new(false);
    let down = Cell::new(false);
    let held = RefCell::new(Vec::new());
    let releases = Cell::new(0);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            if capture.get() {
                craft_ui::runtime::keys::capture(
                    ui.ctx(),
                    craft_ui::testing::focus::named_id("consume remapped X"),
                    craft_keymap::Chord::plain(Key::X),
                );
            }
            *held.borrow_mut() = craft_ui::runtime::keys::held(ui.ctx());
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::X));
                releases.set(releases.get() + input.raw.events.iter().filter(|event| matches!(event, Event::Key { pressed: false, .. })).count());
            });
            if open.get() {
                ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("consumed release modal").show(cui, |_, _| {});
                });
            }
        })
    };
    frame(vec![]);
    frame(vec![recovery_key(egui::Key::X, Some(egui::Key::A), true, false)]);
    assert!(!down.get());
    capture.set(false);
    frame(vec![]);
    frame(vec![recovery_key(egui::Key::X, Some(egui::Key::B), true, false)]);
    assert!(down.get());
    open.set(modal);
    for _ in 0..3 {
        frame(vec![]);
    }
    frame(vec![recovery_key(egui::Key::X, None, false, false)]);
    assert_eq!(*held.borrow(), vec![Key::B], "the typed release ends captured A alone");
    assert!(down.get(), "B still owns egui's logical X");
    assert_eq!(releases.get(), 0, "the captured release reaches no editor");
    frame(vec![recovery_key(egui::Key::X, Some(egui::Key::B), false, false)]);
    assert!(held.borrow().is_empty());
    assert!(!down.get());
    assert_eq!(releases.get(), 1, "B supplies the final logical release");
}

/// A typed-only repeat of a remapped hold cannot create a second physical hold that survives its release.
#[trial]
fn recovery_typed_only_repeats_add_no_phantom_hold() {
    for (repeat, focus_loss) in [(false, false), (true, false), (true, true)] {
        let test = KeyRecovery::new();
        test.system.set_keys_held(Some(&["B"]));
        test.frame(vec![recovery_key(egui::Key::X, Some(egui::Key::B), true, false)]);
        let mut events = Vec::new();
        if focus_loss {
            events.push(Event::WindowFocused(false));
        }
        events.push(recovery_key(egui::Key::X, None, true, repeat));
        test.frame(events);
        assert_eq!(test.held.borrow().contains(&Key::B), !focus_loss);
        assert_eq!(test.held.borrow().contains(&Key::X), !repeat, "only a first press creates the typed-only identity");
        test.frame(vec![recovery_key(egui::Key::X, Some(egui::Key::B), false, false), recovery_key(egui::Key::X, None, false, false)]);
        assert!(test.held.borrow().is_empty(), "the physical release leaves no phantom repeat hold");
    }
}

/// Modal-blocked presses preserve the recovered record until a real release or focus loss clears it.
#[trial]
fn a_recovery_modal_blocked_press_keeps_its_released_record() {
    for focus_loss in [false, true] {
        let system = Arc::new(FakeSystem::new());
        let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
        let open = Cell::new(false);
        let releases = Cell::new(0);
        let frame = |events| {
            windows.frame(events, vec![], |ui| {
                ui.ctx().input(|input| {
                    releases.set(releases.get() + input.raw.events.iter().filter(|event| matches!(event, Event::Key { pressed: false, .. })).count())
                });
                if open.get() {
                    ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                        let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                        Modal { common: Common::new(), props }.id_salt("recovery modal").show(cui, |_, _| {});
                    });
                }
            })
        };
        frame(vec![]);
        system.set_keys_held(Some(&["Space"]));
        frame(vec![key_press(egui::Key::Space, egui::Modifiers::NONE)]);
        frame(vec![]);
        system.set_keys_held(Some(&[]));
        frame(vec![]);
        frame(vec![]);
        assert_eq!(releases.get(), 1);
        open.set(true);
        for _ in 0..3 {
            frame(vec![]);
        }
        system.set_keys_held(Some(&["Space"]));
        frame(vec![key_press(egui::Key::Space, egui::Modifiers::NONE)]);
        if focus_loss {
            frame(vec![Event::WindowFocused(false), Event::WindowFocused(true)]);
        }
        frame(vec![craft_ui::testing::focus::key_release(egui::Key::Space, egui::Modifiers::NONE)]);
        assert_eq!(releases.get(), if focus_loss { 2 } else { 1 });
        open.set(false);
        for _ in 0..3 {
            frame(vec![]);
        }
        frame(vec![
            key_press(egui::Key::Space, egui::Modifiers::NONE),
            craft_ui::testing::focus::key_release(egui::Key::Space, egui::Modifiers::NONE),
        ]);
        assert_eq!(releases.get(), if focus_loss { 3 } else { 2 });
    }
}

/// Lookahead must account for a released key's repeat promoted by a down read or a complete tap.
/// An unanswered read supplies no admission on its own, and focus loss stops tap lookahead.
#[trial]
fn a_recovery_lookahead_applies_intervening_press_admission() {
    for mode in ["down", "unanswered", "tap", "focus"] {
        let test = KeyRecovery::new();
        test.system.set_keys_held(Some(&["Y", "X"]));
        test.frame(vec![recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false), recovery_key(egui::Key::X, Some(egui::Key::X), true, false)]);
        test.release_all();
        if mode == "down" {
            test.system.set_keys_held(Some(&["X"]));
        } else if mode == "unanswered" {
            test.system.set_keys_held(None);
        }
        let mut events = vec![
            recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false),
            Event::Text("stale".into()),
            recovery_key(egui::Key::Y, Some(egui::Key::X), true, true),
        ];
        if mode == "focus" {
            events.push(Event::WindowFocused(false));
        }
        events.push(recovery_key(egui::Key::Y, None, false, false));
        test.frame(events);
        assert_eq!(
            test.seen.borrow().iter().any(|event| matches!(event, Event::Text(text) if text == "stale")),
            mode == "tap" || mode == "unanswered",
            "{mode}: only an admitted X press takes the release from Y's tap"
        );
        assert!(!test.held.borrow().contains(&Key::Y), "{mode}: no stale Y hold survives");
        assert!(!test.held.borrow().contains(&Key::X), "{mode}: X's tap ends or is rejected");
    }
}

/// A typed-only first press is distinct from a live remapped physical key that types the same key.
#[trial]
fn a_recovery_press_checks_held_identity_instead_of_release_matching() {
    for physical in [None, Some(egui::Key::Y)] {
        let test = KeyRecovery::new();
        test.system.set_keys_held(Some(&["A"]));
        test.frame(vec![recovery_key(egui::Key::Z, Some(egui::Key::A), true, false)]);
        test.release_all();
        test.system.set_keys_held(Some(&["Y"]));
        test.frame(vec![recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false)]);
        test.frame(vec![
            recovery_key(egui::Key::Z, physical, true, false),
            recovery_key(egui::Key::Z, Some(egui::Key::Y), false, false),
            recovery_key(egui::Key::Z, None, false, false),
        ]);
        assert!(test.held.borrow().is_empty(), "a fresh typed hold and a repeat both end with their releases");
    }
}

/// Delivered focus loss invalidates old down reads even when focus and a new press arrive in the same batch.
#[trial]
fn a_recovery_focus_loss_invalidates_the_previous_hold_history() {
    for answer in [Some(&[][..]), None] {
        let test = KeyRecovery::new();
        test.system.set_keys_held(Some(&["Space"]));
        test.frame(vec![key_press(egui::Key::Space, egui::Modifiers::NONE)]);
        test.frame(vec![]);
        test.system.set_keys_held(answer);
        test.frame(vec![Event::WindowFocused(false), Event::WindowFocused(true), key_press(egui::Key::Space, egui::Modifiers::NONE)]);
        test.system.set_keys_held(Some(&[]));
        for _ in 0..3 {
            test.frame(vec![]);
            assert!(test.held.borrow().contains(&Key::Space), "the new hold has no down read");
        }
        test.system.set_keys_held(Some(&["Space"]));
        test.frame(vec![]);
        test.system.set_keys_held(Some(&[]));
        test.frame(vec![]);
        test.frame(vec![]);
        assert!(test.held.borrow().is_empty(), "a new down read enables recovery again");
    }
}

/// A buffered press rejected against a released record cannot steal the live hold's real release.
#[trial]
fn a_recovery_pending_scan_applies_released_record_admission() {
    for released_record in [false, true] {
        let test = KeyRecovery::new();
        if released_record {
            test.system.set_keys_held(Some(&["X"]));
            test.frame(vec![key_press(egui::Key::X, egui::Modifiers::NONE)]);
            test.release_all();
        }
        test.system.set_keys_held(Some(&["Y"]));
        test.frame(vec![recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false)]);
        test.frame(vec![]);
        test.system.set_keys_held(Some(&[]));
        test.frame(vec![]);
        test.seen.borrow_mut().clear();
        let at = Pos2::new(20.0, 20.0);
        test.frame(vec![
            press(at),
            release(at),
            press(at),
            release(at),
            recovery_key(egui::Key::Y, Some(egui::Key::X), true, false),
            recovery_key(egui::Key::Y, None, false, false),
        ]);
        assert_eq!(test.held.borrow().contains(&Key::Y), released_record, "only the rejected X press leaves Y's real release pending");
        for _ in 0..3 {
            test.frame(vec![]);
        }
        assert!(test.held.borrow().is_empty());
        let seen = test.seen.borrow();
        assert_eq!(
            seen.iter().filter(|event| matches!(event, Event::Key { pressed: false, .. })).count(),
            if released_record { 1 } else { 2 },
            "each admitted hold receives one release"
        );
    }
}

/// A released record's typed match owns a release before a hypothetical tap's physical fallback.
#[trial]
fn a_recovery_lookahead_resolves_releases_against_released_records() {
    for buffered in [false, true] {
        for repeat in [false, true] {
            for ending in ["other", "typed", "physical", "second"] {
                let test = KeyRecovery::new();
                test.system.set_keys_held(Some(&["Y", "X"]));
                test.frame(vec![
                    recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false),
                    recovery_key(egui::Key::Y, Some(egui::Key::X), true, false),
                ]);
                test.release_all();
                let mut events = Vec::new();
                if buffered {
                    let at = Pos2::new(20.0, 20.0);
                    events.extend([press(at), release(at), press(at), release(at)]);
                }
                events.extend([recovery_key(egui::Key::Z, Some(egui::Key::Y), true, repeat), Event::Text("z".into())]);
                events.push(match ending {
                    "typed" => recovery_key(egui::Key::Z, None, false, false),
                    "physical" => recovery_key(egui::Key::Z, Some(egui::Key::Y), false, false),
                    _ => recovery_key(egui::Key::Y, None, false, false),
                });
                if ending == "second" {
                    events.push(recovery_key(egui::Key::Y, None, false, false));
                }
                test.frame(events);
                for _ in 0..3 {
                    test.frame(vec![]);
                }
                assert!(test.held.borrow().is_empty(), "{buffered}/{repeat}/{ending}: no hypothetical hold survives");
                assert_eq!(
                    test.seen.borrow().iter().any(|event| matches!(event, Event::Text(_))),
                    ending != "other",
                    "{buffered}/{repeat}/{ending}: only a release owned by the tap admits its press and text"
                );
            }
        }
    }
}

/// Exhausted tap speculation discards the whole speculative plan, while direct admissions still reach egui.
#[trial]
fn a_recovery_batch_exhaustion_keeps_direct_admissions_and_drops_stale_text() {
    let keys = [
        egui::Key::A,
        egui::Key::B,
        egui::Key::C,
        egui::Key::D,
        egui::Key::E,
        egui::Key::F,
        egui::Key::G,
        egui::Key::H,
        egui::Key::I,
        egui::Key::J,
        egui::Key::K,
        egui::Key::L,
    ];
    for buffered in [false, true] {
        let test = KeyRecovery::new();
        let mut initial: Vec<_> = keys.iter().map(|&key| recovery_key(key, Some(key), true, false)).collect();
        initial.extend([recovery_key(egui::Key::Y, Some(egui::Key::Y), true, false), recovery_key(egui::Key::Z, Some(egui::Key::Z), true, false)]);
        let names: Vec<_> = keys.iter().map(|key| key.name()).chain(["Y", "Z"]).collect();
        test.system.set_keys_held(Some(&names));
        test.frame(initial);
        test.release_all();
        test.system.set_keys_held(Some(&["Z"]));
        let mut events = Vec::new();
        if buffered {
            let at = Pos2::new(20.0, 20.0);
            events.extend([press(at), release(at), press(at), release(at)]);
        }
        events.extend([
            recovery_key(egui::Key::Y, Some(egui::Key::Y), true, false),
            Event::Text("tap".into()),
            recovery_key(egui::Key::Y, Some(egui::Key::Y), false, false),
        ]);
        for &key in &keys {
            events.extend([recovery_key(key, Some(key), true, false), Event::Text("stale".into())]);
        }
        events.extend([
            recovery_key(egui::Key::Z, Some(egui::Key::Z), true, true),
            Event::Text("direct".into()),
            recovery_key(egui::Key::Z, Some(egui::Key::Z), false, false),
        ]);
        test.frame(events);
        for _ in 0..3 {
            test.frame(vec![]);
        }
        assert!(test.held.borrow().is_empty(), "{buffered}: the rebuilt plan leaves no hold");
        let seen = test.seen.borrow();
        let text: Vec<_> = seen.iter().filter_map(|event| if let Event::Text(text) = event { Some(text.as_str()) } else { None }).collect();
        assert_eq!(text, ["direct"], "{buffered}: stale text and earlier speculative tap text are removed together");
        assert!(
            seen.iter().any(|event| matches!(event, Event::Key { key: egui::Key::Z, pressed: true, repeat: false, .. })),
            "direct admission promotes the repeat"
        );
    }
}

/// Explicit repeats without a recorded hold cannot take a typed release from the tap under examination.
#[trial]
fn untracked_repeat_leaves_typed_release_with_original_hold() {
    for (physical, repeat) in [(egui::Key::Z, false), (egui::Key::Z, true), (egui::Key::X, false), (egui::Key::X, true)] {
        let test = KeyRecovery::new();
        test.system.set_keys_held(Some(&["Y"]));
        test.frame(vec![recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false)]);
        test.release_all();
        test.frame(vec![
            recovery_key(egui::Key::Z, Some(egui::Key::Y), true, false),
            Event::Text("z".into()),
            recovery_key(egui::Key::Y, Some(physical), true, repeat),
            recovery_key(egui::Key::Y, None, false, false),
            recovery_key(egui::Key::Y, Some(physical), false, false),
        ]);
        assert_eq!(test.seen.borrow().iter().any(|event| matches!(event, Event::Text(_))), repeat, "only a first press adds a release owner");
        assert!(test.held.borrow().is_empty());
    }
}

/// A keypad Enter release matches the typed Enter the key stage holds, and a new keypad press starts its reads over.
/// A missed keypad release clears both holds after two up reads, and its late real release adds no second release.
#[trial]
fn a_key_the_platform_reports_up_on_the_keypad_is_released_once_and_pressed_anew() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Enter));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Enter));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Enter, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    let keypad = |pressed| Event::Key {
        key: egui::Key::Enter,
        physical_key: Some(egui::Key::NumpadEnter),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![]);
    system.set_keys_held(Some(&["Enter"]));
    frame(vec![keypad(true)]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![keypad(false)]);
    for _ in 0..3 {
        frame(vec![]);
    }
    assert!(!down.get() && !held.get());
    assert_eq!(releases.get(), 1, "the real keypad release is the only one");

    system.set_keys_held(Some(&["Enter"]));
    frame(vec![keypad(true)]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![keypad(false), keypad(true)]);
    for _ in 0..4 {
        frame(vec![]);
    }
    assert!(down.get() && held.get(), "the new keypad press has no down read of its own");
    assert_eq!(releases.get(), 2, "reads from the earlier hold do not release the new press");

    system.set_keys_held(Some(&["Enter"]));
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    assert!(down.get() && held.get(), "the first up read keeps keypad Enter held");
    frame(vec![]);
    assert!(!down.get() && !held.get(), "the synthetic release clears Enter in egui and the key stage");
    assert_eq!(releases.get(), 3, "the missed keypad release adds one synthetic release");
    frame(vec![keypad(false)]);
    assert!(!down.get() && !held.get(), "the late keypad release keeps Enter up");
    assert_eq!(releases.get(), 3, "the late keypad release adds no second release");
}

/// A real key release buffered behind pointer presses keeps its place and prevents a synthetic release in earlier
/// frames.
#[trial]
fn a_key_the_platform_reports_up_with_a_buffered_release_is_released_once() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let presses = Cell::new(0);
    let presses_at_release = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Space));
                for event in &input.raw.events {
                    match event {
                        Event::PointerButton { pressed: true, .. } => presses.set(presses.get() + 1),
                        Event::Key { key: egui::Key::Space, pressed: false, .. } => {
                            releases.set(releases.get() + 1);
                            presses_at_release.set(presses.get());
                        }
                        _ => {}
                    }
                }
            });
        });
    };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![key_press(egui::Key::Space, egui::Modifiers::NONE)]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    let at = Pos2::new(20.0, 20.0);
    frame(vec![
        press(at),
        release(at),
        press(at),
        release(at),
        press(at),
        release(at),
        craft_ui::testing::focus::key_release(egui::Key::Space, egui::Modifiers::NONE),
    ]);
    for _ in 0..2 {
        frame(vec![]);
        assert!(down.get() && held.get(), "the real release still waits behind pointer presses");
        assert_eq!(releases.get(), 0, "no synthetic release precedes the buffered release");
    }
    frame(vec![]);
    assert!(!down.get() && !held.get());
    assert_eq!(presses_at_release.get(), 3, "all pointer presses precede the real release");
    for _ in 0..3 {
        frame(vec![]);
    }
    assert_eq!(releases.get(), 1, "the buffered release is the only one");

    system.set_keys_held(Some(&["Space"]));
    frame(vec![key_press(egui::Key::Space, egui::Modifiers::NONE)]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![
        press(at),
        release(at),
        press(at),
        release(at),
        press(at),
        release(at),
        craft_ui::testing::focus::key_release(egui::Key::Space, egui::Modifiers::NONE),
        key_press(egui::Key::Space, egui::Modifiers::NONE),
    ]);
    for _ in 0..3 {
        frame(vec![]);
    }
    assert_eq!(releases.get(), 2, "the buffered release arrives before the new press");
    for _ in 0..4 {
        frame(vec![]);
    }
    assert!(down.get() && held.get(), "a buffered first press starts its own read history");
    assert_eq!(releases.get(), 2, "the buffered release and new press keep their order without a synthetic release");
}

/// A first press in one viewport resets only its own read history, so another viewport's missed release still arrives.
#[trial]
fn a_key_the_platform_reports_up_is_followed_separately_in_each_viewport() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let root_held = Cell::new(false);
    let child_held = Cell::new(false);
    let root_releases = Cell::new(0);
    let child_releases = Cell::new(0);
    let frame = |root_events: Vec<Event>, child_events: Vec<Event>| {
        windows.frame(root_events, child_events, |ui| {
            root_held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Space, pressed: false, .. }));
                root_releases.set(root_releases.get() + released.count());
            });
            ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                child_held.set(craft_ui::runtime::keys::held(cui.ctx()).contains(&Key::Space));
                cui.ctx().input(|input| {
                    let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Space, pressed: false, .. }));
                    child_releases.set(child_releases.get() + released.count());
                });
            });
        });
    };
    frame(vec![], vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![key_press(egui::Key::Space, egui::Modifiers::NONE)], vec![]);
    frame(vec![], vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![], vec![key_press(egui::Key::Space, egui::Modifiers::NONE)]);
    assert!(root_held.get() && child_held.get(), "the root has only one up read and the child starts a new hold");
    frame(vec![], vec![]);
    assert!(!root_held.get(), "the root's second up read still ends its earlier hold");
    assert_eq!(root_releases.get(), 1);
    for _ in 0..4 {
        frame(vec![], vec![]);
    }
    assert!(child_held.get(), "the child has no down read since its own press");
    assert_eq!(child_releases.get(), 0, "the root's down read does not belong to the child");
    assert_eq!(root_releases.get(), 1, "the root is released once");
}

/// A late release that names only the typed key (no physical key) ends the held key whose press typed it, as the key
/// stage matches it, so no second release is added.
#[trial]
fn a_late_release_by_typed_key_is_the_only_release() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let releases = Cell::new(0);
    let down = Cell::new(false);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Z));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Z, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    // The key at the US Y place types Z (a German layout).
    let modifiers = egui::Modifiers::NONE;
    frame(vec![]);
    system.set_keys_held(Some(&["Y"]));
    frame(vec![Event::Key { key: egui::Key::Z, physical_key: Some(egui::Key::Y), pressed: true, repeat: false, modifiers }]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![Event::Key { key: egui::Key::Z, physical_key: None, pressed: false, repeat: false, modifiers }]);
    for _ in 0..3 {
        frame(vec![]);
    }
    assert!(!down.get());
    assert_eq!(releases.get(), 1, "the late release is the only one");
}

/// A release that names only a typed key belongs to one held key, the one whose press typed it, as in the key stage:
/// a second held key whose physical key has that name and whose release was lost is let go in the same input.
#[trial]
fn a_typed_key_release_belongs_to_one_held_key() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let (y_down, z_down) = (Cell::new(false), Cell::new(false));
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            ui.ctx().input(|input| {
                y_down.set(input.key_down(egui::Key::Y));
                z_down.set(input.key_down(egui::Key::Z));
            });
        });
    };
    let modifiers = egui::Modifiers::NONE;
    let key = |key, physical, pressed| Event::Key { key, physical_key: physical, pressed, repeat: false, modifiers };
    // A German layout: the key at the US Y place types Z, and the key at the US Z place types Y.
    frame(vec![]);
    system.set_keys_held(Some(&["Y", "Z"]));
    frame(vec![key(egui::Key::Z, Some(egui::Key::Y), true)]);
    frame(vec![key(egui::Key::Y, Some(egui::Key::Z), true)]);
    frame(vec![]);
    assert!(y_down.get() && z_down.get());
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![key(egui::Key::Z, None, false)]);
    assert!(!z_down.get(), "the release of the key that typed Z arrived");
    assert!(!y_down.get(), "the key that typed Y, whose release was lost, is let go in the same input");
}

/// A key the platform reports up while an app-modal layer in another window blocks this one is let go once the modal
/// closes. A real release under the modal reaches egui and clears the key stage's held records, so no synthetic
/// release follows it.
#[trial]
fn a_key_the_platform_reports_up_under_a_modal_elsewhere_is_released_after_it() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let space = egui::Key::Space;
    let open = Cell::new(false);
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                down.set(input.key_down(space));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key, pressed: false, .. } if *key == space));
                releases.set(releases.get() + released.count());
            });
            if open.get() {
                ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("modal").show(cui, |_, _| {});
                });
            }
        });
    };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![key_press(space, egui::Modifiers::NONE)]);
    frame(vec![]);
    open.set(true);
    for _ in 0..3 {
        frame(vec![]);
    }
    system.set_keys_held(Some(&[]));
    for _ in 0..4 {
        frame(vec![]);
    }
    assert!(down.get() && held.get(), "the modal takes this window's keys: the release waits");
    assert_eq!(releases.get(), 0);

    open.set(false);
    for _ in 0..4 {
        frame(vec![]);
    }
    assert!(!down.get() && !held.get(), "after the modal closes the key is let go in egui and in the key stage");
    assert_eq!(releases.get(), 1, "once");

    system.set_keys_held(Some(&["Space"]));
    frame(vec![key_press(space, egui::Modifiers::NONE)]);
    frame(vec![]);
    open.set(true);
    for _ in 0..3 {
        frame(vec![]);
    }
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![craft_ui::testing::focus::key_release(space, egui::Modifiers::NONE)]);
    assert!(!down.get(), "the real release reaches egui under the modal");
    assert!(!held.get(), "the real release clears the held key under the modal");
    assert_eq!(releases.get(), 2, "the real release is kept under the modal");
    open.set(false);
    for _ in 0..4 {
        frame(vec![]);
    }
    assert_eq!(releases.get(), 2, "the real release clears pressed, so no synthetic release follows the modal");

    system.set_keys_held(Some(&["Space"]));
    frame(vec![key_press(space, egui::Modifiers::NONE)]);
    frame(vec![]);
    open.set(true);
    for _ in 0..3 {
        frame(vec![]);
    }
    assert!(held.get());
    frame(vec![Event::WindowFocused(false)]);
    assert!(!held.get(), "a focus loss clears the held key under the modal");
    open.set(false);
    for _ in 0..4 {
        frame(vec![]);
    }
    assert!(!held.get(), "the key stays released after the modal closes");
}

/// A remapped key's typed-only release under a modal in another viewport clears the same held identity from
/// `pressed` and `down`, so the key stays released after the modal closes.
#[trial]
fn a_remapped_typed_only_release_under_a_modal_elsewhere_clears_the_held_key() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let open = Cell::new(false);
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Y));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Z));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Z, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
            if open.get() {
                ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("modal").show(cui, |_, _| {});
                });
            }
        });
    };
    let key = |physical, pressed| Event::Key { key: egui::Key::Z, physical_key: physical, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    system.set_keys_held(Some(&["Y"]));
    frame(vec![key(Some(egui::Key::Y), true)]);
    frame(vec![]);
    open.set(true);
    for _ in 0..3 {
        frame(vec![]);
    }
    assert!(down.get() && held.get(), "the remapped physical Y hold remains down under the modal");
    system.set_keys_held(Some(&[]));
    frame(vec![key(None, false)]);
    assert!(!down.get(), "the typed-only release reaches egui under the modal");
    assert!(!held.get(), "the typed-only release clears the physical Y hold under the modal");
    assert_eq!(releases.get(), 1);
    open.set(false);
    for _ in 0..4 {
        frame(vec![]);
    }
    assert!(!down.get() && !held.get(), "the key stays released after the modal closes");
    assert_eq!(releases.get(), 1, "clearing pressed leaves no synthetic release after the modal");
}

/// A remapped key's typed-only release with no modal clears the held identity its press recorded, so the key stage no
/// longer lists the physical key as held.
#[trial]
fn a_remapped_typed_only_release_clears_the_held_key() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())));
    let held = Cell::new(false);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Y));
        });
    };
    let key = |physical, pressed| Event::Key { key: egui::Key::Z, physical_key: physical, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    frame(vec![key(Some(egui::Key::Y), true)]);
    assert!(held.get(), "the press on physical Y holds Y");
    frame(vec![key(None, false)]);
    assert!(!held.get(), "the typed-only Z release ends the physical Y hold");
}

/// A key injected input holds down is not let go when the platform reports it up, also after the platform told the
/// physical key down while the hold lasted.
#[trial]
fn an_injected_held_key_is_not_released_by_the_platform_state() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let host = WindowHost::of(&windows.ctx);
    let down = Cell::new(false);
    let frame = || {
        windows.frame(vec![], vec![], |ui| down.set(ui.ctx().input(|input| input.key_down(egui::Key::Space))));
    };
    frame();
    system.set_keys_held(Some(&["Space"]));
    host.inject_key(ViewportId::ROOT, Key::Space, Mods::NONE, true);
    for _ in 0..4 {
        frame();
    }
    assert!(down.get(), "the injected press is held");
    system.set_keys_held(Some(&[]));
    for _ in 0..6 {
        frame();
    }
    assert!(down.get(), "the injected hold stays down");
}

/// An injected hold after a native hold's synthetic release starts a new hold while the platform reports Space up.
/// Its press reaches egui and the key stage, and its injected release reaches egui once.
#[trial]
fn an_injected_hold_after_a_synthetic_release_starts_a_new_hold_when_the_platform_reports_up() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let host = WindowHost::of(&windows.ctx);
    let down = Cell::new(false);
    let held = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            held.set(craft_ui::runtime::keys::held(ui.ctx()).contains(&Key::Space));
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Space));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Space, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    frame(vec![]);
    system.set_keys_held(Some(&["Space"]));
    frame(vec![key_press(egui::Key::Space, egui::Modifiers::NONE)]);
    frame(vec![]);
    system.set_keys_held(Some(&[]));
    frame(vec![]);
    frame(vec![]);
    assert!(!down.get() && !held.get(), "the native hold has a synthetic release");
    assert_eq!(releases.get(), 1);

    host.inject_key(ViewportId::ROOT, Key::Space, Mods::NONE, true);
    frame(vec![]);
    assert!(down.get() && held.get(), "the injected hold admits Space while its physical key is up");
    for _ in 0..3 {
        frame(vec![]);
    }
    assert!(down.get() && held.get(), "the injected hold stays down across platform up reads");
    host.inject_release(ViewportId::ROOT, None, craft_ui::runtime::windows::Released::Key(Key::Space));
    for _ in 0..3 {
        frame(vec![]);
    }
    assert!(!down.get() && !held.get(), "the injected release ends the admitted hold");
    assert_eq!(releases.get(), 2, "the admitted hold's release reaches egui once");
}

/// A native remapped hold stays down while injected input holds its physical key, even when the platform reports
/// that key up after a down read.
#[trial]
fn a_remapped_key_with_an_injected_physical_hold_is_not_released_by_the_platform_state() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let host = WindowHost::of(&windows.ctx);
    let down = Cell::new(false);
    let releases = Cell::new(0);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            ui.ctx().input(|input| {
                down.set(input.key_down(egui::Key::Z));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::Key { key: egui::Key::Z, pressed: false, .. }));
                releases.set(releases.get() + released.count());
            });
        });
    };
    frame(vec![]);
    system.set_keys_held(Some(&["Y"]));
    frame(vec![Event::Key { key: egui::Key::Z, physical_key: Some(egui::Key::Y), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
    frame(vec![]);
    host.inject_key(ViewportId::ROOT, Key::Y, Mods::NONE, true);
    for _ in 0..4 {
        frame(vec![]);
    }
    assert!(down.get(), "the native press still holds typed Z after the injected Y press");
    system.set_keys_held(Some(&[]));
    for _ in 0..6 {
        frame(vec![]);
        assert!(down.get(), "the injected physical Y hold keeps typed Z down");
        assert_eq!(releases.get(), 0, "no synthetic Z release interrupts the injected physical hold");
    }
}

/// A key injected input holds down requests no idle poll even when the platform answers for that held key.
#[trial]
fn an_injected_held_key_is_not_polled_when_the_platform_answers() {
    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let host = WindowHost::of(&windows.ctx);
    let down = Cell::new(false);
    let frame = || windows.frame(vec![], vec![], |ui| down.set(ui.ctx().input(|input| input.key_down(egui::Key::Space)))).root_repaint;
    frame();
    system.set_keys_held(Some(&["Space"]));
    host.inject_key(ViewportId::ROOT, Key::Space, Mods::NONE, true);
    for _ in 0..4 {
        frame();
    }
    assert!(down.get(), "the injected press stays held with a platform answer");
    assert!(system.key_reads() > 0, "the platform answers for the held key");
    assert!(frame() > std::time::Duration::from_millis(100), "the idle injected hold requests no key poll");
    assert!(down.get(), "the hold stays down without polling");
}

/// An Alt pressed while a button is down modifies the drag, so its release is no Alt tap. Once the platform reports the
/// button up and the window hook releases it, a plain Alt tap is one again: the release the hook added counts, also
/// when Alt goes down in the first frame the platform reports the button up.
#[trial]
fn an_alt_tap_after_a_button_the_platform_reports_up_is_a_tap() {
    use craft_ui::runtime::keys::{claim_alt_tap, take_alt_tap};
    use craft_ui::testing::focus::named_id;
    use craft_ui::testing::windows::HeldButtons;

    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let tool = named_id("alt tap tool");
    let taps = Cell::new(0);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            taps.set(taps.get() + usize::from(take_alt_tap(ui.ctx(), tool)));
            claim_alt_tap(ui.ctx(), tool);
        });
    };
    let alt = |down| Event::ModifiersChanged(if down { egui::Modifiers::ALT } else { egui::Modifiers::NONE });
    let tap = || {
        frame(vec![alt(true)]);
        frame(vec![alt(false)]);
        frame(vec![]);
    };
    let at = Pos2::new(20.0, 20.0);
    frame(vec![]);
    frame(vec![moved(at)]);
    tap();
    assert_eq!(taps.get(), 1, "a plain Alt tap is a tap");

    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    frame(vec![Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
    tap();
    assert_eq!(taps.get(), 1, "an Alt pressed and released while the button is down is no tap");

    system.set_buttons_held(Some(HeldButtons::NONE));
    frame(vec![moved(Pos2::new(40.0, 20.0))]);
    frame(vec![]);
    tap();
    assert_eq!(taps.get(), 2, "after the window hook releases the button, a plain Alt tap is a tap");

    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    frame(vec![Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
    frame(vec![]);
    system.set_buttons_held(Some(HeldButtons::NONE));
    tap();
    assert_eq!(taps.get(), 3, "an Alt pressed in the first frame the platform reports the button up is a tap");

    let release = Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE };
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    frame(vec![Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
    frame(vec![]);
    system.set_buttons_held(Some(HeldButtons::NONE));
    frame(vec![alt(true), release]);
    frame(vec![alt(false)]);
    frame(vec![]);
    assert_eq!(taps.get(), 3, "an Alt pressed before the release in the same input modifies the drag");
}

/// A press a test or script injects holds a drag though the platform reports the button up, so an Alt pressed during
/// it is no tap.
#[trial]
fn an_alt_during_an_injected_hold_is_no_tap() {
    use craft_ui::runtime::keys::{claim_alt_tap, take_alt_tap};
    use craft_ui::runtime::windows::InjectedPointer;
    use craft_ui::testing::focus::named_id;
    use craft_ui::testing::windows::HeldButtons;

    let system = Arc::new(FakeSystem::new());
    system.set_buttons_held(Some(HeldButtons::NONE));
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system));
    let tool = named_id("injected Alt tool");
    let taps = Cell::new(0);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            taps.set(taps.get() + usize::from(take_alt_tap(ui.ctx(), tool)));
            claim_alt_tap(ui.ctx(), tool);
        });
    };
    frame(vec![]);
    WindowHost::of(&windows.ctx)
        .inject_pointer(ViewportId::ROOT, InjectedPointer::down(PointerButton::Secondary, Pos2::new(20.0, 20.0), Mods::NONE, None));
    frame(vec![]);
    frame(vec![]);
    assert!(windows.ctx.input(|input| input.pointer.button_down(egui::PointerButton::Secondary)), "the injected press has arrived before Alt");
    frame(vec![Event::ModifiersChanged(egui::Modifiers::ALT)]);
    frame(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
    frame(vec![]);
    assert_eq!(taps.get(), 0, "Alt modifies the injected hold even while the platform reports the button up");
}

/// An Alt pressed during a touch hold is no tap, though the system reports no mouse button held. A touch canceled in
/// the frame Alt goes down, before it, holds nothing, so that Alt is a tap. A touch canceled after Alt's press and
/// release in the same input held the drag while Alt was down, so that Alt is no tap. Alt pressed before the cancel still
/// modifies the drag.
#[trial]
fn an_alt_after_a_touch_cancel_is_a_tap() {
    use craft_ui::runtime::keys::{claim_alt_tap, take_alt_tap};
    use craft_ui::testing::focus::named_id;
    use craft_ui::testing::windows::HeldButtons;

    let system = Arc::new(FakeSystem::new());
    system.set_buttons_held(Some(HeldButtons::NONE));
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system));
    let tool = named_id("touch Alt tool");
    let taps = Cell::new(0);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            taps.set(taps.get() + usize::from(take_alt_tap(ui.ctx(), tool)));
            claim_alt_tap(ui.ctx(), tool);
        });
    };
    let at = Pos2::new(20.0, 20.0);
    let touch = |phase| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(7), phase, pos: at, force: None };
    frame(vec![]);
    frame(vec![touch(egui::TouchPhase::Start), moved(at), press(at)]);
    frame(vec![Event::ModifiersChanged(egui::Modifiers::ALT)]);
    frame(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
    frame(vec![]);
    assert_eq!(taps.get(), 0, "an active touch hold makes Alt no tap without another touch event");

    frame(vec![touch(egui::TouchPhase::Cancel), Event::ModifiersChanged(egui::Modifiers::ALT)]);
    frame(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
    frame(vec![]);
    assert_eq!(taps.get(), 1, "a canceled touch no longer seeds a primary hold before Alt");

    frame(vec![touch(egui::TouchPhase::Start), moved(at), press(at)]);
    frame(vec![Event::ModifiersChanged(egui::Modifiers::ALT), touch(egui::TouchPhase::Cancel)]);
    frame(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
    frame(vec![]);
    assert_eq!(taps.get(), 1, "Alt pressed before the touch cancel in the same input is no tap: the touch came while Alt was down");

    frame(vec![touch(egui::TouchPhase::Start), moved(at), press(at)]);
    frame(vec![Event::ModifiersChanged(egui::Modifiers::ALT), Event::ModifiersChanged(egui::Modifiers::NONE), touch(egui::TouchPhase::Cancel)]);
    frame(vec![]);
    assert_eq!(taps.get(), 1, "Alt pressed and released before the touch cancel in the same input modifies the drag");
}

/// A canceled touch with no button snapshot leaves no hold for later Alt taps, even while egui keeps its primary
/// press down.
#[trial]
fn an_alt_after_a_touch_cancel_without_a_button_snapshot_is_a_tap() {
    use craft_ui::runtime::keys::{claim_alt_tap, take_alt_tap};
    use craft_ui::testing::focus::named_id;

    let system = Arc::new(FakeSystem::new());
    system.set_buttons_held(None);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system));
    let tool = named_id("touch Alt tool");
    let taps = Cell::new(0);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            taps.set(taps.get() + usize::from(take_alt_tap(ui.ctx(), tool)));
            claim_alt_tap(ui.ctx(), tool);
        });
    };
    let at = Pos2::new(20.0, 20.0);
    let touch = |phase| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(7), phase, pos: at, force: None };
    frame(vec![]);
    frame(vec![touch(egui::TouchPhase::Start), moved(at), press(at)]);
    frame(vec![touch(egui::TouchPhase::Cancel), Event::PointerGone]);
    assert!(windows.ctx.input(|input| input.pointer.primary_down()), "egui still holds the canceled touch's primary press");
    for expected in 1..=2 {
        frame(vec![Event::ModifiersChanged(egui::Modifiers::ALT)]);
        frame(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
        frame(vec![]);
        assert_eq!(taps.get(), expected, "each later plain Alt is a tap after the touch cancel");
    }
}

/// A touch canceled under an app modal leaves no hold for later Alt taps, even without a button snapshot or release.
#[trial]
fn an_alt_after_a_touch_cancel_under_a_modal_is_a_tap() {
    use craft_ui::runtime::keys::{claim_alt_tap, take_alt_tap};
    use craft_ui::testing::focus::named_id;

    let system = Arc::new(FakeSystem::new());
    system.set_buttons_held(None);
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system));
    let tool = named_id("modal touch Alt tool");
    let taps = Cell::new(0);
    let open = Cell::new(false);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            taps.set(taps.get() + usize::from(take_alt_tap(ui.ctx(), tool)));
            claim_alt_tap(ui.ctx(), tool);
            if open.get() {
                ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("modal").show(cui, |_, _| {});
                });
            }
        });
    };
    let at = Pos2::new(20.0, 20.0);
    let touch = |phase| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(7), phase, pos: at, force: None };
    frame(vec![]);
    frame(vec![touch(egui::TouchPhase::Start), moved(at), press(at)]);
    open.set(true);
    for _ in 0..3 {
        frame(vec![]);
    }
    frame(vec![touch(egui::TouchPhase::Cancel), Event::PointerGone]);
    assert!(windows.ctx.input(|input| input.pointer.primary_down()), "egui still holds the canceled touch's primary press");
    open.set(false);
    for _ in 0..3 {
        frame(vec![]);
    }
    for expected in 1..=2 {
        frame(vec![Event::ModifiersChanged(egui::Modifiers::ALT)]);
        frame(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
        frame(vec![]);
        assert_eq!(taps.get(), expected, "each plain Alt after the modal closes is a tap");
    }
}

/// A secondary release in the input that cancels a touch does not keep the touch's primary hold alive for Alt.
#[trial]
fn an_alt_after_a_touch_cancel_with_a_secondary_release_is_a_tap() {
    use craft_ui::runtime::keys::{claim_alt_tap, take_alt_tap};
    use craft_ui::testing::focus::named_id;
    use craft_ui::testing::windows::HeldButtons;

    let system = Arc::new(FakeSystem::new());
    system.set_buttons_held(Some(HeldButtons::NONE));
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system));
    let tool = named_id("touch Alt tool");
    let taps = Cell::new(0);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            taps.set(taps.get() + usize::from(take_alt_tap(ui.ctx(), tool)));
            claim_alt_tap(ui.ctx(), tool);
        });
    };
    let at = Pos2::new(20.0, 20.0);
    let touch = |phase| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(7), phase, pos: at, force: None };
    let secondary = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    frame(vec![touch(egui::TouchPhase::Start), moved(at), press(at), secondary(true)]);
    frame(vec![touch(egui::TouchPhase::Cancel), secondary(false), Event::ModifiersChanged(egui::Modifiers::ALT)]);
    frame(vec![Event::ModifiersChanged(egui::Modifiers::NONE)]);
    frame(vec![]);
    assert_eq!(taps.get(), 1, "the touch and secondary holds both end before Alt goes down");
}

/// A pen on a pen tablet or a touch screen reaches egui as a touch, which egui turns into the primary press. The
/// system's mouse button state shows that button up for the whole stroke, so the press stays down until the contact
/// ends instead of being let go on the first frame of moves. A mouse press the platform reports up after the contact
/// is still let go.
#[trial]
fn a_touch_contacts_press_stays_down_while_the_platform_reports_the_mouse_button_up() {
    use craft_ui::testing::windows::HeldButtons;

    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let primary = egui::PointerButton::Primary;
    let down = Cell::new(false);
    let releases = Cell::new(0_usize);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| {
            ui.ctx().input(|input| {
                down.set(input.pointer.button_down(primary));
                let released = input.raw.events.iter().filter(|event| matches!(event, Event::PointerButton { pressed: false, .. })).count();
                releases.set(releases.get() + released);
            });
        });
    };
    let touch_of = |id: u64, phase: egui::TouchPhase, pos: Pos2| Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(id),
        phase,
        pos,
        force: Some(0.5),
    };
    let touch = |phase: egui::TouchPhase, pos: Pos2| touch_of(7, phase, pos);
    let button = |pos: Pos2, pressed: bool| Event::PointerButton { pos, button: primary, pressed, modifiers: egui::Modifiers::NONE };
    system.set_buttons_held(Some(HeldButtons::NONE));
    let at = Pos2::new(20.0, 20.0);
    frame(vec![]);
    frame(vec![touch(egui::TouchPhase::Start, at), moved(at), button(at, true)]);
    assert!(down.get(), "the contact's press is down");

    for step in 1..=4 {
        let to = Pos2::new(20.0 + 10.0 * step as f32, 20.0);
        frame(vec![touch(egui::TouchPhase::Move, to), moved(to)]);
        assert!(down.get(), "the press stays down while the contact moves (move {step})");
    }
    assert_eq!(releases.get(), 0, "nothing is released while the contact is down");

    let end = Pos2::new(70.0, 20.0);
    frame(vec![touch(egui::TouchPhase::End, end), button(end, false), Event::PointerGone]);
    assert!(!down.get(), "the contact's end releases the press");
    assert_eq!(releases.get(), 1, "the one release is the contact's own");

    frame(vec![moved(at)]);
    frame(vec![button(at, true)]);
    assert!(down.get(), "a mouse press is down");
    frame(vec![moved(Pos2::new(40.0, 20.0))]);
    frame(vec![moved(Pos2::new(50.0, 20.0))]);
    assert!(!down.get(), "a mouse press the platform reports up after the contact ended is let go");
    assert_eq!(releases.get(), 2);

    // A contact whose end never arrives: its press is released, and the contact no longer keeps a later mouse press.
    frame(vec![touch(egui::TouchPhase::Start, at), moved(at), button(at, true)]);
    frame(vec![button(at, false), Event::PointerGone]);
    assert_eq!(releases.get(), 3);
    frame(vec![moved(at)]);
    frame(vec![button(at, true)]);
    frame(vec![moved(Pos2::new(40.0, 20.0))]);
    frame(vec![moved(Pos2::new(50.0, 20.0))]);
    assert!(!down.get(), "a contact that lost its end does not hold a later mouse press");
    assert_eq!(releases.get(), 4);

    // A second contact does not hold the press of the pointer contact once that one is canceled, which egui reports
    // with no release.
    frame(vec![touch(egui::TouchPhase::Start, at), moved(at), button(at, true)]);
    frame(vec![touch_of(8, egui::TouchPhase::Start, Pos2::new(90.0, 20.0))]);
    frame(vec![touch(egui::TouchPhase::Cancel, at), Event::PointerGone]);
    frame(vec![touch_of(8, egui::TouchPhase::Move, Pos2::new(95.0, 20.0))]);
    frame(vec![touch_of(8, egui::TouchPhase::Move, Pos2::new(100.0, 20.0))]);
    assert!(!down.get(), "the canceled pointer contact's press is let go while another contact stays down");
    assert_eq!(releases.get(), 5);

    // A contact whose release arrives without its end, followed by a mouse press in the same frame: the release ends
    // the contact, so the contact does not hold the mouse press the platform later reports up.
    frame(vec![touch(egui::TouchPhase::Start, at), moved(at), button(at, true)]);
    frame(vec![button(at, false), Event::PointerGone, moved(at), button(at, true)]);
    assert!(down.get(), "the mouse press is down");
    assert_eq!(releases.get(), 6);
    frame(vec![moved(Pos2::new(40.0, 20.0))]);
    frame(vec![moved(Pos2::new(50.0, 20.0))]);
    assert!(!down.get(), "a contact released in the frame of a mouse press does not hold that press");
    assert_eq!(releases.get(), 7);
}

/// A contact that starts before an app-modal layer opens in another window, and is canceled while the modal blocks
/// this one, no longer holds the press: the modal drops the touch events, but the cancel still ends the contact. A
/// canceled contact, with or without the modal, ends its press without activating what it pressed.
#[trial]
fn a_contact_canceled_under_a_modal_in_another_window_lets_its_press_go() {
    for modal in [false, true] {
        a_canceled_contact_lets_its_press_go(modal);
    }
}

/// A contact whose primary press never reaches the window (a menu or a modal took it) does not hold a later mouse
/// press that the platform reports up.
#[trial]
fn a_contact_without_a_delivered_press_does_not_hold_a_mouse_press() {
    use craft_ui::testing::windows::HeldButtons;

    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let primary = egui::PointerButton::Primary;
    let down = Cell::new(false);
    let frame = |events: Vec<Event>| {
        windows.frame(events, vec![], |ui| ui.ctx().input(|input| down.set(input.pointer.button_down(primary))));
    };
    let at = Pos2::new(20.0, 20.0);
    system.set_buttons_held(Some(HeldButtons::NONE));
    frame(vec![moved(at)]);
    frame(vec![Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(7), phase: egui::TouchPhase::Start, pos: at, force: None }]);
    frame(vec![Event::PointerButton { pos: at, button: primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
    assert!(down.get(), "a mouse press is down");
    frame(vec![moved(Pos2::new(40.0, 20.0))]);
    frame(vec![moved(Pos2::new(50.0, 20.0))]);
    assert!(!down.get(), "a contact whose press was not delivered does not hold the mouse press");
}

fn a_canceled_contact_lets_its_press_go(modal: bool) {
    use craft_ui::testing::windows::HeldButtons;

    let system = Arc::new(FakeSystem::new());
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), system.clone()));
    let primary = egui::PointerButton::Primary;
    let down = Cell::new(false);
    let seen = RefCell::new(Seen::default());
    let frame = |events: Vec<Event>, open: bool| {
        windows.frame(events, vec![], |ui| {
            ui.ctx().input(|input| down.set(input.pointer.button_down(primary)));
            Probe::new(&seen).size(Vec2::splat(120.0)).sense(Sense::CLICK).show(ui);
            if open && modal {
                ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("modal").show(cui, |_, _| {});
                });
            }
        });
    };
    let touch =
        |phase: egui::TouchPhase, pos: Pos2| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(7), phase, pos, force: Some(0.5) };
    let pressed = |pos: Pos2| Event::PointerButton { pos, button: primary, pressed: true, modifiers: egui::Modifiers::NONE };
    system.set_buttons_held(Some(HeldButtons::NONE));
    let at = Pos2::new(20.0, 20.0);
    frame(vec![moved(at)], false);
    frame(vec![], false);
    frame(vec![touch(egui::TouchPhase::Start, at), moved(at), pressed(at)], false);
    assert!(down.get(), "modal {modal}: the contact's press is down");
    for _ in 0..3 {
        frame(vec![moved(at)], true);
    }
    assert!(down.get(), "modal {modal}: the press stays down while the contact is down");
    frame(vec![touch(egui::TouchPhase::Cancel, at), Event::PointerGone], true);
    frame(vec![moved(Pos2::new(30.0, 20.0))], true);
    frame(vec![moved(Pos2::new(40.0, 20.0))], true);
    assert!(!down.get(), "modal {modal}: the canceled contact no longer holds the press");
    assert_eq!(seen.borrow().activations, 0, "modal {modal}: the canceled contact does not activate what it pressed");
}

/// A palette window hides while the root window shows an app-modal layer, returns in the frames after it closes, and
/// one that opens meanwhile opens hidden.
#[trial]
fn a_palette_hides_while_the_root_shows_a_modal_or_popup_and_returns_when_it_closes() {
    let windows = Windows::new();
    let frame = |modal: bool, second: bool| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            if second {
                Palette::new("second", Some(WindowSpec::tool())).show(ui, |_, _| {});
            }
            if modal {
                let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
            }
        })
    };
    let visibility = |out: &Out| {
        out.commands.iter().rev().find_map(|(id, command)| match command {
            ViewportCommand::Visible(visible) if *id != ViewportId::ROOT => Some(*visible),
            _ => None,
        })
    };
    for _ in 0..4 {
        frame(false, false);
    }
    assert_eq!((0..2).find_map(|_| visibility(&frame(false, false))), None, "no layer: the palette stays as it is");
    let hidden = (0..3).filter_map(|_| visibility(&frame(true, false))).reduce(|_, latest| latest);
    assert_eq!(hidden, Some(false), "the palette hides under the modal");
    let out = frame(true, true);
    assert_eq!(builder_titled(&out, "second").1.visible, Some(false), "a palette opened meanwhile opens hidden");
    let back = (0..3).filter_map(|_| visibility(&frame(false, false))).reduce(|_, latest| latest);
    assert_eq!(back, Some(true), "the palette returns once the modal closed");
}

/// A window-rank layer of the root window with a focus scope of its own (a floating pane, a bar over a canvas) is no
/// modal or popup: a palette that opens while it shows opens visible, and one already open stays.
#[trial]
fn a_palette_stays_while_the_root_shows_a_floating_pane() {
    let windows = Windows::new();
    let frame = |pane: bool, second: bool| {
        windows.frame(vec![], vec![], |ui| {
            if pane {
                let props = ContainerProps::new().mount(Mount::Layer(Overlay::floating()));
                Modal { common: Common::new(), props }.id_salt("pane").show(ui, |_, _| {});
            }
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            if second {
                Palette::new("second", Some(WindowSpec::tool())).show(ui, |_, _| {});
            }
        })
    };
    let hidden = |out: &Out| out.commands.iter().any(|(id, command)| *id != ViewportId::ROOT && *command == ViewportCommand::Visible(false));
    let first = frame(false, false);
    assert_ne!(builder_titled(&first, "tool").1.visible, Some(false), "the palette opens visible");
    assert!(!hidden(&first), "the palette shows before the pane opens");
    for _ in 0..3 {
        assert!(!hidden(&frame(false, false)), "the palette shows before the pane opens");
    }
    for _ in 0..4 {
        assert!(!hidden(&frame(true, false)), "the palette does not hide when the pane opens beside it");
    }
    let out = frame(true, true);
    assert!(!hidden(&out), "neither palette hides in the frame that opens the second");
    assert_ne!(builder_titled(&out, "second").1.visible, Some(false), "a palette opened beside the pane opens visible");
    for _ in 0..3 {
        assert!(!hidden(&frame(true, true)), "neither palette hides under the pane");
    }
}

/// A palette window stays shown while the root window shows a floating, modeless layer, as a canvas's contextual task bar
/// is: it takes keys within its own focus scope, but it is neither a popup nor a modal, so a click on the palette cannot
/// bring the palette over anything it guards.
#[trial]
fn a_palette_stays_shown_beside_a_floating_layer_of_the_root() {
    let windows = Windows::new();
    let frame = |floating: bool| {
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            if floating {
                let props = ContainerProps::new().mount(Mount::Layer(Overlay::floating().modeless()));
                Modal { common: Common::new(), props }.id_salt("bar").show(ui, |_, _| {});
            }
        })
    };
    // The palette's visibility as its window would have it: opened as its builder says, then each Visible command.
    let first = frame(false);
    let (tool, builder) = builder_titled(&first, "tool");
    let mut shown = builder.visible != Some(false);
    let follow = |shown: &mut bool, out: Out| {
        for (id, command) in out.commands {
            if let (true, ViewportCommand::Visible(visible)) = (id == tool, command) {
                *shown = visible;
            }
        }
    };
    follow(&mut shown, first);
    for _ in 0..3 {
        follow(&mut shown, frame(false));
    }
    assert!(shown, "the palette shows before the floating layer opens");
    for _ in 0..4 {
        follow(&mut shown, frame(true));
    }
    assert!(shown, "the palette is not hidden beside the floating layer");
}

/// Whether the palette titled "tool" shows after each frame of `menu` (opened on the frames it is true), with the main
/// window's inside at the desktop's corner and the palette's window at `palette`.
fn palette_shown_beside_a_menu_of_the_root(palette: Rect, menu: &[bool]) -> Vec<bool> {
    let root = ViewportInfo { inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))), ..ViewportInfo::default() };
    let palette = ViewportInfo { inner_rect: Some(palette), outer_rect: Some(palette), ..ViewportInfo::default() };
    palette_shown_beside_a_root_menu_in(Windows::new(), root, palette, menu)
}

/// [`palette_shown_beside_a_menu_of_the_root`] in `windows`, with the main window's info `root` and the palette's
/// window info `palette`.
fn palette_shown_beside_a_root_menu_in(windows: Windows, root: ViewportInfo, palette: ViewportInfo, menu: &[bool]) -> Vec<bool> {
    windows.root_info(root);
    let frame = |open: bool| {
        // The palette's window stays where the user put it, whatever size its empty body asks for.
        windows.child_info(palette.clone());
        windows.frame(vec![], vec![], |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            if open {
                Modal { common: Common::new(), props: menu_layer() }.id_salt("menu").show(ui, |ui, _| {
                    ui.label("Item");
                });
            }
        })
    };
    let first = frame(false);
    let (tool, builder) = builder_titled(&first, "tool");
    let mut shown = builder.visible != Some(false);
    let mut seen = Vec::new();
    for out in [first].into_iter().chain(menu.iter().map(|open| frame(*open))) {
        for (id, command) in out.commands {
            if let (true, ViewportCommand::Visible(visible)) = (id == tool, command) {
                shown = visible;
            }
        }
        seen.push(shown);
    }
    seen
}

/// A palette window away from a menu the root window shows stays shown while the menu is open: only a popup over a
/// palette's window hides it.
#[trial]
fn a_palette_away_from_a_menu_of_the_root_stays_shown() {
    let palette = Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(150.0, 300.0));
    let seen = palette_shown_beside_a_menu_of_the_root(palette, &[false, false, false, true, true, true, true]);
    assert!(seen.iter().all(|shown| *shown), "the palette shows in every frame: {seen:?}");
}

/// On macOS a window's points are the desktop points every window shares, whatever its display's backing scale: a
/// palette on a 1x display stays shown beside a menu of a main window on a 2x display, even where the two windows'
/// rects scaled to their own pixels would overlap.
#[trial]
fn a_palette_on_another_density_away_from_a_root_menu_stays_shown_on_macos() {
    let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let main = Rect::from_min_size(Pos2::new(400.0, 0.0), Vec2::new(400.0, 600.0));
    let root = ViewportInfo { inner_rect: Some(main), outer_rect: Some(main), native_pixels_per_point: Some(2.0), ..ViewportInfo::default() };
    let palette = Rect::from_min_size(Pos2::new(850.0, 100.0), Vec2::new(150.0, 300.0));
    let palette =
        ViewportInfo { inner_rect: Some(palette), outer_rect: Some(palette), native_pixels_per_point: Some(1.0), ..ViewportInfo::default() };
    let seen = palette_shown_beside_a_root_menu_in(windows, root, palette, &[false, false, false, true, true, true, true]);
    assert!(seen.iter().all(|shown| *shown), "the palette shows in every frame: {seen:?}");
}

/// A palette window under a menu the root window shows hides while the menu is open and returns once it closes.
#[trial]
fn a_palette_under_a_menu_of_the_root_hides_until_it_closes() {
    let palette = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(300.0, 300.0));
    let seen = palette_shown_beside_a_menu_of_the_root(palette, &[false, false, false, true, true, true, false, false, false]);
    assert!(seen[..4].iter().all(|shown| *shown), "the palette shows before the menu opens: {seen:?}");
    assert!(!seen[6], "the palette hides under the open menu: {seen:?}");
    assert!(seen[9], "the palette returns once the menu closed: {seen:?}");
}

/// A menu of the root window closes on a press in a palette window shown beside it.
#[trial]
fn a_menu_of_the_root_closes_on_a_press_in_a_palette_beside_it() {
    let windows = on_x11();
    windows.root_info(focus(true));
    let palette = Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(150.0, 300.0));
    let closed = RefCell::new(Vec::new());
    let frame = |child: Vec<Event>| {
        windows.child_info(ViewportInfo { inner_rect: Some(palette), outer_rect: Some(palette), focused: Some(true), ..ViewportInfo::default() });
        windows.frame(vec![], child, |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("menu").show(ui, |_, _| {});
        })
    };
    let at = Pos2::new(20.0, 20.0);
    for _ in 0..4 {
        frame(vec![]);
    }
    frame(vec![moved(at)]);
    assert_eq!(*closed.borrow(), [], "the menu stays open without a press");
    frame(vec![press(at), release(at)]);
    frame(vec![]);
    assert_eq!(closed.borrow().first(), Some(&CloseReason::Outside), "the press in the palette closes the menu");
}

/// A menu of a palette-level document window (a floating document kept above the main window) stays in that window
/// and closes on a press in the main window, as a menu of the main window does on a press in a palette.
#[trial]
fn a_menu_of_a_palette_level_document_window_closes_on_a_press_in_the_main_window() {
    let windows = on_x11();
    windows.root_info(focus(true));
    let document = Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(400.0, 300.0));
    let closed = RefCell::new(Vec::new());
    let frame = |root: Vec<Event>| {
        windows.child_info(ViewportInfo { inner_rect: Some(document), outer_rect: Some(document), focused: Some(true), ..ViewportInfo::default() });
        windows.frame(root, vec![], |ui| {
            Palette::new("document", Some(WindowSpec::document().level(WindowLevel::Palette))).show(ui, |ui, _| {
                Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("menu").show(ui, |_, _| {});
            });
        })
    };
    let at = Pos2::new(20.0, 20.0);
    for _ in 0..4 {
        frame(vec![]);
    }
    frame(vec![moved(at)]);
    assert_eq!(*closed.borrow(), [], "the menu stays open without a press");
    frame(vec![press(at), release(at)]);
    frame(vec![]);
    assert_eq!(closed.borrow().first(), Some(&CloseReason::Outside), "the press in the main window closes the menu");
}

/// The press in the main window that opens a menu of a document window does not close it, though the document
/// window, shown later, has run fewer passes than the main window: presses and the menu are ordered by root frame.
#[trial]
fn a_main_window_press_that_opens_a_document_window_menu_leaves_it_open() {
    let windows = on_x11();
    windows.root_info(focus(true));
    let document = Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(400.0, 300.0));
    let closed = RefCell::new(Vec::new());
    let shown = Cell::new(false);
    let open = Cell::new(false);
    let frame = |root: Vec<Event>| {
        windows.child_info(ViewportInfo { inner_rect: Some(document), outer_rect: Some(document), focused: Some(false), ..ViewportInfo::default() });
        windows.frame(root, vec![], |ui| {
            if shown.get() {
                Palette::new("document", Some(WindowSpec::document().level(WindowLevel::Palette))).show(ui, |ui, _| {
                    if open.get() {
                        Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("menu").show(ui, |_, _| {});
                    }
                });
            }
        })
    };
    let at = Pos2::new(20.0, 20.0);
    for _ in 0..8 {
        frame(vec![]);
    }
    shown.set(true);
    for _ in 0..3 {
        frame(vec![]);
    }
    frame(vec![moved(at)]);
    open.set(true);
    frame(vec![press(at), release(at)]);
    for _ in 0..3 {
        frame(vec![]);
    }
    assert_eq!(*closed.borrow(), [], "the press that opened the menu leaves it open");
}

/// An absorbing menu of the root closes on secondary and middle presses that also reach the palette beside it.
#[trial]
fn an_absorbing_root_menu_closes_on_other_buttons_in_a_palette() {
    for button in [egui::PointerButton::Secondary, egui::PointerButton::Middle] {
        let windows = on_x11();
        windows.root_info(focus(true));
        let palette = Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(150.0, 300.0));
        let closed = RefCell::new(Vec::new());
        let received = Cell::new(false);
        let frame = |child: Vec<Event>| {
            windows.child_info(ViewportInfo { inner_rect: Some(palette), outer_rect: Some(palette), focused: Some(true), ..ViewportInfo::default() });
            windows.frame(vec![], child, |ui| {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                    received.set(received.get() || ui.ctx().input(|input| input.pointer.button_pressed(button)));
                });
                Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("menu").show(ui, |_, _| {});
            })
        };
        for _ in 0..4 {
            frame(vec![]);
        }
        assert_eq!(*closed.borrow(), [], "the menu stays open without a press");
        let at = Pos2::new(20.0, 20.0);
        frame(vec![
            moved(at),
            Event::PointerButton { pos: at, button, pressed: true, modifiers: egui::Modifiers::NONE },
            Event::PointerButton { pos: at, button, pressed: false, modifiers: egui::Modifiers::NONE },
        ]);
        frame(vec![]);
        assert!(received.get(), "the {button:?} press reaches the palette");
        assert_eq!(closed.borrow().first(), Some(&CloseReason::Outside), "the {button:?} press closes the menu");
    }
}

/// A palette press that opens a root menu leaves it open through a discard pass and later frames.
#[trial]
fn a_palette_press_does_not_dismiss_the_root_menu_it_opens() {
    let windows = on_x11();
    windows.root_info(focus(true));
    let palette = Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(150.0, 300.0));
    let open = Cell::new(false);
    let closed = RefCell::new(Vec::new());
    let frame = |child: Vec<Event>, discard: bool| {
        let discard = Cell::new(discard);
        windows.child_info(ViewportInfo { inner_rect: Some(palette), outer_rect: Some(palette), focused: Some(true), ..ViewportInfo::default() });
        windows.frame(vec![], child, |ui| {
            Palette::new("tool", Some(WindowSpec::tool())).show(ui, |ui, _| {
                if ui.ctx().input(|input| input.pointer.primary_pressed()) {
                    open.set(true);
                }
            });
            if open.get() {
                Capture { common: Common::new(), props: menu_layer(), closed: &closed }.id_salt("menu").show(ui, |_, _| {});
            }
            if discard.take() {
                craft_ui::runtime::frame::discard_pass(ui.ctx(), "test");
            }
        })
    };
    for _ in 0..4 {
        frame(vec![], false);
    }
    let at = Pos2::new(20.0, 20.0);
    frame(vec![moved(at), press(at), release(at)], true);
    assert!(open.get(), "the palette press opens the root menu");
    assert_eq!(*closed.borrow(), [], "the opening press leaves the menu open through the discard pass");
    for _ in 0..3 {
        frame(vec![], false);
    }
    assert_eq!(*closed.borrow(), [], "the opening press leaves the menu open in later frames");
    frame(vec![press(at), release(at)], false);
    frame(vec![], false);
    assert_eq!(closed.borrow().first(), Some(&CloseReason::Outside), "a later palette press closes the menu");
}

/// A palette that opens while the palettes still yield to a modal or popup of the root window that has just closed
/// opens hidden and appears in the frames after.
#[trial]
fn a_palette_opened_as_the_roots_modal_or_popup_closes_appears() {
    let windows = Windows::new();
    let frame = |modal: bool, palette: bool| {
        windows.frame(vec![], vec![], |ui| {
            if modal {
                let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
            }
            if palette {
                Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
            }
        })
    };
    for _ in 0..3 {
        frame(true, false);
    }
    frame(false, false);
    let out = frame(false, true);
    let (tool, builder) = builder_titled(&out, "tool");
    let mut shown = builder.visible != Some(false);
    assert!(!shown, "it opens hidden while the palettes yield");
    for out in [out].into_iter().chain((0..3).map(|_| frame(false, true))) {
        for (id, command) in out.commands {
            if let (true, ViewportCommand::Visible(visible)) = (id == tool, command) {
                shown = visible;
            }
        }
    }
    assert!(shown, "it appears once the modal is gone");
}

/// A key automation holds is in `keys::held` while it is held and not after its release.
#[trial]
fn a_key_held_by_automation_reads_as_held() {
    let windows = Windows::new();
    let host = WindowHost::of(&windows.ctx);
    let seen = RefCell::new(Vec::new());
    let frame = || {
        windows.frame(vec![], vec![], |ui| *seen.borrow_mut() = craft_ui::runtime::keys::held(ui.ctx()));
    };
    frame();
    host.inject_hold(ViewportId::ROOT, Key::A);
    for _ in 0..3 {
        frame();
    }
    assert_eq!(*seen.borrow(), [Key::A], "the held key reads as down");
    host.inject_let_go(ViewportId::ROOT, Key::A);
    for _ in 0..3 {
        frame();
    }
    assert!(seen.borrow().is_empty(), "the released key reads as up");
}

/// SG-30: X11 rejects a window title that holds a NUL, so `act` drops every NUL before it compares the title with the
/// one it sent last: the window gets the title without it, a title sent again (or differing only by NULs) sends no
/// second command, and a changed title sends one.
#[trial]
fn a_title_with_nul_reaches_the_window_without_it() {
    use craft_ui::runtime::windows::{WindowAction, act};
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::X11).caps(Caps::native(Os::Linux));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(NoWindows)));
    windows.frame(vec![], vec![], |_| {});
    // The titles one frame that asks for `title` sends to the main window, over every pass of the frame.
    let send = |title: &str| -> Vec<String> {
        let out = windows.frame(vec![], vec![], |ui| {
            act(ui.ctx(), ViewportId::ROOT, WindowAction::SetTitle(title.to_owned()));
        });
        out.commands
            .iter()
            .filter_map(|(id, command)| match command {
                ViewportCommand::Title(sent) if *id == ViewportId::ROOT => Some(sent.clone()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(send("Report\0 draft.docx"), ["Report draft.docx"], "the window gets the title without its NUL");
    assert!(send("Report\0 draft.docx").is_empty(), "the same title again sends nothing");
    assert!(send("Report draft.docx").is_empty(), "a title that differs only by NULs is the one already sent");
    assert_eq!(send("Notes.docx"), ["Notes.docx"], "a changed title is sent");
    assert_eq!(send("\0Report\0\0 draft.docx\0"), ["Report draft.docx"], "a title changed back is sent again, every NUL dropped");
}

/// A double click on the move band of an app-drawn frame follows the desktop's setting (GNOME's
/// `action-double-click-titlebar` gives an integrated frame minimize or nothing), as a macOS inset frame follows
/// its own; a native frame leaves it to the OS.
#[trial]
fn a_double_click_on_an_app_drawn_frame_follows_the_setting() {
    use craft_host::target::DoubleClick;
    use craft_ui::runtime::windows::{WindowAction, double_click_action};
    use craft_window::policy::{CaptionFamily, Captions};
    let integrated = Frame::Integrated(Captions { family: CaptionFamily::Adwaita, layout: craft_window::Layout::default() });
    let inset = Frame::Inset(MacInset::default());
    for frame in [&integrated, &inset] {
        assert_eq!(double_click_action(frame, DoubleClick::Zoom, false), Some(WindowAction::SetMaximized(true)), "{frame:?}");
        assert_eq!(double_click_action(frame, DoubleClick::Zoom, true), Some(WindowAction::SetMaximized(false)), "{frame:?}");
        assert_eq!(double_click_action(frame, DoubleClick::Minimize, false), Some(WindowAction::Minimize), "{frame:?}");
        assert_eq!(double_click_action(frame, DoubleClick::Nothing, false), None, "{frame:?}");
    }
    assert_eq!(double_click_action(&Frame::Native, DoubleClick::Zoom, false), None, "the OS acts on its own frame");
}

/// What the hosted child window's passes saw: its last pass's pointer, events and OS files, and the clicks since the
/// last reset.
#[derive(Clone, Copy, Debug, Default)]
struct ChildSeen {
    pointer: bool,
    events: usize,
    files: usize,
    primary: bool,
    secondary: bool,
}

/// One frame of a root window that hosts the child window as an OS window with a 200-point click area at its origin:
/// `root` events go to the root, `events` and `dropped` files to the child. Returns whether the root knows the pointer.
fn hosted_frame(windows: &Windows, root: Vec<Event>, events: Vec<Event>, dropped: Vec<String>, seen: &Cell<ChildSeen>) -> bool {
    let root_pointer = Cell::new(false);
    windows.frame_with_files(root, events, FilesOver::Child, Vec::new(), dropped, |ui| {
        root_pointer.set(ui.ctx().input(|input| input.pointer.latest_pos().is_some()));
        ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
            let area = cui.allocate_rect(Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0)), egui::Sense::click());
            let (pointer, events, files) = cui.ctx().input(|input| {
                (input.pointer.latest_pos().is_some(), input.events.len(), input.raw.hovered_files.len() + input.raw.dropped_files.len())
            });
            let was = seen.get();
            seen.set(ChildSeen {
                pointer,
                events,
                files,
                primary: was.primary || area.clicked(),
                secondary: was.secondary || area.secondary_clicked(),
            });
        });
    });
    root_pointer.get()
}

/// A panel floated into its own OS window gets a macOS Control+Click as a secondary click, as the main window does:
/// the Control-click mapping runs on every hosted window's input, which eframe's `raw_input_hook` never sees.
#[trial]
fn a_control_click_in_a_hosted_window_is_a_secondary_click_on_macos() {
    let shell = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let seen = Cell::new(ChildSeen::default());
    let at = Pos2::new(50.0, 50.0);
    let control = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::CTRL };
    hosted_frame(&windows, vec![], vec![], vec![], &seen);
    hosted_frame(&windows, vec![], vec![moved(at)], vec![], &seen);
    hosted_frame(&windows, vec![], vec![control(true)], vec![], &seen);
    hosted_frame(&windows, vec![], vec![control(false)], vec![], &seen);
    hosted_frame(&windows, vec![], vec![], vec![], &seen);
    assert!(seen.get().secondary && !seen.get().primary, "the Control+Click is a secondary click there: {:?}", seen.get());
}

/// Dropped input excludes OS events and files in both windows, while injected clicks and close requests still arrive.
#[trial]
fn dropped_window_input_leaves_a_hosted_window_only_injected_input() {
    use craft_ui::runtime::frame::WindowInput;
    let at = Pos2::new(50.0, 50.0);
    for policy in [WindowInput::Live, WindowInput::Dropped] {
        let windows = Windows::new();
        windows.window_input(policy);
        let seen = Cell::new(ChildSeen::default());
        hosted_frame(&windows, vec![], vec![], vec![], &seen);
        let root_pointer = hosted_frame(&windows, vec![moved(at)], vec![moved(at)], vec!["clip.mov".to_owned()], &seen);
        assert_eq!(root_pointer, policy == WindowInput::Live, "{policy:?}: the root's pointer");
        let after_move = seen.get();
        hosted_frame(&windows, vec![], vec![press(at)], vec![], &seen);
        hosted_frame(&windows, vec![], vec![release(at)], vec![], &seen);
        hosted_frame(&windows, vec![], vec![], vec![], &seen);
        let live = policy == WindowInput::Live;
        assert_eq!(after_move.pointer, live, "{policy:?}: the window's pointer move {after_move:?}");
        assert_eq!(after_move.events > 0, live, "{policy:?}: the window's events {after_move:?}");
        assert_eq!(after_move.files > 0, live, "{policy:?}: the files dropped on the window {after_move:?}");
        assert_eq!(seen.get().primary, live, "{policy:?}: the window's own click {:?}", seen.get());

        seen.set(ChildSeen::default());
        let host = WindowHost::of(&windows.ctx);
        host.inject_click(child(), Pos2::new(60.0, 60.0), PointerButton::Primary, 1, Mods::NONE, false);
        for _ in 0..8 {
            hosted_frame(&windows, vec![], vec![], vec![], &seen);
        }
        assert!(seen.get().primary, "{policy:?}: the injected click reaches the window: {:?}", seen.get());

        let equivalent = Cell::new(false);
        let copy = craft_behavior::Intent::Edit(craft_behavior::EditCommand::Copy);
        let field = craft_ui::testing::focus::named_id("window_input_field");
        for _ in 0..3 {
            windows.frame(vec![], vec![], |ui| {
                craft_ui::testing::focus::widget(ui, field);
                craft_ui::testing::focus::register_stop(
                    ui.ctx(),
                    craft_ui::testing::focus::Stop::new(field, craft_ui::runtime::focus::KeyUse::of(craft_behavior::Input::Text)),
                );
                craft_ui::runtime::focus::request(ui.ctx(), craft_ui::runtime::focus::FocusTarget::Id(field));
            });
        }
        host.key_equivalent(ViewportId::ROOT, craft_ui::runtime::windows::KeyEquivalent::Copy);
        windows.frame(vec![], vec![], |ui| {
            equivalent.set(craft_ui::runtime::keys::intents_of(ui.ctx(), Some(field), false).take(copy.clone()));
        });
        assert_eq!(equivalent.get(), live, "{policy:?}: native key equivalent");
        windows.window_input(WindowInput::Live);
        windows.frame(vec![], vec![], |ui| {
            assert!(!craft_ui::runtime::keys::intents_of(ui.ctx(), Some(field), false).take(copy.clone()), "a dropped equivalent is not replayed");
        });
        windows.window_input(policy);

        let root_files = Cell::new(false);
        let root_click = Cell::new(false);
        let close = Cell::new(false);
        windows.root_info(ViewportInfo { events: vec![ViewportEvent::Close], ..ViewportInfo::default() });
        windows.frame_with_files(vec![], vec![], FilesOver::Root, vec![], vec!["clip.mov".to_owned()], |ui| {
            root_files.set(root_files.get() || ui.ctx().input(|input| !input.raw.dropped_files.is_empty()));
            close.set(close.get() || ui.ctx().input(|input| input.viewport().close_requested()));
        });
        assert_eq!(root_files.get(), live, "{policy:?}: root files");
        assert!(close.get(), "{policy:?}: close request survives");
        windows.root_info(ViewportInfo::default());
        host.inject_click(ViewportId::ROOT, Pos2::new(60.0, 60.0), PointerButton::Primary, 1, Mods::NONE, false);
        for _ in 0..8 {
            windows.frame(vec![], vec![], |ui| {
                let area = ui.allocate_rect(Rect::from_min_size(Pos2::ZERO, Vec2::splat(200.0)), egui::Sense::click());
                root_click.set(root_click.get() || area.clicked());
            });
        }
        assert!(root_click.get(), "{policy:?}: injected root click");
    }
}

/// A child window that one pass of a frame leaves out and the next shows again, as a popup that closes and opens
/// again within a frame, while its OS window stays open: egui drops the viewport and counts its passes from zero again.
/// A component that the window shows before it closes, and again from its third pass after it opens, runs once in
/// each of its passes, as it would in a window opened for the first time.
#[trial]
fn a_child_window_shown_again_in_a_later_pass_of_its_frame_runs_its_component_once_a_pass() {
    let windows = Windows::new();
    let seen = RefCell::new(Seen::default());
    // The window's passes in each frame: 0, 1 and 2 with the component; it opens again as pass 0 in the second pass
    // of frame 3, then 1 without the component and 2 and 3 with it.
    let frames = [(false, true), (false, true), (false, true), (true, false), (false, false), (false, true), (false, true)];
    for (frame, (reopens, shows)) in frames.into_iter().enumerate() {
        let mut passes = 0;
        windows.frame(vec![], vec![], |ui| {
            passes += 1;
            if reopens && passes == 1 {
                ui.ctx().request_discard("the child window opens again in the next pass");
                return;
            }
            ui.ctx().show_viewport_immediate(child(), ViewportBuilder::default(), |cui, _| {
                if shows {
                    Probe::new(&seen).label("Kid").id_salt("kid").show(cui);
                }
            });
        });
        assert_eq!(passes, if reopens { 2 } else { 1 }, "frame {frame}");
    }
    assert!(seen.borrow().id.is_some(), "the child window ran its component");
}
